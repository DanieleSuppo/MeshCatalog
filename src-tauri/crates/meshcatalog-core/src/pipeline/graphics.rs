use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

use tokio_util::sync::CancellationToken;

use super::{
    run, FinishOutcome, IndexerProgressEvent, Inventory, Pass1Stats, PipelineSink, BATCH_SIZE,
};
use crate::{
    contracts::{IndexerBatchUpdatedEvent, IndexerPass},
    db::{
        assets::CatalogAsset,
        writer::{apply_taxonomy_batch, count_pending_taxonomy, write_geometry, GeometryWrite},
        Database,
    },
    error::IpcError,
    mesh::{is_mesh_ext, is_sliced_3mf_name, parse_mesh, MeshError, AUTOMATIC_TRIANGLE_LIMIT},
    scanner::{
        attr_guard::{CheckedReadError, EntryMetadataInspector},
        walker::WalkCoverage,
    },
    thumbs::{
        lookup_cached_image,
        renderer::{MeshThumbnailRenderer, RenderError, ThumbnailAxes},
        store_rgba,
    },
};

pub const AUTOMATIC_BYTE_LIMIT: u64 = 104_857_600;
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
    gate: Option<&'a PauseGate>,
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
        sink,
    )
}

pub(super) fn run_taxonomy(
    db: &Database,
    source_id: i64,
    control: FlowControl<'_>,
    label: &str,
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
        let Some(event) = apply_taxonomy_batch(db, source_id)? else {
            break;
        };
        processed += event.updated_model_ids.len() as u64;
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
            let mut outcome = inventory.finish(root, inspector, control, grouped)?;
            if !outcome.unavailable && control.wait() {
                inventory.previews(
                    root,
                    graphics.cache,
                    coverage,
                    inspector,
                    control,
                    &mut outcome,
                )?;
                run_geometry(
                    inventory,
                    root,
                    coverage,
                    inspector,
                    control,
                    &graphics,
                    &mut outcome,
                )?;
                if !coverage.incomplete && !cancel.is_cancelled() {
                    inventory.prune_cache(graphics.cache, &mut outcome)?;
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
    };
    let coverage = WalkCoverage::default();
    let mut outcome = FinishOutcome::default();
    inventory.previews(
        &root,
        graphics.cache,
        &coverage,
        inspector,
        control,
        &mut outcome,
    )?;
    run_geometry(
        &mut inventory,
        &root,
        &coverage,
        inspector,
        control,
        &graphics,
        &mut outcome,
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
    outcome: &mut FinishOutcome,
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
        let saved_geometry = {
            let _guard = inventory.db.lock_thumbnail_writes()?;
            compute_geometry(inventory.db, root, &asset, inspector, graphics)
                .map(|result| {
                    let saved = (result.thumb.is_some(), result.error.clone());
                    write_geometry(inventory.db, &asset, result)?;
                    Ok::<_, IpcError>(saved)
                })
                .transpose()?
        };
        let mut visible = asset.has_thumbnail;
        if let Some((new_thumb, issue)) = saved_geometry {
            geometry_written = true;
            visible |= new_thumb;
            if let Some(issue) = issue {
                inventory.report_error(root, &asset.local_path, issue, outcome);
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
            });
            saved = Instant::now();
            unreported = 0;
        }
        Ok(visible)
    };
    'scan: for mut pieces in priority.into_values() {
        pieces.sort_by_key(|a| (std::cmp::Reverse(a.size), a.id));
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
        });
    }
    if geometry_written {
        inventory.refresh_smart_folders()?;
    }
    Ok(())
}

fn compute_geometry(
    db: &Database,
    root: &Path,
    asset: &CatalogAsset,
    inspector: &impl EntryMetadataInspector,
    graphics: &GraphicsPasses<'_>,
) -> Option<GeometryWrite> {
    let mut result = GeometryWrite {
        state: "not_applicable",
        metrics: None,
        error: None,
        thumb: None,
    };
    if !is_mesh_ext(&asset.ext) || !matches!(asset.storage.as_str(), "local_resident" | "zip_entry")
    {
        return Some(result);
    }
    let sliced = is_sliced_3mf_name(&asset.ext, &asset.filename);
    if !sliced && asset.size > AUTOMATIC_BYTE_LIMIT {
        result.state = "skipped_size";
        result.error = Some("La mesh supera il limite automatico di 100 MiB.".into());
        return Some(result);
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
        Err(MeshError::Unsupported) => return Some(result),
        Err(err) => {
            result.state = if matches!(err, MeshError::TriangleLimit(_)) {
                "skipped_triangles"
            } else {
                "failed"
            };
            result.error = Some(err.to_string());
            return Some(result);
        }
    };
    result.metrics = Some((mesh.triangle_count(), mesh.bbox_mm()));
    result.state = "done";
    if asset.has_thumbnail {
        return Some(result);
    }
    let axes = ThumbnailAxes::for_extension(&asset.ext);
    let hash = blake3::Hasher::new_derive_key(match axes {
        ThumbnailAxes::YUp => "MeshCatalog wgpu v2 Y-up",
        ThumbnailAxes::ZUp => "MeshCatalog wgpu v2 Z-up",
    })
    .update(&bytes)
    .finalize();
    let key = format!("wgpu_v2:{}", hash.to_hex());
    drop(bytes);
    match lookup_cached_image(db, graphics.cache, &key) {
        Ok(Some(image)) => result.thumb = Some(image),
        Ok(None) => match graphics.renderer.render_four_angles_with_axes(&mesh, axes) {
            Ok(pixels) => match store_rgba(graphics.cache, key, &pixels, 4) {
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
    Some(result)
}
