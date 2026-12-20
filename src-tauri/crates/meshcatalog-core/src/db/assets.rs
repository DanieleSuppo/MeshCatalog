use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use rusqlite::{params, OptionalExtension, Row};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use zip::ZipArchive;

use super::{writer::source_relative, Database};
use crate::{
    archive::remote_zip::{RemoteZip, RemoteZipError, MIN_BUDGET_ARCHIVE},
    dropbox::{account::DropboxConnector, RemoteRangeReader},
    error::IpcError,
    scanner::attr_guard::{
        check_resident_metadata, open_resident_with_status, CheckedReadError, EntryMetadata,
        EntryMetadataInspector,
    },
};

pub(crate) fn store_thumbnail_analysis(
    tx: &rusqlite::Transaction<'_>,
    id: i64,
    status: &str,
    analysis: Option<crate::thumbs::analysis::Analysis>,
) -> rusqlite::Result<bool> {
    let changed = tx.prepare_cached("INSERT INTO thumbnail_analysis(thumbnail_id,analysis_version,status,preferred_frame,visual_quality)
        SELECT id,?2,?3,CASE WHEN ?3='valid' AND frame_count=4 AND width=1024 AND height=256 THEN ?4 END,?5
        FROM thumbnails WHERE id=?1
        ON CONFLICT(thumbnail_id) DO UPDATE SET analysis_version=excluded.analysis_version,status=excluded.status,
            preferred_frame=excluded.preferred_frame,visual_quality=excluded.visual_quality
        WHERE thumbnail_analysis.analysis_version<=excluded.analysis_version AND (
            thumbnail_analysis.analysis_version<>excluded.analysis_version OR thumbnail_analysis.status<>excluded.status OR
            thumbnail_analysis.preferred_frame IS NOT excluded.preferred_frame OR thumbnail_analysis.visual_quality IS NOT excluded.visual_quality)")?
        .execute(rusqlite::params![id,crate::thumbs::analysis::VERSION,status,analysis.and_then(|a|a.preferred_frame),analysis.map(|a|a.visual_quality)])?;
    Ok(changed != 0)
}

pub(crate) struct CatalogAsset {
    pub id: i64,
    pub model_id: Option<i64>,
    pub source_id: i64,
    pub rel_path: String,
    pub filename: String,
    pub ext: String,
    pub storage: String,
    pub has_thumbnail: bool,
    pub model_uncovered: bool,
    pub size: u64,
    pub dropbox_rev: Option<String>,
    remote_hash: Option<String>,
    pub local_path: String,
    local_size: u64,
    local_mtime: Option<i64>,
    archive_offset: Option<u64>,
    mtime: Option<i64>,
    archive_parent: Option<i64>,
    archive_csize: Option<i64>,
    archive_method: Option<i64>,
    pub triangle_count: Option<u64>,
    pub model_context: String,
    member_hash: Option<String>,
}

const ASSET_COLUMNS: &str = "f.id,f.model_id,f.source_id,f.rel_path,f.filename,f.ext,
    f.storage_state,f.size_bytes,coalesce(p.uri,f.uri),coalesce(p.size_bytes,f.size_bytes),
    CASE WHEN p.id IS NULL THEN f.mtime_unix ELSE p.mtime_unix END,f.zip_entry_offset,
    s.root_uri,p.storage_state,f.thumb_id IS NOT NULL,(f.model_id IS NULL OR m.hero_thumb_id IS NULL),
    f.mtime_unix,f.parent_archive_id,f.zip_entry_csize,f.zip_entry_method,coalesce(p.dropbox_rev,f.dropbox_rev),
    CASE WHEN p.id IS NULL THEN f.content_hash ELSE p.content_hash END,f.triangle_count,coalesce(m.display_title,''),f.content_hash";
const ASSET_TABLES: &str = "files f JOIN sources s ON s.id=f.source_id
    LEFT JOIN files p ON p.id=f.parent_archive_id AND p.source_id=f.source_id
    LEFT JOIN models m ON m.id=f.model_id";
const DROPBOX_GEOMETRY: &str =
    "s.kind='dropbox' AND s.cursor_token IS NOT NULL AND m.id IS NOT NULL
    AND f.geometry_state='pending' AND (f.storage_state='dropbox_remote'
      OR (f.storage_state='zip_entry' AND p.storage_state='dropbox_remote'))
    AND NOT EXISTS (SELECT 1 FROM files x WHERE x.model_id=m.id AND
      ((x.cloud_geometry_selected=1 AND x.id<>f.id) OR x.preview_state='pending'
      OR (x.storage_state='dropbox_remote' AND x.ext IN ('zip','3mf') AND x.index_pass=1)
      OR (x.ext IN ('zip','3mf','lys','lyt') AND x.preview_state IN ('failed','skipped'))
      OR (x.ext IN ('3mf','lys') AND x.preview_state='extracted')
      OR x.geometry_state IN ('done','skipped_triangles','skipped_no_adapter','failed')))";
const RESIDENT_ASSET: &str = "f.storage_state IN ('local_resident','zip_entry')
    AND (f.storage_state='local_resident' OR p.storage_state='local_resident')";

pub(super) fn effective_storage<'a>(storage: &'a str, parent_storage: Option<&str>) -> &'a str {
    match (storage, parent_storage) {
        ("zip_entry", Some("dropbox_remote")) => "dropbox_remote",
        ("zip_entry", Some("local_resident")) => "zip_entry",
        ("zip_entry", _) => "cloud_placeholder",
        _ => storage,
    }
}

fn map_asset(row: &Row<'_>) -> rusqlite::Result<CatalogAsset> {
    let uri: String = row.get(8)?;
    let root: String = row.get(12)?;
    let storage = row.get_ref(6)?.as_str()?;
    let parent_storage = row.get_ref(13)?.as_str_or_null()?;
    let local_path = source_relative(&root, &uri).unwrap_or_default().to_owned();
    let unsigned = |value| u64::try_from(value).map_err(|_| rusqlite::Error::InvalidQuery);
    Ok(CatalogAsset {
        id: row.get(0)?,
        model_id: row.get(1)?,
        source_id: row.get(2)?,
        rel_path: row.get(3)?,
        filename: row.get(4)?,
        ext: row.get(5)?,
        storage: effective_storage(storage, parent_storage).to_owned(),
        has_thumbnail: row.get(14)?,
        model_uncovered: row.get(15)?,
        size: unsigned(row.get::<_, i64>(7)?)?,
        dropbox_rev: row.get(20)?,
        remote_hash: row.get(21)?,
        local_path,
        local_size: unsigned(row.get::<_, i64>(9)?)?,
        local_mtime: row.get(10)?,
        archive_offset: row.get::<_, Option<i64>>(11)?.map(unsigned).transpose()?,
        mtime: row.get(16)?,
        archive_parent: row.get(17)?,
        archive_csize: row.get(18)?,
        archive_method: row.get(19)?,
        triangle_count: row
            .get::<_, Option<i64>>(22)?
            .and_then(|n| u64::try_from(n).ok()),
        model_context: row.get(23)?,
        member_hash: row.get(24)?,
    })
}

impl Database {
    pub fn sources_with_pending_graphics(&self) -> Result<Vec<i64>, IpcError> {
        self.with_reader(|conn| {
            let eligible = "FROM files f LEFT JOIN files p ON p.id=f.parent_archive_id AND p.source_id=f.source_id";
            let mut stmt = conn.prepare_cached(&format!("SELECT s.id FROM sources s WHERE s.kind='local_dir' AND (
                EXISTS(SELECT 1 {eligible} WHERE f.source_id=s.id AND {RESIDENT_ASSET} AND f.preview_state='pending') OR
                EXISTS(SELECT 1 {eligible} WHERE f.source_id=s.id AND {RESIDENT_ASSET} AND f.geometry_state='pending')) ORDER BY s.id"))?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub(crate) fn pending_previews(&self, source: i64) -> Result<Vec<CatalogAsset>, IpcError> {
        self.pending_assets(source, "preview_state")
    }

    pub(crate) fn pending_geometry(&self, source: i64) -> Result<Vec<CatalogAsset>, IpcError> {
        self.pending_assets(source, "geometry_state")
    }

    pub(crate) fn geometry_thumbnail(
        &self,
        file: i64,
    ) -> Result<Option<(String, String)>, IpcError> {
        self.with_reader(|conn| Ok(conn.prepare_cached("SELECT t.cache_key,t.origin FROM files f JOIN thumbnails t ON t.id=f.thumb_id WHERE f.id=?1")?
            .query_row([file],|row|Ok((row.get(0)?,row.get(1)?))).optional()?))
    }

    pub fn sources_with_pending_cloud_render(&self) -> Result<Vec<i64>, IpcError> {
        let sources: Vec<i64> = self.with_reader(|conn| {
            let sql = format!("SELECT DISTINCT s.id FROM {ASSET_TABLES} WHERE s.status!='unavailable' AND {DROPBOX_GEOMETRY} ORDER BY s.id");
            let mut query = conn.prepare_cached(&sql)?;
            let rows = query.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })?;
        let mut pending = Vec::new();
        for source in sources {
            if !self.pending_dropbox_geometry(source)?.is_empty() {
                pending.push(source);
            }
        }
        Ok(pending)
    }

    pub(crate) fn pending_dropbox_geometry(
        &self,
        source: i64,
    ) -> Result<Vec<CatalogAsset>, IpcError> {
        self.with_reader(|conn| {
            let tx=conn.unchecked_transaction()?;
            let mut blockers=std::collections::BTreeSet::new();
            let mut photos=tx.prepare_cached("SELECT model_id,filename FROM files WHERE source_id=?1 AND model_id IS NOT NULL
                AND ext IN ('jpg','jpeg','png','webp')")?;
            for row in photos.query_map([source],|row|Ok((row.get::<_,i64>(0)?,row.get::<_,String>(1)?)))? {
                let (model,filename)=row?;
                if !crate::thumbs::extractors::ignored_name(&filename) {blockers.insert(model);}
            }
            let sql = format!("SELECT {ASSET_COLUMNS} FROM {ASSET_TABLES} WHERE s.id=?1 AND s.status!='unavailable' AND {DROPBOX_GEOMETRY} ORDER BY m.id");
            let mut query = tx.prepare_cached(&sql)?;
            let rows=query.query_map([source],map_asset)?.collect::<Result<Vec<_>,_>>()?;
            Ok(rows.into_iter().filter(|asset|asset.model_id.is_none_or(|id|!blockers.contains(&id))).collect())
        })
    }

    pub(crate) fn select_cloud_geometry(&self, asset: &CatalogAsset) -> Result<bool, IpcError> {
        self.with_writer(|conn| {
            let tx=conn.transaction()?;
            if !asset.is_current(&tx)? { return Ok(false); }
            let changed=tx.prepare_cached("UPDATE files SET cloud_geometry_selected=1 WHERE id=?1 AND source_id=?2 AND geometry_state='pending'
                AND NOT EXISTS(SELECT 1 FROM files other WHERE other.model_id=files.model_id AND other.id<>files.id AND other.cloud_geometry_selected=1)")?
                .execute(params![asset.id,asset.source_id])?;
            tx.commit()?;
            Ok(changed==1)
        })
    }

    pub(crate) fn pending_dropbox_archives(
        &self,
        source: i64,
    ) -> Result<Vec<CatalogAsset>, IpcError> {
        self.pending_dropbox_assets(
            source,
            "f.ext IN ('zip','3mf') AND (f.index_pass=1 OR f.preview_state='pending')",
        )
    }

    pub(crate) fn pending_dropbox_previews(
        &self,
        source: i64,
    ) -> Result<Vec<CatalogAsset>, IpcError> {
        self.pending_dropbox_assets(
            source,
            "f.ext IN ('lys','lyt') AND f.preview_state='pending'",
        )
    }

    pub(crate) fn pending_dropbox_thumbnails(
        &self,
        source: i64,
    ) -> Result<Vec<CatalogAsset>, IpcError> {
        self.pending_dropbox_assets(
            source,
            "f.ext IN ('jpg','jpeg','png','webp') AND f.preview_state='pending'",
        )
    }

    fn pending_dropbox_assets(
        &self,
        source: i64,
        eligible: &str,
    ) -> Result<Vec<CatalogAsset>, IpcError> {
        self.with_reader(|conn| {
            let sql = format!("SELECT {ASSET_COLUMNS} FROM {ASSET_TABLES} WHERE f.source_id=?1 AND s.kind='dropbox' AND f.storage_state='dropbox_remote' AND {eligible} ORDER BY f.id");
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map([source], map_asset)?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    fn pending_assets(
        &self,
        source: i64,
        state: &'static str,
    ) -> Result<Vec<CatalogAsset>, IpcError> {
        self.with_reader(|conn| {
            let sql = format!(
                "SELECT {ASSET_COLUMNS} FROM {ASSET_TABLES}
                WHERE f.source_id=?1 AND {RESIDENT_ASSET} AND f.{state}='pending'
                ORDER BY f.id"
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map([source], map_asset)?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub(crate) fn catalog_asset(&self, id: i64) -> Result<CatalogAsset, IpcError> {
        self.with_reader(|conn| {
            let sql = format!("SELECT {ASSET_COLUMNS} FROM {ASSET_TABLES} WHERE f.id=?1");
            conn.prepare_cached(&sql)?
                .query_row([id], map_asset)
                .optional()?
                .ok_or(IpcError::FileNotFound)
        })
    }
}

impl CatalogAsset {
    pub(crate) fn is_current(&self, tx: &rusqlite::Transaction<'_>) -> rusqlite::Result<bool> {
        let current = tx
            .prepare_cached(&format!(
                "SELECT {ASSET_COLUMNS} FROM {ASSET_TABLES} WHERE f.id=?1"
            ))?
            .query_row([self.id], map_asset)
            .optional()?;
        Ok(current.is_some_and(|now| {
            self.source_id == now.source_id
                && self.model_id == now.model_id
                && self.rel_path == now.rel_path
                && self.filename == now.filename
                && self.ext == now.ext
                && self.storage == now.storage
                && self.size == now.size
                && self.dropbox_rev == now.dropbox_rev
                && self.remote_hash == now.remote_hash
                && self.local_path == now.local_path
                && self.local_size == now.local_size
                && self.local_mtime == now.local_mtime
                && self.archive_offset == now.archive_offset
                && self.mtime == now.mtime
                && self.archive_parent == now.archive_parent
                && self.archive_csize == now.archive_csize
                && self.archive_method == now.archive_method
                && self.member_hash == now.member_hash
        }))
    }

    pub(crate) fn remote_stamp(&self) -> Result<Option<String>, IpcError> {
        let identity = serde_json::to_vec(&(
            "dropbox",
            self.id,
            self.source_id,
            self.size,
            &self.ext,
            &self.remote_hash,
            &self.dropbox_rev,
            self.local_size,
            &self.local_path,
            &self.rel_path,
            self.archive_parent,
            self.archive_offset,
            self.archive_csize,
            self.archive_method,
        ))
        .map_err(|_| IpcError::InternalError)?;
        Ok(Some(blake3::hash(&identity).to_hex().to_string()))
    }

    pub(crate) fn remote_reader(
        &self,
        db: &Database,
        connector: &DropboxConnector,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn RemoteRangeReader>, IpcError> {
        let (root, account, _) = db.dropbox_scan_state(self.source_id)?;
        if self.local_path.is_empty() || self.dropbox_rev.as_deref().is_none_or(str::is_empty) {
            return Err(IpcError::CorruptMeshOrAsset);
        }
        let path = format!("{}/{}", root.trim_end_matches('/'), self.local_path);
        let client = connector.client();
        let link = connector
            .tokens
            .account_request(&account, client, cancel, None, |access| {
                client.get_temporary_link(access, &path)
            })?;
        if link.size != self.local_size
            || Some(link.revision.as_str()) != self.dropbox_rev.as_deref()
        {
            return Err(IpcError::CorruptMeshOrAsset);
        }
        client.open_range(link.url, link.size, cancel)
    }

    pub(crate) fn remote_container_size(&self) -> u64 {
        self.local_size
    }

    pub(crate) fn charge_archive_bytes(&self, db: &Database, bytes: u64) -> Result<bool, IpcError> {
        if self.local_size < MIN_BUDGET_ARCHIVE {
            return Ok(true);
        }
        let revision = self
            .dropbox_rev
            .as_deref()
            .ok_or(IpcError::CorruptMeshOrAsset)?;
        reserve_archive_bytes(
            db,
            self.source_id,
            revision,
            self.remote_hash.as_deref().unwrap_or(""),
            self.local_size,
            bytes,
        )
    }

    pub(crate) fn extract_remote(
        &self,
        zip: &mut RemoteZip<'_>,
    ) -> Result<Vec<u8>, RemoteZipError> {
        let (offset, csize, method) = self.remote_member_coordinates()?;
        let bytes = zip.extract_at(offset, csize, method, self.size, None)?;
        if bytes.len() as u64 != self.size {
            return Err(IpcError::CorruptMeshOrAsset.into());
        }
        Ok(bytes)
    }

    fn remote_member_coordinates(&self) -> Result<(u64, u64, u16), IpcError> {
        let offset = self.archive_offset.ok_or(IpcError::CorruptMeshOrAsset)?;
        let csize = self
            .archive_csize
            .and_then(|n| u64::try_from(n).ok())
            .ok_or(IpcError::CorruptMeshOrAsset)?;
        let method = self
            .archive_method
            .and_then(|n| u16::try_from(n).ok())
            .ok_or(IpcError::CorruptMeshOrAsset)?;
        Ok((offset, csize, method))
    }

    pub(crate) fn is_archive_entry(&self) -> bool {
        self.archive_parent.is_some()
    }

    pub(crate) fn remote_transfer_bytes(&self) -> u64 {
        self.archive_csize
            .and_then(|n| u64::try_from(n).ok())
            .filter(|&n| self.is_archive_entry() && n > 0)
            .unwrap_or(self.size)
    }

    pub(crate) fn read_remote_with_progress(
        &self,
        db: &Database,
        connector: &DropboxConnector,
        cancel: &CancellationToken,
        on_progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> Result<Vec<u8>, IpcError> {
        if self.size > isize::MAX as u64 {
            return Err(IpcError::MeshTooLargeBlocked);
        }
        if self.is_archive_entry() {
            let (offset, csize, method) = self.remote_member_coordinates()?;
            let reader = self.remote_reader(db, connector, cancel)?;
            let progress_reader = ProgressRangeReader {
                inner: reader,
                downloaded: AtomicU64::new(0),
                total: self.remote_transfer_bytes().max(1),
                on_progress,
            };
            return RemoteZip::for_viewer(&progress_reader, u64::MAX)
                .extract_viewer_at(offset, csize, method, self.size, cancel)
                .map_err(remote_zip_error);
        }
        let (_, account, _) = db.dropbox_scan_state(self.source_id)?;
        let revision = self
            .dropbox_rev
            .as_deref()
            .filter(|rev| !rev.is_empty())
            .ok_or(IpcError::CorruptMeshOrAsset)?;
        let selector = format!("rev:{revision}");
        let client = connector.client();
        let bytes = connector
            .tokens
            .account_request(&account, client, cancel, None, |access| {
                client.download_with_progress(access, &selector, self.size, cancel, &|loaded| {
                    on_progress(loaded, self.size)
                })
            })?;
        if bytes.len() as u64 != self.size {
            return Err(IpcError::CorruptMeshOrAsset);
        }
        // Older rows can lack a Dropbox content hash. The revision still pins those reads.
        if let Some(expected) = self
            .remote_hash
            .as_deref()
            .filter(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        {
            let mut digest = Sha256::new();
            for block in bytes.chunks(4 * 1024 * 1024) {
                if cancel.is_cancelled() {
                    return Err(IpcError::InternalError);
                }
                digest.update(Sha256::digest(block));
            }
            if !expected.eq_ignore_ascii_case(&format!("{:x}", digest.finalize())) {
                return Err(IpcError::CorruptMeshOrAsset);
            }
        }
        Ok(bytes)
    }

    fn container_path(&self, root: &Path) -> Result<std::path::PathBuf, IpcError> {
        if !matches!(self.storage.as_str(), "local_resident" | "zip_entry") {
            return Err(IpcError::CloudPlaceholderBlocked);
        }
        let mut path = root.to_owned();
        for component in self.local_path.split('/') {
            if component.is_empty()
                || matches!(component, "." | "..")
                || component.contains(['\\', ':', '\0'])
            {
                return Err(IpcError::CorruptMeshOrAsset);
            }
            path.push(component);
        }
        Ok(path)
    }

    pub(crate) fn open_container(
        &self,
        root: &Path,
        inspector: &impl EntryMetadataInspector,
    ) -> Result<File, CheckedReadError> {
        open_resident_with_status(
            &self.container_path(root)?,
            Some(self.local_size),
            self.local_mtime,
            inspector,
        )
    }

    pub(crate) fn check_container(
        &self,
        root: &Path,
        inspector: &impl EntryMetadataInspector,
    ) -> Result<EntryMetadata, CheckedReadError> {
        check_resident_metadata(
            &self.container_path(root)?,
            Some(self.local_size),
            self.local_mtime,
            inspector,
        )
    }

    pub(crate) fn viewer_cache_stamp(
        &self,
        root: &Path,
        inspector: &impl EntryMetadataInspector,
    ) -> Result<Option<String>, IpcError> {
        let live = self.check_container(root, inspector)?;
        let (Some(seconds), Some(subsec)) = (live.mtime_unix, live.mtime_subsec_nanos) else {
            return Ok(None);
        };
        let identity = serde_json::to_vec(&(
            (self.id, self.source_id, root, &self.local_path),
            (
                &self.rel_path,
                &self.ext,
                &self.storage,
                self.size,
                self.mtime,
            ),
            (
                self.archive_parent,
                self.archive_offset,
                self.archive_csize,
                self.archive_method,
            ),
            (live.size_bytes, seconds, subsec),
        ))
        .map_err(|_| IpcError::InternalError)?;
        Ok(Some(blake3::hash(&identity).to_hex().to_string()))
    }

    pub(crate) fn read(
        &self,
        root: &Path,
        inspector: &impl EntryMetadataInspector,
        limit: u64,
    ) -> Result<Vec<u8>, CheckedReadError> {
        let cancel = CancellationToken::new();
        self.read_with_progress(root, inspector, limit, &cancel, |_| {})
    }

    pub(crate) fn read_with_progress(
        &self,
        root: &Path,
        inspector: &impl EntryMetadataInspector,
        limit: u64,
        cancel: &CancellationToken,
        on_progress: impl FnMut(u64),
    ) -> Result<Vec<u8>, CheckedReadError> {
        if self.size > limit {
            return Err(IpcError::MeshTooLargeBlocked.into());
        }
        let file = self.open_container(root, inspector)?;
        if self.storage == "zip_entry" {
            let mut archive =
                ZipArchive::new(BufReader::new(file)).map_err(|_| IpcError::CorruptMeshOrAsset)?;
            let name = if archive.index_for_name(&self.rel_path).is_some() {
                self.rel_path.clone()
            } else {
                self.rel_path.replace('/', "\\")
            };
            let entry = archive.by_name(&name).map_err(zip_read_error)?;
            if entry.size() != self.size
                || self.archive_offset != Some(entry.header_start())
                || !entry.is_file()
                || entry.enclosed_name().is_none()
            {
                return Err(IpcError::CorruptMeshOrAsset.into());
            }
            Ok(read_bounded_with_progress(
                entry,
                self.size,
                limit,
                Some(cancel),
                on_progress,
            )?)
        } else {
            Ok(read_bounded_with_progress(
                file,
                self.size,
                limit,
                Some(cancel),
                on_progress,
            )?)
        }
    }
}

struct ProgressRangeReader<'a> {
    inner: Box<dyn RemoteRangeReader>,
    downloaded: AtomicU64,
    total: u64,
    on_progress: &'a (dyn Fn(u64, u64) + Send + Sync),
}

impl RemoteRangeReader for ProgressRangeReader<'_> {
    fn content_len(&self) -> u64 {
        self.inner.content_len()
    }

    fn read_range(&self, start: u64, end_inclusive: u64) -> Result<Vec<u8>, IpcError> {
        let bytes = self.inner.read_range(start, end_inclusive)?;
        let loaded = self
            .downloaded
            .fetch_add(bytes.len() as u64, Ordering::Relaxed)
            .saturating_add(bytes.len() as u64)
            .min(self.total);
        (self.on_progress)(loaded, self.total);
        Ok(bytes)
    }
}

fn zip_read_error(error: zip::result::ZipError) -> IpcError {
    match error {
        zip::result::ZipError::CompressionMethodNotSupported(_) => {
            IpcError::UnsupportedViewerFormat
        }
        _ => IpcError::CorruptMeshOrAsset,
    }
}

pub(crate) fn remote_zip_error(error: RemoteZipError) -> IpcError {
    match error {
        RemoteZipError::Asset(error) => error,
        RemoteZipError::BudgetExceeded
        | RemoteZipError::DirectoryTooLarge
        | RemoteZipError::EntryTooLarge => IpcError::MeshTooLargeBlocked,
        RemoteZipError::UnsupportedCompression => IpcError::UnsupportedViewerFormat,
        RemoteZipError::BudgetAlreadyReserved => IpcError::InternalError,
    }
}

fn reserve_archive_bytes(
    db: &Database,
    source: i64,
    revision: &str,
    hash: &str,
    size: u64,
    bytes: u64,
) -> Result<bool, IpcError> {
    // Autocommit the worst-case charge before I/O, including interrupted requests.
    let size = i64::try_from(size).map_err(|_| IpcError::CorruptMeshOrAsset)?;
    let bytes = i64::try_from(bytes).map_err(|_| IpcError::CorruptMeshOrAsset)?;
    db.with_writer(|conn| Ok(conn.execute(
        "UPDATE remote_archive_attempts SET spent_bytes=spent_bytes+?5
        WHERE account_id=(SELECT account_id FROM sources WHERE id=?1 AND kind='dropbox')
          AND revision=?2 AND content_hash=?3 AND size_bytes=?4 AND ?5 <= (size_bytes-1)/50-spent_bytes",
        rusqlite::params![source, revision, hash, size, bytes],
    )? == 1))
}

pub(crate) fn read_bounded(
    reader: impl Read,
    expected: u64,
    limit: u64,
) -> Result<Vec<u8>, IpcError> {
    read_bounded_with_progress(reader, expected, limit, None, |_| {})
}

pub(crate) fn read_bounded_with_progress(
    mut reader: impl Read,
    expected: u64,
    limit: u64,
    cancel: Option<&CancellationToken>,
    mut on_progress: impl FnMut(u64),
) -> Result<Vec<u8>, IpcError> {
    if expected > limit || expected > isize::MAX as u64 {
        return Err(IpcError::MeshTooLargeBlocked);
    }
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 128 * 1024];
    loop {
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err(IpcError::InternalError);
        }
        let remaining = expected - bytes.len() as u64;
        let want = (remaining + 1).min(chunk.len() as u64) as usize;
        let n = reader
            .read(&mut chunk[..want])
            .map_err(|_| IpcError::CorruptMeshOrAsset)?;
        if n == 0 {
            break;
        }
        if n as u64 > remaining {
            return Err(IpcError::CorruptMeshOrAsset);
        }
        bytes
            .try_reserve(n)
            .map_err(|_| IpcError::MeshTooLargeBlocked)?;
        bytes.extend_from_slice(&chunk[..n]);
        on_progress(bytes.len() as u64);
    }
    if bytes.len() as u64 != expected {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    Ok(bytes)
}

#[cfg(test)]
mod archive_budget_tests {
    use super::*;

    #[test]
    fn bounded_read_separates_size_limit_from_invalid_length() {
        assert!(matches!(
            read_bounded(&b"ok"[..], 2, 1),
            Err(IpcError::MeshTooLargeBlocked)
        ));
        assert!(matches!(
            read_bounded(&b"x"[..], 2, 2),
            Err(IpcError::CorruptMeshOrAsset)
        ));
        assert!(matches!(
            read_bounded(&b"long"[..], 2, 2),
            Err(IpcError::CorruptMeshOrAsset)
        ));
        assert_eq!(read_bounded(&b"ok"[..], 2, 2).unwrap(), b"ok");
    }

    #[test]
    fn legacy_reservations_fail_closed_after_migration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.db");
        let legacy = rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("../../migrations/001_initial_schema.sql"),
            include_str!("../../migrations/002_allow_unassociated_images.sql"),
            include_str!("../../migrations/003_folder_visibility.sql"),
            include_str!("../../migrations/004_m2_thumbnails_and_geometry.sql"),
            include_str!("../../migrations/005_m2_zup_and_sliced_3mf.sql"),
            include_str!("../../migrations/006_m3_taxonomy_and_smart_folders.sql"),
            include_str!("../../migrations/007_unresolved_model_overrides.sql"),
            include_str!("../../migrations/008_m4_dropbox_connector.sql"),
            include_str!("../../migrations/009_remote_archive_budget.sql"),
        ] {
            legacy.execute_batch(sql).unwrap();
        }
        legacy.execute_batch("INSERT INTO remote_archive_attempts VALUES ('account','legacy','hash',500000000); PRAGMA user_version=9;").unwrap();
        drop(legacy);
        let reopened = Database::open(&path).unwrap();
        let source = reopened
            .add_dropbox_source("account", "/Remote", None)
            .unwrap();
        assert!(
            !reserve_archive_bytes(&reopened, source, "legacy", "hash", 500_000_000, 1).unwrap()
        );
    }

    #[test]
    fn archive_debits_are_atomic_across_connections_and_survive_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.db");
        let db = Database::open(&path).unwrap();
        let source = db.add_dropbox_source("account", "/Remote", None).unwrap();
        db.with_writer(|conn| {
            conn.execute("INSERT INTO remote_archive_attempts (account_id,revision,content_hash,size_bytes) VALUES ('account','rev','hash',500000000)", [])?;
            Ok(())
        }).unwrap();
        let other = Database::open(&path).unwrap();
        let spent = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                reserve_archive_bytes(&db, source, "rev", "hash", 500_000_000, 6_000_000).unwrap()
            });
            let second = scope.spawn(|| {
                reserve_archive_bytes(&other, source, "rev", "hash", 500_000_000, 6_000_000)
                    .unwrap()
            });
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(spent.0, spent.1);
        drop(db);
        drop(other);
        let reopened = Database::open(&path).unwrap();
        assert!(
            !reserve_archive_bytes(&reopened, source, "rev", "hash", 500_000_000, 4_000_000)
                .unwrap()
        );
        assert!(
            reserve_archive_bytes(&reopened, source, "rev", "hash", 500_000_000, 3_999_999)
                .unwrap()
        );
        assert!(!reserve_archive_bytes(&reopened, source, "rev", "hash", 500_000_000, 1).unwrap());
    }
}
