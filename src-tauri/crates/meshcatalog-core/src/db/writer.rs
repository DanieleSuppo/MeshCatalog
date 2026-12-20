use std::{
    collections::{BTreeMap, BTreeSet},
    time::SystemTime,
};

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::json;

use crate::{
    archive::zip_reader::ZipEntry,
    contracts::{IndexerBatchUpdatedEvent, TagOverrideAction},
    error::IpcError,
    hasher::{dropbox_fingerprint, fingerprint},
    scanner::{
        attr_guard::unix_seconds,
        grouping::{absorbable_candidate, is_image, parent_path, technical, Grouping},
        title::{contextual_display_title, stem},
        walker::{InventoryEntry, WalkCoverage},
    },
    taxonomy::{
        classify_model, creator_token, dictionary, role_path, unknown_print_tech,
        ClassificationInput, Evidence, Role, TaxonomyFile, SEARCH_BOUNDARY, TAXONOMY_RULES_VERSION,
    },
};

use super::{
    assets::CatalogAsset, Database, StoredScrubItem, FOLDER_MOSAIC_LIMIT, FOLDER_SCRUB_LIMIT,
};
use crate::thumbs::{
    extractors::Preview,
    selection::{self, Rank, Representation},
    CachedImage,
};

mod dropbox;
mod thumbnail_changes;
pub(crate) use dropbox::{
    finish_remote_archive, prepare_remote_archive, write_dropbox_delta, write_remote_entry_preview,
    write_remote_zip_entries, ArchiveAttempt,
};
pub(crate) use thumbnail_changes::ThumbnailChanges;

pub(super) fn sync_taxonomy_tags(connection: &mut Connection) -> rusqlite::Result<()> {
    let tx = connection.transaction()?;
    {
        let mut upsert = tx.prepare(
            "INSERT INTO tags (facet, slug, label_it, label_en) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(facet, slug) DO UPDATE SET label_it = excluded.label_it, label_en = excluded.label_en
             WHERE (tags.label_it, tags.label_en) IS NOT (excluded.label_it, excluded.label_en)",
        )?;
        for (facet, rule) in dictionary().vocabulary() {
            upsert.execute(params![
                facet.as_str(),
                rule.slug,
                rule.label_it,
                rule.label_en
            ])?;
        }
    }
    tx.commit()
}

pub(crate) fn write_previews(
    db: &Database,
    source_id: i64,
    batch: &[(CatalogAsset, Result<Preview, IpcError>)],
) -> Result<Vec<IndexerBatchUpdatedEvent>, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let mut models = BTreeSet::new();
        let mut changes = ThumbnailChanges::default();
        for (asset, preview) in batch {
            if asset.is_current(&tx)? {
                write_preview(
                    &tx,
                    &mut changes,
                    asset.id,
                    asset.model_id,
                    &asset.ext,
                    preview,
                )?;
                models.extend(asset.model_id);
            }
        }
        for model in &models {
            refresh_hero(&tx, *model)?;
        }
        changes.refresh(&tx, false)?;
        let event = changes.event(source_id);
        event.updated_model_ids.extend(models);
        event.preview_only = false;
        tx.commit()?;
        Ok(changes.into_events().collect())
    })
}

fn write_preview(
    tx: &Transaction<'_>,
    changes: &mut ThumbnailChanges,
    id: i64,
    model: Option<i64>,
    ext: &str,
    preview: &Result<Preview, IpcError>,
) -> Result<(), IpcError> {
    if !tx
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM files WHERE id=?1 AND preview_state='pending')",
        )?
        .query_row([id], |row| row.get::<_, bool>(0))?
    {
        return Ok(());
    }
    let (state, thumb, rank, refs) = match preview {
        Ok(Preview::Thumbnail {
            image,
            origin,
            rank,
        }) => (
            "extracted",
            Some(persist_thumb(tx, changes, image, origin)?),
            *rank,
            None,
        ),
        Ok(Preview::References(refs)) => ("extracted", None, 0, Some(refs)),
        Ok(Preview::Skipped) => ("skipped", None, 0, None),
        Ok(Preview::NotApplicable) => ("not_applicable", None, 0, None),
        Err(_) => ("failed", None, 0, None),
    };
    let changed = tx.prepare_cached("UPDATE files SET preview_state=?2, thumb_id=coalesce(?3,thumb_id), preview_rank=?4, index_pass=CASE WHEN storage_state='dropbox_remote' THEN max(index_pass,2) ELSE index_pass END WHERE id=?1 AND preview_state='pending'")?
        .execute(params![id, state, thumb, rank])?;
    if changed == 0 {
        return Ok(());
    }
    if matches!(
        preview,
        Ok(Preview::Thumbnail {
            origin: "3mf_plate",
            ..
        })
    ) {
        tx.prepare_cached(
            "UPDATE models SET taxonomy_version=0 WHERE id=?1 AND taxonomy_version<>0",
        )?
        .execute([model])?;
    }
    if ext == "lyt" {
        tx.prepare_cached("DELETE FROM file_references WHERE file_id=?1")?
            .execute([id])?;
        for (ord, path) in refs.into_iter().flatten().enumerate() {
            let kind = match path
                .rsplit_once('.')
                .map(|(_, ext)| ext.to_ascii_lowercase())
                .as_deref()
            {
                Some("obj") => "lyt_obj",
                Some("3mf") => "lyt_3mf",
                _ => "lyt_stl",
            };
            tx.prepare_cached(
                "INSERT INTO file_references(file_id,ord,ref_path,ref_kind) VALUES(?1,?2,?3,?4)",
            )?
            .execute(params![id, ord as i64, path, kind])?;
        }
    }
    Ok(())
}

fn persist_thumb(
    tx: &Transaction<'_>,
    changes: &mut ThumbnailChanges,
    image: &CachedImage,
    origin: &str,
) -> Result<i64, IpcError> {
    let retiring: Option<i64> = tx.prepare_cached("SELECT t.id FROM thumbnails t JOIN thumbnail_analysis a ON a.thumbnail_id=t.id
        WHERE t.cache_key=?1 AND t.rel_webp_path<>?2 AND t.origin=?3 AND t.frame_count=?4 AND a.status='invalid'")?
        .query_row(params![image.cache_key,image.relative,origin,image.frame_count],|row|row.get(0)).optional()?;
    if let Some(old) = retiring {
        changes.record(tx, old)?;
        tx.prepare_cached("INSERT OR IGNORE INTO thumbnail_retired_blobs SELECT rel_webp_path FROM thumbnails WHERE id=?1")?.execute([old])?;
        tx.prepare_cached("DELETE FROM thumbnails WHERE id=?1")?
            .execute([old])?;
    }
    tx.prepare_cached(
        "INSERT INTO thumbnails(cache_key,rel_webp_path,origin,frame_count,width,height,created_at)
        VALUES(?1,?2,?3,?4,?4*256,256,?5) ON CONFLICT(cache_key) DO NOTHING",
    )?
    .execute(params![
        image.cache_key,
        image.relative,
        origin,
        image.frame_count,
        unix_seconds(SystemTime::now()),
    ])?;
    let id = tx.prepare_cached("SELECT id FROM thumbnails WHERE cache_key=?1 AND rel_webp_path=?2 AND origin=?3 AND frame_count=?4")?
        .query_row(params![image.cache_key, image.relative, origin, image.frame_count], |row| row.get(0))
        .optional()?.ok_or(IpcError::CorruptMeshOrAsset)?;
    if let Some(old) = retiring {
        // Inventory writers detach changed versions before allowing publication.
        // Surviving file associations are the only evidence for retargeting;
        // derived model/folder references are rebuilt from those files.
        tx.prepare_cached("UPDATE files SET thumb_id=?2 WHERE thumb_id=?1")?
            .execute(params![old, id])?;
        tx.prepare_cached("UPDATE models SET hero_thumb_id=NULL WHERE hero_thumb_id=?1")?
            .execute([old])?;
    }
    if let Some(result) = image.analysis {
        if super::assets::store_thumbnail_analysis(tx, id, "valid", Some(result))? {
            changes.record(tx, id)?;
        }
    }
    Ok(id)
}

pub(crate) const COVER_RANK_VERSION: i64 = 1;

pub(crate) fn refresh_hero(tx: &Transaction<'_>, model_id: i64) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare_cached(
        "SELECT t.id,t.origin,f.filename,f.uri,t.cache_key,a.visual_quality,
          m.display_title || ' ' || coalesce(d.name,'')
        FROM models m JOIN files f ON f.model_id=m.id JOIN ready_thumbnails t ON t.id=f.thumb_id
        LEFT JOIN folders d ON d.id=m.folder_id
        LEFT JOIN thumbnail_analysis a ON a.thumbnail_id=t.id AND a.analysis_version=?2
        WHERE m.id=?1",
    )?;
    let mut rows = stmt.query(params![model_id, crate::thumbs::analysis::VERSION])?;
    let mut best = None::<(Rank, i64)>;
    while let Some(row) = rows.next()? {
        if let Some(rank) = representation_rank(row, 1, row.get_ref(6)?.as_str()?)? {
            if best.as_ref().is_none_or(|(previous, _)| rank < *previous) {
                best = Some((rank, row.get(0)?));
            }
        }
    }
    tx.prepare_cached("UPDATE models SET hero_thumb_id=?2,cover_rank_version=?3 WHERE id=?1")?
        .execute(params![
            model_id,
            best.map(|(_, id)| id),
            COVER_RANK_VERSION
        ])?;
    Ok(())
}

fn representation_rank(
    row: &rusqlite::Row<'_>,
    start: usize,
    context: &str,
) -> rusqlite::Result<Option<Rank>> {
    Ok(selection::rank(
        Representation {
            origin: row.get_ref(start)?.as_str()?,
            name: row.get_ref(start + 1)?.as_str()?,
            path: row.get_ref(start + 2)?.as_str()?,
            cache_key: row.get_ref(start + 3)?.as_str()?,
            quality: row.get(start + 4)?,
        },
        context,
    ))
}

pub(crate) struct GeometryWrite {
    pub state: &'static str,
    pub metrics: Option<(u32, [f32; 3])>,
    pub error: Option<String>,
    pub thumb: Option<CachedImage>,
    pub discard_cached_render: bool,
}

pub(crate) fn write_geometry(
    db: &Database,
    asset: &CatalogAsset,
    geometry: GeometryWrite,
) -> Result<Vec<IndexerBatchUpdatedEvent>, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        if !asset.is_current(&tx)?
            || !tx
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM files WHERE id=?1 AND geometry_state='pending')",
                )?
                .query_row([asset.id], |row| row.get::<_, bool>(0))?
        {
            return Ok(Vec::new());
        }
        let mut changes = ThumbnailChanges::default();
        let thumb = geometry
            .thumb
            .as_ref()
            .map(|image| persist_thumb(&tx, &mut changes, image, "wgpu_render"))
            .transpose()?;
        let count = geometry.metrics.map(|m| m.0);
        let bbox = geometry.metrics.map_or([None; 3], |m| m.1.map(Some));
        tx.prepare_cached(
            "UPDATE files SET geometry_state=?2,pass3_error=?3,thumb_id=coalesce(?4,CASE WHEN NOT ?9 THEN thumb_id END),
            triangle_count=?5,bbox_x_mm=?6,bbox_y_mm=?7,bbox_z_mm=?8,index_pass=3
            WHERE id=?1 AND geometry_state='pending'",
        )?
        .execute(params![
            asset.id,
            geometry.state,
            geometry.error,
            thumb,
            count,
            bbox[0],
            bbox[1],
            bbox[2],
            geometry.discard_cached_render,
        ])?;
        if let Some(model) = asset.model_id {
            refresh_hero(&tx, model)?;
        }
        changes.refresh(&tx, false)?;
        tx.commit()?;
        Ok(changes.into_events().collect())
    })
}

pub(crate) fn write_inventory_batch(
    db: &Database,
    source_id: i64,
    entries: &[InventoryEntry],
) -> Result<IndexerBatchUpdatedEvent, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let (root, source_name) = source(&tx, source_id)?;
        let mut folders = BTreeSet::new();
        let mut models = BTreeSet::new();
        let mut previews_changed = false;
        for entry in entries {
            match entry {
                InventoryEntry::Directory { rel_path, name, opaque } => {
                    // A new absorbable candidate may disappear into its parent pack at grouping.
                    let visible = *opaque || parent_path(rel_path).is_empty() || !absorbable_candidate(name);
                    let id = upsert_folder(&tx, source_id, rel_path,
                        if rel_path.is_empty() { &source_name } else { name }, visible)?;
                    folders.insert(id);
                }
                InventoryEntry::UnobservedLink { .. } => {}
                InventoryEntry::File { rel_path, name, ext, metadata } => {
                    let parent_rel = parent_path(rel_path);
                    let folder = folder_id(&tx, source_id, parent_rel)?;
                    if ext == "zip" {
                        reveal_folder(&tx, folder)?;
                    }
                    let uri = local_uri(&root, rel_path);
                    let cloud = metadata.flags.is_placeholder();
                    let storage = if cloud { "cloud_placeholder" } else { "local_resident" };
                    let (pass, state) = if cloud { (3, "not_applicable") } else { (1, "pending") };
                    let size = i64::try_from(metadata.size_bytes).map_err(|_| IpcError::InternalError)?;
                    let existing = tx.prepare_cached(
                        "SELECT model_id, folder_id, (storage_state,size_bytes,mtime_unix,ext,filename) IS NOT (?2,?3,?4,?5,?6),
                            (size_bytes,ext) IS NOT (?3,?5) OR (mtime_unix IS NOT NULL AND ?4 IS NOT NULL AND mtime_unix<>?4),thumb_id IS NOT NULL
                         FROM files WHERE uri=?1",
                    )?.query_row(params![uri, storage, size, metadata.mtime_unix, ext, name], |r| Ok((r.get::<_,Option<i64>>(0)?, r.get::<_,Option<i64>>(1)?, r.get::<_,bool>(2)?,r.get::<_,bool>(3)?,r.get::<_,bool>(4)?))).optional()?;
                    let version_changed = existing.is_some_and(|(_,_,_,changed,_)| changed);
                    let retain_offline = cloud && existing.is_some() && !version_changed;
                    let (model, folder) = match &existing {
                        Some((model, current_folder, _, _, _)) => (*model, current_folder.unwrap_or(folder)),
                        None if is_image(ext) => (None, folder),
                        None => {
                            let kind = if ext == "zip" { "zip_archive" } else { "single_file" };
                            (Some(upsert_model(&tx, (source_id, &source_name), folder, parent_rel, kind, &uri, name, ext, cloud)?), folder)
                        }
                    };
                    let changed: Option<i64> = tx.prepare_cached(
                        "INSERT INTO files (model_id, source_id, folder_id, uri, rel_path, filename, ext,
                                           storage_state, size_bytes, mtime_unix, index_pass, preview_state, geometry_state)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
                         ON CONFLICT(uri) DO UPDATE SET folder_id = excluded.folder_id,
                             storage_state = excluded.storage_state, size_bytes = excluded.size_bytes,
                             mtime_unix = excluded.mtime_unix, index_pass = excluded.index_pass,
                             preview_state = excluded.preview_state, geometry_state = excluded.geometry_state,
                             content_hash = NULL, pass3_error = NULL,
                             thumb_id = CASE WHEN ?12 THEN files.thumb_id END,
                             preview_rank = CASE WHEN ?12 THEN files.preview_rank ELSE 0 END,
                             triangle_count = NULL, bbox_x_mm = NULL, bbox_y_mm = NULL, bbox_z_mm = NULL
                         WHERE excluded.storage_state='cloud_placeholder'
                             OR (files.storage_state, files.size_bytes) <> (excluded.storage_state, excluded.size_bytes)
                             OR files.mtime_unix IS NULL OR files.mtime_unix IS NOT excluded.mtime_unix
                         RETURNING id",
                    )?.query_row(params![model, source_id, folder, uri, name, ext, storage, size, metadata.mtime_unix, pass, state, retain_offline], |r| r.get(0)).optional()?;
                    let id = changed.map_or_else(|| tx.prepare_cached("UPDATE files SET folder_id=?2 WHERE uri=?1 RETURNING id")?
                        .query_row(params![uri, folder], |r| r.get(0)), Ok)?;
                    if ext == "zip" && version_changed {
                        let children = tx.prepare_cached("SELECT id FROM files WHERE parent_archive_id=?1")?
                            .query_map([id],|r|r.get(0))?.collect::<Result<Vec<i64>,_>>()?;
                        previews_changed |= !children.is_empty();
                        delete_disk_files(&tx,&children)?;
                    }
                    previews_changed |= changed.is_some() && !retain_offline && existing.is_some_and(|(_,_,_,_,had_thumb)| had_thumb);
                    sync_file_fts(&tx, id)?;
                    if let Some(model) = model {
                        if let Some((_, _, metadata_changed, _, had_thumb)) = existing {
                            if metadata_changed || (ext == "3mf" && !cloud && changed.is_some()) {
                                invalidate_model(&tx, model)?;
                            }
                            if metadata_changed || (changed.is_some() && had_thumb && !retain_offline) {
                                refresh_hero(&tx,model)?;
                            }
                        } else {
                            tx.prepare_cached("UPDATE models SET primary_file_id=?2, taxonomy_version=0 WHERE id=?1")?.execute(params![model, id])?;
                        }
                        models.insert(model);
                    }
                    folders.insert(folder);
                }
            }
        }
        for &model in &models {
            sync_model(&tx, &root, model)?;
        }
        if previews_changed {
            folders.extend(refresh_folders(&tx,source_id)?);
        }
        tx.commit()?;
        Ok(IndexerBatchUpdatedEvent {
            source_id,
            updated_folder_ids: folders.into_iter().collect(),
            updated_model_ids: models.into_iter().collect(),
            preview_only: false,
        })
    })
}

pub(crate) fn write_groups(
    db: &Database,
    source_id: i64,
    grouping: &Grouping<'_>,
    entries: &[InventoryEntry],
    history: &ModelHistory,
) -> Result<IndexerBatchUpdatedEvent, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let updated_model_ids = write_groups_in(&tx, source_id, grouping, entries, history)?;
        let updated_folder_ids = refresh_folders(&tx, source_id)?;
        tx.commit()?;
        Ok(IndexerBatchUpdatedEvent {
            source_id,
            updated_model_ids,
            updated_folder_ids,
            preview_only: false,
        })
    })
}

fn write_groups_in(
    tx: &Transaction<'_>,
    source_id: i64,
    grouping: &Grouping<'_>,
    entries: &[InventoryEntry],
    history: &ModelHistory,
) -> Result<Vec<i64>, IpcError> {
    let (root, source_name) = source(tx, source_id)?;
    let mut model_ids = BTreeSet::new();
    let mut previous_models = BTreeSet::new();
    for model in &grouping.models {
        let folder = folder_id(tx, source_id, model.folder)?;
        let uri = local_uri(&root, model.path);
        let primary = model.members[0];
        let id = upsert_model(
            tx,
            (source_id, &source_name),
            folder,
            model.folder,
            model.kind,
            &uri,
            model.name,
            primary.ext,
            model.members.iter().any(|f| f.cloud),
        )?;
        for member in &model.members {
            let member_uri = local_uri(&root, member.path);
            let rel = if model.kind == "folder_pack" {
                relative_to(model.path, member.path)
            } else {
                relative_to(model.folder, member.path)
            };
            let file_id =
                assign_file(tx, &member_uri, Some(id), folder, rel, &mut previous_models)?;
            if member.path == primary.path {
                tx.prepare_cached("UPDATE models SET primary_file_id=?2 WHERE id=?1")?
                    .execute(params![id, file_id])?;
            }
        }
        model_ids.insert(id);
    }
    for member in &grouping.orphans {
        // Images from absorbed technical directories must remain browsable in Files.
        let mut parent = parent_path(member.path);
        while grouping.folded.contains(parent) {
            parent = parent_path(parent);
        }
        let folder = folder_id(tx, source_id, parent)?;
        let uri = local_uri(&root, member.path);
        assign_file(
            tx,
            &uri,
            None,
            folder,
            relative_to(parent, member.path),
            &mut previous_models,
        )?;
    }
    for &id in model_ids.union(&previous_models) {
        sync_model(tx, &root, id)?;
        let pending = tx
            .prepare_cached("SELECT cover_rank_version<>?2 FROM models WHERE id=?1")?
            .query_row(params![id, COVER_RANK_VERSION], |row| row.get::<_, bool>(0))?;
        if pending {
            refresh_hero(tx, id)?;
        }
    }
    // Models emptied by regrouping need not survive until move reconciliation unless historical.
    let empty = tx.prepare_cached(
            "SELECT id,canonical_uri FROM models m WHERE source_id=?1 AND container_kind='single_file'
             AND NOT EXISTS (SELECT 1 FROM files WHERE model_id=m.id)",
        )?.query_map([source_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
          .collect::<Result<Vec<_>, _>>()?;
    for (id, uri) in empty {
        if !history.contains_key(source_relative(&root, &uri)?) {
            delete_model(tx, id)?;
        }
    }
    let mut visibility = tx.prepare_cached(
        "UPDATE folders SET is_visible=?3 WHERE source_id=?1 AND rel_path=?2 AND is_visible<>?3",
    )?;
    for entry in entries {
        if let InventoryEntry::Directory { rel_path, .. } = entry {
            visibility.execute(params![
                source_id,
                rel_path,
                !grouping.folded.contains(rel_path.as_str())
            ])?;
        }
    }
    Ok(model_ids.into_iter().collect())
}

fn assign_file(
    tx: &Transaction<'_>,
    uri: &str,
    model: Option<i64>,
    folder: i64,
    rel: &str,
    previous_models: &mut BTreeSet<i64>,
) -> rusqlite::Result<i64> {
    let (id, previous, changed): (i64, Option<i64>, bool) = tx.prepare_cached(
        "SELECT id, model_id, (model_id, folder_id, rel_path) IS NOT (?2,?3,?4) FROM files WHERE uri=?1",
    )?.query_row(params![uri, model, folder, rel], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    if changed {
        tx.prepare_cached("UPDATE files SET model_id=?2, folder_id=?3, rel_path=?4 WHERE id=?1")?
            .execute(params![id, model, folder, rel])?;
        for affected in [previous, model].into_iter().flatten() {
            invalidate_model(tx, affected)?;
        }
        previous_models.extend(previous);
    }
    sync_file_fts(tx, id)?;
    Ok(id)
}

fn invalidate_model(tx: &Transaction<'_>, model: i64) -> rusqlite::Result<()> {
    tx.prepare_cached("UPDATE models SET taxonomy_version=0,cover_rank_version=0 WHERE id=?1 AND (taxonomy_version<>0 OR cover_rank_version<>0)")?
        .execute([model])?;
    Ok(())
}

pub(crate) struct FileAnalysis<'a> {
    pub path: &'a str,
    pub hash: Option<String>,
    pub zip: Option<Vec<ZipEntry>>,
    pub complete: bool,
}

// Cache presence means the Pass 1 size/mtime check kept a resident hash.
// A non-null count also means the rest of Pass 2 completed.
pub(crate) fn cached_analysis(
    db: &Database,
    source_id: i64,
) -> Result<BTreeMap<String, Option<i64>>, IpcError> {
    db.with_reader(|conn| {
        let root: String = conn.query_row("SELECT root_uri FROM sources WHERE id=?1", [source_id], |r| r.get(0))?;
        let prefix = local_prefix(&root);
        let mut stmt = conn.prepare(
            "SELECT f.uri, CASE WHEN f.index_pass>=2 THEN CASE WHEN f.ext='zip' THEN
               (SELECT count(*) FROM files entry WHERE entry.parent_archive_id=f.id) ELSE 0 END END
             FROM files f WHERE f.source_id=?1 AND f.storage_state='local_resident' AND f.content_hash IS NOT NULL",
        )?;
        let mut cached = BTreeMap::new();
        let mut rows = stmt.query([source_id])?;
        while let Some(row) = rows.next()? {
            let uri: String = row.get(0)?;
            if let Some(path) = uri.strip_prefix(prefix.as_ref()) {
                cached.insert(path.to_owned(), row.get(1)?);
            }
        }
        Ok(cached)
    })
}

pub(crate) fn write_analysis(
    db: &Database,
    source_id: i64,
    batch: &[FileAnalysis<'_>],
) -> Result<IndexerBatchUpdatedEvent, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let (root, _) = source(&tx, source_id)?;
        let mut models = Vec::new();
        for FileAnalysis { path, hash, zip, complete } in batch {
            let parent_uri = local_uri(&root, path);
            tx.prepare_cached(
                "UPDATE files SET content_hash=coalesce(?2, content_hash),
                   index_pass=CASE WHEN ?3 THEN max(index_pass, 2) ELSE index_pass END WHERE uri=?1",
            )?.execute(params![parent_uri, hash, complete])?;
            let Some(entries) = zip else { continue };
            let (parent, model, folder): (i64, i64, i64) = tx.prepare_cached(
                "SELECT id, model_id, folder_id FROM files WHERE uri=?1",
            )?.query_row([&parent_uri], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            let mut previous = tx.prepare_cached("SELECT rel_path,id FROM files WHERE parent_archive_id=?1")?;
            let mut previous = previous.query_map([parent], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                .collect::<Result<BTreeMap<_, _>, _>>()?;
            // Reanalysis can change member metadata even when tokens stay equal.
            invalidate_model(&tx, model)?;
            for entry in entries {
                // Escape percent and the URI delimiter in the parent to prevent ambiguous zip IDs.
                let archive_uri = parent_uri.replace('%', "%25").replace('#', "%23");
                let uri = format!("zip://{archive_uri}#{}", entry.path);
                let name = entry.path.rsplit('/').next().unwrap_or(&entry.path);
                let id: i64 = tx.prepare_cached(
                    "INSERT INTO files (model_id, source_id, folder_id, parent_archive_id, uri, rel_path, filename, ext,
                        storage_state, size_bytes, zip_entry_csize, zip_entry_offset, zip_entry_method, index_pass)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'zip_entry', ?9, ?10, ?11, ?12, 2)
                     ON CONFLICT(uri) DO UPDATE SET folder_id=excluded.folder_id,
                       size_bytes=excluded.size_bytes, zip_entry_csize=excluded.zip_entry_csize,
                       zip_entry_offset=excluded.zip_entry_offset, zip_entry_method=excluded.zip_entry_method,
                       index_pass=2, preview_state='pending', geometry_state='pending',
                       content_hash=NULL, pass3_error=NULL, thumb_id=NULL, preview_rank=0, triangle_count=NULL,
                       bbox_x_mm=NULL, bbox_y_mm=NULL, bbox_z_mm=NULL
                     RETURNING id",
                )?.query_row(params![model, source_id, folder, parent, uri, entry.path, name, entry.ext,
                                     entry.size, entry.compressed_size, entry.offset, entry.method], |r| r.get(0))?;
                previous.remove(&entry.path);
                sync_file_fts(&tx, id)?;
            }
            for id in previous.into_values() {
                tx.prepare_cached("DELETE FROM files_fts WHERE rowid=?1")?.execute([id])?;
                tx.prepare_cached("DELETE FROM files WHERE id=?1")?.execute([id])?;
            }
            sync_model(&tx, &root, model)?;
            models.push(model);
        }
        tx.commit()?;
        Ok(IndexerBatchUpdatedEvent { source_id, updated_model_ids: models, updated_folder_ids: Vec::new(), preview_only: false })
    })
}

pub(crate) struct HistoricalModel {
    fingerprint: Option<String>,
    pub pack: bool,
    cloud: bool,
}

pub(crate) type ModelHistory = BTreeMap<String, HistoricalModel>;

pub(crate) fn scan_history(db: &Database, source_id: i64) -> Result<ModelHistory, IpcError> {
    db.with_reader(|conn| scan_history_in(conn, source_id))
}

fn scan_history_in(conn: &Connection, source_id: i64) -> Result<ModelHistory, IpcError> {
    let sql = "SELECT root_uri FROM sources WHERE id=?1";
    let root: String = conn.query_row(sql, [source_id], |r| r.get(0))?;
    let mut stmt = conn.prepare("SELECT canonical_uri,fingerprint,container_kind='folder_pack',has_cloud_placeholder FROM models WHERE source_id=?1")?;
    let mut rows = stmt.query([source_id])?;
    let mut history = ModelHistory::new();
    while let Some(row) = rows.next()? {
        let uri: String = row.get(0)?;
        let path = source_relative(&root, &uri)?;
        history.insert(
            path.to_owned(),
            HistoricalModel {
                fingerprint: row.get(1)?,
                pack: row.get(2)?,
                cloud: row.get(3)?,
            },
        );
    }
    Ok(history)
}

struct ScanFile {
    id: i64,
    uri: String,
    hash: Option<String>,
    size: i64,
    cloud: bool,
}

pub(crate) fn finish_scan(
    db: &Database,
    source_id: i64,
    entries: &[InventoryEntry],
    grouping: &Grouping<'_>,
    history: &ModelHistory,
    coverage: &WalkCoverage,
) -> Result<IndexerBatchUpdatedEvent, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let event = finish_scan_in(&tx, source_id, entries, grouping, history, coverage)?;
        tx.commit()?;
        Ok(event)
    })
}

fn finish_scan_in(
    tx: &Transaction<'_>,
    source_id: i64,
    entries: &[InventoryEntry],
    grouping: &Grouping<'_>,
    history: &ModelHistory,
    coverage: &WalkCoverage,
) -> Result<IndexerBatchUpdatedEvent, IpcError> {
    let (root, _) = source(tx, source_id)?;
    let remote = root.starts_with("dropbox://");
    let model_fingerprint = |kind: &str, hashes: Vec<(String, i64)>| {
        if remote {
            dropbox_fingerprint(
                kind,
                hashes.into_iter().map(|(hash, size)| (Some(hash), size)),
            )
        } else {
            fingerprint(kind, hashes)
        }
    };
    let mut live_files = BTreeSet::new();
    let mut live_folders = BTreeSet::new();
    for entry in entries {
        match entry {
            InventoryEntry::File { rel_path, .. } => {
                live_files.insert(rel_path.as_str());
            }
            InventoryEntry::Directory { rel_path, .. } => {
                live_folders.insert(rel_path.as_str());
            }
            _ => {}
        }
    }
    let mut files = read_scan_files(tx, source_id)?;
    let live_models: BTreeSet<_> = grouping.models.iter().map(|model| model.path).collect();
    let mut missing = BTreeMap::<_, Vec<_>>::new();
    let mut new = BTreeMap::<String, Vec<i64>>::new();
    let mut active = BTreeSet::new();
    let mut resync = BTreeSet::new();
    let mut acquired_fingerprints = BTreeSet::new();
    let mut prune_files = Vec::new();
    let mut obsolete = BTreeSet::new();
    let mut model_rows =
        tx.prepare("SELECT id,canonical_uri,container_kind FROM models WHERE source_id=?1")?;
    let mut rows = model_rows.query([source_id])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let uri: String = row.get(1)?;
        let path = source_relative(&root, &uri)?;
        let kind: String = row.get(2)?;
        let pack = kind == "folder_pack";
        let members = files.entry(Some(id)).or_default();
        let mut unobserved =
            coverage.protects_history(path) || (pack && grouping.incomplete_pack(path));
        let mut has_live_file = false;
        let mut stale = Vec::new();
        let mut hashes = Vec::new();
        let mut historical_hashes = Vec::new();
        let mut analyzed = true;
        let mut cloud = false;
        for file in members {
            let path = source_relative(&root, &file.uri)?;
            if live_files.contains(path) {
                has_live_file = true;
                cloud |= file.cloud;
                if let Some(hash) = file.hash.take() {
                    hashes.push((hash, file.size));
                } else if !file.cloud {
                    analyzed = false;
                }
            } else if coverage.protects_history(path) {
                unobserved = true;
            } else {
                stale.push(file.id);
                if let Some(hash) = file.hash.take() {
                    historical_hashes.push((hash, file.size));
                }
            }
        }
        if !coverage.incomplete && !stale.is_empty() {
            prune_files.extend_from_slice(&stale);
            resync.insert(id);
        }
        if live_models.contains(path) {
            active.insert(id);
            if !unobserved && (remote || analyzed) && (stale.is_empty() || !coverage.incomplete) {
                // A resident subset cannot identify the contents of a mixed pack.
                let hash = if cloud || !analyzed {
                    None
                } else {
                    model_fingerprint(&kind, hashes)
                };
                let changed = tx
                    .prepare_cached(
                        "UPDATE models SET fingerprint=?2 WHERE id=?1 AND fingerprint IS NOT ?2",
                    )?
                    .execute(params![id, hash])?;
                if changed != 0 && hash.is_some() {
                    acquired_fingerprints.insert(id);
                }
                if !history.contains_key(path) {
                    if let Some(hash) = hash {
                        new.entry(hash).or_default().push(id);
                    }
                }
            }
        } else if !unobserved {
            let stale_empty = stale.is_empty();
            if let Some(previous) = history.get(path) {
                // A path still observed on disk may simply have been regrouped.
                if !previous.cloud
                    && !has_live_file
                    && !live_files.contains(path)
                    && !live_folders.contains(path)
                {
                    if let Some(hash) = &previous.fingerprint {
                        // A retained fingerprint is not proof if member analysis failed
                        // or regrouping changed the old set in an earlier partial run.
                        if stale.len() == historical_hashes.len()
                            && model_fingerprint(&kind, historical_hashes).as_ref() == Some(hash)
                        {
                            missing.entry(hash.as_str()).or_default().push((id, stale));
                        }
                    }
                }
                if !has_live_file && (!coverage.incomplete || stale_empty) {
                    obsolete.insert(id);
                }
            } else if !has_live_file && (!coverage.incomplete || stale_empty) {
                // Empty Pass 1 provisional model, not a historical deletion.
                obsolete.insert(id);
            }
        }
    }
    drop(rows);
    drop(model_rows);
    // General pruning requires a complete walk; protected paths are never pruned.
    if !coverage.incomplete {
        for file in files.get(&None).into_iter().flatten() {
            let path = source_relative(&root, &file.uri)?;
            if !live_files.contains(path) && !coverage.protects_history(path) {
                prune_files.push(file.id);
            }
        }
    }
    let mut preserved_files = BTreeSet::new();
    let mut restore_candidates = BTreeSet::new();
    for (hash, destinations) in new {
        let ([destination], originals) = (
            destinations.as_slice(),
            missing.get(hash.as_str()).map(Vec::as_slice),
        ) else {
            continue;
        };
        if let Some([(original, stale)]) = originals {
            if !remote {
                reuse_local_members(tx, *original, *destination)?;
            }
            // Only the confirmed move's old rows are removed on a partial walk.
            if coverage.incomplete {
                delete_disk_files(tx, stale)?;
            }
            if remote {
                preserved_files.extend(dropbox::relocate_remote_members(
                    tx,
                    *original,
                    *destination,
                )?);
            }
            reconcile_move(tx, *original, *destination)?;
            obsolete.remove(original);
            active.remove(destination);
            active.insert(*original);
            acquired_fingerprints.remove(destination);
            acquired_fingerprints.insert(*original);
            resync.insert(*original);
        } else if originals.is_none() {
            // A matched move keeps its own assignments. Replay the shared ledger
            // only when rebuilding a model without a known live or moving identity.
            restore_candidates.insert(*destination);
        }
    }
    if !coverage.incomplete {
        prune_files.retain(|id| !preserved_files.contains(id));
        delete_disk_files(tx, &prune_files)?;
    }
    for id in obsolete {
        delete_model(tx, id)?;
    }
    for id in acquired_fingerprints {
        export_fingerprint_overrides(tx, id, None)?;
        let restored = restore_candidates.contains(&id) && restore_fingerprint_overrides(tx, id)?;
        if restored || resync.contains(&id) {
            sync_unknown_fallback(tx, id)?;
            resync.insert(id);
        }
    }
    let folders = tx
        .prepare("SELECT id,rel_path FROM folders WHERE source_id=?1 ORDER BY rel_path DESC")?
        .query_map([source_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, path) in folders {
        if !coverage.protects_history(&path)
            && (grouping.folded.contains(path.as_str())
                || (!coverage.incomplete && !live_folders.contains(path.as_str())))
        {
            tx.prepare_cached(
                "DELETE FROM folders WHERE id=?1
                     AND NOT EXISTS (SELECT 1 FROM files WHERE folder_id=?1)
                     AND NOT EXISTS (SELECT 1 FROM models WHERE folder_id=?1)
                     AND NOT EXISTS (SELECT 1 FROM folders WHERE parent_id=?1)",
            )?
            .execute([id])?;
        }
    }
    for &id in resync.intersection(&active) {
        sync_model(tx, &root, id)?;
    }
    let pending = tx
        .prepare_cached("SELECT id FROM models WHERE source_id=?1 AND cover_rank_version<>?2")?
        .query_map(params![source_id, COVER_RANK_VERSION], |r| r.get(0))?
        .collect::<Result<Vec<i64>, _>>()?;
    for id in pending {
        refresh_hero(tx, id)?;
    }
    let folders = refresh_folders(tx, source_id)?;
    Ok(IndexerBatchUpdatedEvent {
        source_id,
        updated_folder_ids: folders,
        updated_model_ids: active.into_iter().collect(),
        preview_only: false,
    })
}

fn read_scan_files(
    tx: &Transaction<'_>,
    source_id: i64,
) -> rusqlite::Result<BTreeMap<Option<i64>, Vec<ScanFile>>> {
    let mut stmt = tx.prepare("SELECT id,uri,content_hash,size_bytes,storage_state='cloud_placeholder',model_id FROM files WHERE source_id=?1 AND parent_archive_id IS NULL")?;
    let mut rows = stmt.query([source_id])?;
    let mut files = BTreeMap::<_, Vec<_>>::new();
    while let Some(row) = rows.next()? {
        files.entry(row.get(5)?).or_default().push(ScanFile {
            id: row.get(0)?,
            uri: row.get(1)?,
            hash: row.get(2)?,
            size: row.get(3)?,
            cloud: row.get(4)?,
        });
    }
    Ok(files)
}

fn delete_disk_files(tx: &Transaction<'_>, ids: &[i64]) -> rusqlite::Result<()> {
    let mut fts = tx.prepare_cached("DELETE FROM files_fts WHERE rowid=?1 OR rowid IN (SELECT id FROM files WHERE parent_archive_id=?1)")?;
    let mut invalidate = tx.prepare_cached("UPDATE models SET taxonomy_version=0,cover_rank_version=0
        WHERE (taxonomy_version<>0 OR cover_rank_version<>0) AND id IN
        (SELECT model_id FROM files WHERE id=?1 UNION SELECT model_id FROM files WHERE parent_archive_id=?1)")?;
    let mut folders = tx.prepare_cached("UPDATE sources SET folder_preview_version=0 WHERE folder_preview_version<>0 AND id IN
        (SELECT source_id FROM files WHERE id=?1 UNION SELECT source_id FROM files WHERE parent_archive_id=?1)")?;
    let mut files = tx.prepare_cached("DELETE FROM files WHERE id=?1")?;
    for id in ids {
        invalidate.execute([id])?;
        folders.execute([id])?;
        fts.execute([id])?;
        files.execute([id])?;
    }
    Ok(())
}

fn delete_model(tx: &Transaction<'_>, id: i64) -> rusqlite::Result<()> {
    tx.prepare_cached("DELETE FROM models_fts WHERE rowid=?1")?
        .execute([id])?;
    tx.prepare_cached("DELETE FROM models WHERE id=?1")?
        .execute([id])?;
    Ok(())
}

fn reuse_local_members(
    tx: &Transaction<'_>,
    original: i64,
    destination: i64,
) -> rusqlite::Result<()> {
    tx.prepare_cached("WITH matches AS (
        SELECT n.id,min(o.thumb_id) AS thumb FROM files n
        LEFT JOIN files np ON np.id=n.parent_archive_id
        JOIN files o ON o.model_id=?1 AND o.source_id=n.source_id AND o.ext=n.ext
        LEFT JOIN files op ON op.id=o.parent_archive_id
        JOIN ready_thumbnails t ON t.id=o.thumb_id
        WHERE n.model_id=?2 AND n.thumb_id IS NULL AND (
            (op.id IS NULL AND np.id IS NULL AND n.content_hash IS NOT NULL AND n.content_hash=o.content_hash)
            OR (op.ext='zip' AND np.ext='zip' AND np.content_hash IS NOT NULL AND np.content_hash=op.content_hash AND n.rel_path=o.rel_path)
        ) GROUP BY n.id HAVING count(DISTINCT o.thumb_id)=1
    ) UPDATE files SET thumb_id=matches.thumb FROM matches WHERE files.id=matches.id")?
        .execute(params![original,destination])?;
    Ok(())
}

fn reconcile_move(tx: &Transaction<'_>, original: i64, destination: i64) -> rusqlite::Result<()> {
    let mut moved =
        tx.prepare_cached("UPDATE files SET model_id=?1 WHERE model_id=?2 RETURNING id")?;
    let moved = moved
        .query_map(params![original, destination], |r| r.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for id in moved {
        sync_file_fts(tx, id)?;
    }
    // Free the unique canonical URI before assigning it to the preserved model row.
    let mut update = tx.prepare_cached(
        "UPDATE models SET folder_id=?2, container_kind=?3, canonical_uri=?4, raw_name=?5,
          display_title=?6, primary_file_id=?7, primary_ext=?8, fingerprint=?9, updated_at=?10,
          taxonomy_version=0,cover_rank_version=0 WHERE id=?1",
    )?;
    let mut snapshot = tx.prepare_cached(
        "SELECT folder_id,container_kind,canonical_uri,raw_name,display_title,primary_file_id,primary_ext,fingerprint,updated_at FROM models WHERE id=?1",
    )?;
    let mut values = vec![rusqlite::types::Value::Integer(original)];
    snapshot.query_row([destination], |row| {
        for column in 0..9 {
            values.push(row.get(column)?);
        }
        Ok(())
    })?;
    // A user can edit the provisional destination between Pass 1 and Pass 2.
    tx.prepare_cached(
        "INSERT INTO model_tags(model_id,tag_id,origin,confidence,is_excluded,evidence_json)
         SELECT ?1,tag_id,origin,confidence,is_excluded,evidence_json FROM model_tags
         WHERE model_id=?2 AND origin='user_override'
         ON CONFLICT(model_id,tag_id) DO UPDATE SET origin=excluded.origin,confidence=excluded.confidence,
           is_excluded=excluded.is_excluded,evidence_json=excluded.evidence_json
         WHERE model_tags.origin<>'user_override' OR
           coalesce(CASE WHEN json_valid(excluded.evidence_json) THEN json_extract(excluded.evidence_json,'$.editedAt') END,0)
           >= coalesce(CASE WHEN json_valid(model_tags.evidence_json) THEN json_extract(model_tags.evidence_json,'$.editedAt') END,0)",
    )?
    .execute(params![original, destination])?;
    delete_model(tx, destination)?;
    update.execute(rusqlite::params_from_iter(values))?;
    Ok(())
}

fn source(tx: &Transaction<'_>, source_id: i64) -> rusqlite::Result<(String, String)> {
    tx.query_row(
        "SELECT root_uri, name FROM sources WHERE id=?1",
        [source_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

fn local_uri(root: &str, path: &str) -> String {
    if path.is_empty() {
        return root.to_owned();
    }
    let separator = if root.ends_with('/') { "" } else { "/" };
    format!("{root}{separator}{path}")
}

fn local_prefix(root: &str) -> std::borrow::Cow<'_, str> {
    if root.ends_with('/') {
        root.into()
    } else {
        format!("{root}/").into()
    }
}

pub(crate) fn source_relative<'a>(root: &str, uri: &'a str) -> rusqlite::Result<&'a str> {
    if uri == root {
        return Ok("");
    }
    uri.strip_prefix(root)
        .and_then(|rest| {
            if root.ends_with('/') {
                Some(rest)
            } else {
                rest.strip_prefix('/')
            }
        })
        .ok_or(rusqlite::Error::InvalidQuery)
}

fn relative_to<'a>(parent: &str, path: &'a str) -> &'a str {
    if parent.is_empty() {
        path
    } else {
        &path[parent.len() + 1..]
    }
}

fn folder_id(tx: &Transaction<'_>, source_id: i64, rel_path: &str) -> rusqlite::Result<i64> {
    tx.prepare_cached("SELECT id FROM folders WHERE source_id=?1 AND rel_path=?2")?
        .query_row(params![source_id, rel_path], |r| r.get(0))
}

fn upsert_folder(
    tx: &Transaction<'_>,
    source_id: i64,
    path: &str,
    name: &str,
    visible: bool,
) -> rusqlite::Result<i64> {
    let parent = (!path.is_empty())
        .then(|| folder_id(tx, source_id, parent_path(path)))
        .transpose()?;
    if visible {
        if let Some(parent) = parent {
            // A navigable child proves that none of its hidden ancestors were purely absorbed.
            reveal_folder(tx, parent)?;
        }
    }
    tx.prepare_cached(
        "INSERT INTO folders (source_id, parent_id, rel_path, name, is_visible) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(source_id, rel_path) DO UPDATE SET parent_id=excluded.parent_id, name=excluded.name,
           is_visible=max(folders.is_visible, excluded.is_visible)
         RETURNING id",
    )?.query_row(params![source_id, parent, path, name, visible], |r| r.get(0))
}

fn reveal_folder(tx: &Transaction<'_>, id: i64) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "WITH RECURSIVE chain(id, parent_id) AS (
            SELECT id, parent_id FROM folders WHERE id=?1
            UNION ALL
            SELECT f.id, f.parent_id FROM folders f JOIN chain c ON f.id=c.parent_id
        )
        UPDATE folders SET is_visible=1 WHERE id IN (SELECT id FROM chain) AND is_visible=0",
    )?
    .execute([id])?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn upsert_model(
    tx: &Transaction<'_>,
    (source, source_name): (i64, &str),
    folder: i64,
    folder_rel_path: &str,
    kind: &str,
    uri: &str,
    name: &str,
    ext: &str,
    cloud: bool,
) -> rusqlite::Result<i64> {
    let pack = kind == "folder_pack";
    let title = contextual_display_title(name, pack, source_name, folder_rel_path, technical);
    tx.prepare_cached(
        "INSERT INTO models (source_id, folder_id, container_kind, canonical_uri, raw_name, display_title,
           primary_ext, has_cloud_placeholder, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT(canonical_uri) DO UPDATE SET folder_id=excluded.folder_id, container_kind=excluded.container_kind,
           raw_name=excluded.raw_name, display_title=excluded.display_title, primary_ext=excluded.primary_ext,
           taxonomy_version=CASE WHEN (models.folder_id, models.container_kind, models.raw_name, models.primary_ext, models.display_title)
                IS NOT (excluded.folder_id, excluded.container_kind, excluded.raw_name, excluded.primary_ext, excluded.display_title)
                THEN 0 ELSE models.taxonomy_version END,
           cover_rank_version=CASE WHEN (models.folder_id,models.container_kind,models.raw_name,models.primary_ext,models.display_title)
                IS NOT (excluded.folder_id,excluded.container_kind,excluded.raw_name,excluded.primary_ext,excluded.display_title)
                THEN 0 ELSE models.cover_rank_version END,
           has_cloud_placeholder=excluded.has_cloud_placeholder, updated_at=excluded.updated_at
         RETURNING id",
    )?.query_row(params![source, folder, kind, uri, name, title, ext, cloud, unix_seconds(SystemTime::now())], |r| r.get(0))
}

struct SearchFile {
    filename: String,
    ext: String,
    uri: String,
    rel_path: String,
    archive_uri: Option<String>,
}

impl SearchFile {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            filename: row.get(0)?,
            ext: row.get(1)?,
            uri: row.get(2)?,
            rel_path: row.get(3)?,
            archive_uri: row.get(4)?,
        })
    }

    fn project(&self, root: &str, source: &str, orphan: bool) -> (String, String) {
        let local = |uri| source_relative(root, uri).unwrap_or_default();
        let path = if let Some(archive) = &self.archive_uri {
            format!("{}/{}", local(archive), self.rel_path)
        } else {
            local(&self.uri).to_owned()
        };
        let name = stem(&self.filename);
        let name = if name == self.filename && !self.ext.is_empty() {
            name.rsplit_once('.')
                .filter(|(_, suffix)| suffix.eq_ignore_ascii_case(&self.ext))
                .map_or(name, |(stem, _)| stem)
        } else {
            name
        };
        let sections = role_path(source, parent_path(&path), name, false, true);
        let (leaf, ancestors) = sections.split_last().expect("file name in role path");
        let filename = leaf.projection(|role| !matches!(role, Role::Creator | Role::Release));
        let context = join_search_spans(
            ancestors
                .iter()
                .skip(usize::from(!orphan))
                .map(|s| s.projection(|role| role != Role::Creator))
                .chain(std::iter::once(
                    leaf.projection(|role| role == Role::Release),
                ))
                .chain(sections.iter().filter_map(|s| {
                    s.creator
                        .as_ref()
                        .filter(|_| orphan)
                        .map(|m| creator_token(&m.rule.slug))
                })),
        );
        (filename, context)
    }
}

fn join_search_spans(spans: impl IntoIterator<Item = String>) -> String {
    spans
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(&format!(" {SEARCH_BOUNDARY} "))
}

fn sync_file_fts(tx: &Transaction<'_>, id: i64) -> rusqlite::Result<()> {
    let (file, model, root, source): (_, Option<i64>, String, String) = tx.prepare_cached(
        "SELECT f.filename,f.ext,f.uri,f.rel_path,p.uri,f.model_id,s.root_uri,s.name
         FROM files f JOIN sources s ON s.id=f.source_id LEFT JOIN files p ON p.id=f.parent_archive_id WHERE f.id=?1",
    )?.query_row([id], |r| Ok((SearchFile::read(r)?, r.get(5)?, r.get(6)?, r.get(7)?)))?;
    let (name, context) = file.project(&root, &source, model.is_none());
    tx.prepare_cached(
        "INSERT OR REPLACE INTO files_fts (rowid, file_id, model_id, filename, rel_path, ext)
         SELECT ?1,?1,?2,?3,?4,?5 WHERE NOT EXISTS (
           SELECT 1 FROM files_fts WHERE rowid=?1 AND file_id IS ?1 AND model_id IS ?2
             AND filename IS ?3 AND rel_path IS ?4 AND ext IS ?5)",
    )?
    .execute(params![id, model, name, context, file.ext])?;
    tx.prepare_cached("UPDATE files SET search_version=?2 WHERE id=?1 AND search_version<>?2")?
        .execute(params![id, TAXONOMY_RULES_VERSION])?;
    Ok(())
}

fn sync_model(tx: &Transaction<'_>, root: &str, model: i64) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "WITH totals(n, bytes, cloud) AS (
            SELECT count(*), coalesce(sum(size_bytes),0), coalesce(max(storage_state='cloud_placeholder'),0)
            FROM files WHERE model_id=?1
         ) UPDATE models SET file_count=n,total_bytes=bytes,has_cloud_placeholder=cloud
         FROM totals WHERE id=?1 AND (file_count,total_bytes,has_cloud_placeholder) IS NOT (n,bytes,cloud)",
    )?.execute([model])?;
    sync_model_fts(tx, root, model)
}

fn sync_model_fts(tx: &Transaction<'_>, root: &str, model: i64) -> rusqlite::Result<()> {
    let (raw, uri, source, pack): (String, String, String, bool) = tx
        .prepare_cached(
            "SELECT m.raw_name,m.canonical_uri,s.name,m.container_kind='folder_pack'
         FROM models m JOIN sources s ON s.id=m.source_id WHERE m.id=?1",
        )?
        .query_row([model], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
    let path = source_relative(root, &uri).unwrap_or_default();
    let sections = role_path(&source, parent_path(path), &raw, pack, false);
    let (leaf, ancestors) = sections.split_last().expect("model name in role path");
    // Do not feed a contextual or technical display-title fallback back as evidence.
    let title = join_search_spans(
        ancestors
            .iter()
            .map(|s| s.projection(|role| role == Role::Subject))
            .chain([leaf.projection(|role| {
                !matches!(role, Role::Creator | Role::Release | Role::Collection)
            })]),
    );
    let context = join_search_spans(
        ancestors
            .iter()
            .map(|s| s.projection(|role| !matches!(role, Role::Creator | Role::Subject)))
            .chain([leaf.projection(|role| matches!(role, Role::Collection | Role::Release))]),
    );
    let mut members = tx.prepare_cached(
        "SELECT f.filename,f.ext,f.uri,f.rel_path,p.uri FROM files f
         LEFT JOIN files p ON p.id=f.parent_archive_id WHERE f.model_id=?1 ORDER BY f.rel_path,f.id",
    )?;
    let file_tokens = join_search_spans(
        members
            .query_map([model], SearchFile::read)?
            .map(|file| {
                let file = file?;
                if file.ext == "zip" && file.archive_uri.is_none() {
                    // The container's name is already model evidence, not a component.
                    return Ok(file.ext);
                }
                let (name, _) = file.project(root, &source, false);
                Ok(format!("{name} {}", file.ext))
            })
            .collect::<Result<Vec<_>, rusqlite::Error>>()?,
    );
    let tag_tokens = active_tag_tokens(tx, model)?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO models_fts (rowid, model_id, title, path_tokens, file_tokens, tags_it_en)
         SELECT ?1,?1,?2,?3,?4,?5 WHERE NOT EXISTS (
           SELECT 1 FROM models_fts WHERE rowid=?1 AND model_id IS ?1 AND title IS ?2
             AND path_tokens IS ?3 AND file_tokens IS ?4 AND tags_it_en IS ?5)",
    )?.execute(params![model, title, context, file_tokens, tag_tokens])?;
    Ok(())
}

fn active_tag_tokens(tx: &Transaction<'_>, model: i64) -> rusqlite::Result<Option<String>> {
    let mut stmt = tx.prepare_cached(
        "SELECT facet,slug,label_it,label_en FROM model_tags mt JOIN tags t ON t.id=mt.tag_id
         WHERE mt.model_id=?1 AND mt.is_excluded=0 ORDER BY facet,slug",
    )?;
    let mut rows = stmt.query([model])?;
    let mut tokens = Vec::new();
    let mut seen = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let facet: String = row.get(0)?;
        let slug: String = row.get(1)?;
        let ordered = [row.get(2)?, row.get(3)?, slug.clone()];
        let expansions = dictionary()
            .query_expansions
            .iter()
            .filter(|rule| rule.facet.as_str() == facet && rule.slug == slug)
            .flat_map(|rule| rule.phrases.iter().cloned());
        for token in ordered.into_iter().chain(expansions) {
            if seen.insert(token.clone()) {
                tokens.push(token);
            }
        }
    }
    Ok((!tokens.is_empty()).then(|| tokens.join(" ")))
}

impl Database {
    pub fn override_model_tag(
        &self,
        model: i64,
        facet: &str,
        slug: &str,
        action: TagOverrideAction,
    ) -> Result<(), IpcError> {
        // Seeding preserves retired rows and IDs, but only current rules allow new edits.
        if !dictionary()
            .vocabulary()
            .any(|(key, rule)| key.as_str() == facet && rule.slug == slug)
        {
            return Err(IpcError::InvalidTag);
        }
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            let tag: i64 = tx
                .query_row("SELECT id FROM tags WHERE facet=?1 AND slug=?2", params![facet, slug], |r| r.get(0))
                .optional()?
                .ok_or(IpcError::InvalidTag)?;
            let (source, root): (i64, String) = tx
                .query_row("SELECT s.id,s.root_uri FROM models m JOIN sources s ON s.id=m.source_id WHERE m.id=?1", [model], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?
                .ok_or(IpcError::ModelNotFound)?;
            let excluded = action == TagOverrideAction::Exclude;
            let edited_at = next_override_timestamp(&tx, tag)?;
            write_model_override(&tx, model, tag, slug, excluded, Some(edited_at))?;
            if facet == "print_tech" && matches!(slug, "resin" | "fdm") {
                sync_unknown_fallback(&tx, model)?;
            }
            export_fingerprint_overrides(&tx, model, Some(tag))?;
            sync_model_fts(&tx, &root, model)?;
            refresh_folder_aggregates(&tx, source, false)?;
            tx.commit()?;
            Ok(())
        })
    }
}

fn write_model_override(
    tx: &Transaction<'_>,
    model: i64,
    tag: i64,
    slug: &str,
    excluded: bool,
    edited_at: Option<i64>,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO model_tags(model_id,tag_id,origin,confidence,is_excluded,evidence_json)
         VALUES(?1,?2,'user_override',1.0,?3,?4)
         ON CONFLICT(model_id,tag_id) DO UPDATE SET origin='user_override',confidence=1.0,
           is_excluded=excluded.is_excluded,evidence_json=excluded.evidence_json",
    )?
    .execute(params![
        model,
        tag,
        excluded,
        override_evidence(slug, excluded, edited_at)
    ])?;
    Ok(())
}

fn override_evidence(slug: &str, excluded: bool, edited_at: Option<i64>) -> String {
    let mut evidence = json!(Evidence {
        version: TAXONOMY_RULES_VERSION,
        source: "user_override",
        token: slug.to_owned(),
        weight: 1.0,
        motivation_it: if excluded {
            "Escluso dall'utente".into()
        } else {
            "Aggiunto manualmente dall'utente".into()
        },
    });
    if let Some(edited_at) = edited_at {
        evidence["editedAt"] = json!(edited_at);
    } else {
        evidence["restored"] = json!(true);
    }
    evidence.to_string()
}

fn next_override_timestamp(tx: &Transaction<'_>, tag: i64) -> rusqlite::Result<i64> {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_micros() as i64);
    // Use microseconds for new edits. Existing registry values are Unix seconds and
    // therefore sort before them. Advance past both saved and still-deferred edits.
    tx.prepare_cached(
        "SELECT max(?2, coalesce((SELECT max(updated_at) FROM fingerprint_overrides WHERE tag_id=?1),0)+1,
                coalesce((SELECT max(CASE WHEN json_valid(evidence_json) THEN json_extract(evidence_json,'$.editedAt') END)
                          FROM model_tags WHERE tag_id=?1 AND origin='user_override'),0)+1)",
    )?.query_row(params![tag, now], |r| r.get(0))
}

fn sync_unknown_fallback(tx: &Transaction<'_>, model: i64) -> rusqlite::Result<()> {
    let known: bool = tx
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM model_tags mt JOIN tags t ON t.id=mt.tag_id
         WHERE mt.model_id=?1 AND mt.is_excluded=0
           AND t.facet='print_tech' AND t.slug IN ('resin','fdm'))",
        )?
        .query_row([model], |r| r.get(0))?;
    if known {
        tx.prepare_cached(
            "DELETE FROM model_tags WHERE model_id=?1 AND origin='auto' AND is_excluded=0
             AND tag_id=(SELECT id FROM tags WHERE facet='print_tech' AND slug='unknown')",
        )?
        .execute([model])?;
    } else {
        let fallback = unknown_print_tech();
        tx.prepare_cached(
            "INSERT INTO model_tags(model_id,tag_id,origin,confidence,is_excluded,evidence_json)
             SELECT ?1,id,'auto',?2,0,?3 FROM tags WHERE facet='print_tech' AND slug='unknown'
             ON CONFLICT(model_id,tag_id) DO UPDATE SET confidence=excluded.confidence,evidence_json=excluded.evidence_json
             WHERE model_tags.origin='auto' AND model_tags.is_excluded=0
               AND (model_tags.confidence,model_tags.evidence_json) IS NOT (excluded.confidence,excluded.evidence_json)",
        )?
        .execute(params![model, fallback.confidence, json!(fallback.evidence).to_string()])?;
    }
    Ok(())
}

fn export_fingerprint_overrides(
    tx: &Transaction<'_>,
    model: i64,
    tag: Option<i64>,
) -> rusqlite::Result<()> {
    // Scope Dropbox ledger keys by account and root (row IDs may be reused).
    // Legacy edits without timestamps may seed an empty slot but cannot replace
    // a verified intent. A restored row never counts as a new user edit.
    tx.prepare_cached(
        "WITH edits AS (
           SELECT CASE WHEN s.kind='dropbox' THEN m.fingerprint || ':' || json_array(s.account_id,lower(s.root_uri)) ELSE m.fingerprint END AS fingerprint,mt.tag_id,mt.is_excluded,
             CASE WHEN json_valid(mt.evidence_json) THEN json_extract(mt.evidence_json,'$.editedAt') END AS edited_at,
             CASE WHEN json_valid(mt.evidence_json) THEN json_extract(mt.evidence_json,'$.restored') END AS restored
           FROM models m JOIN sources s ON s.id=m.source_id JOIN model_tags mt ON mt.model_id=m.id
           WHERE m.id=?1 AND m.fingerprint IS NOT NULL AND NOT m.has_cloud_placeholder
             AND mt.origin='user_override' AND (?2 IS NULL OR mt.tag_id=?2)
         )
         INSERT INTO fingerprint_overrides(fingerprint,tag_id,is_excluded,updated_at)
         SELECT fingerprint,tag_id,is_excluded,coalesce(edited_at,0) FROM edits WHERE restored IS NOT 1
         ON CONFLICT(fingerprint,tag_id) DO UPDATE SET is_excluded=excluded.is_excluded,updated_at=excluded.updated_at
         WHERE excluded.updated_at > fingerprint_overrides.updated_at",
    )?
    .execute(params![model, tag])?;
    Ok(())
}

fn restore_fingerprint_overrides(tx: &Transaction<'_>, model: i64) -> rusqlite::Result<bool> {
    let mut stmt = tx.prepare_cached(
        "SELECT fo.tag_id,t.slug,fo.is_excluded FROM models m JOIN sources s ON s.id=m.source_id
         JOIN fingerprint_overrides fo ON fo.fingerprint=CASE WHEN s.kind='dropbox' THEN m.fingerprint || ':' || json_array(s.account_id,lower(s.root_uri)) ELSE m.fingerprint END
         JOIN tags t ON t.id=fo.tag_id
         WHERE m.id=?1 AND NOT m.has_cloud_placeholder AND NOT EXISTS (
           SELECT 1 FROM models copy WHERE copy.fingerprint=m.fingerprint AND copy.id<>m.id
             AND (s.kind<>'dropbox' OR copy.source_id=m.source_id) AND NOT copy.has_cloud_placeholder
         ) AND NOT EXISTS (
           SELECT 1 FROM model_tags mt WHERE mt.model_id=m.id AND mt.tag_id=fo.tag_id
             AND (mt.origin='user_override' OR mt.is_excluded=1)
         )",
    )?;
    let rows = stmt
        .query_map([model], |r| {
            Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (tag, slug, excluded) in &rows {
        write_model_override(tx, model, *tag, slug, *excluded, None)?;
    }
    Ok(!rows.is_empty())
}

const TAXONOMY_BATCH_SIZE: i64 = 250;
const PENDING_MODELS: &str = "FROM models WHERE taxonomy_version<?1";
const PENDING_ORPHANS: &str = "FROM files WHERE model_id IS NULL AND search_version<?1";

impl Database {
    pub fn sources_with_pending_taxonomy(&self) -> Result<Vec<i64>, IpcError> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT source_id {PENDING_MODELS} UNION SELECT source_id {PENDING_ORPHANS} ORDER BY source_id"
            ))?;
            let ids = stmt.query_map([TAXONOMY_RULES_VERSION], |row| row.get(0))?;
            Ok(ids.collect::<Result<_, _>>()?)
        })
    }
}

pub(crate) fn count_pending_taxonomy(db: &Database, source: i64) -> Result<u64, IpcError> {
    db.with_reader(|conn| {
        let count: i64 = conn
            .prepare_cached(&format!(
                "SELECT (SELECT count(*) {PENDING_MODELS} AND source_id=?2)
                  + (SELECT count(*) {PENDING_ORPHANS} AND source_id=?2)"
            ))?
            .query_row(params![TAXONOMY_RULES_VERSION, source], |row| row.get(0))?;
        Ok(count as u64)
    })
}

fn pending_taxonomy_ids(
    tx: &Transaction<'_>,
    pending: &str,
    source: i64,
    limit: i64,
) -> rusqlite::Result<Vec<i64>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let mut stmt = tx.prepare_cached(&format!(
        "SELECT id {pending} AND source_id=?2 ORDER BY id LIMIT ?3"
    ))?;
    let rows = stmt.query_map(params![TAXONOMY_RULES_VERSION, source, limit], |row| {
        row.get(0)
    })?;
    rows.collect()
}

pub(crate) fn apply_taxonomy_batch(
    db: &Database,
    source_id: i64,
    refresh_previews: bool,
) -> Result<Option<(IndexerBatchUpdatedEvent, u64)>, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        // Read pending IDs and inputs in the write transaction so a rescan cannot invalidate the snapshot.
        let ids = pending_taxonomy_ids(&tx, PENDING_MODELS, source_id, TAXONOMY_BATCH_SIZE)?;
        let orphans = pending_taxonomy_ids(
            &tx,
            PENDING_ORPHANS,
            source_id,
            TAXONOMY_BATCH_SIZE - ids.len() as i64,
        )?;
        let units = (ids.len() + orphans.len()) as u64;
        if units == 0 {
            return Ok(None);
        }
        let folders = if ids.is_empty() {
            Vec::new()
        } else {
            let (root, source_name) = source(&tx, source_id)?;
            let mut members =
                tx.prepare_cached("SELECT id FROM files WHERE model_id=?1 ORDER BY id")?;
            for &id in &ids {
                let file_ids = members.query_map([id], |r| r.get(0))?;
                for file_id in file_ids {
                    sync_file_fts(&tx, file_id?)?;
                }
                apply_taxonomy(&tx, id, &root, &source_name)?;
            }
            refresh_folder_aggregates(&tx, source_id, refresh_previews)?
        };
        for id in orphans {
            sync_file_fts(&tx, id)?;
        }
        tx.commit()?;
        Ok(Some((
            IndexerBatchUpdatedEvent {
                source_id,
                updated_model_ids: ids,
                updated_folder_ids: folders,
                preview_only: false,
            },
            units,
        )))
    })
}

fn apply_taxonomy(
    tx: &Transaction<'_>,
    id: i64,
    root: &str,
    source_name: &str,
) -> Result<(), IpcError> {
    let (raw_name, folder, primary_ext, kind, placeholder, uri): (
        String,
        Option<String>,
        String,
        String,
        bool,
        String,
    ) = tx
        .prepare_cached(
            "SELECT m.raw_name, f.rel_path, coalesce(m.primary_ext,''), m.container_kind,
             m.has_cloud_placeholder, m.canonical_uri
         FROM models m LEFT JOIN folders f ON f.id=m.folder_id WHERE m.id=?1",
        )?
        .query_row([id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?;
    let pack = kind == "folder_pack";
    let placeholder = !pack && placeholder;
    let folder = folder
        .as_deref()
        .unwrap_or_else(|| parent_path(source_relative(root, &uri).unwrap_or_default()));
    let files = if placeholder {
        Vec::new()
    } else {
        let mut stmt = tx.prepare_cached(
            "SELECT f.rel_path, f.filename, f.ext, coalesce(t.origin='3mf_plate',0)
             FROM files f LEFT JOIN thumbnails t ON t.id=f.thumb_id
             LEFT JOIN files p ON p.id=f.parent_archive_id
             WHERE f.model_id=?1 AND (f.storage_state IN ('local_resident','dropbox_remote')
                  OR (f.storage_state='zip_entry' AND p.storage_state IN ('local_resident','dropbox_remote'))) ORDER BY f.rel_path,f.id",
        )?;
        let rows = stmt.query_map([id], |r| {
            Ok(TaxonomyFile {
                rel_path: r.get(0)?,
                filename: r.get(1)?,
                ext: r.get(2)?,
                has_plate: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let classification = classify_model(&ClassificationInput {
        raw_name: &raw_name,
        folder_path: folder,
        source_name,
        primary_ext: &primary_ext,
        folder_pack: pack,
        cloud_placeholder: placeholder,
        files: &files,
    });
    let mut desired = Vec::new();
    let mut tag_id = tx.prepare_cached("SELECT id FROM tags WHERE facet=?1 AND slug=?2")?;
    let mut upsert = tx.prepare_cached("INSERT INTO model_tags(model_id,tag_id,origin,confidence,is_excluded,evidence_json) VALUES(?1,?2,'auto',?3,0,?4)
        ON CONFLICT(model_id,tag_id) DO UPDATE SET confidence=excluded.confidence,evidence_json=excluded.evidence_json
        WHERE model_tags.origin='auto' AND model_tags.is_excluded=0
            AND (model_tags.confidence,model_tags.evidence_json) IS NOT (excluded.confidence,excluded.evidence_json)")?;
    for tag in classification.tags {
        if tag.facet == crate::contracts::FacetKey::PrintTech && tag.slug == "unknown" {
            continue; // Derive fallback from the active assignments below, not raw predictions.
        }
        let tag_id: i64 = tag_id.query_row(params![tag.facet.as_str(), tag.slug], |r| r.get(0))?;
        desired.push(tag_id);
        upsert.execute(params![
            id,
            tag_id,
            tag.confidence,
            json!(tag.evidence).to_string()
        ])?;
    }
    tx.prepare_cached(
        "DELETE FROM model_tags WHERE model_id=?1 AND origin='auto' AND is_excluded=0
        AND tag_id NOT IN (SELECT value FROM json_each(?2)
            UNION ALL SELECT id FROM tags WHERE facet='print_tech' AND slug='unknown')",
    )?
    .execute(params![id, json!(desired).to_string()])?;
    sync_unknown_fallback(tx, id)?;
    tx.prepare_cached(
        "UPDATE models SET display_title=?2 WHERE id=?1 AND display_title IS NOT ?2",
    )?
    .execute(params![id, classification.display_title])?;
    sync_model_fts(tx, root, id)?;
    tx.prepare_cached("UPDATE models SET taxonomy_version=?2 WHERE id=?1")?
        .execute(params![id, TAXONOMY_RULES_VERSION])?;
    Ok(())
}

fn is_short_code(title: &str) -> bool {
    let count = title.chars().count();
    (1..=2).contains(&count) && title.chars().all(|c| c.is_ascii_alphanumeric())
}

fn push_unique_title(bucket: &mut Vec<String>, title: String) {
    if bucket.len() < 4
        && !bucket
            .iter()
            .any(|existing| existing.to_lowercase() == title.to_lowercase())
    {
        bucket.push(title);
    }
}

#[derive(Default)]
struct DirectTitles {
    descriptive: Vec<String>,
    short: Vec<String>,
}

impl DirectTitles {
    fn push(&mut self, title: String) {
        if is_short_code(&title) {
            push_unique_title(&mut self.short, title);
        } else {
            push_unique_title(&mut self.descriptive, title);
        }
    }

    fn into_vec(mut self) -> Vec<String> {
        self.descriptive.extend(self.short);
        self.descriptive
    }
}

fn merge_sample_titles(direct: &[String], descendants: &[String]) -> Vec<String> {
    let mut best = BTreeMap::<String, (bool, bool, String)>::new();
    for (is_direct, list) in [(true, direct), (false, descendants)] {
        for title in list {
            let key = title.to_lowercase();
            let candidate = (is_short_code(title), !is_direct, title.clone());
            best.entry(key)
                .and_modify(|current| {
                    if (candidate.0, candidate.1, &candidate.2) < (current.0, current.1, &current.2)
                    {
                        *current = candidate.clone();
                    }
                })
                .or_insert(candidate);
        }
    }
    let mut ranked: Vec<_> = best.into_values().collect();
    ranked.sort_unstable_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    ranked.truncate(4);
    ranked.into_iter().map(|(_, _, title)| title).collect()
}

#[derive(Default)]
struct DirectAggregate {
    models: i64,
    files: i64,
    titles: DirectTitles,
    formats: BTreeMap<String, i64>,
    storage: StorageCounts,
    tech: [i64; 2],
}

#[derive(Default)]
struct Aggregate {
    models: i64,
    files: i64,
    folder_count: i64,
    titles: Vec<String>,
    formats: BTreeMap<String, i64>,
    storage: StorageCounts,
    tech: [i64; 2],
}

#[derive(Default)]
struct StorageCounts {
    local: i64,
    placeholders: i64,
}

impl StorageCounts {
    fn merge(&mut self, other: Self) {
        self.local += other.local;
        self.placeholders += other.placeholders;
    }
}

#[derive(Clone)]
struct RankedSample {
    rank: usize,
    item: StoredScrubItem,
}

#[derive(Default)]
struct FolderPreviews {
    samples: Vec<RankedSample>,
    // Before aggregation this is the best direct unassociated file, if any.
    hero: Option<(usize, i64)>,
}

impl FolderPreviews {
    fn fill_from_children(&mut self, children: &mut [(String, String, Self)]) {
        children.sort_unstable_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        // Compare direct candidates first; if none exist, compare the selected child
        // Heroes by the same rank. Poster-only folders never contribute to scrub.
        self.hero = self
            .hero
            .into_iter()
            .chain(self.samples.first().map(|s| (s.rank, s.item.thumb_id)))
            .min()
            .or_else(|| children.iter().filter_map(|(_, _, child)| child.hero).min());
        let promoted = if self.samples.is_empty() {
            let best = children
                .iter()
                .enumerate()
                .filter_map(|(i, (_, _, child))| child.samples.first().map(|sample| (i, sample)))
                .min_by_key(|(_, sample)| sample.rank);
            if let Some((i, sample)) = best {
                self.samples.push(sample.clone());
                Some(i)
            } else {
                None
            }
        } else {
            None
        };
        for depth in 0..FOLDER_SCRUB_LIMIT {
            let mut found = false;
            for (i, (_, _, child)) in children.iter().enumerate() {
                if self.samples.len() == FOLDER_SCRUB_LIMIT {
                    return;
                }
                if let Some(sample) = child.samples.get(depth) {
                    found = true;
                    if depth != 0 || promoted != Some(i) {
                        self.samples.push(sample.clone());
                    }
                }
            }
            if !found {
                break;
            }
        }
    }

    fn hero_and_mosaic(&self) -> (Option<i64>, Vec<i64>) {
        let hero = self.hero.map(|(_, id)| id);
        let mut seen: BTreeSet<_> = hero.into_iter().collect();
        let mosaic = self
            .samples
            .iter()
            .map(|sample| sample.item.thumb_id)
            .filter(|&id| seen.insert(id))
            .take(FOLDER_MOSAIC_LIMIT)
            .collect();
        (hero, mosaic)
    }
}

fn load_folder_previews(
    tx: &Transaction<'_>,
    source: i64,
    direct: &mut BTreeMap<i64, FolderPreviews>,
) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare("WITH candidates AS (
        SELECT m.folder_id, m.id AS model_id, m.display_title, m.hero_thumb_id AS thumb_id,
            f.filename, f.uri, m.display_title || ' ' || d.name AS context
        FROM models m JOIN folders d ON d.id=m.folder_id
        JOIN files f ON f.model_id=m.id AND f.thumb_id=m.hero_thumb_id
        WHERE m.source_id=?1
        UNION ALL
        SELECT f.folder_id, NULL, f.filename, f.thumb_id, f.filename, f.uri, d.name
        FROM files f JOIN folders d ON d.id=f.folder_id
        WHERE f.source_id=?1 AND f.model_id IS NULL
    ) SELECT c.folder_id,c.model_id,c.display_title,t.id,t.origin,c.filename,c.uri,t.cache_key,a.visual_quality,c.context
      FROM candidates c JOIN ready_thumbnails t ON t.id=c.thumb_id
      LEFT JOIN thumbnail_analysis a ON a.thumbnail_id=t.id AND a.analysis_version=?2")?;
    let mut candidates = Vec::new();
    let mut rows = stmt.query(params![source, crate::thumbs::analysis::VERSION])?;
    while let Some(row) = rows.next()? {
        if let Some(key) = representation_rank(row, 4, row.get_ref(9)?.as_str()?)? {
            candidates.push((
                key,
                row.get::<_, i64>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ));
        }
    }
    candidates.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for (rank, (_, folder, model, title, thumb_id)) in candidates.into_iter().enumerate() {
        let previews = direct.entry(folder).or_default();
        if let Some(model_id) = model {
            if previews.samples.len() < FOLDER_SCRUB_LIMIT
                && !previews
                    .samples
                    .iter()
                    .any(|sample| sample.item.model_id == model_id)
            {
                previews.samples.push(RankedSample {
                    rank,
                    item: StoredScrubItem {
                        model_id,
                        display_title: title,
                        thumb_id,
                    },
                });
            }
        } else if previews.hero.is_none() {
            previews.hero = Some((rank, thumb_id));
        }
    }
    Ok(())
}

pub(crate) fn refresh_source_folders(db: &Database, source: i64) -> Result<Vec<i64>, IpcError> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let folders = refresh_folders(&tx, source)?;
        tx.commit()?;
        Ok(folders)
    })
}

pub(crate) fn refresh_folders(tx: &Transaction<'_>, source: i64) -> Result<Vec<i64>, IpcError> {
    refresh_folder_aggregates(tx, source, true)
}

pub(crate) fn refresh_cached_folder_previews(
    tx: &Transaction<'_>,
    source: i64,
) -> Result<Vec<i64>, IpcError> {
    let mut direct = BTreeMap::new();
    load_folder_previews(tx, source, &mut direct)?;
    let folders=tx.prepare_cached("SELECT id,parent_id,is_visible,lower(name),rel_path FROM folders WHERE source_id=?1 ORDER BY rel_path COLLATE BINARY DESC")?
        .query_map([source],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<i64>>(1)?,r.get::<_,bool>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?)))?
        .collect::<Result<Vec<_>,_>>()?;
    let mut children = BTreeMap::<i64, Vec<_>>::new();
    let mut changed = Vec::new();
    let mut update=tx.prepare_cached("UPDATE folders SET hero_thumb_id=?2,preview_json=?3,scrub_json=?4 WHERE id=?1
        AND (hero_thumb_id,coalesce(preview_json,'[]'),coalesce(scrub_json,'[]')) IS NOT (?2,?3,?4)")?;
    for (id, parent, visible, name, path) in folders {
        let mut previews = direct.remove(&id).unwrap_or_default();
        previews.fill_from_children(&mut children.remove(&id).unwrap_or_default());
        let (hero, mosaic) = previews.hero_and_mosaic();
        let scrub: Vec<_> = previews.samples.iter().map(|sample| &sample.item).collect();
        if update.execute(params![
            id,
            hero,
            json!(mosaic).to_string(),
            json!(scrub).to_string()
        ])? != 0
        {
            changed.push(id);
        }
        if let Some(parent) = parent.filter(|_| visible) {
            children
                .entry(parent)
                .or_default()
                .push((name, path, previews));
        }
    }
    tx.execute(
        "UPDATE sources SET folder_preview_version=?2 WHERE id=?1",
        params![source, COVER_RANK_VERSION],
    )?;
    Ok(changed)
}

fn refresh_folder_aggregates(
    tx: &Transaction<'_>,
    source: i64,
    refresh_previews: bool,
) -> Result<Vec<i64>, IpcError> {
    // Canonical relative paths sort strictly after their ancestors.
    let folders = tx.prepare("SELECT id, parent_id, is_visible FROM folders WHERE source_id=?1 ORDER BY rel_path COLLATE BINARY DESC")?
        .query_map([source], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, bool>(2)?)))?.collect::<Result<Vec<_>, _>>()?;
    let mut direct = BTreeMap::<i64, DirectAggregate>::new();
    let mut stmt = tx.prepare("SELECT folder_id, display_title FROM models WHERE source_id=?1 AND folder_id IS NOT NULL ORDER BY folder_id, display_title COLLATE NOCASE, id")?;
    let mut rows = stmt.query([source])?;
    while let Some(row) = rows.next()? {
        let folder = direct.entry(row.get(0)?).or_default();
        folder.models += 1;
        folder.titles.push(row.get(1)?);
    }
    let mut stmt = tx.prepare("SELECT f.folder_id, f.ext, count(*),
        sum(f.storage_state='local_resident' OR (f.storage_state='zip_entry' AND p.storage_state IS 'local_resident')),
        sum(f.storage_state='cloud_placeholder')
        FROM files f LEFT JOIN files p ON p.id=f.parent_archive_id AND p.source_id=f.source_id
        WHERE f.source_id=?1 AND f.folder_id IS NOT NULL GROUP BY f.folder_id, f.ext")?;
    let mut rows = stmt.query([source])?;
    while let Some(row) = rows.next()? {
        let folder = direct.entry(row.get(0)?).or_default();
        let count = row.get::<_, i64>(2)?;
        let local: i64 = row.get(3)?;
        folder.files += count;
        folder.formats.insert(row.get(1)?, count);
        folder.storage.local += local;
        folder.storage.placeholders += row.get::<_, i64>(4)?;
    }
    let mut stmt = tx.prepare(
        "SELECT m.folder_id, t.slug='fdm', count(*)
        FROM models m JOIN model_tags mt ON mt.model_id=m.id JOIN tags t ON t.id=mt.tag_id
        WHERE m.source_id=?1 AND m.folder_id IS NOT NULL AND mt.is_excluded=0
            AND t.facet='print_tech' AND t.slug IN ('resin','fdm')
        GROUP BY m.folder_id,t.slug",
    )?;
    let mut rows = stmt.query([source])?;
    while let Some(row) = rows.next()? {
        let index = usize::from(row.get::<_, bool>(1)?);
        direct.entry(row.get(0)?).or_default().tech[index] = row.get(2)?;
    }
    let mut recursive = BTreeMap::<i64, Aggregate>::new();
    let mut update = tx.prepare("UPDATE folders SET model_count=?2,file_count=?3,recursive_model_count=?4,
        recursive_file_count=?5,nested_folder_count=?6,sample_titles_json=?7,summary_json=?8 WHERE id=?1
        AND (model_count,file_count,recursive_model_count,recursive_file_count,nested_folder_count,sample_titles_json,summary_json)
            IS NOT (?2,?3,?4,?5,?6,?7,?8)")?;
    let mut ids = Vec::with_capacity(folders.len());
    for (id, parent, visible) in folders {
        let here = direct.remove(&id).unwrap_or_default();
        let mut tree = recursive.remove(&id).unwrap_or_default();
        let (model_count, file_count) = (here.models, here.files);
        let here_titles = here.titles.into_vec();
        let sample_titles = merge_sample_titles(&here_titles, &tree.titles);
        tree.models += here.models;
        tree.files += here.files;
        tree.storage.merge(here.storage);
        for (total, count) in tree.tech.iter_mut().zip(here.tech) {
            *total += count;
        }
        for (ext, count) in here.formats {
            *tree.formats.entry(ext).or_default() += count;
        }
        tree.titles = sample_titles;
        let mut summary = json!(tree.formats);
        // Non-resident files include both Dropbox API rows and Win32 placeholders.
        summary["cloud"] = json!(tree.files - tree.storage.local);
        summary["local"] = json!(tree.storage.local);
        summary["placeholders"] = json!(tree.storage.placeholders);
        summary["resin"] = json!(tree.tech[0]);
        summary["fdm"] = json!(tree.tech[1]);
        let titles = json!(tree.titles).to_string();
        let summary = summary.to_string();
        update.execute(params![
            id,
            model_count,
            file_count,
            tree.models,
            tree.files,
            tree.folder_count,
            titles,
            summary
        ])?;
        ids.push(id);
        if let Some(parent) = parent {
            tree.folder_count += i64::from(visible);
            recursive.entry(parent).or_default().merge(tree);
        }
    }
    // Taxonomy-only refreshes update badges without changing preview selection.
    if refresh_previews {
        refresh_cached_folder_previews(tx, source)?;
    }
    Ok(ids)
}

impl Aggregate {
    fn merge(&mut self, other: Self) {
        self.models += other.models;
        self.files += other.files;
        self.folder_count += other.folder_count;
        self.storage.merge(other.storage);
        for (total, count) in self.tech.iter_mut().zip(other.tech) {
            *total += count;
        }
        self.titles = merge_sample_titles(
            &[],
            &[self.titles.as_slice(), other.titles.as_slice()].concat(),
        );
        for (ext, count) in other.formats {
            *self.formats.entry(ext).or_default() += count;
        }
    }
}
