use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{atomic::AtomicBool, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

use tokio_util::sync::CancellationToken;

use super::{
    archive_notice_path,
    dropbox::{persist_auth_notice, RemoteContent},
    run, IndexerProgressEvent, Inventory, Notices, Pass1Stats, PipelineSink, BATCH_SIZE,
};
use crate::{
    archive::remote_zip::RemoteZip,
    contracts::{IndexerBatchUpdatedEvent, IndexerErrorEvent, IndexerPass},
    db::{
        assets::CatalogAsset,
        writer::{
            apply_taxonomy_batch, count_pending_taxonomy, refresh_source_folders, write_geometry,
            GeometryWrite,
        },
        Database,
    },
    dropbox::account::DropboxConnector,
    error::IpcError,
    mesh::{
        is_mesh_ext, is_sliced_3mf_name, parse_mesh,
        threemf::{parse_remote_three_mf, RemoteMeshError},
        MeshError, NormalizedMesh, AUTOMATIC_TRIANGLE_LIMIT,
    },
    scanner::{
        attr_guard::{CheckedReadError, EntryMetadataInspector},
        walker::WalkCoverage,
    },
    thumbs::{
        renderer::{MeshThumbnailRenderer, RenderError, ThumbnailAxes},
        store_rgba, ThumbnailLookup,
    },
};

pub const AUTOMATIC_BYTE_LIMIT: u64 = 104_857_600;
pub const DROPBOX_GEOMETRY_LABEL: &str = "Passata 3/3 — Rendering RAM modelli cloud";
const GEOMETRY_LABEL: &str = "Passata 3/3 — Geometria e rendering";
pub const TAXONOMY_LABEL: &str = "Passata 2/3 — Classificazione automatica";
pub(super) const TWO_PASS_TAXONOMY_LABEL: &str = "Passata 2/2 — Classificazione automatica";

#[derive(Default)]
pub struct PauseGate {
    paused: Mutex<bool>,
    changed: Condvar,
}
impl PauseGate {
    pub fn set_paused(&self, paused: bool) {
        *self.paused.lock().unwrap_or_else(PoisonError::into_inner) = paused;
        self.changed.notify_all();
    }
    pub fn is_paused(&self) -> bool {
        *self.paused.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn wake(&self) {
        let _guard = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        self.changed.notify_all();
    }
    pub fn wait(&self, cancel: &CancellationToken) -> bool {
        let mut paused = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        while *paused && !cancel.is_cancelled() {
            paused = self
                .changed
                .wait_timeout(paused, Duration::from_millis(100))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        !cancel.is_cancelled()
    }
}

#[derive(Clone, Copy)]
pub(super) struct FlowControl<'a> {
    pub(super) gate: Option<&'a PauseGate>,
    pub cancel: &'a CancellationToken,
}
impl<'a> FlowControl<'a> {
    pub fn unpaused(cancel: &'a CancellationToken) -> Self {
        Self { gate: None, cancel }
    }
    pub fn wait(self) -> bool {
        self.gate.map_or_else(
            || !self.cancel.is_cancelled(),
            |gate| gate.wait(self.cancel),
        )
    }
    pub fn ready(self) -> bool {
        !self.cancel.is_cancelled() && !self.gate.is_some_and(PauseGate::is_paused)
    }
}

/// Resume pending taxonomy for a source using only catalog metadata, even if it is offline.
pub fn run_pending_taxonomy(
    db: &Database,
    source_id: i64,
    cancel: &CancellationToken,
    gate: &PauseGate,
    sink: &mut impl PipelineSink,
) -> Result<u64, IpcError> {
    run_taxonomy(
        db,
        source_id,
        FlowControl {
            gate: Some(gate),
            cancel,
        },
        TAXONOMY_LABEL,
        false,
        sink,
    )
}

pub(super) fn run_taxonomy(
    db: &Database,
    source_id: i64,
    control: FlowControl<'_>,
    label: &str,
    refresh_previews: bool,
    sink: &mut impl PipelineSink,
) -> Result<u64, IpcError> {
    if !control.wait() {
        return Ok(0);
    }
    let total = count_pending_taxonomy(db, source_id)?;
    if total == 0 {
        return Ok(0);
    }
    let progress = |processed| IndexerProgressEvent {
        source_id,
        pass: IndexerPass::Metadata,
        phase_label: label.into(),
        processed,
        total: total.max(processed),
        current_item: String::new(),
        is_paused: None,
    };
    let mut processed = 0;
    sink.progress(progress(processed));
    while control.wait() {
        let Some((event, units)) = apply_taxonomy_batch(db, source_id, refresh_previews)? else {
            break;
        };
        processed += units;
        sink.batch_updated(event);
        sink.progress(progress(processed));
        std::thread::yield_now();
    }
    Ok(processed)
}

pub struct GraphicsPasses<'a> {
    pub cache: &'a Path,
    pub renderer: &'a dyn MeshThumbnailRenderer,
    pub gate: &'a PauseGate,
}

pub fn run_graphics_scan(
    db: &Database,
    source_id: i64,
    inspector: &(impl EntryMetadataInspector + Sync),
    cancel: &CancellationToken,
    sink: &mut impl PipelineSink,
    graphics: GraphicsPasses<'_>,
) -> Result<Pass1Stats, IpcError> {
    let control = FlowControl {
        gate: Some(graphics.gate),
        cancel,
    };
    run(
        db,
        source_id,
        inspector,
        control,
        sink,
        true,
        |inventory, root, grouped| {
            let coverage = grouped.coverage;
            let outcome = inventory.finish(root, inspector, control, grouped)?;
            if !outcome.unavailable && control.wait() {
                inventory.previews(root, graphics.cache, coverage, inspector, control)?;
                run_geometry(inventory, root, coverage, inspector, control, &graphics)?;
                if !coverage.incomplete && !cancel.is_cancelled() {
                    inventory.prune_cache(graphics.cache)?;
                }
            }
            Ok(outcome)
        },
    )
}

pub fn run_pending_passes(
    db: &Database,
    source_id: i64,
    inspector: &impl EntryMetadataInspector,
    cancel: &CancellationToken,
    sink: &mut impl PipelineSink,
    graphics: GraphicsPasses<'_>,
) -> Result<Pass1Stats, IpcError> {
    let root = db.local_source_root(source_id)?;
    let control = FlowControl {
        gate: Some(graphics.gate),
        cancel,
    };
    let mut inventory = Inventory {
        db,
        source_id,
        sink,
        entries: Vec::with_capacity(BATCH_SIZE),
        recorded: Vec::new(),
        stats: Pass1Stats::default(),
        current_item: String::new(),
        graphics_scan: true,
        notices: Notices::default(),
    };
    let coverage = WalkCoverage::default();
    inventory.previews(&root, graphics.cache, &coverage, inspector, control)?;
    run_geometry(
        &mut inventory,
        &root,
        &coverage,
        inspector,
        control,
        &graphics,
    )?;
    inventory.stats.cancelled = cancel.is_cancelled();
    Ok(inventory.stats)
}

fn run_geometry<S: PipelineSink>(
    inventory: &mut Inventory<'_, S>,
    root: &Path,
    coverage: &WalkCoverage,
    inspector: &impl EntryMetadataInspector,
    control: FlowControl<'_>,
    graphics: &GraphicsPasses<'_>,
) -> Result<(), IpcError> {
    let assets: Vec<_> = inventory
        .db
        .pending_geometry(inventory.source_id)?
        .into_iter()
        .filter(|a| !coverage.protects_history(&a.local_path))
        .collect();
    if assets.is_empty() {
        return Ok(());
    }
    let total = assets.len() as u64;
    let mut priority = BTreeMap::<(Option<i64>, i64), Vec<CatalogAsset>>::new();
    let mut secondary = Vec::new();
    for asset in assets {
        if asset.model_uncovered && is_mesh_ext(&asset.ext) {
            priority
                .entry((
                    asset.model_id,
                    if asset.model_id.is_none() {
                        asset.id
                    } else {
                        0
                    },
                ))
                .or_default()
                .push(asset);
        } else {
            secondary.push(asset);
        }
    }
    let mut processed = 0;
    let mut changed = BTreeSet::new();
    let mut unreported = 0;
    let mut geometry_written = false;
    let mut saved = Instant::now();
    let mut process = |asset: CatalogAsset| -> Result<bool, IpcError> {
        let progress = |processed| IndexerProgressEvent {
            source_id: asset.source_id,
            pass: IndexerPass::Geometry,
            phase_label: GEOMETRY_LABEL.to_owned(),
            processed,
            total,
            current_item: asset.rel_path.clone(),
            is_paused: None,
        };
        inventory.sink.progress(progress(processed));
        let mut lookup = ThumbnailLookup::new(inventory.db, graphics.cache);
        let saved_geometry = {
            let _guard = inventory.db.lock_thumbnail_writes()?;
            compute_geometry(&mut lookup, root, &asset, inspector, graphics.renderer)
                .map(|result| {
                    let visible = result.thumb.is_some()
                        || (asset.has_thumbnail && !result.discard_cached_render);
                    let warning = geometry_warning(&result);
                    let events = write_geometry(inventory.db, &asset, result)?;
                    Ok::<_, IpcError>((visible, warning, events))
                })
                .transpose()
        };
        for event in lookup.events {
            inventory.sink.batch_updated(event);
        }
        let mut visible = asset.has_thumbnail;
        if let Some((has_thumb, issue, events)) = saved_geometry? {
            geometry_written = true;
            visible = has_thumb;
            for event in events {
                inventory.sink.batch_updated(event);
            }
            if let Some(issue) = issue {
                let path = archive_notice_path(&asset)
                    .unwrap_or_else(|| root.join(&asset.local_path).to_string_lossy().into_owned());
                inventory.report_error(path, issue)?;
            }
            changed.extend(asset.model_id);
            unreported += 1;
        }
        processed += 1;
        inventory.sink.progress(progress(processed));
        if unreported > 0 && (unreported >= 25 || saved.elapsed() >= Duration::from_millis(250)) {
            inventory.sink.batch_updated(IndexerBatchUpdatedEvent {
                source_id: inventory.source_id,
                updated_model_ids: std::mem::take(&mut changed).into_iter().collect(),
                updated_folder_ids: Vec::new(),
                preview_only: false,
            });
            saved = Instant::now();
            unreported = 0;
        }
        Ok(visible)
    };
    'scan: for mut pieces in priority.into_values() {
        pieces.sort_by_cached_key(geometry_priority);
        let mut pieces = pieces.into_iter();
        while let Some(asset) = pieces.next() {
            if !control.wait() {
                break 'scan;
            }
            if process(asset)? {
                secondary.extend(pieces);
                break;
            }
        }
    }
    for asset in secondary {
        if !control.wait() {
            break;
        }
        process(asset)?;
    }
    if unreported > 0 {
        inventory.sink.batch_updated(IndexerBatchUpdatedEvent {
            source_id: inventory.source_id,
            updated_model_ids: changed.into_iter().collect(),
            updated_folder_ids: Vec::new(),
            preview_only: false,
        });
    }
    if geometry_written {
        inventory.refresh_smart_folders()?;
    }
    Ok(())
}

pub fn run_dropbox_pass3(
    db: &Database,
    source_id: i64,
    connector: &DropboxConnector,
    cancel: &CancellationToken,
    sink: &mut impl PipelineSink,
    graphics: GraphicsPasses<'_>,
    enabled: &AtomicBool,
) -> Result<(), IpcError> {
    let (root, account, _) = db.dropbox_scan_state(source_id)?;
    let content = RemoteContent {
        connector,
        account: &account,
        root: &root,
        cancel,
        pause: graphics.gate,
        enabled: Some(enabled),
    };
    if !content.ready() {
        return Ok(());
    }
    let assets = db.pending_dropbox_geometry(source_id)?;
    let models = assets.chunk_by(|a, b| a.model_id == b.model_id);
    let total = models.clone().count() as u64;
    let mut changed = false;
    let mut notices = Notices::default();
    for (processed, assets) in models.enumerate() {
        if !content.ready() {
            break;
        }
        let progress = |processed, current_item| IndexerProgressEvent {
            source_id,
            pass: IndexerPass::Geometry,
            phase_label: DROPBOX_GEOMETRY_LABEL.into(),
            processed,
            total,
            current_item,
            is_paused: None,
        };
        let mut candidate = None;
        for asset in assets {
            if !is_mesh_ext(&asset.ext) || is_sliced_3mf_name(&asset.ext, &asset.filename) {
                continue;
            }
            if asset.size > AUTOMATIC_BYTE_LIMIT {
                for event in write_geometry(db, asset, oversized_geometry())? {
                    sink.batch_updated(event);
                }
                changed = true;
            } else if candidate.is_none_or(|current: &CatalogAsset| {
                geometry_priority(asset) < geometry_priority(current)
            }) {
                candidate = Some(asset);
            }
        }
        let first = &assets[0];
        let item = candidate.unwrap_or(first).rel_path.clone();
        sink.progress(progress(processed as u64, item.clone()));
        if let Some(asset) = candidate {
            if !content.ready() {
                break;
            }
            if !db.select_cloud_geometry(asset)? {
                continue;
            }
            let input = load_cloud_geometry(db, &content, asset);
            if !content.enabled() {
                break;
            }
            let notice_path =
                archive_notice_path(asset).unwrap_or_else(|| asset.local_path.clone());
            let mut lookup = ThumbnailLookup::new(db, graphics.cache);
            let (result, guard) = match input {
                Ok((mesh, key)) => {
                    let guard = db.lock_thumbnail_writes()?;
                    (
                        rendered_geometry(&mut lookup, asset, graphics.renderer, &mesh, key),
                        Some(guard),
                    )
                }
                Err(RemoteMeshError::Ipc(
                    err @ (IpcError::DropboxAuthRequired
                    | IpcError::DropboxNetworkError
                    | IpcError::DropboxRateLimited),
                )) => {
                    let event = IndexerErrorEvent {
                        source_id,
                        message: err.to_string(),
                        path: Some(notice_path),
                        recoverable: true,
                        notice_id: None,
                    };
                    if matches!(err, IpcError::DropboxAuthRequired) {
                        persist_auth_notice(db, event, sink)?;
                    } else {
                        notices.report(db, event, sink)?;
                    }
                    break;
                }
                Err(RemoteMeshError::Mesh(
                    err @ (MeshError::TriangleLimit(_) | MeshError::TooLarge | MeshError::Corrupt),
                )) => (mesh_error_geometry(err), None),
                Err(err) => (
                    GeometryWrite {
                        state: "failed",
                        metrics: None,
                        error: Some(err.to_string()),
                        thumb: None,
                        discard_cached_render: false,
                    },
                    None,
                ),
            };
            let warning = geometry_warning(&result);
            let events = write_geometry(db, asset, result);
            drop(guard);
            for event in lookup.events {
                sink.batch_updated(event);
            }
            for event in events? {
                sink.batch_updated(event);
            }
            if let Some(message) = warning {
                notices.report(
                    db,
                    IndexerErrorEvent {
                        source_id,
                        message,
                        path: Some(notice_path),
                        recoverable: true,
                        notice_id: None,
                    },
                    sink,
                )?;
            }
        }
        changed = true;
        sink.batch_updated(IndexerBatchUpdatedEvent {
            source_id,
            updated_model_ids: first.model_id.into_iter().collect(),
            updated_folder_ids: Vec::new(),
            preview_only: false,
        });
        sink.progress(progress(processed as u64 + 1, item));
    }
    if changed {
        sink.batch_updated(IndexerBatchUpdatedEvent {
            source_id,
            updated_model_ids: Vec::new(),
            updated_folder_ids: refresh_source_folders(db, source_id)?,
            preview_only: false,
        });
    }
    Ok(())
}

fn geometry_priority(asset: &CatalogAsset) -> (std::cmp::Reverse<u8>, String, String) {
    (
        std::cmp::Reverse(crate::thumbs::selection::subject_priority(
            &asset.filename,
            &asset.model_context,
        )),
        asset.rel_path.to_lowercase(),
        asset.rel_path.clone(),
    )
}

fn load_cloud_geometry(
    db: &Database,
    content: &RemoteContent<'_>,
    asset: &CatalogAsset,
) -> Result<(NormalizedMesh, String), RemoteMeshError> {
    let parse = |bytes: Vec<u8>| {
        let mesh = parse_mesh(&asset.ext, &bytes, AUTOMATIC_TRIANGLE_LIMIT)?;
        Ok::<_, RemoteMeshError>((mesh, geometry_key(&asset.ext, &bytes)))
    };
    if asset.is_archive_entry() || asset.ext == "3mf" {
        let reader = content.reader(asset)?;
        let charge = |bytes| asset.charge_archive_bytes(db, bytes);
        let mut zip = RemoteZip::for_indexing(&reader).with_charge(&charge);
        if asset.is_archive_entry() {
            return parse(asset.extract_remote(&mut zip)?);
        }
        let mesh = parse_remote_three_mf(&mut zip, AUTOMATIC_TRIANGLE_LIMIT, content.cancel)?;
        let key = format!(
            "wgpu_v2:dropbox_3mf:{}",
            asset.remote_stamp()?.ok_or(IpcError::CorruptMeshOrAsset)?
        );
        return Ok((mesh, key));
    }
    let revision = asset
        .dropbox_rev
        .as_deref()
        .filter(|rev| !rev.is_empty())
        .ok_or(IpcError::CorruptMeshOrAsset)?;
    let selector = format!("rev:{revision}");
    let bytes = content.request(|access| {
        content
            .connector
            .client()
            .download(access, &selector, asset.size, content.cancel)
    })?;
    if bytes.len() as u64 != asset.size {
        return Err(IpcError::CorruptMeshOrAsset.into());
    }
    parse(bytes)
}

fn geometry_warning(result: &GeometryWrite) -> Option<String> {
    match result.state {
        "skipped_size" | "skipped_triangles" => None,
        _ => result.error.clone(),
    }
}

fn oversized_geometry() -> GeometryWrite {
    GeometryWrite {
        state: "skipped_size",
        metrics: None,
        error: Some("La mesh supera il limite automatico di 100 MiB.".into()),
        thumb: None,
        discard_cached_render: false,
    }
}

fn mesh_error_geometry(err: MeshError) -> GeometryWrite {
    let (state, error) = match err {
        MeshError::Unsupported => ("not_applicable", None),
        MeshError::TooLarge => ("skipped_size", Some(err.to_string())),
        MeshError::TriangleLimit(_) => ("skipped_triangles", Some(err.to_string())),
        MeshError::Corrupt => ("failed", Some(err.to_string())),
        MeshError::Cancelled => ("pending", None),
    };
    GeometryWrite {
        state,
        metrics: None,
        error,
        thumb: None,
        discard_cached_render: false,
    }
}

fn compute_geometry(
    cache: &mut ThumbnailLookup<'_>,
    root: &Path,
    asset: &CatalogAsset,
    inspector: &impl EntryMetadataInspector,
    renderer: &dyn MeshThumbnailRenderer,
) -> Option<GeometryWrite> {
    let mut result = GeometryWrite {
        state: "not_applicable",
        metrics: None,
        error: None,
        thumb: None,
        discard_cached_render: false,
    };
    if !is_mesh_ext(&asset.ext) || !matches!(asset.storage.as_str(), "local_resident" | "zip_entry")
    {
        return Some(result);
    }
    let sliced = is_sliced_3mf_name(&asset.ext, &asset.filename);
    if !sliced && asset.size > AUTOMATIC_BYTE_LIMIT {
        return Some(oversized_geometry());
    }
    let input = if sliced {
        asset.check_container(root, inspector).map(|_| None)
    } else {
        asset.read(root, inspector, AUTOMATIC_BYTE_LIMIT).map(Some)
    };
    let bytes = match input {
        Ok(None) => return Some(result),
        Ok(Some(bytes)) => bytes,
        // Keep the row pending until Pass 1 can refresh the catalog metadata.
        Err(CheckedReadError::StaleMetadata) => return None,
        Err(CheckedReadError::Other(err)) => {
            result.state = "failed";
            result.error = Some(err.to_string());
            return Some(result);
        }
    };
    let mesh = match parse_mesh(&asset.ext, &bytes, AUTOMATIC_TRIANGLE_LIMIT) {
        Ok(mesh) => mesh,
        Err(err) => return Some(mesh_error_geometry(err)),
    };
    let key = geometry_key(&asset.ext, &bytes);
    drop(bytes);
    Some(rendered_geometry(cache, asset, renderer, &mesh, key))
}

fn geometry_key(ext: &str, bytes: &[u8]) -> String {
    let hash = blake3::Hasher::new_derive_key(match ThumbnailAxes::for_extension(ext) {
        ThumbnailAxes::YUp => "MeshCatalog wgpu v2 Y-up",
        ThumbnailAxes::ZUp => "MeshCatalog wgpu v2 Z-up",
    })
    .update(bytes)
    .finalize();
    format!("wgpu_v2:{}", hash.to_hex())
}

fn rendered_geometry(
    cache: &mut ThumbnailLookup<'_>,
    asset: &CatalogAsset,
    renderer: &dyn MeshThumbnailRenderer,
    mesh: &NormalizedMesh,
    key: String,
) -> GeometryWrite {
    let mut result = GeometryWrite {
        state: "done",
        metrics: Some((mesh.triangle_count(), mesh.bbox_mm())),
        error: None,
        thumb: None,
        discard_cached_render: false,
    };
    if asset.has_thumbnail {
        match cache.db.geometry_thumbnail(asset.id) {
            // Do not turn a publication with a native preview into another render.
            Ok(Some((_, origin))) if origin != "wgpu_render" => return result,
            Ok(Some((cached, _))) if cached != key => {
                // Only an already pending mesh reaches this path. Its verified
                // bytes and axes decide which render can remain associated.
                result.discard_cached_render = true;
            }
            Err(error) => {
                result.state = "failed";
                result.error = Some(error.to_string());
                return result;
            }
            _ => {}
        }
    }
    let axes = ThumbnailAxes::for_extension(&asset.ext);
    match cache.get(&key) {
        Ok(Some(image)) => result.thumb = Some(image),
        Ok(None) => match renderer.render_four_angles_with_axes(mesh, axes) {
            Ok(pixels) => match store_rgba(cache.root, key, &pixels, 4) {
                Ok(image) => result.thumb = Some(image),
                Err(err) => {
                    result.state = "failed";
                    result.error = Some(err.to_string());
                }
            },
            Err(err) => {
                result.state = if matches!(err, RenderError::NoAdapter) {
                    "skipped_no_adapter"
                } else {
                    "failed"
                };
                result.error = Some(err.to_string());
            }
        },
        Err(err) => {
            result.state = "failed";
            result.error = Some(err.to_string());
        }
    }
    result
}
