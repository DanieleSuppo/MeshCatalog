use std::{
    fs,
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
    str::FromStr,
};

pub mod analysis;
pub(crate) mod extractors;
pub mod renderer;
pub(crate) mod selection;

use image::{
    codecs::webp::{WebPDecoder, WebPEncoder},
    ExtendedColorType, ImageDecoder,
};
use rusqlite::OptionalExtension;

use crate::{
    contracts::IndexerBatchUpdatedEvent,
    db::{writer::ThumbnailChanges, Database},
    error::IpcError,
    scanner::attr_guard::{
        check_directory, check_resident_metadata, open_resident_checked, EntryMetadataInspector,
        OsMetadataInspector,
    },
};

// More than the uncompressed RGBA size of four 256 px frames.
const MAX_WEBP_BYTES: u64 = 2 * 1024 * 1024;
const MAX_THUMBNAIL_ID: i64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ThumbnailId(i64);

impl ThumbnailId {
    pub(crate) fn get(self) -> i64 {
        self.0
    }
}

impl FromStr for ThumbnailId {
    type Err = IpcError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let Some((first, rest)) = value.as_bytes().split_first() else {
            return Err(IpcError::InvalidPath);
        };
        if !matches!(first, b'1'..=b'9') || rest.len() >= 16 || !rest.iter().all(u8::is_ascii_digit)
        {
            return Err(IpcError::InvalidPath);
        }
        value
            .parse::<i64>()
            .ok()
            .filter(|id| *id <= MAX_THUMBNAIL_ID)
            .map(Self)
            .ok_or(IpcError::InvalidPath)
    }
}

/// Create only the application directory and its private cache descendants.
/// A missing or unsafe OS data directory is not created or repaired by the app.
pub fn initialize_cache(app_data: &Path) -> io::Result<PathBuf> {
    let parent = app_data.parent().ok_or(io::ErrorKind::InvalidInput)?;
    check_directory(parent, &OsMetadataInspector).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "Directory dati locale non disponibile ({}): {error}",
                parent.display()
            ),
        )
    })?;
    let cache = app_data.join("cache");
    let root = cache.join("thumbs");
    for directory in [app_data, &cache, &root] {
        match fs::create_dir(directory) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
        check_directory(directory, &OsMetadataInspector)?;
    }
    Ok(root)
}

pub fn thumbnail_relative_path(webp: &[u8]) -> String {
    let hash = blake3::hash(webp).to_hex();
    format!("{}/{hash}.webp", &hash[..2])
}

/// Load a content-addressed thumbnail from the configured app cache, never a caller-supplied path.
pub fn read_cached_thumbnail(
    db: &Database,
    cache_root: &Path,
    id: ThumbnailId,
    inspector: &impl EntryMetadataInspector,
) -> Result<Vec<u8>, IpcError> {
    let record = db.with_reader(|conn| {
        conn.prepare_cached("SELECT id,cache_key,rel_webp_path,frame_count,width,height FROM ready_thumbnails WHERE id=?1")?
            .query_row([id.0], ThumbnailRecord::from_row)
            .optional()?
            .ok_or(IpcError::FileNotFound)
    })?;
    read_thumbnail_record(cache_root, &record, inspector)
}

#[derive(Debug)]
pub(crate) struct ThumbnailRecord {
    pub id: i64,
    pub key: String,
    pub relative: String,
    pub frames: u8,
    pub width: u32,
    pub height: u32,
}

impl ThumbnailRecord {
    pub(crate) fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        use rusqlite::types::ValueRef;
        let integer = |column| match row.get_ref(column)? {
            ValueRef::Integer(value) => Ok::<_, rusqlite::Error>(value),
            _ => Ok(0),
        };
        Ok(Self {
            id: row.get(0)?,
            key: row.get(1)?,
            relative: row.get(2)?,
            frames: u8::try_from(integer(3)?).unwrap_or_default(),
            width: u32::try_from(integer(4)?).unwrap_or_default(),
            height: u32::try_from(integer(5)?).unwrap_or_default(),
        })
    }
}

pub(crate) fn read_thumbnail_record(
    cache_root: &Path,
    record: &ThumbnailRecord,
    inspector: &impl EntryMetadataInspector,
) -> Result<Vec<u8>, IpcError> {
    if !(matches!(record.frames, 1 | 4)
        && record.width == u32::from(record.frames) * 256
        && record.height == 256)
        || record.key.starts_with("wgpu_v1:")
    {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    let hash = record_hash(&record.relative).ok_or(IpcError::CorruptMeshOrAsset)?;
    let path = cache_root.join(&record.relative);
    check_resident_metadata(&path, None, None, inspector).map_err(IpcError::from)?;
    let file = fs::File::open(&path).map_err(cache_io_error)?;
    let length = file.metadata().map_err(cache_io_error)?.len();
    if length > MAX_WEBP_BYTES {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    let mut bytes = Vec::with_capacity(length as usize);
    file.take(MAX_WEBP_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(cache_io_error)?;
    if bytes.len() as u64 != length
        || blake3::hash(&bytes) != hash
        || bytes.get(8..16) != Some(b"WEBPVP8L")
    {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    let decoder =
        WebPDecoder::new(Cursor::new(&bytes)).map_err(|_| IpcError::CorruptMeshOrAsset)?;
    if decoder.has_animation() || decoder.dimensions() != (record.width, record.height) {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    Ok(bytes)
}

pub(crate) struct CachedImage {
    pub cache_key: String,
    pub relative: String,
    pub frame_count: u8,
    pub analysis: Option<analysis::Analysis>,
}

pub(crate) struct ThumbnailLookup<'a> {
    pub db: &'a Database,
    pub root: &'a Path,
    pub events: Vec<IndexerBatchUpdatedEvent>,
}

impl<'a> ThumbnailLookup<'a> {
    pub(crate) fn new(db: &'a Database, root: &'a Path) -> Self {
        Self {
            db,
            root,
            events: Vec::new(),
        }
    }

    pub(crate) fn get(&mut self, key: &str) -> Result<Option<CachedImage>, IpcError> {
        let Self { db, root, events } = self;
        let record: Option<(ThumbnailRecord, bool)> = db.with_reader(|conn| {
        Ok(conn
            .prepare_cached(
                "SELECT t.id,t.cache_key,t.rel_webp_path,t.frame_count,t.width,t.height,coalesce(a.status='valid' AND a.analysis_version=?2,0)
                   FROM thumbnails t LEFT JOIN thumbnail_analysis a ON a.thumbnail_id=t.id WHERE t.cache_key=?1",
            )?
            .query_row(rusqlite::params![key,analysis::VERSION], |row| Ok((ThumbnailRecord::from_row(row)?,row.get(6)?)))
            .optional()?)
    })?;
        let Some((record, analyzed)) = record else {
            return Ok(None);
        };
        let result = read_thumbnail_record(root, &record, &OsMetadataInspector).and_then(|bytes| {
            if analyzed {
                Ok(None)
            } else {
                analysis::analyze_webp(&bytes, record.frames).map(Some)
            }
        });
        match result {
            Ok(analysis) => Ok(Some(CachedImage {
                cache_key: record.key,
                relative: record.relative,
                frame_count: record.frames,
                analysis,
            })),
            Err(error) => {
                events.extend(db.with_writer(|conn| {
                    let tx = conn.transaction()?;
                    let mut changes = ThumbnailChanges::default();
                    if crate::db::assets::store_thumbnail_analysis(
                        &tx,
                        record.id,
                        cache_failure_status(&error),
                        None,
                    )? {
                        changes.record(&tx, record.id)?;
                        changes.refresh(&tx, false)?;
                    }
                    tx.commit()?;
                    Ok(changes.into_events())
                })?);
                match error {
                    IpcError::FileNotFound | IpcError::CorruptMeshOrAsset => Ok(None),
                    error => Err(error),
                }
            }
        }
    }
}

fn cache_io_error(error: io::Error) -> IpcError {
    if error.kind() == io::ErrorKind::NotFound {
        IpcError::FileNotFound
    } else {
        IpcError::SourceUnavailable
    }
}

pub(crate) fn cache_failure_status(error: &IpcError) -> &'static str {
    match error {
        IpcError::FileNotFound | IpcError::CorruptMeshOrAsset => "invalid",
        _ => "unavailable",
    }
}

pub(crate) fn store_rgba(
    root: &Path,
    cache_key: String,
    pixels: &[u8],
    frame_count: u8,
) -> Result<CachedImage, IpcError> {
    let width = match frame_count {
        1 => 256,
        4 => 1024,
        _ => return Err(IpcError::CorruptMeshOrAsset),
    };
    if pixels.len() != width as usize * 256 * 4 {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    let mut webp = Vec::new();
    WebPEncoder::new_lossless(&mut webp)
        .encode(pixels, width, 256, ExtendedColorType::Rgba8)
        .map_err(|_| IpcError::CorruptMeshOrAsset)?;
    let relative = thumbnail_relative_path(&webp);
    let file = root.join(&relative);
    let guard = &OsMetadataInspector;
    check_directory(root, guard).map_err(|_| IpcError::CloudPlaceholderBlocked)?;
    let shard = file.parent().ok_or(IpcError::InternalError)?;
    match fs::create_dir(shard) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(IpcError::CorruptMeshOrAsset),
    }
    check_directory(shard, guard).map_err(|_| IpcError::CloudPlaceholderBlocked)?;
    let check_existing = || -> Result<(), IpcError> {
        let mut old = open_resident_checked(&file, Some(webp.len() as u64), None, guard)?
            .take(MAX_WEBP_BYTES + 1);
        let mut bytes = Vec::new();
        old.read_to_end(&mut bytes)
            .map_err(|_| IpcError::CorruptMeshOrAsset)?;
        if bytes != webp {
            return Err(IpcError::CorruptMeshOrAsset);
        }
        Ok(())
    };
    match check_existing() {
        Ok(()) => {}
        Err(error @ (IpcError::FileNotFound | IpcError::CorruptMeshOrAsset)) => {
            let mut staged =
                tempfile::NamedTempFile::new_in(shard).map_err(|_| IpcError::CorruptMeshOrAsset)?;
            staged
                .write_all(&webp)
                .map_err(|_| IpcError::CorruptMeshOrAsset)?;
            check_directory(shard, guard).map_err(|_| IpcError::CloudPlaceholderBlocked)?;
            if matches!(error, IpcError::CorruptMeshOrAsset) {
                // Restore only the bytes named by this content hash. A guarded
                // regular-file check must succeed before replacing a bad blob.
                check_resident_metadata(&file, None, None, guard).map_err(IpcError::from)?;
                staged.persist(&file).map_err(|e| cache_io_error(e.error))?;
            } else {
                match staged.persist_noclobber(&file) {
                    Ok(_) => {}
                    Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => {
                        check_existing()?
                    }
                    Err(_) => return Err(IpcError::CorruptMeshOrAsset),
                }
            }
        }
        Err(err) => return Err(err),
    }
    Ok(CachedImage {
        cache_key,
        relative,
        frame_count,
        analysis: Some(analysis::analyze_rgba(pixels, frame_count)?),
    })
}

pub(crate) fn prune_orphan_cache(
    db: &Database,
    root: &Path,
    on_remove_error: impl FnMut(&str, io::Error),
) -> Result<(), IpcError> {
    prune_orphan_cache_with(db, root, |file| fs::remove_file(file), on_remove_error)
}

fn prune_orphan_cache_with(
    db: &Database,
    root: &Path,
    mut remove: impl FnMut(&Path) -> io::Result<()>,
    mut on_remove_error: impl FnMut(&str, io::Error),
) -> Result<(), IpcError> {
    let _gate = db.lock_thumbnail_writes()?;
    let paths = db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let mut paths = {
            let mut stmt = tx.prepare(
                "WITH refs(id) AS (
                    SELECT thumb_id FROM files
                    UNION ALL SELECT hero_thumb_id FROM models
                    UNION ALL SELECT hero_thumb_id FROM folders
                    UNION ALL SELECT p.value FROM folders f, json_each(coalesce(f.preview_json, '[]')) p
                    UNION ALL SELECT json_extract(s.value, '$.thumbId')
                    FROM folders f, json_each(coalesce(f.scrub_json, '[]')) s
                )
                DELETE FROM thumbnails WHERE id NOT IN (SELECT id FROM refs WHERE id IS NOT NULL)
                RETURNING rel_webp_path",
            )?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<std::collections::BTreeSet<_>, _>>()?
        };
        {
            let mut retired = tx.prepare("DELETE FROM thumbnail_retired_blobs RETURNING rel_webp_path")?;
            for path in retired.query_map([], |row| row.get::<_, String>(0))? { paths.insert(path?); }
        }
        let orphaned = if paths.is_empty() {
            Vec::new()
        } else {
            // Different thumbnail IDs can share one cache file.
            let mut stmt = tx.prepare_cached(
                "SELECT value FROM json_each(?1) EXCEPT SELECT rel_webp_path FROM thumbnails",
            )?;
            let rows = stmt.query_map([serde_json::json!(paths).to_string()], |row| row.get(0))?;
            rows.collect::<Result<Vec<String>, _>>()?
        };
        tx.commit()?;
        Ok(orphaned)
    })?;
    let inspector = &OsMetadataInspector;
    for relative in paths {
        if record_hash(&relative).is_none() {
            continue;
        }
        let file = root.join(&relative);
        let parent = file.parent().ok_or(IpcError::InternalError)?;
        if check_directory(parent, inspector).is_err() {
            continue;
        }
        if inspector
            .inspect(&file)
            .is_ok_and(|entry| entry.is_file && entry.flags.allows_resident_access())
        {
            if let Err(error) = remove(&file) {
                if error.kind() != io::ErrorKind::NotFound {
                    on_remove_error(&relative, error);
                }
            }
        }
    }
    Ok(())
}

fn record_hash(relative: &str) -> Option<blake3::Hash> {
    let (shard, name) = relative.split_once('/')?;
    let hash = name.strip_suffix(".webp")?;
    if hash.len() != 64
        || hash.get(..2) != Some(shard)
        || !hash
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    {
        return None;
    }
    blake3::Hash::from_hex(hash).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orphan_cleanup_keeps_pruning_when_one_cache_file_cannot_be_deleted() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().canonicalize().unwrap().join("MeshCatalog");
        let cache = initialize_cache(&app).unwrap();
        let db = Database::open(&app.join("catalog.db")).unwrap();
        let mut paths = [1, 2].map(|color| {
            store_rgba(&cache, color.to_string(), &vec![color; 256 * 256 * 4], 1).unwrap()
        });
        paths.sort_by(|a, b| a.relative.cmp(&b.relative));
        db.with_writer(|conn| {
            for image in &paths {
                conn.execute("INSERT INTO thumbnails(cache_key,rel_webp_path,origin,frame_count,width,height,created_at) VALUES(?1,?2,'creator_image',1,256,256,0)", [&image.cache_key, &image.relative])?;
            }
            Ok(())
        }).unwrap();
        let locked = cache.join(&paths[0].relative);
        let mut warnings = Vec::new();
        prune_orphan_cache_with(
            &db,
            &cache,
            |file| {
                if file == locked {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                fs::remove_file(file)
            },
            |path, error| warnings.push((path.to_owned(), error.kind())),
        )
        .unwrap();
        assert_eq!(
            warnings,
            [(paths[0].relative.clone(), io::ErrorKind::PermissionDenied)]
        );
        assert!(locked.is_file());
        assert!(!cache.join(&paths[1].relative).exists());
        db.with_reader(|conn| {
            assert_eq!(
                conn.query_row("SELECT count(*) FROM thumbnails", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            Ok(())
        })
        .unwrap();
    }
}
