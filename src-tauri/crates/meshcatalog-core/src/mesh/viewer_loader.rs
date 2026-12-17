use std::{
    io::Cursor,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use image::{ImageFormat, ImageReader};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    is_mesh_ext, is_sliced_3mf_name, parse_with_builder,
    threemf::{parse_remote_three_mf_with_builder, RemoteMeshError as ViewerMeshError},
    MeshBuilder, MeshError, MAX_VIEWER_TRIANGLES,
};
use crate::{
    archive::remote_zip::RemoteZip,
    contracts::{ViewerLoadStage, ViewerProgressEvent},
    db::{
        assets::{remote_zip_error, CatalogAsset},
        Database,
    },
    dropbox::{account::DropboxConnector, RemoteRangeReader},
    error::IpcError,
    scanner::attr_guard::EntryMetadataInspector,
    thumbs::extractors::{extract_viewer_png, lychee_preview, plate, preview_format, preview_rank},
};

const DIRECT_MESH_BYTES: u64 = 1 << 30;
const MAX_MESH_BYTES: u64 = 2 << 30;
const MAX_IMAGE_BYTES: u64 = 52_428_800;

#[derive(Default)]
pub struct ViewerConsent {
    pub allow_remote_fetch: bool,
    pub expected_size_bytes: Option<u64>,
}

impl From<bool> for ViewerConsent {
    fn from(allow_remote_fetch: bool) -> Self {
        Self {
            allow_remote_fetch,
            expected_size_bytes: None,
        }
    }
}

impl ViewerConsent {
    fn check(&self, size: u64) -> Result<(), IpcError> {
        if !self.allow_remote_fetch
            || self
                .expected_size_bytes
                .is_some_and(|expected| size != expected)
        {
            return Err(remote_confirmation(size));
        }
        Ok(())
    }
}

fn viewer_asset(db: &Database, id: i64) -> Result<CatalogAsset, IpcError> {
    if id <= 0 {
        return Err(IpcError::FileNotFound);
    }
    let file = db.catalog_asset(id)?;
    if !matches!(
        file.storage.as_str(),
        "local_resident" | "zip_entry" | "dropbox_remote"
    ) {
        return Err(IpcError::CloudPlaceholderBlocked);
    }
    Ok(file)
}

/// Validates the live local identity without opening it, or uses only SQLite for Dropbox.
pub fn validate_viewer_cache(
    db: &Database,
    id: i64,
    inspector: &impl EntryMetadataInspector,
) -> Result<Option<String>, IpcError> {
    let file = viewer_asset(db, id)?;
    if file.storage == "dropbox_remote" {
        return file.remote_stamp();
    }
    let root = db.local_source_root(file.source_id)?;
    file.viewer_cache_stamp(&root, inspector)
}

pub fn load_resident_mesh_msh1(
    db: &Database,
    id: i64,
    _allow_remote_fetch: bool,
    confirm_large: bool,
    inspector: &impl EntryMetadataInspector,
) -> Result<Vec<u8>, IpcError> {
    load_mesh_msh1(
        db,
        id,
        ViewerConsent::default(),
        confirm_large,
        inspector,
        None,
        &CancellationToken::new(),
    )
}

pub fn load_mesh_msh1(
    db: &Database,
    id: i64,
    consent: ViewerConsent,
    confirm_large: bool,
    inspector: &impl EntryMetadataInspector,
    connector: Option<&DropboxConnector>,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, IpcError> {
    load_mesh_msh1_with_progress(
        db,
        id,
        consent,
        confirm_large,
        inspector,
        connector,
        cancel,
        |_| {},
    )
}

#[allow(clippy::too_many_arguments)]
pub fn load_mesh_msh1_with_progress(
    db: &Database,
    id: i64,
    consent: ViewerConsent,
    confirm_large: bool,
    inspector: &impl EntryMetadataInspector,
    connector: Option<&DropboxConnector>,
    cancel: &CancellationToken,
    on_progress: impl Fn(ViewerProgressEvent) + Send + Sync + 'static,
) -> Result<Vec<u8>, IpcError> {
    let file = viewer_asset(db, id)?;
    let remote = file.storage == "dropbox_remote";
    if !is_mesh_ext(&file.ext) {
        return Err(IpcError::UnsupportedViewerFormat);
    }
    if is_sliced_3mf_name(&file.ext, &file.filename) {
        if !remote {
            file.check_container(&db.local_source_root(file.source_id)?, inspector)?;
        }
        return Err(IpcError::UnsupportedViewerFormat);
    }
    if file.size > MAX_MESH_BYTES {
        return Err(IpcError::MeshTooLargeBlocked);
    }
    let confirmed = confirm_large
        && consent
            .expected_size_bytes
            .is_none_or(|size| size == file.size);
    if file.size > DIRECT_MESH_BYTES && !confirmed {
        return Err(large_confirmation(file.size, None));
    }
    check_cancel(cancel)?;
    let total_bytes = if remote {
        file.remote_transfer_bytes().max(1)
    } else {
        file.size.max(1)
    };
    let acquire_stage = if remote {
        ViewerLoadStage::Download
    } else if file.storage == "zip_entry" {
        ViewerLoadStage::Extract
    } else {
        ViewerLoadStage::Read
    };
    let acquire_cap: u8 = if remote {
        72
    } else if file.storage == "zip_entry" {
        45
    } else {
        30
    };
    let reporter = Arc::new(ProgressReporter::new(id, file.triangle_count, on_progress));
    let builder_reporter = Arc::clone(&reporter);
    let builder = MeshBuilder::for_viewer(confirmed).with_viewer_progress(
        file.triangle_count,
        cancel.clone(),
        Arc::new(move |parsed, total| {
            builder_reporter.emit_parse(total_bytes, parsed, total);
        }),
    );
    reporter.emit_bytes(acquire_stage, 0, total_bytes, 0, acquire_cap, true);
    let mesh = if remote {
        let connector = connector.ok_or(IpcError::DropboxAuthRequired)?;
        if file.ext == "3mf" && !file.is_archive_entry() {
            let reader = file.remote_reader(db, connector, cancel)?;
            let range_reporter = Arc::clone(&reporter);
            let adapter = RangeProgressAdapter {
                inner: reader,
                downloaded: AtomicU64::new(0),
                total: total_bytes,
                on_progress: Arc::new(move |loaded, total| {
                    range_reporter.emit_bytes(
                        ViewerLoadStage::Download,
                        loaded,
                        total,
                        0,
                        acquire_cap,
                        loaded >= total,
                    );
                }),
            };
            let mut zip = RemoteZip::for_viewer(&adapter, MAX_MESH_BYTES);
            parse_remote_three_mf_with_builder(&mut zip, builder, cancel)
        } else {
            let dl_reporter = Arc::clone(&reporter);
            let bytes = file.read_remote_with_progress(
                db,
                connector,
                cancel,
                MAX_MESH_BYTES,
                &|loaded, total| {
                    dl_reporter.emit_bytes(
                        ViewerLoadStage::Download,
                        loaded,
                        total,
                        0,
                        acquire_cap,
                        loaded >= total,
                    );
                },
            )?;
            reporter.emit_bytes(
                ViewerLoadStage::Download,
                total_bytes,
                total_bytes,
                0,
                acquire_cap,
                true,
            );
            check_cancel(cancel)?;
            reporter.emit_parse(total_bytes, 0, file.triangle_count);
            parse_with_builder(&file.ext, &bytes, builder).map_err(ViewerMeshError::from)
        }
    } else {
        let read_reporter = Arc::clone(&reporter);
        let bytes = file.read_with_progress(
            &db.local_source_root(file.source_id)?,
            inspector,
            MAX_MESH_BYTES,
            cancel,
            |loaded| {
                read_reporter.emit_bytes(
                    acquire_stage,
                    loaded,
                    total_bytes,
                    0,
                    acquire_cap,
                    loaded >= total_bytes,
                );
            },
        )?;
        reporter.emit_bytes(
            acquire_stage,
            total_bytes,
            total_bytes,
            0,
            acquire_cap,
            true,
        );
        check_cancel(cancel)?;
        reporter.emit_parse(total_bytes, 0, file.triangle_count);
        parse_with_builder(&file.ext, &bytes, builder).map_err(ViewerMeshError::from)
    }
    .map_err(|error| match error {
        ViewerMeshError::Ipc(error) => error,
        ViewerMeshError::Archive(error) => remote_zip_error(error),
        ViewerMeshError::Mesh(MeshError::Cancelled) => IpcError::InternalError,
        ViewerMeshError::Mesh(MeshError::TriangleLimit(count))
            if !confirmed && count <= MAX_VIEWER_TRIANGLES =>
        {
            large_confirmation(file.size, Some(count))
        }
        ViewerMeshError::Mesh(MeshError::TriangleLimit(_) | MeshError::TooLarge) => {
            IpcError::MeshTooLargeBlocked
        }
        ViewerMeshError::Mesh(MeshError::Unsupported) => IpcError::UnsupportedViewerFormat,
        ViewerMeshError::Mesh(MeshError::Corrupt) => IpcError::CorruptMeshOrAsset,
    })?;
    check_cancel(cancel)?;
    reporter.emit_prepare(total_bytes, Some(u64::from(mesh.triangle_count())), 96);
    let bytes = mesh
        .msh1_bytes()
        .map_err(|_| IpcError::CorruptMeshOrAsset)?;
    check_cancel(cancel)?;
    Ok(bytes)
}

fn remote_confirmation(size: u64) -> IpcError {
    IpcError::ConfirmationRequired(json!({"sizeBytes": size, "reason": "remote_fetch"}).to_string())
}

fn large_confirmation(size: u64, triangles: Option<u64>) -> IpcError {
    IpcError::ConfirmationRequired(
        json!({"sizeBytes": size, "triangleCount": triangles, "reason": "large_size"}).to_string(),
    )
}

fn check_cancel(cancel: &CancellationToken) -> Result<(), IpcError> {
    if cancel.is_cancelled() {
        Err(IpcError::InternalError)
    } else {
        Ok(())
    }
}

pub fn load_resident_image_bytes(
    db: &Database,
    id: i64,
    inspector: &impl EntryMetadataInspector,
) -> Result<Vec<u8>, IpcError> {
    load_image_bytes(
        db,
        id,
        ViewerConsent::default(),
        inspector,
        None,
        &CancellationToken::new(),
    )
}

pub fn load_image_bytes(
    db: &Database,
    id: i64,
    consent: ViewerConsent,
    inspector: &impl EntryMetadataInspector,
    connector: Option<&DropboxConnector>,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, IpcError> {
    load_image_bytes_with_progress(db, id, consent, inspector, connector, cancel, |_| {})
}

pub fn load_image_bytes_with_progress(
    db: &Database,
    id: i64,
    consent: ViewerConsent,
    inspector: &impl EntryMetadataInspector,
    connector: Option<&DropboxConnector>,
    cancel: &CancellationToken,
    on_progress: impl Fn(ViewerProgressEvent) + Send + Sync + 'static,
) -> Result<Vec<u8>, IpcError> {
    let file = viewer_asset(db, id)?;
    let remote = file.storage == "dropbox_remote";
    let embedded = matches!(file.ext.as_str(), "3mf" | "lys");
    let format = if embedded {
        None
    } else {
        Some(
            ImageFormat::from_extension(&file.ext)
                .filter(|format| {
                    matches!(
                        format,
                        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
                    )
                })
                .ok_or(IpcError::UnsupportedViewerFormat)?,
        )
    };
    if (remote || !embedded) && file.size > MAX_IMAGE_BYTES {
        return Err(IpcError::MeshTooLargeBlocked);
    }
    let total_bytes = if remote {
        file.remote_transfer_bytes().max(1)
    } else {
        file.size.max(1)
    };
    let acquire_stage = if remote {
        ViewerLoadStage::Download
    } else if file.storage == "zip_entry" {
        ViewerLoadStage::Extract
    } else {
        ViewerLoadStage::Read
    };
    let reporter = Arc::new(ProgressReporter::new(id, None, on_progress));
    let bytes = if remote {
        consent.check(file.size)?;
        check_cancel(cancel)?;
        reporter.emit_bytes(ViewerLoadStage::Download, 0, total_bytes, 0, 90, true);
        let connector = connector.ok_or(IpcError::DropboxAuthRequired)?;
        if file.ext == "3mf" && !file.is_archive_entry() {
            let reader = file.remote_reader(db, connector, cancel)?;
            let range_reporter = Arc::clone(&reporter);
            let adapter = RangeProgressAdapter {
                inner: reader,
                downloaded: AtomicU64::new(0),
                total: total_bytes,
                on_progress: Arc::new(move |loaded, total| {
                    range_reporter.emit_bytes(
                        ViewerLoadStage::Download,
                        loaded,
                        total,
                        0,
                        90,
                        loaded >= total,
                    );
                }),
            };
            let mut zip = RemoteZip::for_viewer(&adapter, file.size);
            let entries = zip.inspect().map_err(remote_zip_error)?;
            let entry = entries
                .iter()
                .filter_map(|entry| preview_rank(&entry.path).map(|rank| (rank, entry)))
                .min_by_key(|(rank, _)| *rank)
                .map(|(_, entry)| entry)
                .ok_or(IpcError::UnsupportedViewerFormat)?;
            if entry.size > MAX_IMAGE_BYTES {
                return Err(IpcError::MeshTooLargeBlocked);
            }
            zip.extract(entry, MAX_IMAGE_BYTES)
                .map_err(remote_zip_error)?
        } else {
            let dl_reporter = Arc::clone(&reporter);
            let bytes = file.read_remote_with_progress(
                db,
                connector,
                cancel,
                MAX_IMAGE_BYTES,
                &|loaded, total| {
                    dl_reporter.emit_bytes(
                        ViewerLoadStage::Download,
                        loaded,
                        total,
                        0,
                        90,
                        loaded >= total,
                    );
                },
            )?;
            reporter.emit_bytes(
                ViewerLoadStage::Download,
                total_bytes,
                total_bytes,
                0,
                90,
                true,
            );
            match file.ext.as_str() {
                "3mf" => plate(Cursor::new(bytes))?
                    .map(|(png, _)| png)
                    .ok_or(IpcError::UnsupportedViewerFormat)?,
                "lys" => lychee_preview(&bytes)?.ok_or(IpcError::UnsupportedViewerFormat)?,
                _ => bytes,
            }
        }
    } else {
        reporter.emit_bytes(acquire_stage, 0, total_bytes, 0, 90, true);
        let root = db.local_source_root(file.source_id)?;
        if embedded {
            extract_viewer_png(&root, &file, inspector)?.ok_or(IpcError::UnsupportedViewerFormat)?
        } else {
            let read_reporter = Arc::clone(&reporter);
            file.read_with_progress(&root, inspector, MAX_IMAGE_BYTES, cancel, |loaded| {
                read_reporter.emit_bytes(
                    acquire_stage,
                    loaded,
                    total_bytes,
                    0,
                    90,
                    loaded >= total_bytes,
                );
            })?
        }
    };
    check_cancel(cancel)?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(IpcError::MeshTooLargeBlocked);
    }
    reporter.emit_prepare(total_bytes, None, 95);
    let format = match format {
        Some(format) => format,
        None => preview_format(&bytes)?,
    };
    let (w, h) = ImageReader::with_format(Cursor::new(&bytes), format)
        .into_dimensions()
        .map_err(|_| IpcError::CorruptMeshOrAsset)?;
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    Ok(bytes)
}

struct RangeProgressAdapter {
    inner: Box<dyn RemoteRangeReader>,
    downloaded: AtomicU64,
    total: u64,
    on_progress: Arc<dyn Fn(u64, u64) + Send + Sync>,
}

impl RemoteRangeReader for RangeProgressAdapter {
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

struct ProgressState {
    last_emit: Option<Instant>,
    last_stage: Option<ViewerLoadStage>,
    max_percent: u8,
    parse_floor: Option<u8>,
}

struct ProgressReporter {
    file_id: i64,
    known_triangles: Option<u64>,
    state: Mutex<ProgressState>,
    emit: Box<dyn Fn(ViewerProgressEvent) + Send + Sync>,
}

impl ProgressReporter {
    fn new(
        file_id: i64,
        known_triangles: Option<u64>,
        emit: impl Fn(ViewerProgressEvent) + Send + Sync + 'static,
    ) -> Self {
        Self {
            file_id,
            known_triangles,
            state: Mutex::new(ProgressState {
                last_emit: None,
                last_stage: None,
                max_percent: 0,
                parse_floor: None,
            }),
            emit: Box::new(emit),
        }
    }

    fn emit_bytes(
        &self,
        stage: ViewerLoadStage,
        loaded: u64,
        total: u64,
        from_pct: u8,
        to_pct: u8,
        force: bool,
    ) {
        let total = total.max(1);
        let loaded = loaded.min(total);
        let span = f64::from(to_pct.saturating_sub(from_pct));
        let pct = from_pct.saturating_add(((loaded as f64 / total as f64) * span).round() as u8);
        self.dispatch(
            ViewerProgressEvent {
                file_id: self.file_id,
                stage,
                loaded_bytes: loaded,
                total_bytes: total,
                parsed_triangles: None,
                total_triangles: self.known_triangles,
                percent: pct.min(98),
            },
            force,
        );
    }

    fn emit_parse(&self, total_bytes: u64, parsed: u64, total_triangles: Option<u64>) {
        let total_triangles = total_triangles.or(self.known_triangles);
        let (floor, ratio) = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let max_percent = guard.max_percent;
            let floor = *guard.parse_floor.get_or_insert(max_percent);
            let ratio = match total_triangles.filter(|&n| n > 0) {
                Some(total) => (parsed as f64 / total as f64).clamp(0.0, 1.0),
                None => parsed as f64 / (parsed as f64 + 1_500_000.0),
            };
            (floor, ratio)
        };
        let span = f64::from(94u8.saturating_sub(floor));
        let pct = floor.saturating_add((ratio * span).round() as u8);
        let force = parsed == 0 || total_triangles.is_some_and(|total| parsed >= total);
        self.dispatch(
            ViewerProgressEvent {
                file_id: self.file_id,
                stage: ViewerLoadStage::Parse,
                loaded_bytes: total_bytes,
                total_bytes,
                parsed_triangles: Some(parsed),
                total_triangles,
                percent: pct.min(94),
            },
            force,
        );
    }

    fn emit_prepare(&self, total_bytes: u64, triangles: Option<u64>, pct: u8) {
        self.dispatch(
            ViewerProgressEvent {
                file_id: self.file_id,
                stage: ViewerLoadStage::Prepare,
                loaded_bytes: total_bytes,
                total_bytes,
                parsed_triangles: triangles,
                total_triangles: triangles,
                percent: pct.min(98),
            },
            true,
        );
    }

    fn dispatch(&self, mut event: ViewerProgressEvent, force: bool) {
        let now = Instant::now();
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let stage_changed = guard.last_stage != Some(event.stage);
            if !force
                && !stage_changed
                && guard
                    .last_emit
                    .is_some_and(|prev| now.duration_since(prev) < Duration::from_millis(60))
            {
                return;
            }
            guard.max_percent = guard.max_percent.max(event.percent).min(98);
            event.percent = guard.max_percent;
            guard.last_stage = Some(event.stage);
            guard.last_emit = Some(now);
        }
        (self.emit)(event);
    }
}
