use std::{path::PathBuf, sync::Arc};

use meshcatalog_core::{
    db::Database,
    error::IpcError,
    scanner::attr_guard::OsMetadataInspector,
    thumbs::{read_cached_thumbnail, ThumbnailId},
};
use tauri::{http, AppHandle, Manager, Runtime};
use tokio::sync::Semaphore;

#[derive(Clone)]
pub(crate) struct ThumbnailCache {
    db: Arc<Database>,
    root: PathBuf,
    readers: Arc<Semaphore>,
}

impl ThumbnailCache {
    pub(crate) fn new(db: Arc<Database>, root: PathBuf) -> Self {
        Self {
            db,
            root,
            readers: Arc::new(Semaphore::new(8)),
        }
    }
}

pub(crate) fn register<R: Runtime>(
    builder: tauri::Builder<R>,
    confirm: fn(&AppHandle<R>, ThumbnailId),
) -> tauri::Builder<R> {
    builder.register_asynchronous_uri_scheme_protocol("mcthumb", move |ctx, request, responder| {
        let Some(id) = request_id(&request) else {
            responder.respond(response(Err(IpcError::InvalidPath)));
            return;
        };
        let Some(cache) = ctx.app_handle().try_state::<ThumbnailCache>() else {
            responder.respond(response(Err(IpcError::InternalError)));
            return;
        };
        let cache = cache.inner().clone();
        let app = ctx.app_handle().clone();
        tauri::async_runtime::spawn(async move {
            let result = match cache.readers.clone().acquire_owned().await {
                Ok(permit) => tauri::async_runtime::spawn_blocking(move || {
                    let _permit = permit;
                    read_and_confirm(&cache, id, |id| confirm(&app, id))
                })
                .await
                .unwrap_or(Err(IpcError::InternalError)),
                Err(_) => Err(IpcError::InternalError),
            };
            responder.respond(response(result));
        });
    })
}

pub(crate) fn read_and_confirm(
    cache: &ThumbnailCache,
    id: ThumbnailId,
    confirm: impl FnOnce(ThumbnailId),
) -> Result<Vec<u8>, IpcError> {
    let result = read_cached_thumbnail(&cache.db, &cache.root, id, &OsMetadataInspector);
    if result.as_ref().is_err_and(should_confirm) {
        confirm(id);
    }
    result
}

fn should_confirm(error: &IpcError) -> bool {
    matches!(
        error,
        IpcError::FileNotFound
            | IpcError::CorruptMeshOrAsset
            | IpcError::CloudPlaceholderBlocked
            | IpcError::SourceUnavailable
    )
}

fn request_id(request: &http::Request<Vec<u8>>) -> Option<ThumbnailId> {
    let uri = request.uri();
    // Wry converts WebView2's http(s)://mcthumb.localhost URL back to the custom scheme.
    if request.method() != http::Method::GET
        || !request.body().is_empty()
        || uri.scheme_str() != Some("mcthumb")
        || uri.authority()?.as_str() != "localhost"
        || uri.query().is_some()
    {
        return None;
    }
    uri.path().strip_prefix('/')?.parse().ok()
}

fn response(result: Result<Vec<u8>, IpcError>) -> http::Response<Vec<u8>> {
    use http::{header, StatusCode};
    let builder = http::Response::builder().header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    match result {
        Ok(bytes) => builder
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/webp")
            .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
            .body(bytes),
        Err(err) => builder
            .status(match err {
                IpcError::InvalidPath => StatusCode::BAD_REQUEST,
                IpcError::InternalError | IpcError::DatabaseError(_) => {
                    StatusCode::INTERNAL_SERVER_ERROR
                }
                _ => StatusCode::NOT_FOUND,
            })
            .header(header::CACHE_CONTROL, "no-store")
            .body(Vec::new()),
    }
    .expect("static thumbnail response headers")
}

#[cfg(test)]
#[path = "thumbnail_protocol_tests.rs"]
mod tests;
