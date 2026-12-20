use std::{ffi::OsStr, path::Path};

use tokio_util::sync::CancellationToken;

use crate::{
    archive::remote_zip::{RemoteZipEntry, MIN_BUDGET_ARCHIVE},
    dropbox::{DropboxEntry, DropboxError, DropboxPath, DropboxResult},
    mesh::{is_mesh_ext, is_sliced_3mf_name},
    scanner::{
        attr_guard::{EntryMetadata, RawWin32AttrFlags},
        exclusions::{is_excluded, supported_extension},
        grouping::group,
    },
};

use super::*;

struct RemoteFile {
    size: i64,
    modified: Option<i64>,
    rev: String,
    hash: Option<String>,
}

struct Item {
    name: String,
    file: Option<RemoteFile>,
}

type Inventory = BTreeMap<String, Item>;

pub(crate) fn write_dropbox_delta(
    db: &Database,
    source_id: i64,
    path: &str,
    cursor: &str,
    full: bool,
    delta: Vec<DropboxEntry>,
    cancel: &CancellationToken,
) -> DropboxResult<(IndexerBatchUpdatedEvent, u64)> {
    let mut cancelled = false;
    let result = db.with_writer(|conn| {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let history = scan_history_in(&tx, source_id)?;
        let (root, source_name) = source(&tx, source_id)?;
        let mut inventory = if full { Inventory::new() } else { read_inventory(&tx, source_id, &root)? };
        let source_key = path.to_lowercase();
        for entry in delta {
            apply(&mut inventory, &source_key, entry)?;
        }
        // Missing parents are possible after folding previous technical directories into a pack.
        let mut directories = BTreeMap::from([(String::new(), String::new())]);
        let mut entries = Vec::with_capacity(inventory.len() + 1);
        entries.push(InventoryEntry::Directory { rel_path: String::new(), name: source_name.clone(), opaque: false });
        upsert_folder(&tx, source_id, "", &source_name, true)?;
        let mut files = 0;
        let mut old_files = file_uris(&tx, source_id, &root)?;
        for (key, item) in inventory {
            if cancel.is_cancelled() {
                cancelled = true;
                return Err(IpcError::InternalError);
            }
            // Use one display spelling per ancestor. Dropbox path_display may vary in ancestor case.
            let parent = parent_path(&key);
            let display_parent = directories.get(parent).ok_or(IpcError::InvalidPath)?;
            let rel = if display_parent.is_empty() { item.name.clone() } else { format!("{display_parent}/{}", item.name) };
            if let Some(file) = item.file {
                let Some(ext) = supported_extension(Path::new(&item.name)) else { continue };
                let folder = folder_id(&tx, source_id, display_parent)?;
                let uri = local_uri(&root, &rel);
                let provisional = if let Some(old) = old_files.remove(&key) {
                    if old != rel {
                        // Case-only renames change the URI but keep the SQLite file and its cached metadata.
                        let old = local_uri(&root, &old);
                        let (parent, model, folder) = tx.prepare_cached("UPDATE files SET uri=?2,filename=?3 WHERE uri=?1 RETURNING id,model_id,folder_id")?
                            .query_row(params![old, uri, item.name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                        tx.prepare_cached("UPDATE models SET canonical_uri=?2 WHERE canonical_uri=?1 AND container_kind<>'folder_pack'")?.execute(params![old, uri])?;
                        if let Some(model) = model { invalidate_model(&tx, model)?; }
                        if ext == "zip" { update_archive_children(&tx, parent, model, folder, &uri)?; }
                    }
                    None
                } else if is_image(&ext) {
                    None
                } else {
                    let kind = if ext == "zip" { "zip_archive" } else { "single_file" };
                    Some(upsert_model(&tx, (source_id, &source_name), folder, display_parent, kind, &uri, &item.name, &ext, false)?)
                };
                let metadata = EntryMetadata { flags: RawWin32AttrFlags { file_attributes: 0, is_symlink: false, reparse_tag: None }, is_dir: false, is_file: true, size_bytes: file.size.try_into().map_err(|_| IpcError::InvalidPath)?, mtime_unix: file.modified, mtime_subsec_nanos: None };
                upsert_file(&tx, (source_id, folder, provisional), &uri, &item.name, &ext, file)?;
                entries.push(InventoryEntry::File { rel_path: rel, name: item.name, ext, metadata });
                files += 1;
            } else {
                upsert_folder(&tx, source_id, &rel, &item.name, true)?;
                directories.insert(key, rel.clone());
                entries.push(InventoryEntry::Directory { rel_path: rel, name: item.name, opaque: false });
            }
        }
        let coverage = WalkCoverage::default();
        let grouping = group(&entries, &coverage, |path| {
            history.get(path).is_some_and(|model| model.pack)
        });
        write_groups_in(&tx, source_id, &grouping, &entries, &history)?;
        let event = finish_scan_in(&tx, source_id, &entries, &grouping, &history, &coverage)?;
        if cancel.is_cancelled() {
            cancelled = true;
            return Err(IpcError::InternalError);
        }
        // One atomic publication: readers never see a cursor or catalog from a partial pass.
        tx.execute("UPDATE sources SET cursor_token=?2 WHERE id=?1", params![source_id, cursor])?;
        tx.commit()?;
        Ok((event, files))
    });
    if cancelled {
        Err(DropboxError::Cancelled)
    } else {
        result.map_err(Into::into)
    }
}

fn file_uris(
    tx: &Transaction<'_>,
    source: i64,
    root: &str,
) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut stmt =
        tx.prepare("SELECT uri FROM files WHERE source_id=?1 AND parent_archive_id IS NULL")?;
    let mut paths = BTreeMap::new();
    for uri in stmt.query_map([source], |r| r.get::<_, String>(0))? {
        let uri = uri?;
        let path = source_relative(root, &uri)?;
        paths.insert(path.to_lowercase(), path.to_owned());
    }
    Ok(paths)
}

fn read_inventory(tx: &Transaction<'_>, source: i64, root: &str) -> Result<Inventory, IpcError> {
    let mut inventory = Inventory::new();
    let mut dirs =
        tx.prepare("SELECT rel_path FROM folders WHERE source_id=?1 AND rel_path<>''")?;
    for dir in dirs.query_map([source], |r| r.get::<_, String>(0))? {
        let dir = dir?;
        insert_ancestors(&mut inventory, &dir);
        inventory.insert(
            dir.to_lowercase(),
            Item {
                name: leaf(&dir).to_owned(),
                file: None,
            },
        );
    }
    let mut files = tx.prepare("SELECT uri,size_bytes,mtime_unix,dropbox_rev,content_hash FROM files WHERE source_id=?1 AND parent_archive_id IS NULL")?;
    let mut rows = files.query([source])?;
    while let Some(row) = rows.next()? {
        let uri: String = row.get(0)?;
        let rel = source_relative(root, &uri)?;
        insert_ancestors(&mut inventory, rel);
        inventory.insert(
            rel.to_lowercase(),
            Item {
                name: leaf(rel).to_owned(),
                file: Some(RemoteFile {
                    size: row.get(1)?,
                    modified: row.get(2)?,
                    rev: row.get(3)?,
                    hash: row.get(4)?,
                }),
            },
        );
    }
    Ok(inventory)
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn insert_ancestors(inventory: &mut Inventory, rel: &str) {
    let mut parent = parent_path(rel);
    while !parent.is_empty() {
        inventory
            .entry(parent.to_lowercase())
            .or_insert_with(|| Item {
                name: leaf(parent).to_owned(),
                file: None,
            });
        parent = parent_path(parent);
    }
}

fn remove_branch(inventory: &mut Inventory, key: &str) {
    inventory.remove(key);
    let prefix = format!("{key}/");
    let descendants = inventory
        .range(prefix.clone()..)
        .take_while(|(k, _)| k.starts_with(&prefix))
        .map(|(k, _)| k.clone())
        .collect::<Vec<_>>();
    for key in descendants {
        inventory.remove(&key);
    }
}

fn relative_path<'a>(
    root: &str,
    path: &'a DropboxPath,
) -> DropboxResult<Option<(&'a str, &'a str)>> {
    let key = path.path_normalized.as_str();
    let display = path.path_display.as_str();
    if key == root {
        return Ok(None);
    }
    let key = key
        .strip_prefix(root)
        .and_then(|s| s.strip_prefix('/'))
        .ok_or(IpcError::InvalidPath)?;
    let root_depth = root.bytes().filter(|&b| b == b'/').count();
    let display = display
        .strip_prefix('/')
        .and_then(|mut s| {
            for _ in 0..root_depth {
                s = s.split_once('/')?.1;
            }
            Some(s)
        })
        .ok_or(IpcError::InvalidPath)?;
    if display.to_lowercase() != key
        || display.split('/').any(|s| {
            s.is_empty()
                || matches!(s, "." | "..")
                || s.contains('\\')
                || s.chars().any(char::is_control)
        })
    {
        return Err(IpcError::InvalidPath.into());
    }
    Ok(Some((key, display)))
}

fn apply(inventory: &mut Inventory, root: &str, entry: DropboxEntry) -> Result<(), IpcError> {
    let (path, file, deleted) = match entry {
        DropboxEntry::Folder(path) => (path, None, false),
        DropboxEntry::Deleted(path) => (path, None, true),
        DropboxEntry::File {
            path,
            size_bytes,
            content_hash,
            rev,
            modified_at_unix,
        } => (
            path,
            Some(RemoteFile {
                size: size_bytes.try_into().map_err(|_| IpcError::InvalidPath)?,
                modified: modified_at_unix,
                rev,
                hash: content_hash,
            }),
            false,
        ),
    };
    let Some((key, display)) = relative_path(root, &path).map_err(IpcError::from)? else {
        if deleted {
            inventory.clear();
        }
        return Ok(());
    };
    if deleted || file.is_some() {
        remove_branch(inventory, key);
    }
    if deleted
        || display.split('/').any(|s| is_excluded(OsStr::new(s)))
        || (file.is_some() && supported_extension(Path::new(leaf(display))).is_none())
    {
        return Ok(());
    }
    insert_ancestors(inventory, display);
    inventory.insert(
        key.to_owned(),
        Item {
            name: leaf(display).to_owned(),
            file,
        },
    );
    Ok(())
}

// Retain the original payload-bearing rows, including their ZIP children and references.
pub(super) fn relocate_remote_members(
    tx: &Transaction<'_>,
    original: i64,
    destination: i64,
) -> rusqlite::Result<Vec<i64>> {
    let mut stmt = tx.prepare_cached("WITH members AS (
        SELECT id,model_id,content_hash,size_bytes,ext,uri,folder_id,filename,rel_path,dropbox_rev,mtime_unix,
        row_number() OVER (PARTITION BY model_id,content_hash,size_bytes,ext ORDER BY rel_path,id) AS slot
        FROM files WHERE model_id IN (?1,?2) AND storage_state='dropbox_remote' AND content_hash IS NOT NULL
    ) SELECT o.id,n.id,n.uri,n.folder_id,n.filename,n.rel_path,n.ext,n.dropbox_rev,n.mtime_unix
      FROM members o JOIN members n USING(content_hash,size_bytes,ext,slot)
      WHERE o.model_id=?1 AND n.model_id=?2")?;
    let pairs = stmt
        .query_map(params![original, destination], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<i64>>(8)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut preserved = Vec::with_capacity(pairs.len());
    for (old, new, uri, folder, name, rel, ext, revision, modified) in pairs {
        delete_disk_files(tx, &[new])?;
        tx.prepare_cached("UPDATE files SET model_id=?2,uri=?3,folder_id=?4,filename=?5,rel_path=?6,dropbox_rev=?7,mtime_unix=?8 WHERE id=?1")?
            .execute(params![old, destination, uri, folder, name, rel, revision, modified])?;
        tx.prepare_cached(
            "UPDATE models SET primary_file_id=?3 WHERE id=?1 AND primary_file_id=?2",
        )?
        .execute(params![destination, new, old])?;
        invalidate_model(tx, original)?;
        invalidate_model(tx, destination)?;
        sync_file_fts(tx, old)?;
        if ext == "zip" {
            update_archive_children(tx, old, Some(destination), folder, &uri)?;
        }
        preserved.push(old);
    }
    Ok(preserved)
}

fn update_archive_children(
    tx: &Transaction<'_>,
    parent: i64,
    model: Option<i64>,
    folder: i64,
    uri: &str,
) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare_cached("SELECT id,rel_path FROM files WHERE parent_archive_id=?1")?;
    let children = stmt
        .query_map([parent], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, path) in children {
        tx.prepare_cached("UPDATE files SET model_id=?2,folder_id=?3,uri=?4 WHERE id=?1")?
            .execute(params![id, model, folder, zip_uri(uri, &path)])?;
        sync_file_fts(tx, id)?;
    }
    Ok(())
}

pub(crate) enum ArchiveAttempt {
    Start,
    NotPending,
    QuotaSpent,
}

// Keep work pending until its outcome is committed. A retry or restart must not clear the
// shared ledger: every automatic Range charges its requested length before I/O.
pub(crate) fn prepare_remote_archive(
    db: &Database,
    asset: &CatalogAsset,
) -> Result<ArchiveAttempt, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let changed = tx.execute("UPDATE files SET preview_state='pending' WHERE id=?1 AND source_id=?2
            AND storage_state='dropbox_remote' AND (index_pass=1 OR preview_state='pending')", params![asset.id, asset.source_id])?;
        let action = if changed == 0 { ArchiveAttempt::NotPending } else if asset.size < MIN_BUDGET_ARCHIVE {
            ArchiveAttempt::Start
        } else {
            tx.execute("INSERT INTO remote_archive_attempts(account_id,revision,content_hash,size_bytes)
                SELECT s.account_id,f.dropbox_rev,coalesce(f.content_hash,''),f.size_bytes FROM files f JOIN sources s ON s.id=f.source_id
                WHERE f.id=?1 ON CONFLICT DO NOTHING", [asset.id])?;
            let remaining: bool = tx.query_row("SELECT a.spent_bytes < (a.size_bytes-1)/50
                FROM files f JOIN sources s ON s.id=f.source_id JOIN remote_archive_attempts a
                  ON (a.account_id,a.revision,a.content_hash,a.size_bytes) =
                     (s.account_id,f.dropbox_rev,coalesce(f.content_hash,''),f.size_bytes)
                WHERE f.id=?1", [asset.id], |r| r.get(0))?;
            if remaining { ArchiveAttempt::Start } else { ArchiveAttempt::QuotaSpent }
        };
        tx.commit()?;
        Ok(action)
    })
}

pub(crate) fn write_remote_zip_entries(
    db: &Database,
    parent: &CatalogAsset,
    entries: &[RemoteZipEntry],
) -> Result<Vec<Option<(i64, String)>>, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let (root, _) = source(&tx, parent.source_id)?;
        let (uri, folder, model): (String, i64, Option<i64>) = tx.query_row("SELECT uri,folder_id,model_id FROM files WHERE id=?1 AND source_id=?2 AND storage_state='dropbox_remote' AND ext='zip'", params![parent.id, parent.source_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let mut stmt = tx.prepare_cached("INSERT INTO files(model_id,source_id,folder_id,parent_archive_id,uri,rel_path,filename,ext,storage_state,size_bytes,zip_entry_csize,zip_entry_offset,zip_entry_method,index_pass,preview_state,geometry_state)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'zip_entry',?9,?10,?11,?12,2,?13,?14)
            ON CONFLICT(uri) DO NOTHING RETURNING id")?;
        let mut pending = tx.prepare_cached("SELECT id FROM files WHERE uri=?1 AND preview_state='pending'")?;
        let mut indexed = Vec::with_capacity(entries.len());
        let mut added = false;
        for entry in entries {
            let name = leaf(&entry.path);
            let ext = Path::new(name).extension().and_then(OsStr::to_str).unwrap_or_default().to_ascii_lowercase();
            let preview = if is_image(&ext) || matches!(ext.as_str(), "lys" | "lyt") { "pending" } else { "not_applicable" };
            let geometry = if is_mesh_ext(&ext) && !is_sliced_3mf_name(&ext, name) { "pending" } else { "not_applicable" };
            let signed = |value| i64::try_from(value).map_err(|_| IpcError::CorruptMeshOrAsset);
            let member_uri = zip_uri(&uri, &entry.path);
            let id = stmt.query_row(params![model, parent.source_id, folder, parent.id, member_uri, entry.path, name, ext, signed(entry.size)?, signed(entry.compressed_size)?, signed(entry.offset)?, entry.method, preview, geometry], |row| row.get(0)).optional()?;
            if let Some(id) = id {
                added = true;
                sync_file_fts(&tx, id)?;
                indexed.push((preview == "pending").then_some((id, ext)));
            } else {
                indexed.push(pending.query_row([member_uri], |row| row.get(0)).optional()?.map(|id| (id, ext)));
            }
        }
        drop((stmt, pending));
        if let Some(model) = model.filter(|_| added) {
            tx.execute("UPDATE models SET taxonomy_version=0 WHERE id=?1", [model])?;
            sync_model(&tx, &root, model)?;
        }
        tx.commit()?;
        Ok(indexed)
    })
}

pub(crate) fn write_remote_entry_preview(
    db: &Database,
    parent: &CatalogAsset,
    id: i64,
    ext: &str,
    preview: Result<Preview, IpcError>,
) -> Result<Vec<IndexerBatchUpdatedEvent>, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let mut changes = ThumbnailChanges::default();
        if parent.is_current(&tx)?
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE id=?1 AND parent_archive_id=?2)",
                params![id, parent.id],
                |r| r.get::<_, bool>(0),
            )?
        {
            write_preview(&tx, &mut changes, id, parent.model_id, ext, &preview)?;
        }
        changes.refresh(&tx, false)?;
        tx.commit()?;
        Ok(changes.into_events().collect())
    })
}

pub(crate) fn finish_remote_archive(
    db: &Database,
    parent: &CatalogAsset,
    preview: Result<Preview, IpcError>,
) -> Result<Vec<IndexerBatchUpdatedEvent>, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let mut changes = ThumbnailChanges::default();
        let current=parent.is_current(&tx)?;
        if current {
            if parent.ext == "zip" {
                tx.execute("UPDATE files SET preview_state='skipped' WHERE parent_archive_id=?1 AND preview_state='pending'", [parent.id])?;
            }
            write_preview(&tx, &mut changes, parent.id, parent.model_id, &parent.ext, &preview)?;
            if let Some(model)=parent.model_id { refresh_hero(&tx,model)?; }
        }
        changes.refresh(&tx, false)?;
        let event = changes.event(parent.source_id);
        event.updated_model_ids.extend(parent.model_id.filter(|_| current));
        event.preview_only = false;
        tx.commit()?;
        Ok(changes.into_events().collect())
    })
}

pub(super) fn zip_uri(parent: &str, path: &str) -> String {
    let parent = parent.replace('%', "%25").replace('#', "%23");
    format!("zip://{parent}#{path}")
}

fn upsert_file(
    tx: &Transaction<'_>,
    (source, folder, provisional): (i64, i64, Option<i64>),
    uri: &str,
    name: &str,
    ext: &str,
    file: RemoteFile,
) -> rusqlite::Result<()> {
    let preview = if is_image(ext) || matches!(ext, "3mf" | "lys" | "lyt") {
        "pending"
    } else {
        "not_applicable"
    };
    let geometry = if is_mesh_ext(ext) && !is_sliced_3mf_name(ext, name) {
        "pending"
    } else {
        "not_applicable"
    };
    let changed = tx.prepare_cached(
        "INSERT INTO files(source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes,mtime_unix,content_hash,dropbox_rev,index_pass,preview_state,geometry_state,model_id)
         VALUES(?1,?2,?3,?4,?4,?5,'dropbox_remote',?6,?7,?8,?9,1,?10,?11,
             coalesce(?12,(SELECT model_id FROM files WHERE uri=?3)))
         ON CONFLICT(uri) DO UPDATE SET size_bytes=excluded.size_bytes,mtime_unix=excluded.mtime_unix,
             content_hash=excluded.content_hash,dropbox_rev=excluded.dropbox_rev,index_pass=1,
             preview_state=excluded.preview_state,geometry_state=excluded.geometry_state,
             cloud_geometry_selected=0,pass3_error=NULL,thumb_id=NULL,preview_rank=0,triangle_count=NULL,bbox_x_mm=NULL,bbox_y_mm=NULL,bbox_z_mm=NULL
         WHERE (files.size_bytes,files.content_hash) IS NOT (excluded.size_bytes,excluded.content_hash)
             OR (files.content_hash IS NULL AND files.dropbox_rev IS NOT excluded.dropbox_rev)
         RETURNING id,model_id",
    )?.query_row(params![source, folder, uri, name, ext, file.size, file.modified, file.hash, file.rev, preview, geometry, provisional], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))).optional()?;
    if changed.is_none() {
        let metadata_change = tx
            .prepare_cached(
                "UPDATE files SET dropbox_rev=?2,mtime_unix=?3
            WHERE uri=?1 AND (dropbox_rev,mtime_unix) IS NOT (?2,?3) RETURNING model_id",
            )?
            .query_row(params![uri, file.rev, file.modified], |r| {
                r.get::<_, Option<i64>>(0)
            })
            .optional()?;
        if let Some(Some(model)) = metadata_change {
            invalidate_model(tx, model)?;
        }
    }
    if let Some((id, model)) = changed {
        if ext == "zip" {
            tx.prepare_cached("DELETE FROM files_fts WHERE rowid IN (SELECT id FROM files WHERE parent_archive_id=?1)")?.execute([id])?;
            tx.prepare_cached("DELETE FROM files WHERE parent_archive_id=?1")?
                .execute([id])?;
        }
        if let Some(model) = model {
            tx.prepare_cached("DELETE FROM file_references WHERE file_id=?1")?
                .execute([id])?;
            invalidate_model(tx, model)?;
            refresh_hero(tx, model)?;
        }
    }
    Ok(())
}
