use std::path::Path;

use meshcatalog_core::{
    contracts::{
        DropboxAccountStatusDto, DropboxConnectResultDto, DropboxRemoteFolderDto, FolderTreeNode,
        IndexerSettingsDto, ModelDetailDto, ScanStatusDto, SearchQuery, SearchResultPage,
        SourceDto, SourceFilter, TagOverrideAction, TaxonomyTagDto, INDEXER_BATCH_UPDATED,
        INDEXER_COMPLETED, INDEXER_ERROR, INDEXER_PROGRESS, VIEWER_PROGRESS,
    },
    error::IpcError,
    mesh::viewer_loader::{
        load_image_bytes_with_progress, load_mesh_msh1_with_progress,
        validate_viewer_cache as validate_cache_metadata, ViewerConsent,
    },
    scanner::attr_guard::OsMetadataInspector,
};
use tauri::{ipc::Response, AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;
use tokio_util::sync::CancellationToken;

use crate::{scanner_service::ScanEvent, AppState, ViewerFetch};

#[tauri::command]
pub(crate) async fn list_sources(state: State<'_, AppState>) -> Result<Vec<SourceDto>, IpcError> {
    let db = state.db.clone();
    blocking(move || db.list_sources()).await
}

#[tauri::command]
pub(crate) async fn get_dropbox_account_status(
    state: State<'_, AppState>,
) -> Result<DropboxAccountStatusDto, IpcError> {
    let scans = state.scans.clone();
    blocking(move || scans.dropbox_status()).await
}

#[tauri::command]
pub(crate) async fn connect_dropbox_oauth(
    state: State<'_, AppState>,
) -> Result<DropboxConnectResultDto, IpcError> {
    let scans = state.scans.clone();
    let cancel = CancellationToken::new();
    let _cancel_on_drop = cancel.clone().drop_guard();
    blocking(move || scans.connect_dropbox(cancel)).await
}

#[tauri::command]
pub(crate) async fn disconnect_dropbox_account(state: State<'_, AppState>) -> Result<(), IpcError> {
    let scans = state.scans.clone();
    blocking(move || scans.disconnect_dropbox()).await
}

#[tauri::command]
pub(crate) async fn browse_dropbox_folders(
    state: State<'_, AppState>,
    parent_path: Option<String>,
) -> Result<Vec<DropboxRemoteFolderDto>, IpcError> {
    let scans = state.scans.clone();
    let cancel = CancellationToken::new();
    let _cancel_on_drop = cancel.clone().drop_guard();
    blocking(move || scans.browse_dropbox(parent_path.as_deref().unwrap_or(""), &cancel)).await
}

#[tauri::command]
pub(crate) async fn add_dropbox_source(
    state: State<'_, AppState>,
    remote_path: String,
    name: Option<String>,
) -> Result<i64, IpcError> {
    let scans = state.scans.clone();
    blocking(move || scans.add_dropbox(&remote_path, name.as_deref())).await
}

#[tauri::command]
pub(crate) fn get_indexer_settings(state: State<'_, AppState>) -> IndexerSettingsDto {
    state.scans.settings()
}

#[tauri::command]
pub(crate) async fn set_cloud_ram_render_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<IndexerSettingsDto, IpcError> {
    let scans = state.scans.clone();
    blocking(move || {
        scans.set_cloud_ram_render_enabled(enabled, move |event| emit_scan_event(&app, event))
    })
    .await
}

#[tauri::command]
pub(crate) async fn add_local_source(
    state: State<'_, AppState>,
    path: String,
    name: Option<String>,
) -> Result<i64, IpcError> {
    let scans = state.scans.clone();
    blocking(move || scans.add(Path::new(&path), name.as_deref())).await
}

#[tauri::command]
pub(crate) async fn remove_source(
    state: State<'_, AppState>,
    source_id: i64,
) -> Result<(), IpcError> {
    let scans = state.scans.clone();
    blocking(move || scans.remove(source_id)).await
}

#[tauri::command]
pub(crate) async fn pick_local_folder(app: AppHandle) -> Result<Option<String>, IpcError> {
    let (resolve, picked) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |path| {
        let _ = resolve.send(path);
    });
    picked
        .await
        .map_err(|_| IpcError::InternalError)?
        .map(|path| {
            path.into_path()
                .map_err(|_| IpcError::InvalidPath)?
                .into_os_string()
                .into_string()
                .map_err(|_| IpcError::InvalidPath)
        })
        .transpose()
}

#[tauri::command]
pub(crate) async fn start_index_scan(
    app: AppHandle,
    state: State<'_, AppState>,
    source_id: Option<i64>,
) -> Result<(), IpcError> {
    let scans = state.scans.clone();
    blocking(move || scans.start(source_id, move |event| emit_scan_event(&app, event))).await
}

pub(crate) fn emit_scan_event(app: &AppHandle, event: ScanEvent) {
    let _ = match event {
        ScanEvent::Progress(payload) => app.emit(INDEXER_PROGRESS, payload),
        ScanEvent::BatchUpdated(payload) => app.emit(INDEXER_BATCH_UPDATED, payload),
        ScanEvent::Error(payload) => app.emit(INDEXER_ERROR, payload),
        ScanEvent::Completed(payload) => app.emit(INDEXER_COMPLETED, payload),
    };
}

#[tauri::command]
pub(crate) fn pause_index_scan(app: AppHandle, state: State<'_, AppState>, source_id: Option<i64>) {
    for event in state.scans.set_paused(source_id, true) {
        emit_scan_event(&app, ScanEvent::Progress(event));
    }
}

#[tauri::command]
pub(crate) fn resume_index_scan(
    app: AppHandle,
    state: State<'_, AppState>,
    source_id: Option<i64>,
) {
    for event in state.scans.set_paused(source_id, false) {
        emit_scan_event(&app, ScanEvent::Progress(event));
    }
}

#[tauri::command]
pub(crate) fn cancel_index_scan(state: State<'_, AppState>, source_id: Option<i64>) {
    state.scans.cancel(source_id);
}

#[tauri::command]
pub(crate) fn get_scan_status(state: State<'_, AppState>) -> ScanStatusDto {
    state.scans.status()
}

#[tauri::command]
pub(crate) async fn dismiss_scan_notices(
    state: State<'_, AppState>,
    source_id: Option<i64>,
    message: Option<String>,
) -> Result<(), IpcError> {
    let scans = state.scans.clone();
    blocking(move || scans.dismiss_scan_notices(source_id, message.as_deref())).await
}

#[tauri::command]
pub(crate) async fn get_folder_tree(
    state: State<'_, AppState>,
    source_filter: SourceFilter,
) -> Result<Vec<FolderTreeNode>, IpcError> {
    let db = state.db.clone();
    blocking(move || db.get_folder_tree(source_filter)).await
}

#[tauri::command]
pub(crate) async fn search_catalog(
    state: State<'_, AppState>,
    query: SearchQuery,
    request_affinity: Option<bool>,
) -> Result<SearchResultPage, IpcError> {
    let db = state.db.clone();
    blocking(move || db.search_catalog_with_affinity(&query, request_affinity.unwrap_or(false)))
        .await
}

#[tauri::command]
pub(crate) async fn list_taxonomy_tags(
    state: State<'_, AppState>,
) -> Result<Vec<TaxonomyTagDto>, IpcError> {
    let db = state.db.clone();
    blocking(move || db.list_taxonomy_tags()).await
}

#[tauri::command]
pub(crate) async fn override_model_tag(
    state: State<'_, AppState>,
    model_id: i64,
    facet: String,
    slug: String,
    action: TagOverrideAction,
) -> Result<(), IpcError> {
    let db = state.db.clone();
    blocking(move || db.override_model_tag(model_id, &facet, &slug, action)).await
}

#[tauri::command]
pub(crate) async fn get_model_detail(
    state: State<'_, AppState>,
    model_id: i64,
) -> Result<ModelDetailDto, IpcError> {
    let db = state.db.clone();
    blocking(move || db.get_model_detail(model_id)).await
}

#[tauri::command]
pub(crate) async fn validate_viewer_cache(
    state: State<'_, AppState>,
    file_id: i64,
) -> Result<Option<String>, IpcError> {
    let db = state.db.clone();
    blocking(move || validate_cache_metadata(&db, file_id, &OsMetadataInspector)).await
}

#[tauri::command]
pub(crate) async fn load_mesh_bytes_for_viewer(
    app: AppHandle,
    state: State<'_, AppState>,
    file_id: i64,
    allow_remote_fetch: Option<bool>,
    confirm_large: Option<bool>,
    expected_size_bytes: Option<u64>,
) -> Result<Response, IpcError> {
    let db = state.db.clone();
    let scans = state.scans.clone();
    let active = ViewerFetch::start(&state.viewer_fetches, file_id)?;
    let cancel = (*active.token).clone();
    let _cancel_on_drop = cancel.clone().drop_guard();
    blocking(move || {
        let _active = active;
        load_mesh_msh1_with_progress(
            &db,
            file_id,
            ViewerConsent {
                allow_remote_fetch: allow_remote_fetch.unwrap_or(false),
                expected_size_bytes,
            },
            confirm_large.unwrap_or(false),
            &OsMetadataInspector,
            scans.dropbox_connector(),
            &cancel,
            move |event| {
                let _ = app.emit(VIEWER_PROGRESS, event);
            },
        )
        .map(Response::new)
    })
    .await
}

#[tauri::command]
pub(crate) async fn load_image_for_viewer(
    app: AppHandle,
    state: State<'_, AppState>,
    file_id: i64,
    allow_remote_fetch: Option<bool>,
    expected_size_bytes: Option<u64>,
) -> Result<Response, IpcError> {
    let db = state.db.clone();
    let scans = state.scans.clone();
    let allow_remote = allow_remote_fetch.unwrap_or(false);
    let active = allow_remote
        .then(|| ViewerFetch::start(&state.viewer_fetches, file_id))
        .transpose()?;
    let cancel = active
        .as_ref()
        .map(|fetch| (*fetch.token).clone())
        .unwrap_or_default();
    let _cancel_on_drop = cancel.clone().drop_guard();
    blocking(move || {
        let _active = active;
        load_image_bytes_with_progress(
            &db,
            file_id,
            ViewerConsent {
                allow_remote_fetch: allow_remote,
                expected_size_bytes,
            },
            &OsMetadataInspector,
            scans.dropbox_connector(),
            &cancel,
            move |event| {
                let _ = app.emit(VIEWER_PROGRESS, event);
            },
        )
        .map(Response::new)
    })
    .await
}

#[tauri::command]
pub(crate) fn cancel_viewer_fetch(
    state: State<'_, AppState>,
    file_id: i64,
) -> Result<(), IpcError> {
    let active = state
        .viewer_fetches
        .lock()
        .map_err(|_| IpcError::InternalError)?;
    if let Some(token) = active.get(&file_id) {
        token.cancel();
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, IpcError> + Send + 'static,
) -> Result<T, IpcError> {
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|_| IpcError::InternalError)?
}
