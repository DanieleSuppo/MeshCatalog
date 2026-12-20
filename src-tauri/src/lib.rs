mod commands;
mod scanner_service;
mod thumbnail_protocol;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;

use meshcatalog_core::{
    config::ConfigStore,
    db::Database,
    thumbs::{initialize_cache, renderer::WgpuThumbnailRenderer},
};
use scanner_service::ScannerService;
use tauri::Manager;

pub struct AppState {
    pub db: Arc<Database>,
    scans: ScannerService,
    viewer_fetches: ViewerFetches,
}

type ViewerFetches = Arc<Mutex<HashMap<i64, Arc<CancellationToken>>>>;

struct ViewerFetch {
    file_id: i64,
    token: Arc<CancellationToken>,
    active: ViewerFetches,
}

impl ViewerFetch {
    fn start(
        active: &ViewerFetches,
        file_id: i64,
    ) -> Result<Self, meshcatalog_core::error::IpcError> {
        let token = Arc::new(CancellationToken::new());
        let mut current = active
            .lock()
            .map_err(|_| meshcatalog_core::error::IpcError::InternalError)?;
        if let Some(previous) = current.insert(file_id, token.clone()) {
            previous.cancel();
        }
        Ok(Self {
            file_id,
            token,
            active: active.clone(),
        })
    }
}

impl Drop for ViewerFetch {
    fn drop(&mut self) {
        if let Ok(mut active) = self.active.lock() {
            if active
                .get(&self.file_id)
                .is_some_and(|token| Arc::ptr_eq(token, &self.token))
            {
                active.remove(&self.file_id);
            }
        }
    }
}

#[cfg(test)]
mod viewer_fetch_tests {
    use super::*;

    #[test]
    fn completing_old_transfer_cannot_unregister_replacement() {
        let active = ViewerFetches::default();
        let old = ViewerFetch::start(&active, 1).unwrap();
        let other = ViewerFetch::start(&active, 2).unwrap();
        let replacement = ViewerFetch::start(&active, 1).unwrap();
        assert!(old.token.is_cancelled());
        drop(old);
        assert!(!replacement.token.is_cancelled());
        active.lock().unwrap()[&1].cancel();
        assert!(replacement.token.is_cancelled());
        assert!(!other.token.is_cancelled());
        drop(replacement);
        drop(other);
        assert!(active.lock().unwrap().is_empty());
    }
}

pub fn run() {
    thumbnail_protocol::register(tauri::Builder::default(), |app, id| {
        if let Some(state) = app.try_state::<AppState>() {
            let app = app.clone();
            let _ = state.scans.request_preview_check(id, move |event| {
                commands::emit_scan_event(&app, event);
            });
        }
    })
    .plugin(tauri_plugin_dialog::init())
    .setup(|app| {
        let directory = app.path().app_local_data_dir()?;
        let thumbnails = initialize_cache(&directory).unwrap_or_else(|error| {
            // The database still validates its own directory. An unavailable
            // cache must not prevent browsing a safe, resident catalog.
            eprintln!("Cache miniature non disponibile: {error}");
            directory.join("cache").join("thumbs")
        });
        let db = Arc::new(Database::open(&directory.join("catalog.db"))?);
        app.manage(thumbnail_protocol::ThumbnailCache::new(
            db.clone(),
            thumbnails.clone(),
        ));
        #[cfg(windows)]
        let dropbox = {
            use meshcatalog_core::dropbox::{
                account::DropboxConnector, oauth, reqwest_client::ReqwestDropboxClient,
                secret_store::DpapiSecretStore,
            };
            Some(DropboxConnector::new(
                Arc::new(ReqwestDropboxClient::new(oauth::client_id().ok())?),
                Arc::new(DpapiSecretStore::new(&directory)),
            ))
        };
        #[cfg(not(windows))]
        let dropbox = None;
        let scans = ScannerService::new(
            db.clone(),
            thumbnails,
            Arc::new(WgpuThumbnailRenderer::default()),
            dropbox,
            ConfigStore::new(&directory),
        );
        let handle = app.handle().clone();
        let startup_scans = scans.clone();
        app.manage(AppState {
            db,
            scans,
            viewer_fetches: ViewerFetches::default(),
        });
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(error) = startup_scans
                .resume_pending_at_startup(move |event| commands::emit_scan_event(&handle, event))
            {
                eprintln!("Impossibile riprendere l'indicizzazione all'avvio: {error}");
            }
        });
        Ok(())
    })
    .invoke_handler(tauri::generate_handler![
        commands::list_sources,
        commands::get_dropbox_account_status,
        commands::connect_dropbox_oauth,
        commands::disconnect_dropbox_account,
        commands::browse_dropbox_folders,
        commands::add_dropbox_source,
        commands::get_indexer_settings,
        commands::set_cloud_ram_render_enabled,
        commands::add_local_source,
        commands::remove_source,
        commands::pick_local_folder,
        commands::start_index_scan,
        commands::pause_index_scan,
        commands::resume_index_scan,
        commands::cancel_index_scan,
        commands::get_scan_status,
        commands::dismiss_scan_notices,
        commands::get_folder_tree,
        commands::search_catalog,
        commands::list_taxonomy_tags,
        commands::override_model_tag,
        commands::get_model_detail,
        commands::validate_viewer_cache,
        commands::load_mesh_bytes_for_viewer,
        commands::load_image_for_viewer,
        commands::cancel_viewer_fetch,
    ])
    .run(tauri::generate_context!())
    .expect("Impossibile avviare MeshCatalog");
}
