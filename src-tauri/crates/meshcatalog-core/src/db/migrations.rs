use rusqlite::{Connection, TransactionBehavior};

use crate::error::IpcError;

const MIGRATIONS: &[&str] = &[
    include_str!("../../migrations/001_initial_schema.sql"),
    include_str!("../../migrations/002_allow_unassociated_images.sql"),
    include_str!("../../migrations/003_folder_visibility.sql"),
    include_str!("../../migrations/004_m2_thumbnails_and_geometry.sql"),
    include_str!("../../migrations/005_m2_zup_and_sliced_3mf.sql"),
    include_str!("../../migrations/006_m3_taxonomy_and_smart_folders.sql"),
    include_str!("../../migrations/007_unresolved_model_overrides.sql"),
    include_str!("../../migrations/008_m4_dropbox_connector.sql"),
    include_str!("../../migrations/009_remote_archive_budget.sql"),
    include_str!("../../migrations/010_shared_archive_budget.sql"),
    include_str!("../../migrations/011_retry_mesh_previews.sql"),
    include_str!("../../migrations/012_file_search_version.sql"),
    include_str!("../../migrations/013_smart_preview.sql"),
];

pub(super) fn run(connection: &mut Connection) -> Result<(), IpcError> {
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let start = usize::try_from(version).map_err(|_| IpcError::UnsupportedSchema(version))?;
    let pending = MIGRATIONS
        .get(start..)
        .ok_or(IpcError::UnsupportedSchema(version))?;

    for sql in pending {
        tx.execute_batch(sql)?;
    }
    if !pending.is_empty() {
        tx.pragma_update(None, "user_version", MIGRATIONS.len() as i64)?;
    }
    tx.commit()?;
    Ok(())
}
