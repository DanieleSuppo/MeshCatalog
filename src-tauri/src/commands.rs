use std::path::Path;

use meshcatalog_core::{
    contracts::{
        FolderTreeNode, ModelDetailDto, ScanStatusDto, SearchQuery, SearchResultPage, SourceDto,
        SourceFilter, TagOverrideAction, TaxonomyTagDto, INDEXER_BATCH_UPDATED, INDEXER_COMPLETED,
        INDEXER_ERROR, INDEXER_PROGRESS,
    },
    error::IpcError,
    mesh::viewer_loader::{
        load_resident_image_bytes, load_resident_mesh_msh1,
        validate_viewer_cache as validate_cache_metadata,
    },
    scanner::attr_guard::OsMetadataInspector,
};
use tauri::{ipc::Response, AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

use crate::{scanner_service::ScanEvent, AppState};

#[tauri::command]
pub(crate) async fn list_sources(state: State<'_, AppState>) -> Result<Vec<SourceDto>, IpcError> {
    let db = state.db.clone();
    blocking(move || db.list_sources()).await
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
) -> Result<SearchResultPage, IpcError> {
    let db = state.db.clone();
    blocking(move || db.search_catalog(&query)).await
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
    state: State<'_, AppState>,
    file_id: i64,
    allow_remote_fetch: Option<bool>,
    confirm_large: Option<bool>,
) -> Result<Response, IpcError> {
    let db = state.db.clone();
    blocking(move || {
        load_resident_mesh_msh1(
            &db,
            file_id,
            allow_remote_fetch.unwrap_or(false),
            confirm_large.unwrap_or(false),
            &OsMetadataInspector,
        )
        .map(Response::new)
    })
    .await
}

#[tauri::command]
pub(crate) async fn load_image_for_viewer(
    state: State<'_, AppState>,
    file_id: i64,
) -> Result<Response, IpcError> {
    let db = state.db.clone();
    blocking(move || {
        load_resident_image_bytes(&db, file_id, &OsMetadataInspector).map(Response::new)
    })
    .await
}

async fn blocking<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, IpcError> + Send + 'static,
) -> Result<T, IpcError> {
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|_| IpcError::InternalError)?
}
