use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use meshcatalog_core::{
    contracts::{
        IndexerBatchUpdatedEvent, IndexerCompletedEvent, IndexerErrorEvent, IndexerPass,
        IndexerProgressEvent, ScanStatusDto,
    },
    db::Database,
    error::IpcError,
    pipeline::{
        run_graphics_scan, run_pending_passes, run_pending_taxonomy, GraphicsPasses, Pass1Stats,
        PauseGate, PipelineSink, GRAPHICS_INVENTORY_LABEL, TAXONOMY_LABEL,
    },
    scanner::attr_guard::OsMetadataInspector,
    thumbs::renderer::MeshThumbnailRenderer,
};
use tokio_util::sync::CancellationToken;

const RECENT_ERROR_LIMIT: usize = 20;

#[derive(Clone)]
pub(crate) struct ScannerService(Arc<Service>);

struct Service {
    db: Arc<Database>,
    cache: PathBuf,
    renderer: Arc<dyn MeshThumbnailRenderer>,
    // Serialize source selection and removal without blocking progress/status readers on the DB.
    source_gate: Mutex<()>,
    state: Mutex<ScanState>,
    released: Condvar,
}

#[derive(Default)]
struct ScanState {
    active: BTreeMap<i64, ActiveSource>,
    recent_errors: VecDeque<IndexerErrorEvent>,
}

struct ActiveSource {
    token: Arc<CancellationToken>,
    gate: Arc<PauseGate>,
    work: SourceWork,
    running: bool,
    progress: Option<IndexerProgressEvent>,
}

#[derive(Clone, Copy)]
enum SourceWork {
    Inventory,
    Startup { taxonomy: bool, graphics: bool },
}

impl SourceWork {
    fn pass(self) -> IndexerPass {
        match self {
            Self::Inventory => IndexerPass::Inventory,
            Self::Startup { .. } => IndexerPass::Metadata,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Inventory => GRAPHICS_INVENTORY_LABEL,
            Self::Startup { taxonomy: true, .. } => TAXONOMY_LABEL,
            Self::Startup { .. } => "Passata 2/3 — Ripresa anteprime",
        }
    }
}

pub(crate) enum ScanEvent {
    Progress(IndexerProgressEvent),
    BatchUpdated(IndexerBatchUpdatedEvent),
    Error(IndexerErrorEvent),
    Completed(IndexerCompletedEvent),
}

impl ScannerService {
    pub(crate) fn new(
        db: Arc<Database>,
        cache: PathBuf,
        renderer: Arc<dyn MeshThumbnailRenderer>,
    ) -> Self {
        Self(Arc::new(Service {
            db,
            cache,
            renderer,
            source_gate: Mutex::new(()),
            state: Mutex::default(),
            released: Condvar::new(),
        }))
    }

    pub(crate) fn add(&self, path: &Path, name: Option<&str>) -> Result<i64, IpcError> {
        let _gate = self.source_gate();
        self.0.db.add_local_source(path, name)
    }

    pub(crate) fn start(
        &self,
        source_id: Option<i64>,
        emit: impl FnMut(ScanEvent) + Send + 'static,
    ) -> Result<(), IpcError> {
        use meshcatalog_core::contracts::SourceKind;

        let _gate = self.source_gate();
        let sources = self
            .0
            .db
            .list_sources()?
            .into_iter()
            .filter(|s| s.kind == SourceKind::LocalDir);
        let ids: Vec<_> = sources
            .map(|s| s.id)
            .filter(|id| source_id.is_none_or(|selected| selected == *id))
            .collect();
        if source_id.is_some() && ids.is_empty() {
            return Err(IpcError::SourceNotFound);
        }
        self.schedule(
            ids.into_iter()
                .map(|id| (id, SourceWork::Inventory))
                .collect(),
            source_id,
            emit,
        )
    }

    pub(crate) fn resume_pending_at_startup(
        &self,
        emit: impl FnMut(ScanEvent) + Send + 'static,
    ) -> Result<(), IpcError> {
        let _gate = self.source_gate();
        let mut sources = BTreeMap::<i64, (bool, bool)>::new();
        for id in self.0.db.sources_with_pending_taxonomy()? {
            sources.entry(id).or_default().0 = true;
        }
        for id in self.0.db.sources_with_pending_graphics()? {
            sources.entry(id).or_default().1 = true;
        }
        self.schedule(
            sources
                .into_iter()
                .map(|(id, (taxonomy, graphics))| (id, SourceWork::Startup { taxonomy, graphics }))
                .collect(),
            None,
            emit,
        )
    }

    fn schedule(
        &self,
        mut sources: BTreeMap<i64, SourceWork>,
        source_id: Option<i64>,
        emit: impl FnMut(ScanEvent) + Send + 'static,
    ) -> Result<(), IpcError> {
        let mut state = self.state();
        if sources.iter().any(|(id, work)| {
            matches!(work, SourceWork::Inventory) && state.active.contains_key(id)
        }) {
            return Err(IpcError::ScanAlreadyRunning);
        }
        // A manual scan can start before startup discovery; it handles its own taxonomy.
        sources.retain(|id, _| !state.active.contains_key(id));
        if sources.is_empty() {
            return Ok(());
        }
        if state.active.is_empty() {
            state.recent_errors.clear();
        }
        let mut pending = BTreeMap::new();
        for (id, work) in sources {
            let token = Arc::new(CancellationToken::new());
            pending.insert(id, token.clone());
            state.active.insert(
                id,
                ActiveSource {
                    token,
                    gate: Arc::new(PauseGate::default()),
                    work,
                    running: false,
                    progress: None,
                },
            );
        }
        drop(state);
        let job = Job {
            service: self.clone(),
            pending,
        };
        tauri::async_runtime::spawn_blocking(move || job.run(source_id, emit));
        Ok(())
    }

    pub(crate) fn cancel(&self, source_id: Option<i64>) {
        self.state().active.retain(|&id, source| {
            if source_id.is_none_or(|selected| selected == id) {
                source.token.cancel();
                source.gate.wake();
                source.running
            } else {
                true
            }
        });
    }

    pub(crate) fn set_paused(
        &self,
        source_id: Option<i64>,
        paused: bool,
    ) -> Vec<IndexerProgressEvent> {
        self.state()
            .active
            .iter_mut()
            .filter_map(|(&id, source)| {
                if source_id.is_some_and(|selected| selected != id) {
                    return None;
                }
                source.gate.set_paused(paused);
                let mut event = source
                    .progress
                    .clone()
                    .unwrap_or_else(|| IndexerProgressEvent {
                        source_id: id,
                        pass: source.work.pass(),
                        phase_label: source.work.label().into(),
                        processed: 0,
                        total: 0,
                        current_item: String::new(),
                        is_paused: None,
                    });
                event.is_paused = Some(paused);
                source.progress = Some(event.clone());
                Some(event)
            })
            .collect()
    }

    pub(crate) fn remove(&self, source_id: i64) -> Result<(), IpcError> {
        let _gate = self.source_gate();
        self.cancel(Some(source_id));
        let state = self
            .0
            .released
            .wait_while(self.state(), |state| state.active.contains_key(&source_id))
            .unwrap_or_else(PoisonError::into_inner);
        drop(state);
        self.0.db.remove_source(source_id)
    }

    pub(crate) fn status(&self) -> ScanStatusDto {
        let state = self.state();
        let current = state
            .active
            .iter()
            .find(|(_, active)| active.running)
            .or_else(|| state.active.first_key_value());
        let progress = current.and_then(|(_, active)| active.progress.as_ref());
        ScanStatusDto {
            is_running: current.is_some(),
            is_paused: current.is_some_and(|(_, source)| source.gate.is_paused()),
            active_source_id: current.map(|(&id, _)| id),
            pass: current
                .map(|(_, source)| progress.map_or_else(|| source.work.pass(), |p| p.pass)),
            phase_label: current.map(|(_, source)| {
                progress.map_or_else(|| source.work.label().into(), |p| p.phase_label.clone())
            }),
            processed: progress.map_or(0, |p| p.processed),
            total: progress.map_or(0, |p| p.total),
            current_item: progress
                .filter(|p| !p.current_item.is_empty())
                .map(|p| p.current_item.clone()),
            recent_errors: state.recent_errors.iter().cloned().collect(),
        }
    }

    fn source_gate(&self) -> MutexGuard<'_, ()> {
        self.0
            .source_gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn state(&self) -> MutexGuard<'_, ScanState> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ScanState {
    fn reservation(
        &mut self,
        id: i64,
        token: &Arc<CancellationToken>,
    ) -> Option<&mut ActiveSource> {
        // IDs can be reused after a queued source has been removed.
        self.active
            .get_mut(&id)
            .filter(|source| Arc::ptr_eq(&source.token, token))
    }

    fn release(&mut self, id: i64, token: &Arc<CancellationToken>) {
        if self.reservation(id, token).is_some() {
            self.active.remove(&id);
        }
    }
}

struct Job {
    service: ScannerService,
    pending: BTreeMap<i64, Arc<CancellationToken>>,
}

impl Job {
    fn run(mut self, source_id: Option<i64>, emit: impl FnMut(ScanEvent)) {
        let start = Instant::now();
        let mut sink = EventSink {
            service: self.service.clone(),
            emit,
            completed: IndexerCompletedEvent {
                source_id,
                cancelled: false,
                duration_ms: 0,
                models_indexed: 0,
                files_indexed: 0,
                errors_count: 0,
            },
        };
        while let Some((&id, token)) = self.pending.first_key_value() {
            let reservation = self.service.state().reservation(id, token).map(|source| {
                source.running = true;
                (source.work, source.gate.clone())
            });
            let Some((work, gate)) = reservation else {
                sink.completed.cancelled = true;
                self.pending.remove(&id);
                continue;
            };
            let service = &self.service.0;
            let graphics = GraphicsPasses {
                cache: &service.cache,
                renderer: service.renderer.as_ref(),
                gate: &gate,
            };
            let stats = match work {
                SourceWork::Startup {
                    taxonomy,
                    graphics: pending_graphics,
                } => {
                    let classified = if taxonomy {
                        run_pending_taxonomy(&service.db, id, token, &gate, &mut sink)
                    } else {
                        Ok(0)
                    };
                    classified.and_then(|count| {
                        sink.completed.models_indexed += count;
                        if pending_graphics && !token.is_cancelled() {
                            run_pending_passes(
                                &service.db,
                                id,
                                &OsMetadataInspector,
                                token,
                                &mut sink,
                                graphics,
                            )
                        } else {
                            Ok(Pass1Stats {
                                cancelled: token.is_cancelled(),
                                ..Pass1Stats::default()
                            })
                        }
                    })
                }
                SourceWork::Inventory => run_graphics_scan(
                    &service.db,
                    id,
                    &OsMetadataInspector,
                    token,
                    &mut sink,
                    graphics,
                ),
            };
            match stats {
                Ok(stats) => {
                    sink.completed.cancelled |= stats.cancelled;
                    sink.completed.models_indexed += stats.models_indexed;
                    sink.completed.files_indexed += stats.files_indexed;
                }
                Err(error) => sink.error(IndexerErrorEvent {
                    source_id: id,
                    message: error.to_string(),
                    path: None,
                    recoverable: false,
                }),
            }
            self.service.state().release(id, token);
            self.pending.remove(&id);
            self.service.0.released.notify_all();
        }
        sink.completed.duration_ms = start.elapsed().as_millis() as u64;
        (sink.emit)(ScanEvent::Completed(sink.completed));
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // Release reservations even if the background worker unwinds.
        let mut state = self.service.state();
        for (&id, token) in &self.pending {
            state.release(id, token);
        }
        self.service.0.released.notify_all();
    }
}

struct EventSink<F> {
    service: ScannerService,
    emit: F,
    completed: IndexerCompletedEvent,
}

impl<F: FnMut(ScanEvent)> PipelineSink for EventSink<F> {
    fn progress(&mut self, mut event: IndexerProgressEvent) {
        if let Some(source) = self.service.state().active.get_mut(&event.source_id) {
            event.is_paused = Some(source.gate.is_paused());
            source.progress = Some(event.clone());
        }
        (self.emit)(ScanEvent::Progress(event));
    }

    fn batch_updated(&mut self, event: IndexerBatchUpdatedEvent) {
        (self.emit)(ScanEvent::BatchUpdated(event));
    }

    fn error(&mut self, event: IndexerErrorEvent) {
        self.completed.errors_count += 1;
        {
            let mut state = self.service.state();
            if state.recent_errors.len() == RECENT_ERROR_LIMIT {
                state.recent_errors.pop_front();
            }
            state.recent_errors.push_back(event.clone());
        }
        (self.emit)(ScanEvent::Error(event));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshcatalog_core::thumbs::{initialize_cache, renderer::MockThumbnailRenderer};
    use std::{fs, sync::mpsc, time::Duration};

    fn test_service(db: &Arc<Database>, root: &Path) -> ScannerService {
        ScannerService::new(
            db.clone(),
            initialize_cache(&root.join("app")).unwrap(),
            Arc::new(MockThumbnailRenderer),
        )
    }

    #[test]
    fn startup_classifies_an_offline_placeholder_without_pending_graphics() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let db = Arc::new(Database::open(&root.join("catalog.db")).unwrap());
        let source_root = root.join("offline");
        fs::create_dir(&source_root).unwrap();
        let id = db.add_local_source(&source_root, None).unwrap();
        fs::remove_dir(&source_root).unwrap();
        let uri = format!("{}/FDM_Bracket.zip", db.list_sources().unwrap()[0].root_uri);
        db.with_writer(|c| {
            c.execute("INSERT INTO models(source_id,canonical_uri,container_kind,display_title,raw_name,primary_ext,has_cloud_placeholder,updated_at)
                VALUES (?1,?2,'zip_archive','OLD','FDM_Bracket.zip','zip',1,0)", (&id,&uri))?;
            Ok(())
        }).unwrap();
        assert!(db.sources_with_pending_graphics().unwrap().is_empty());
        let service = test_service(&db, &root);
        let (tx, rx) = mpsc::channel();
        let (continue_tx, continue_rx) = mpsc::channel();
        let observing = service.clone();
        service
            .resume_pending_at_startup(move |event| {
                let mut initial_progress = false;
                if let ScanEvent::Progress(progress) = &event {
                    let status = observing.status();
                    assert_eq!(status.active_source_id, Some(id));
                    assert_eq!(status.pass, Some(IndexerPass::Metadata));
                    assert_eq!(status.processed, progress.processed);
                    initial_progress = progress.processed == 0;
                }
                tx.send(event).unwrap();
                if initial_progress {
                    continue_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
            })
            .unwrap();
        assert!(
            matches!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), ScanEvent::Progress(event) if event.processed == 0)
        );
        service.set_paused(Some(id), true);
        assert!(service.status().is_paused);
        continue_tx.send(()).unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        service.set_paused(Some(id), false);
        let mut saw_batch = false;
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                ScanEvent::Progress(event) => assert_eq!(event.processed, 1),
                ScanEvent::BatchUpdated(event) => {
                    saw_batch = true;
                    assert_eq!(event.source_id, id);
                    assert_eq!(event.updated_model_ids.len(), 1);
                }
                ScanEvent::Error(event) => panic!("{}", event.message),
                ScanEvent::Completed(event) => {
                    assert_eq!(event.models_indexed, 1);
                    assert!(!event.cancelled);
                    break;
                }
            }
        }
        assert!(saw_batch);
        assert!(!service.status().is_running);
        db.with_reader(|c| {
            let row = c.query_row(
                "SELECT taxonomy_version,display_title,has_cloud_placeholder FROM models",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, bool>(2)?,
                    ))
                },
            )?;
            assert_eq!(
                row,
                (
                    meshcatalog_core::taxonomy::TAXONOMY_RULES_VERSION,
                    "FDM Bracket".into(),
                    true,
                )
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn scan_all_rejects_an_overlapping_run_without_reserving_other_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&tmp.path().join("catalog.db")).unwrap());
        let root = tmp.path().canonicalize().unwrap();
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(a.join("model.stl"), []).unwrap();
        fs::write(b.join("other.obj"), []).unwrap();
        let a = db.add_local_source(&a, None).unwrap();
        let b = db.add_local_source(&b, None).unwrap();
        let service = test_service(&db, &root);
        let (first_tx, first_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let mut first_progress = true;
        service
            .start(Some(a), move |event| {
                if matches!(event, ScanEvent::Progress(_)) && std::mem::take(&mut first_progress) {
                    first_tx.send(event).unwrap();
                    resume_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                } else {
                    first_tx.send(event).unwrap();
                }
            })
            .unwrap();
        assert!(matches!(
            first_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            ScanEvent::Progress(_)
        ));
        assert_eq!(service.status().active_source_id, Some(a));
        assert!(matches!(
            service.start(None, |_| {}),
            Err(IpcError::ScanAlreadyRunning)
        ));
        let (second_tx, second_rx) = mpsc::channel();
        service
            .start(Some(b), move |event| second_tx.send(event).unwrap())
            .unwrap();
        service.cancel(Some(a));
        resume_tx.send(()).unwrap();
        for (rx, id, cancelled) in [(first_rx, a, true), (second_rx, b, false)] {
            loop {
                if let ScanEvent::Completed(event) =
                    rx.recv_timeout(Duration::from_secs(5)).unwrap()
                {
                    assert_eq!(event.source_id, Some(id));
                    assert_eq!(event.cancelled, cancelled);
                    assert_eq!(event.files_indexed, u64::from(!cancelled));
                    break;
                }
            }
        }
        assert!(!service.status().is_running);
    }

    #[test]
    fn removes_queued_source_before_current_scan_finishes_and_never_claims_its_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let db = Arc::new(Database::open(&root.join("catalog.db")).unwrap());
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(b.join("mesh.stl"), b"mesh").unwrap();
        let a_id = db.add_local_source(&a, None).unwrap();
        let b_id = db.add_local_source(&b, None).unwrap();
        let service = test_service(&db, &root);
        let deadline = Duration::from_secs(5);
        let (first_tx, first_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let mut first = true;
        service
            .start(None, move |event| {
                if matches!(&event, ScanEvent::Progress(p) if p.source_id == a_id)
                    && std::mem::take(&mut first)
                {
                    first_tx.send(event).unwrap();
                    let _ = resume_rx.recv();
                } else {
                    let _ = first_tx.send(event);
                }
            })
            .unwrap();
        assert!(matches!(
            first_rx.recv_timeout(deadline).unwrap(),
            ScanEvent::Progress(_)
        ));
        let (removed_tx, removed_rx) = mpsc::channel();
        let removing = service.clone();
        let remover = std::thread::spawn(move || {
            let _ = removed_tx.send(removing.remove(b_id));
        });
        let removed = removed_rx.recv_timeout(deadline);
        if removed.is_err() {
            resume_tx.send(()).unwrap();
            remover.join().unwrap();
            panic!("removal waited for the first source");
        }
        removed.unwrap().unwrap();
        remover.join().unwrap();
        let replacement = service.add(&b, None).unwrap();
        assert_eq!(replacement, b_id); // SQLite can reuse the deleted source ID.
        let (next_tx, next_rx) = mpsc::channel();
        let (next_resume_tx, next_resume_rx) = mpsc::channel();
        let mut first = true;
        service
            .start(Some(replacement), move |event| {
                if matches!(event, ScanEvent::Progress(_)) && std::mem::take(&mut first) {
                    next_tx.send(event).unwrap();
                    let _ = next_resume_rx.recv();
                } else {
                    let _ = next_tx.send(event);
                }
            })
            .unwrap();
        assert!(matches!(
            next_rx.recv_timeout(deadline).unwrap(),
            ScanEvent::Progress(_)
        ));
        resume_tx.send(()).unwrap();
        loop {
            match first_rx.recv_timeout(deadline).unwrap() {
                ScanEvent::Completed(event) => {
                    assert!(event.cancelled);
                    break;
                }
                ScanEvent::Progress(event) => assert_eq!(event.source_id, a_id),
                ScanEvent::Error(event) => panic!("{}", event.message),
                ScanEvent::BatchUpdated(event) => assert_eq!(event.source_id, a_id),
            }
        }
        assert_eq!(service.status().active_source_id, Some(replacement));
        assert!(matches!(
            service.start(Some(replacement), |_| {}),
            Err(IpcError::ScanAlreadyRunning)
        ));
        next_resume_tx.send(()).unwrap();
        loop {
            if let ScanEvent::Completed(event) = next_rx.recv_timeout(deadline).unwrap() {
                assert!(!event.cancelled);
                assert_eq!(event.files_indexed, 1);
                break;
            }
        }
    }

    #[test]
    fn scan_all_survives_unavailable_source_and_reports_committed_inventory() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let db = Arc::new(Database::open(&root.join("catalog.db")).unwrap());
        let missing = root.join("missing");
        let resident = root.join("resident");
        fs::create_dir(&missing).unwrap();
        fs::create_dir(&resident).unwrap();
        fs::write(resident.join("model.stl"), b"solid test\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid test\n").unwrap();
        let unavailable_id = db.add_local_source(&missing, None).unwrap();
        let resident_id = db.add_local_source(&resident, None).unwrap();
        fs::remove_dir(&missing).unwrap();
        let service = test_service(&db, &root);
        let (tx, rx) = mpsc::channel();
        service
            .start(None, move |event| tx.send(event).unwrap())
            .unwrap();

        let mut saw_unavailable = false;
        let mut saw_batch = false;
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                ScanEvent::Error(event) => {
                    assert_eq!(event.source_id, unavailable_id);
                    assert!(event.recoverable);
                    saw_unavailable = true;
                }
                ScanEvent::BatchUpdated(event) => {
                    assert_eq!(event.source_id, resident_id);
                    assert_eq!(db.list_sources().unwrap()[1].file_count, 1);
                    saw_batch = true;
                }
                ScanEvent::Completed(event) => {
                    assert_eq!(event.source_id, None);
                    assert_eq!(
                        (
                            event.models_indexed,
                            event.files_indexed,
                            event.errors_count
                        ),
                        (1, 1, 1)
                    );
                    break;
                }
                ScanEvent::Progress(_) => {}
            }
        }
        assert!(saw_unavailable && saw_batch);
        let status = service.status();
        assert!(!status.is_running);
        assert_eq!(status.recent_errors.len(), 1);
        service.remove(resident_id).unwrap();
        assert!(resident.join("model.stl").is_file());
        assert_eq!(db.list_sources().unwrap().len(), 1);
    }
}
