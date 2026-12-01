mod commands;
mod scanner_service;
mod thumbnail_protocol;

use std::sync::Arc;

use meshcatalog_core::{
    db::Database,
    thumbs::{initialize_cache, renderer::WgpuThumbnailRenderer},
};
use scanner_service::ScannerService;
use tauri::Manager;

pub struct AppState {
    pub db: Arc<Database>,
    scans: ScannerService,
}

pub fn run() {
    thumbnail_protocol::register(tauri::Builder::default())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let directory = app.path().app_local_data_dir()?;
            let thumbnails = initialize_cache(&directory)?;
            let db = Arc::new(Database::open(&directory.join("catalog.db"))?);
            app.manage(thumbnail_protocol::ThumbnailCache::new(
                db.clone(),
                thumbnails.clone(),
            ));
            let scans = ScannerService::new(
                db.clone(),
                thumbnails,
                Arc::new(WgpuThumbnailRenderer::default()),
            );
            let handle = app.handle().clone();
            let startup_scans = scans.clone();
            app.manage(AppState { db, scans });
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(error) = startup_scans.resume_pending_at_startup(move |event| {
                    commands::emit_scan_event(&handle, event)
                }) {
                    eprintln!("Impossibile riprendere l'indicizzazione all'avvio: {error}");
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_sources,
            commands::add_local_source,
            commands::remove_source,
            commands::pick_local_folder,
            commands::start_index_scan,
            commands::pause_index_scan,
            commands::resume_index_scan,
            commands::cancel_index_scan,
            commands::get_scan_status,
            commands::get_folder_tree,
            commands::search_catalog,
            commands::list_taxonomy_tags,
            commands::override_model_tag,
            commands::get_model_detail,
            commands::validate_viewer_cache,
            commands::load_mesh_bytes_for_viewer,
            commands::load_image_for_viewer,
        ])
        .run(tauri::generate_context!())
        .expect("Impossibile avviare MeshCatalog");
}
