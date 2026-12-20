use std::{collections::BTreeSet, path::Path};

use rusqlite::{params, OptionalExtension};
use tokio_util::sync::CancellationToken;

use crate::{
    contracts::IndexerBatchUpdatedEvent,
    db::{
        assets::store_thumbnail_analysis,
        writer::{
            refresh_cached_folder_previews, refresh_hero, ThumbnailChanges, COVER_RANK_VERSION,
        },
        Database,
    },
    error::IpcError,
    scanner::attr_guard::EntryMetadataInspector,
    thumbs::{
        analysis::{analyze_webp, Analysis, VERSION},
        cache_failure_status, read_thumbnail_record, ThumbnailId, ThumbnailRecord,
    },
};

use super::{PauseGate, PipelineSink};

pub const PREVIEW_REFRESH_LABEL: &str = "Rivalutazione anteprime in cache";
const BATCH_SIZE: i64 = 32;

pub struct PreviewRefresh<'a, I> {
    pub cache: &'a Path,
    pub inspector: &'a I,
    pub cancel: &'a CancellationToken,
    pub gate: &'a PauseGate,
    /// None checks every asset referenced by this source, including already analyzed ones.
    pub only: Option<&'a [ThumbnailId]>,
}

impl Database {
    /// Protocol failures can schedule only known, still-servable, referenced IDs.
    /// Once the worker confirms a fault, repeated requests cannot restart it.
    pub fn preview_sources_for_thumbnail(&self, id: ThumbnailId) -> Result<Vec<i64>, IpcError> {
        self.with_reader(|conn| {
            let mut statement=conn.prepare_cached("SELECT DISTINCT f.source_id FROM files f
                JOIN thumbnails t ON t.id=f.thumb_id WHERE f.thumb_id=?1 AND NOT EXISTS (
                    SELECT 1 FROM thumbnail_analysis a WHERE a.thumbnail_id=t.id AND a.status<>'valid') ORDER BY f.source_id")?;
            let sources=statement.query_map([id.get()],|row|row.get(0))?.collect::<Result<_,_>>()?;
            Ok(sources)
        })
    }
}

type StoredAnalysis = Option<(i64, String, Option<u8>, Option<i64>)>;

struct CheckedThumbnail {
    record: ThumbnailRecord,
    previous: StoredAnalysis,
    update: Option<(&'static str, Option<Analysis>)>,
}

fn stored_analysis(row: &rusqlite::Row<'_>, start: usize) -> rusqlite::Result<StoredAnalysis> {
    match row.get::<_, Option<i64>>(start)? {
        Some(version) => Ok(Some((
            version,
            row.get(start + 1)?,
            row.get(start + 2)?,
            row.get(start + 3)?,
        ))),
        None => Ok(None),
    }
}

fn event(source_id: i64) -> IndexerBatchUpdatedEvent {
    IndexerBatchUpdatedEvent {
        source_id,
        updated_model_ids: Vec::new(),
        updated_folder_ids: Vec::new(),
        preview_only: true,
    }
}

pub fn run_preview_refresh(
    db: &Database,
    source: i64,
    options: PreviewRefresh<'_, impl EntryMetadataInspector>,
    sink: &mut impl PipelineSink,
) -> Result<(), IpcError> {
    let ids = options.only.map(|ids| {
        serde_json::json!(ids.iter().map(|id| id.get()).collect::<BTreeSet<_>>()).to_string()
    });
    let mut folder_sources = BTreeSet::from([source]);
    let mut cursor = 0;
    while options.gate.wait(options.cancel) {
        let batch=db.with_reader(|conn| {
            let mut stmt=conn.prepare_cached("WITH ids AS (
                SELECT DISTINCT f.thumb_id AS id FROM files f JOIN thumbnails live ON live.id=f.thumb_id
                WHERE f.source_id=?1 AND f.thumb_id>?2
                    AND (?3 IS NULL OR f.thumb_id IN (SELECT value FROM json_each(?3)))
                ORDER BY thumb_id LIMIT ?4
            ) SELECT t.id,t.cache_key,t.rel_webp_path,t.frame_count,t.width,t.height,
                a.analysis_version,a.status,a.preferred_frame,a.visual_quality
                FROM ids JOIN thumbnails t ON t.id=ids.id LEFT JOIN thumbnail_analysis a ON a.thumbnail_id=t.id ORDER BY ids.id")?;
            let rows=stmt.query_map(params![source,cursor,ids,BATCH_SIZE],|row| Ok((ThumbnailRecord::from_row(row)?,stored_analysis(row,6)?)))?
                .collect::<Result<Vec<_>,_>>()?;
            Ok(rows)
        })?;
        let Some((last, _)) = batch.last() else {
            break;
        };
        cursor = last.id;
        let mut checked = Vec::with_capacity(batch.len());
        for (record, previous) in batch {
            if options.cancel.is_cancelled() {
                return Ok(());
            }
            let up_to_date = previous
                .as_ref()
                .is_some_and(|(version, status, _, _)| *version >= VERSION && status == "valid");
            // Hash and shape are checked even on startup with a current score.
            // At most one verified WebP and one decoded atlas live at a time.
            let update = match read_thumbnail_record(options.cache, &record, options.inspector) {
                Ok(_) if up_to_date => None,
                Ok(bytes) => Some(match analyze_webp(&bytes, record.frames) {
                    Ok(result) => ("valid", Some(result)),
                    Err(error) => (cache_failure_status(&error), None),
                }),
                Err(error) => Some((cache_failure_status(&error), None)),
            };
            checked.push(CheckedThumbnail {
                record,
                previous,
                update,
            });
        }
        if !options.gate.wait(options.cancel) {
            return Ok(());
        }
        let events = db.with_writer(|conn| {
            let tx = conn.transaction()?;
            let mut affected = ThumbnailChanges::default();
            let mut visibility_changed = false;
            for CheckedThumbnail {
                record,
                previous,
                update,
            } in checked
            {
                let Some((status, analysis)) = update else {
                    continue;
                };
                let snapshot = tx
                    .prepare_cached(
                        "SELECT a.analysis_version,a.status,a.preferred_frame,a.visual_quality
                    FROM thumbnails t LEFT JOIN thumbnail_analysis a ON a.thumbnail_id=t.id
                    WHERE (t.id,t.cache_key,t.rel_webp_path)=(?1,?2,?3)
                    AND EXISTS(SELECT 1 FROM files WHERE source_id=?4 AND thumb_id=t.id)",
                    )?
                    .query_row(
                        params![record.id, record.key, record.relative, source],
                        |row| stored_analysis(row, 0),
                    )
                    .optional()?;
                if snapshot.as_ref() != Some(&previous) {
                    continue;
                }
                if store_thumbnail_analysis(&tx, record.id, status, analysis)? {
                    affected.record(&tx, record.id)?;
                    let was_visible = previous
                        .as_ref()
                        .is_none_or(|(_, state, _, _)| state == "valid");
                    visibility_changed |= was_visible != (status == "valid");
                }
            }
            // Publish fallback/recovery atomically. For score-only backfill,
            // fold folders once per source rather than once per asset batch.
            affected.refresh(&tx, !visibility_changed)?;
            tx.commit()?;
            Ok(affected)
        })?;
        for affected in events.into_events() {
            folder_sources.insert(affected.source_id);
            sink.batch_updated(affected);
        }
    }

    let mut cursor = 0;
    while options.gate.wait(options.cancel) {
        let result = db.with_writer(|conn| {
            let tx = conn.transaction()?;
            let models = tx
                .prepare_cached(
                    "SELECT id,hero_thumb_id FROM models WHERE source_id=?1 AND id>?2
                AND cover_rank_version<>?3 ORDER BY id LIMIT ?4",
                )?
                .query_map(
                    params![source, cursor, COVER_RANK_VERSION, BATCH_SIZE],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?)),
                )?
                .collect::<Result<Vec<_>, _>>()?;
            let Some(&(last, _)) = models.last() else {
                return Ok(None);
            };
            let mut affected = event(source);
            for (id, before) in models {
                refresh_hero(&tx, id)?;
                let after = tx.query_row(
                    "SELECT hero_thumb_id FROM models WHERE id=?1",
                    [id],
                    |row| row.get::<_, Option<i64>>(0),
                )?;
                if before != after {
                    affected.updated_model_ids.push(id);
                }
            }
            if !affected.updated_model_ids.is_empty() {
                tx.execute(
                    "UPDATE sources SET folder_preview_version=0 WHERE id=?1",
                    [source],
                )?;
            }
            tx.commit()?;
            Ok(Some((last, affected)))
        })?;
        let Some((last, affected)) = result else {
            break;
        };
        cursor = last;
        if !affected.updated_model_ids.is_empty() {
            sink.batch_updated(affected);
        }
    }
    for source in folder_sources {
        if !options.gate.wait(options.cancel) {
            break;
        }
        let folders = db.with_writer(|conn| {
            let tx = conn.transaction()?;
            let pending = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sources WHERE id=?1 AND folder_preview_version<>?2)",
                params![source, COVER_RANK_VERSION],
                |row| row.get::<_, bool>(0),
            )?;
            let folders = if pending {
                refresh_cached_folder_previews(&tx, source)?
            } else {
                Vec::new()
            };
            tx.commit()?;
            Ok(folders)
        })?;
        if !folders.is_empty() {
            sink.batch_updated(IndexerBatchUpdatedEvent {
                updated_folder_ids: folders,
                ..event(source)
            });
        }
    }
    Ok(())
}
