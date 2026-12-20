//! Background indexing passes.

mod dropbox;
mod graphics;
mod preview_refresh;
pub use dropbox::{run_dropbox_pass1, run_dropbox_pass2, DROPBOX_INVENTORY_LABEL};
use graphics::FlowControl;
pub use graphics::{
    run_dropbox_pass3, run_graphics_scan, run_pending_passes, run_pending_taxonomy, GraphicsPasses,
    PauseGate, DROPBOX_GEOMETRY_LABEL, TAXONOMY_LABEL,
};
use graphics::{run_taxonomy, TWO_PASS_TAXONOMY_LABEL};
pub use preview_refresh::{run_preview_refresh, PreviewRefresh, PREVIEW_REFRESH_LABEL};

use std::{collections::BTreeSet, fs, io::Seek, path::Path, thread};

use rayon::prelude::*;
use tokio_util::sync::CancellationToken;

use crate::{
    archive::zip_reader::read_zip_directory,
    contracts::{
        IndexerBatchUpdatedEvent, IndexerErrorEvent, IndexerPass, IndexerProgressEvent,
        SourceStatus,
    },
    db::{
        writer::{
            cached_analysis, finish_scan, refresh_source_folders, scan_history, write_analysis,
            write_groups, write_inventory_batch, write_previews, FileAnalysis, ModelHistory,
        },
        Database,
    },
    error::IpcError,
    hasher::content_hash,
    scanner::{
        attr_guard::{open_resident, CheckedReadError, EntryMetadata, EntryMetadataInspector},
        grouping::{group, Grouping},
        walker::{check_source_directory, walk_inventory, InventoryEntry, WalkCoverage},
    },
    thumbs::{extractors::extract_preview, prune_orphan_cache, ThumbnailLookup},
};

const BATCH_SIZE: usize = 500;
pub const RECENT_ERROR_LIMIT: usize = 20;
pub const INVENTORY_LABEL: &str = "Passata 1/2 — Inventario cartelle";
pub const GRAPHICS_INVENTORY_LABEL: &str = "Passata 1/3 — Inventario cartelle";
const METADATA_LABEL: &str = "Passata 2/2 — Analisi ZIP e impronte";
const GRAPHICS_METADATA_LABEL: &str = "Passata 2/3 — Analisi ZIP e impronte";

pub trait PipelineSink {
    fn progress(&mut self, event: IndexerProgressEvent);
    fn batch_updated(&mut self, event: IndexerBatchUpdatedEvent);
    fn error(&mut self, event: IndexerErrorEvent);

    /// Persist before notifying listeners. Stateful sinks can serialize both updates with dismiss.
    fn notice(
        &mut self,
        event: IndexerErrorEvent,
        persist: &mut dyn FnMut() -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        persist()?;
        self.error(event);
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct Pass1Stats {
    pub models_indexed: u64,
    pub files_indexed: u64,
    pub errors_count: u64,
    pub cancelled: bool,
}

pub fn run_pass1(
    db: &Database,
    source_id: i64,
    inspector: &impl EntryMetadataInspector,
    cancel: &CancellationToken,
    sink: &mut impl PipelineSink,
) -> Result<Pass1Stats, IpcError> {
    run(
        db,
        source_id,
        inspector,
        FlowControl::unpaused(cancel),
        sink,
        false,
        |_, _, _| Ok(FinishOutcome::default()),
    )
}

pub fn run_scan(
    db: &Database,
    source_id: i64,
    inspector: &(impl EntryMetadataInspector + Sync),
    cancel: &CancellationToken,
    sink: &mut impl PipelineSink,
) -> Result<Pass1Stats, IpcError> {
    run(
        db,
        source_id,
        inspector,
        FlowControl::unpaused(cancel),
        sink,
        false,
        |inventory, root, grouped| {
            inventory.finish(root, inspector, FlowControl::unpaused(cancel), grouped)
        },
    )
}

pub fn run_scan_with_previews(
    db: &Database,
    source_id: i64,
    cache: &Path,
    inspector: &(impl EntryMetadataInspector + Sync),
    cancel: &CancellationToken,
    sink: &mut impl PipelineSink,
) -> Result<Pass1Stats, IpcError> {
    run(
        db,
        source_id,
        inspector,
        FlowControl::unpaused(cancel),
        sink,
        false,
        |inventory, root, grouped| {
            let coverage = grouped.coverage;
            let outcome =
                inventory.finish(root, inspector, FlowControl::unpaused(cancel), grouped)?;
            if !outcome.unavailable && !cancel.is_cancelled() {
                inventory.previews(
                    root,
                    cache,
                    coverage,
                    inspector,
                    FlowControl::unpaused(cancel),
                )?;
                if !coverage.incomplete && !cancel.is_cancelled() {
                    inventory.prune_cache(cache)?;
                }
            }
            Ok(outcome)
        },
    )
}

fn run<S: PipelineSink>(
    db: &Database,
    source_id: i64,
    inspector: &impl EntryMetadataInspector,
    control: FlowControl<'_>,
    sink: &mut S,
    graphics_scan: bool,
    finish: impl FnOnce(
        &mut Inventory<'_, S>,
        &Path,
        GroupedInventory<'_>,
    ) -> Result<FinishOutcome, IpcError>,
) -> Result<Pass1Stats, IpcError> {
    let root = db.local_source_root(source_id)?;
    let cancel = control.cancel;
    if !control.wait() {
        return Ok(Pass1Stats {
            cancelled: true,
            ..Pass1Stats::default()
        });
    }
    let history = scan_history(db, source_id)?;
    db.finish_source_scan(source_id, SourceStatus::Scanning, false)?;
    let mut inventory = Inventory {
        db,
        source_id,
        sink,
        entries: Vec::with_capacity(BATCH_SIZE),
        recorded: Vec::new(),
        stats: Pass1Stats::default(),
        current_item: String::new(),
        graphics_scan,
        notices: Notices::default(),
    };
    inventory.progress(0);
    let mut unavailable = false;
    let mut coverage = WalkCoverage::default();
    let mut opaque = false;
    let mut walk_failed = false;
    let result = walk_inventory(&root, inspector, cancel, |entry| {
        if !control.wait() {
            return Ok(());
        }
        match entry {
            Ok(entry) => {
                if let InventoryEntry::File { rel_path, .. } = &entry {
                    inventory.current_item.clone_from(rel_path);
                }
                match &entry {
                    InventoryEntry::Directory {
                        rel_path,
                        opaque: true,
                        ..
                    } => {
                        coverage.exclude(rel_path);
                        coverage.incomplete = true;
                        if !opaque {
                            opaque = true;
                            inventory.notices.record(db, source_id,
                                "Scansione parziale: cartelle Online-Only non enumerate; storico conservato.")?;
                        }
                    }
                    InventoryEntry::UnobservedLink { rel_path } => {
                        coverage.exclude_link(rel_path);
                        return Ok(());
                    }
                    _ => {}
                }
                inventory.entries.push(entry);
                if inventory.entries.len() == BATCH_SIZE && !cancel.is_cancelled() {
                    inventory.commit()?;
                }
            }
            Err(issue) => {
                let mut relative = issue.path.strip_prefix(&root).unwrap_or(Path::new(""));
                while relative.to_str().is_none() {
                    relative = relative.parent().unwrap_or(Path::new(""));
                }
                coverage.exclude(
                    &relative
                        .to_str()
                        .unwrap_or_default()
                        .replace(std::path::MAIN_SEPARATOR, "/"),
                );
                coverage.incomplete = true;
                walk_failed = true;
                let message = if issue.at_root {
                    unavailable = true;
                    format!("Sorgente non accessibile: {}", issue.error)
                } else {
                    issue.error.to_string()
                };
                inventory.stats.errors_count += 1;
                inventory.notices.report(db, IndexerErrorEvent {
                    source_id,
                    message,
                    path: Some(issue.path.to_string_lossy().into_owned()),
                    recoverable: true,
                    notice_id: None,
                }, inventory.sink)?;
            }
        }
        Ok(())
    })
    .and_then(|()| {
        if !unavailable && !cancel.is_cancelled() {
            if !inventory.entries.is_empty() {
                inventory.commit()?;
            }
            if !cancel.is_cancelled() {
                let recorded = std::mem::take(&mut inventory.recorded);
                let grouping = group(&recorded, &coverage, |path| {
                    history.get(path).is_some_and(|model| model.pack)
                });
                inventory.progress(inventory.stats.files_indexed);
                if !cancel.is_cancelled() {
                    inventory.sink.batch_updated(write_groups(
                        db, source_id, &grouping, &recorded, &history,
                    )?);
                    inventory.stats.models_indexed = grouping.models.len() as u64;
                }
                if !cancel.is_cancelled() {
                    let grouped = GroupedInventory {
                        recorded: &recorded,
                        grouping,
                        history: &history,
                        coverage: &coverage,
                    };
                    let outcome = finish(&mut inventory, &root, grouped)?;
                    unavailable = outcome.unavailable;
                }
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        let event = IndexerErrorEvent {
            source_id,
            message: error.to_string(),
            path: None,
            recoverable: false,
            notice_id: None,
        };
        let _ = db.finish_source_scan(source_id, SourceStatus::Error, false);
        let _ = inventory
            .notices
            .record(db, source_id, &event.notice_line());
        return Err(error);
    }
    inventory.stats.cancelled = cancel.is_cancelled();
    let status = if unavailable {
        SourceStatus::Unavailable
    } else if walk_failed {
        SourceStatus::Error
    } else {
        SourceStatus::Idle
    };
    let completed = !inventory.stats.cancelled && !unavailable && !walk_failed;
    db.finish_source_scan(source_id, status, completed)?;
    Ok(inventory.stats)
}

struct GroupedInventory<'a> {
    recorded: &'a [InventoryEntry],
    grouping: Grouping<'a>,
    history: &'a ModelHistory,
    coverage: &'a WalkCoverage,
}

#[derive(Default)]
struct FinishOutcome {
    unavailable: bool,
}

#[derive(Default)]
struct Notices {
    // SQLite keeps at most RECENT_ERROR_LIMIT rows plus the summary. Track omitted
    // keys here so repeated reports do not inflate the summary during this pass.
    omitted: BTreeSet<String>,
}

impl Notices {
    fn record(&mut self, db: &Database, source_id: i64, line: &str) -> Result<(), IpcError> {
        let (omitted, reset) =
            db.append_scan_notice(source_id, line, self.omitted.contains(line))?;
        if reset {
            self.omitted.clear();
        }
        if omitted {
            self.omitted.insert(line.to_owned());
        } else {
            self.omitted.remove(line);
        }
        Ok(())
    }

    fn report(
        &mut self,
        db: &Database,
        event: IndexerErrorEvent,
        sink: &mut impl PipelineSink,
    ) -> Result<(), IpcError> {
        let source_id = event.source_id;
        let line = event.notice_line();
        sink.notice(event, &mut || self.record(db, source_id, &line))
    }
}

#[cfg(test)]
#[test]
fn local_hard_failure_preserves_existing_notices() {
    use crate::scanner::attr_guard::OsMetadataInspector;

    struct Sink;
    impl PipelineSink for Sink {
        fn progress(&mut self, _: IndexerProgressEvent) {}
        fn batch_updated(&mut self, _: IndexerBatchUpdatedEvent) {}
        fn error(&mut self, _: IndexerErrorEvent) {}
    }

    let user = tempfile::tempdir().unwrap();
    let app = tempfile::tempdir().unwrap();
    let db = Database::open(&app.path().join("catalog.db")).unwrap();
    let id = db.add_local_source(user.path(), None).unwrap();
    db.mark_source_status(id, SourceStatus::Idle, Some("pack.zip: bad header"), false)
        .unwrap();
    let cancel = CancellationToken::new();
    let result = run(
        &db,
        id,
        &OsMetadataInspector,
        FlowControl::unpaused(&cancel),
        &mut Sink,
        false,
        |_, _, _| Err(IpcError::InternalError),
    );
    assert!(matches!(result, Err(IpcError::InternalError)));
    let source = &db.list_sources().unwrap()[0];
    assert_eq!(source.status, SourceStatus::Error);
    assert_eq!(
        source.last_error,
        Some(format!("pack.zip: bad header\n{}", IpcError::InternalError))
    );
}

#[cfg(test)]
#[test]
fn dismissed_overflow_does_not_suppress_new_identical_warnings() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("catalog.db")).unwrap();
    let source = db.add_dropbox_source("account", "/Remote", None).unwrap();
    let mut notices = Notices::default();
    for i in 0..RECENT_ERROR_LIMIT {
        notices
            .record(&db, source, &format!("file{i}: warning"))
            .unwrap();
    }
    let summary = || {
        db.list_sources()
            .unwrap()
            .remove(0)
            .last_error
            .unwrap()
            .lines()
            .last()
            .unwrap()
            .to_owned()
    };
    for line in ["omitted-a", "omitted-b", "omitted-a"] {
        notices.record(&db, source, line).unwrap();
    }
    assert_eq!(summary(), "Altri avvisi: 2");
    db.dismiss_scan_notices(Some(source), Some("Altri avvisi: 2"))
        .unwrap();
    for line in ["omitted-c", "omitted-a", "omitted-a"] {
        notices.record(&db, source, line).unwrap();
    }
    assert_eq!(summary(), "Altri avvisi: 2");
    db.dismiss_scan_notices(Some(source), None).unwrap();
    notices.record(&db, source, "omitted-a").unwrap();
    db.finish_source_scan(source, SourceStatus::Idle, true)
        .unwrap();
    assert_eq!(
        db.list_sources().unwrap()[0].last_error.as_deref(),
        Some("omitted-a")
    );
}

fn archive_member_path(container: &str, member: &str) -> String {
    format!("{container}/{member}")
}

fn archive_notice_path(asset: &crate::db::assets::CatalogAsset) -> Option<String> {
    asset
        .is_archive_entry()
        .then(|| archive_member_path(&asset.local_path, &asset.rel_path))
}

struct Inventory<'a, S> {
    db: &'a Database,
    source_id: i64,
    sink: &'a mut S,
    entries: Vec<InventoryEntry>,
    recorded: Vec<InventoryEntry>,
    stats: Pass1Stats,
    current_item: String,
    graphics_scan: bool,
    notices: Notices,
}

impl<S: PipelineSink> Inventory<'_, S> {
    fn commit(&mut self) -> Result<(), IpcError> {
        let batch = write_inventory_batch(self.db, self.source_id, &self.entries)?;
        self.stats.files_indexed += self
            .entries
            .iter()
            .filter(|entry| matches!(entry, InventoryEntry::File { .. }))
            .count() as u64;
        self.stats.models_indexed += batch.updated_model_ids.len() as u64;
        self.recorded.append(&mut self.entries);
        self.sink.batch_updated(batch);
        self.progress(0); // A streaming walk only knows the total when it finishes.
        Ok(())
    }

    fn finish(
        &mut self,
        root: &Path,
        inspector: &(impl EntryMetadataInspector + Sync),
        control: FlowControl<'_>,
        GroupedInventory {
            recorded,
            grouping,
            history,
            coverage,
        }: GroupedInventory<'_>,
    ) -> Result<FinishOutcome, IpcError> {
        let cancel = control.cancel;
        let mut outcome = FinishOutcome::default();
        let cached = cached_analysis(self.db, self.source_id)?;
        let files: Vec<_> = recorded
            .iter()
            .filter_map(|entry| match entry {
                InventoryEntry::File {
                    rel_path,
                    ext,
                    metadata,
                    ..
                } => {
                    let cached = cached.get(rel_path).copied();
                    let zip = ext == "zip";
                    let cloud = metadata.flags.is_placeholder();
                    if let Some(count) = cached.flatten() {
                        self.stats.files_indexed += count as u64;
                    }
                    if (zip && cached.flatten().is_none()) || (!cloud && cached.is_none()) {
                        Some((rel_path.as_str(), zip, metadata, cached.is_some()))
                    } else {
                        None
                    }
                }
                _ => None,
            })
            .collect();
        let total = files.len() as u64;
        let mut processed = 0;
        self.metadata_progress(processed, total, "");
        if !files.is_empty() && !cancel.is_cancelled() {
            let workers = thread::available_parallelism().map_or(1, |n| n.get().min(8));
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(workers)
                .build()
                .map_err(|_| IpcError::InternalError)?;
            let mut updates = Vec::with_capacity(BATCH_SIZE);
            let mut rows = 0;
            for chunk in files.chunks(workers) {
                if !control.wait() {
                    break;
                }
                let batch = pool.install(|| {
                    chunk
                        .par_iter()
                        .filter_map(|&(path, zip, metadata, cached)| {
                            (!cancel.is_cancelled()).then(|| {
                                analyze(root, path, zip, metadata, cached, inspector, cancel)
                            })
                        })
                        .collect::<Vec<_>>()
                });
                for (result, error) in batch {
                    if cancel.is_cancelled() {
                        break;
                    }
                    if let Some(error) = error {
                        self.report_error(
                            root.join(result.path).to_string_lossy().into_owned(),
                            error,
                        )?;
                    }
                    processed += 1;
                    self.metadata_progress(processed, total, result.path);
                    rows += 1 + result.zip.as_ref().map_or(0, Vec::len);
                    updates.push(result);
                    if rows >= BATCH_SIZE && !cancel.is_cancelled() {
                        self.flush_analysis(&mut updates)?;
                        rows = 0;
                    }
                }
            }
            if !updates.is_empty() && !cancel.is_cancelled() {
                self.flush_analysis(&mut updates)?;
            }
        }
        if !cancel.is_cancelled() {
            // Recheck availability before interpreting unobserved paths as deletions.
            if let Err(error) =
                check_source_directory(root, inspector).and_then(|()| fs::read_dir(root))
            {
                self.report_error(
                    root.to_string_lossy().into_owned(),
                    format!("Sorgente non accessibile: {error}"),
                )?;
                outcome.unavailable = true;
            } else if !cancel.is_cancelled() {
                self.sink.batch_updated(finish_scan(
                    self.db,
                    self.source_id,
                    recorded,
                    &grouping,
                    history,
                    coverage,
                )?);
                self.taxonomy(control)?;
            }
        }
        Ok(outcome)
    }

    fn previews(
        &mut self,
        root: &Path,
        cache: &Path,
        coverage: &WalkCoverage,
        inspector: &impl EntryMetadataInspector,
        control: FlowControl<'_>,
    ) -> Result<(), IpcError> {
        let assets: Vec<_> = self
            .db
            .pending_previews(self.source_id)?
            .into_iter()
            .filter(|asset| !coverage.protects_history(&asset.local_path))
            .collect();
        let total = assets.len() as u64;
        let mut assets = assets.into_iter().enumerate().peekable();
        let mut batch = Vec::with_capacity(25);
        let mut previews_written = false;
        while assets.peek().is_some() && control.wait() {
            let guard = self.db.lock_thumbnail_writes()?;
            let mut lookup = ThumbnailLookup::new(self.db, cache);
            let started = std::time::Instant::now();
            while control.ready() && batch.len() < 25 && started.elapsed().as_millis() < 250 {
                let Some((i, asset)) = assets.next() else {
                    break;
                };
                let preview = extract_preview(&mut lookup, root, &asset, inspector);
                if let Err(CheckedReadError::Other(err)) = &preview {
                    let path = archive_notice_path(&asset).unwrap_or_else(|| {
                        root.join(&asset.local_path).to_string_lossy().into_owned()
                    });
                    self.report_error(path, err.to_string())?;
                }
                self.sink.progress(IndexerProgressEvent {
                    source_id: self.source_id,
                    pass: IndexerPass::Metadata,
                    phase_label: "Passata 2/3 — Estrazione anteprime".to_owned(),
                    processed: i as u64 + 1,
                    total,
                    current_item: asset.rel_path.clone(),
                    is_paused: None,
                });
                // Only Pass 1 can refresh stale catalog metadata.
                if !matches!(preview, Err(CheckedReadError::StaleMetadata)) {
                    batch.push((asset, preview.map_err(IpcError::from)));
                }
            }
            let committed = if batch.is_empty() {
                Ok(Vec::new())
            } else {
                previews_written = true;
                let events = write_previews(self.db, self.source_id, &batch);
                batch.clear();
                events
            };
            drop(guard);
            for event in lookup.events {
                self.sink.batch_updated(event);
            }
            for event in committed? {
                self.sink.batch_updated(event);
            }
        }
        if previews_written {
            self.refresh_smart_folders()?;
        }
        // Preview extraction can add the first plate metadata for a resident 3MF.
        self.taxonomy(control)
    }

    fn refresh_smart_folders(&mut self) -> Result<(), IpcError> {
        // Fold the source once after the pass's batches, not once per asset or per card.
        let folders = refresh_source_folders(self.db, self.source_id)?;
        self.sink.batch_updated(IndexerBatchUpdatedEvent {
            source_id: self.source_id,
            updated_model_ids: Vec::new(),
            updated_folder_ids: folders,
            preview_only: false,
        });
        Ok(())
    }

    fn taxonomy(&mut self, control: FlowControl<'_>) -> Result<(), IpcError> {
        let label = if self.graphics_scan {
            TAXONOMY_LABEL
        } else {
            TWO_PASS_TAXONOMY_LABEL
        };
        run_taxonomy(self.db, self.source_id, control, label, true, self.sink)?;
        Ok(())
    }

    fn flush_analysis(&mut self, updates: &mut Vec<FileAnalysis<'_>>) -> Result<(), IpcError> {
        let event = write_analysis(self.db, self.source_id, updates)?;
        self.stats.files_indexed += updates
            .iter()
            .filter_map(|result| result.zip.as_ref())
            .map(|entries| entries.len() as u64)
            .sum::<u64>();
        updates.clear();
        if !event.updated_model_ids.is_empty() {
            self.sink.batch_updated(event);
        }
        Ok(())
    }

    fn prune_cache(&mut self, cache: &Path) -> Result<(), IpcError> {
        let mut result = Ok(());
        prune_orphan_cache(self.db, cache, |relative, error| {
            if result.is_ok() {
                result = self.report_error(
                    cache.join(relative).to_string_lossy().into_owned(),
                    format!("Impossibile rimuovere la miniatura dalla cache: {error}"),
                );
            }
        })?;
        result
    }

    fn report_error(&mut self, path: String, message: String) -> Result<(), IpcError> {
        self.stats.errors_count += 1;
        self.notices.report(
            self.db,
            IndexerErrorEvent {
                source_id: self.source_id,
                message,
                path: Some(path),
                recoverable: true,
                notice_id: None,
            },
            self.sink,
        )
    }

    fn metadata_progress(&mut self, processed: u64, total: u64, path: &str) {
        self.sink.progress(IndexerProgressEvent {
            source_id: self.source_id,
            pass: IndexerPass::Metadata,
            phase_label: if self.graphics_scan {
                GRAPHICS_METADATA_LABEL
            } else {
                METADATA_LABEL
            }
            .to_owned(),
            processed,
            total,
            current_item: path.to_owned(),
            is_paused: None,
        });
    }

    fn progress(&mut self, total: u64) {
        self.sink.progress(IndexerProgressEvent {
            source_id: self.source_id,
            pass: IndexerPass::Inventory,
            phase_label: if self.graphics_scan {
                GRAPHICS_INVENTORY_LABEL
            } else {
                INVENTORY_LABEL
            }
            .to_owned(),
            processed: self.stats.files_indexed,
            total,
            current_item: self.current_item.clone(),
            is_paused: None,
        });
    }
}

fn analyze<'a>(
    root: &Path,
    path: &'a str,
    zip: bool,
    metadata: &EntryMetadata,
    cached: bool,
    inspector: &impl EntryMetadataInspector,
    cancel: &CancellationToken,
) -> (FileAnalysis<'a>, Option<String>) {
    let mut result = FileAnalysis {
        path,
        hash: None,
        zip: None,
        complete: false,
    };
    if metadata.flags.is_placeholder() {
        result.zip = zip.then(Vec::new);
        return (result, None);
    }
    let analysis = (|| -> Result<(), Box<dyn std::error::Error>> {
        let mut file = open_resident(&root.join(path), metadata, inspector)?;
        if !cached {
            result.hash = Some(content_hash(&mut file, cancel)?);
        }
        if zip {
            file.rewind()?;
            match read_zip_directory(file) {
                Ok(entries) => result.zip = Some(entries),
                Err(error) => {
                    result.zip = Some(Vec::new());
                    return Err(error.into());
                }
            }
        }
        result.complete = true;
        Ok(())
    })();
    let error = analysis.err().map(|error| {
        if zip {
            format!("Archivio ZIP non leggibile: {error}")
        } else {
            format!("Impronta non calcolata: {error}")
        }
    });
    (result, error)
}
