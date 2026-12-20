use std::collections::BTreeMap;

use rusqlite::Transaction;

use crate::{contracts::IndexerBatchUpdatedEvent, error::IpcError};

use super::{refresh_cached_folder_previews, refresh_hero};

#[derive(Default)]
pub(crate) struct ThumbnailChanges(BTreeMap<i64, IndexerBatchUpdatedEvent>);

impl ThumbnailChanges {
    /// Capture references before retiring an ID, while its derived folder samples
    /// can still be found. Files can belong to a different source from the writer.
    pub(crate) fn record(&mut self, tx: &Transaction<'_>, id: i64) -> rusqlite::Result<()> {
        let mut stmt = tx.prepare_cached(
            "WITH RECURSIVE refs(source_id,model_id,folder_id) AS (
                SELECT source_id,model_id,folder_id FROM files WHERE thumb_id=?1
                UNION SELECT source_id,id,folder_id FROM models WHERE hero_thumb_id=?1
                UNION SELECT source_id,NULL,id FROM folders WHERE hero_thumb_id=?1
            ), ancestors(id) AS (
                SELECT folder_id FROM refs WHERE folder_id IS NOT NULL
                UNION SELECT f.parent_id FROM folders f JOIN ancestors a ON f.id=a.id WHERE f.parent_id IS NOT NULL
            ) SELECT source_id,model_id,folder_id FROM refs
            UNION SELECT f.source_id,NULL,f.id FROM folders f JOIN ancestors a ON a.id=f.id WHERE
                EXISTS(SELECT 1 FROM json_each(f.preview_json) WHERE value=?1)
                OR EXISTS(SELECT 1 FROM json_each(f.scrub_json) WHERE json_extract(value,'$.thumbId')=?1)",
        )?;
        let mut rows = stmt.query([id])?;
        while let Some(row) = rows.next()? {
            let event = self.event(row.get(0)?);
            event
                .updated_model_ids
                .extend(row.get::<_, Option<i64>>(1)?);
            event
                .updated_folder_ids
                .extend(row.get::<_, Option<i64>>(2)?);
        }
        Ok(())
    }

    pub(super) fn event(&mut self, source_id: i64) -> &mut IndexerBatchUpdatedEvent {
        self.0
            .entry(source_id)
            .or_insert_with(|| IndexerBatchUpdatedEvent {
                source_id,
                updated_model_ids: Vec::new(),
                updated_folder_ids: Vec::new(),
                preview_only: true,
            })
    }

    pub(crate) fn refresh(
        &mut self,
        tx: &Transaction<'_>,
        defer_folders: bool,
    ) -> Result<(), IpcError> {
        for event in self.0.values_mut() {
            event.updated_model_ids.sort_unstable();
            event.updated_model_ids.dedup();
            for id in &event.updated_model_ids {
                refresh_hero(tx, *id)?;
            }
            if defer_folders {
                tx.prepare_cached("UPDATE sources SET folder_preview_version=0 WHERE id=?1 AND folder_preview_version<>0")?
                    .execute([event.source_id])?;
            } else {
                event
                    .updated_folder_ids
                    .extend(refresh_cached_folder_previews(tx, event.source_id)?);
            }
        }
        Ok(())
    }

    pub(crate) fn into_events(self) -> impl Iterator<Item = IndexerBatchUpdatedEvent> {
        self.0.into_values().map(|mut event| {
            event.updated_model_ids.sort_unstable();
            event.updated_model_ids.dedup();
            event.updated_folder_ids.sort_unstable();
            event.updated_folder_ids.dedup();
            event
        })
    }
}
