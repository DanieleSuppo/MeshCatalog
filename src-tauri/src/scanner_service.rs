use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    time::Instant,
};

use meshcatalog_core::{
    config::{ConfigStore, IndexerSettings},
    contracts::{
        DropboxAccountStatusDto, DropboxConnectResultDto, DropboxRemoteFolderDto,
        IndexerBatchUpdatedEvent, IndexerCompletedEvent, IndexerErrorEvent, IndexerPass,
        IndexerProgressEvent, IndexerSettingsDto, ScanStatusDto, SourceKind,
    },
    db::Database,
    dropbox::{account::DropboxConnector, oauth},
    error::IpcError,
    pipeline::{
        run_dropbox_pass1, run_dropbox_pass2, run_dropbox_pass3, run_graphics_scan,
        run_pending_passes, run_pending_taxonomy, run_preview_refresh, GraphicsPasses, Pass1Stats,
        PauseGate, PipelineSink, PreviewRefresh, DROPBOX_GEOMETRY_LABEL, DROPBOX_INVENTORY_LABEL,
        GRAPHICS_INVENTORY_LABEL, PREVIEW_REFRESH_LABEL, RECENT_ERROR_LIMIT, TAXONOMY_LABEL,
    },
    scanner::attr_guard::OsMetadataInspector,
    thumbs::{renderer::MeshThumbnailRenderer, ThumbnailId},
};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(crate) struct ScannerService(Arc<Service>);

struct Service {
    db: Arc<Database>,
    cache: PathBuf,
    renderer: Arc<dyn MeshThumbnailRenderer>,
    dropbox: Option<DropboxConnector>,
    config: ConfigStore,
    cloud_render_enabled: AtomicBool,
    oauth: Mutex<Option<CancellationToken>>,
    // Serialize source selection and removal without blocking progress/status readers on the DB.
    source_gate: Mutex<()>,
    state: Mutex<ScanState>,
    released: Condvar,
}

#[derive(Default)]
struct ScanState {
    active: BTreeMap<i64, ActiveSource>,
    recent_errors: VecDeque<IndexerErrorEvent>,
    last_notice_id: u64,
}

struct ActiveSource {
    token: Arc<CancellationToken>,
    gate: Arc<PauseGate>,
    work: SourceWork,
    cloud_render_requested: bool,
    previews: PreviewRequest,
    checking: BTreeSet<ThumbnailId>,
    running: bool,
    progress: Option<IndexerProgressEvent>,
}

#[derive(Default)]
struct PreviewRequest {
    all: bool,
    suspects: BTreeSet<ThumbnailId>,
}

impl PreviewRequest {
    fn pending(&self) -> bool {
        self.all || !self.suspects.is_empty()
    }

    fn merge(&mut self, incoming: &Self, checking: &BTreeSet<ThumbnailId>) {
        self.all |= incoming.all;
        if self.all {
            self.suspects.clear();
        } else {
            self.suspects
                .extend(incoming.suspects.difference(checking).copied());
        }
    }
}

#[derive(Clone, Copy)]
enum SourceWork {
    Inventory,
    Dropbox,
    DropboxRender,
    Preview,
    Startup {
        taxonomy: bool,
        graphics: bool,
        cloud_render: bool,
    },
}

impl SourceWork {
    fn pass(self) -> IndexerPass {
        match self {
            Self::Inventory | Self::Dropbox => IndexerPass::Inventory,
            Self::DropboxRender => IndexerPass::Geometry,
            Self::Startup { .. } | Self::Preview => IndexerPass::Metadata,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Inventory => GRAPHICS_INVENTORY_LABEL,
            Self::Dropbox => DROPBOX_INVENTORY_LABEL,
            Self::DropboxRender => DROPBOX_GEOMETRY_LABEL,
            Self::Preview => PREVIEW_REFRESH_LABEL,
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
        dropbox: Option<DropboxConnector>,
        config: ConfigStore,
    ) -> Self {
        let cloud_render_enabled = AtomicBool::new(config.load().render_cloud_stl_in_ram);
        Self(Arc::new(Service {
            db,
            cache,
            renderer,
            dropbox,
            config,
            cloud_render_enabled,
            oauth: Mutex::default(),
            source_gate: Mutex::new(()),
            state: Mutex::default(),
            released: Condvar::new(),
        }))
    }

    pub(crate) fn settings(&self) -> IndexerSettingsDto {
        IndexerSettingsDto {
            render_cloud_stl_in_ram: self.0.cloud_render_enabled.load(Ordering::Acquire),
        }
    }

    pub(crate) fn set_cloud_ram_render_enabled(
        &self,
        enabled: bool,
        emit: impl FnMut(ScanEvent) + Send + 'static,
    ) -> Result<IndexerSettingsDto, IpcError> {
        let _gate = self.source_gate();
        let mut state = self.state();
        let sources = if enabled && self.0.dropbox.is_some() {
            self.0.db.sources_with_pending_cloud_render()?
        } else {
            Vec::new()
        };
        self.0
            .config
            .save(IndexerSettings {
                render_cloud_stl_in_ram: enabled,
            })
            .map_err(|_| IpcError::InternalError)?;
        let was_enabled = self.0.cloud_render_enabled.swap(enabled, Ordering::AcqRel);
        if enabled && !was_enabled {
            // A scan may already have passed its last toggle check but still own the source.
            for (&id, active) in &mut state.active {
                if matches!(active.work, SourceWork::Dropbox | SourceWork::DropboxRender)
                    || (matches!(
                        active.work,
                        SourceWork::Startup { .. } | SourceWork::Preview
                    ) && sources.contains(&id))
                {
                    active.cloud_render_requested = true;
                }
            }
        }
        drop(state);
        if enabled {
            self.schedule(
                sources
                    .into_iter()
                    .map(|id| (id, SourceWork::DropboxRender))
                    .collect(),
                None,
                emit,
            )?;
        }
        Ok(self.settings())
    }

    pub(crate) fn add(&self, path: &Path, name: Option<&str>) -> Result<i64, IpcError> {
        let _gate = self.source_gate();
        self.0.db.add_local_source(path, name)
    }

    fn dropbox(&self) -> Result<&DropboxConnector, IpcError> {
        self.dropbox_connector().ok_or(IpcError::DropboxAuthFailed)
    }

    pub(crate) fn dropbox_connector(&self) -> Option<&DropboxConnector> {
        self.0.dropbox.as_ref()
    }

    pub(crate) fn dropbox_status(&self) -> Result<DropboxAccountStatusDto, IpcError> {
        if let Some(connector) = &self.0.dropbox {
            connector.status(&self.0.db)
        } else {
            let account_id = self.0.db.dropbox_account_id()?;
            Ok(DropboxAccountStatusDto {
                connected: false,
                needs_reauth: account_id.is_some(),
                account_id,
                account_email: None,
            })
        }
    }

    pub(crate) fn connect_dropbox(
        &self,
        cancel: CancellationToken,
    ) -> Result<DropboxConnectResultDto, IpcError> {
        let connector = self.dropbox()?;
        let client_id = oauth::client_id()?;
        let reservation = {
            let _gate = self.source_gate();
            let mut active = self.0.oauth.lock().map_err(|_| IpcError::InternalError)?;
            if active.is_some() {
                return Err(IpcError::DropboxAuthFailed);
            }
            *active = Some(cancel.clone());
            OAuthReservation(&self.0.oauth)
        };
        let session = oauth::authorize(connector.client(), &client_id, &cancel, |url| {
            open::that_detached(url.as_str()).map_err(|_| IpcError::DropboxAuthFailed)
        })?;
        let _gate = self.source_gate();
        if cancel.is_cancelled() {
            return Err(IpcError::DropboxAuthFailed);
        }
        connector.save_authorization(&self.0.db, &session)?;
        drop(reservation);
        Ok(DropboxConnectResultDto {
            account_email: session.account_email,
        })
    }

    pub(crate) fn disconnect_dropbox(&self) -> Result<(), IpcError> {
        let _gate = self.source_gate();
        self.cancel_oauth();
        let ids: Vec<_> = self
            .state()
            .active
            .iter()
            .filter_map(|(&id, source)| {
                (source.cloud_render_requested
                    || matches!(
                        source.work,
                        SourceWork::Dropbox
                            | SourceWork::DropboxRender
                            | SourceWork::Startup {
                                cloud_render: true,
                                ..
                            }
                    ))
                .then_some(id)
            })
            .collect();
        for id in &ids {
            self.cancel(Some(*id));
        }
        let state = self
            .0
            .released
            .wait_while(self.state(), |state| {
                ids.iter().any(|id| state.active.contains_key(id))
            })
            .unwrap_or_else(PoisonError::into_inner);
        drop(state);
        self.dropbox()?.disconnect(&self.0.db)
    }

    fn cancel_oauth(&self) {
        if let Some(token) = self
            .0
            .oauth
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            token.cancel();
        }
    }

    pub(crate) fn browse_dropbox(
        &self,
        parent: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<DropboxRemoteFolderDto>, IpcError> {
        self.dropbox()?.browse(parent, cancel)
    }

    pub(crate) fn add_dropbox(&self, path: &str, name: Option<&str>) -> Result<i64, IpcError> {
        let _gate = self.source_gate();
        self.dropbox()?.add_source(&self.0.db, path, name)
    }

    pub(crate) fn start(
        &self,
        source_id: Option<i64>,
        emit: impl FnMut(ScanEvent) + Send + 'static,
    ) -> Result<(), IpcError> {
        let _gate = self.source_gate();
        let sources: BTreeMap<_, _> = self
            .0
            .db
            .list_sources()?
            .into_iter()
            .filter(|s| source_id.is_none_or(|selected| selected == s.id))
            .map(|s| {
                (
                    s.id,
                    match s.kind {
                        SourceKind::LocalDir => SourceWork::Inventory,
                        SourceKind::Dropbox => SourceWork::Dropbox,
                    },
                )
            })
            .collect();
        if source_id.is_some() && sources.is_empty() {
            return Err(IpcError::SourceNotFound);
        }
        self.schedule(sources, source_id, emit)
    }

    pub(crate) fn resume_pending_at_startup(
        &self,
        emit: impl FnMut(ScanEvent) + Send + 'static,
    ) -> Result<(), IpcError> {
        let _gate = self.source_gate();
        // Taxonomy only reads SQLite, including for disconnected Dropbox sources.
        let mut sources = BTreeMap::<i64, (bool, bool, bool)>::new();
        for source in self.0.db.list_sources()? {
            sources.entry(source.id).or_default();
        }
        for id in self.0.db.sources_with_pending_taxonomy()? {
            sources.entry(id).or_default().0 = true;
        }
        for id in self.0.db.sources_with_pending_graphics()? {
            sources.entry(id).or_default().1 = true;
        }
        if self.0.dropbox.is_some() && self.settings().render_cloud_stl_in_ram {
            for id in self.0.db.sources_with_pending_cloud_render()? {
                sources.entry(id).or_default().2 = true;
            }
        }
        let work = sources
            .into_iter()
            .map(|(id, (taxonomy, graphics, cloud_render))| {
                let work = if cloud_render && !taxonomy {
                    SourceWork::DropboxRender
                } else if !taxonomy && !graphics {
                    SourceWork::Preview
                } else {
                    SourceWork::Startup {
                        taxonomy,
                        graphics,
                        cloud_render,
                    }
                };
                (id, work)
            })
            .collect();
        self.schedule_with_previews(
            work,
            None,
            PreviewRequest {
                all: true,
                ..PreviewRequest::default()
            },
            emit,
        )
    }

    pub(crate) fn request_preview_check(
        &self,
        id: ThumbnailId,
        emit: impl FnMut(ScanEvent) + Send + 'static,
    ) -> Result<(), IpcError> {
        let _gate = self.source_gate();
        let sources = self
            .0
            .db
            .preview_sources_for_thumbnail(id)?
            .into_iter()
            .map(|id| (id, SourceWork::Preview))
            .collect();
        self.schedule_with_previews(
            sources,
            None,
            PreviewRequest {
                all: false,
                suspects: BTreeSet::from([id]),
            },
            emit,
        )
    }

    fn schedule(
        &self,
        sources: BTreeMap<i64, SourceWork>,
        source_id: Option<i64>,
        emit: impl FnMut(ScanEvent) + Send + 'static,
    ) -> Result<(), IpcError> {
        self.schedule_with_previews(sources, source_id, PreviewRequest::default(), emit)
    }

    fn schedule_with_previews(
        &self,
        mut sources: BTreeMap<i64, SourceWork>,
        source_id: Option<i64>,
        preview: PreviewRequest,
        emit: impl FnMut(ScanEvent) + Send + 'static,
    ) -> Result<(), IpcError> {
        let mut state = self.state();
        if sources.iter().any(|(id, work)| {
            matches!(work, SourceWork::Inventory | SourceWork::Dropbox)
                && state.active.contains_key(id)
        }) {
            return Err(IpcError::ScanAlreadyRunning);
        }
        // A manual scan handles its own taxonomy. Cache work still gets the
        // same source slot after that scan, without creating a second writer.
        sources.retain(|id, _| match state.active.get_mut(id) {
            Some(active) => {
                active.previews.merge(&preview, &active.checking);
                false
            }
            None => true,
        });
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
            let mut previews = PreviewRequest::default();
            let checking = BTreeSet::new();
            previews.merge(&preview, &checking);
            state.active.insert(
                id,
                ActiveSource {
                    token,
                    gate: Arc::new(PauseGate::default()),
                    work,
                    cloud_render_requested: false,
                    previews,
                    checking,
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
        if let Some(connector) = &self.0.dropbox {
            if connector.remove_source(&self.0.db, source_id)? {
                self.cancel_oauth();
            }
        } else {
            self.0.db.remove_source(source_id)?;
        }
        // SQLite can reuse the deleted source's ID.
        self.state().dismiss_notices(Some(source_id), None);
        Ok(())
    }

    pub(crate) fn dismiss_scan_notices(
        &self,
        source_id: Option<i64>,
        message: Option<&str>,
    ) -> Result<(), IpcError> {
        let _gate = self.source_gate();
        let mut state = self.state();
        self.0.db.dismiss_scan_notices(source_id, message)?;
        state.dismiss_notices(source_id, message);
        Ok(())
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
            last_notice_id: state.last_notice_id,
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

struct OAuthReservation<'a>(&'a Mutex<Option<CancellationToken>>);

impl Drop for OAuthReservation<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

impl ScanState {
    fn dismiss_notices(&mut self, source_id: Option<i64>, message: Option<&str>) {
        self.recent_errors.retain(|event| {
            !source_id.is_none_or(|id| id == event.source_id)
                || !message.is_none_or(|message| message == event.notice_line())
        });
    }

    fn record_error(&mut self, event: &mut IndexerErrorEvent) {
        self.last_notice_id += 1;
        event.notice_id = Some(self.last_notice_id);
        if self.recent_errors.len() == RECENT_ERROR_LIMIT {
            self.recent_errors.pop_front();
        }
        self.recent_errors.push_back(event.clone());
    }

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
            taxonomy_progress: None,
        };
        while let Some((&id, token)) = self.pending.first_key_value() {
            let reservation = self.service.state().reservation(id, token).map(|source| {
                source.running = true;
                if !matches!(
                    source.work,
                    SourceWork::Startup { .. } | SourceWork::Preview
                ) {
                    source.cloud_render_requested = false;
                }
                let previews = std::mem::take(&mut source.previews);
                source.checking.clone_from(&previews.suspects);
                (source.work, source.gate.clone(), previews)
            });
            let Some((work, gate, previews)) = reservation else {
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
            if previews.pending() {
                let ids: Vec<_> = previews.suspects.into_iter().collect();
                if let Err(error) = run_preview_refresh(
                    &service.db,
                    id,
                    PreviewRefresh {
                        cache: &service.cache,
                        inspector: &OsMetadataInspector,
                        cancel: token,
                        gate: &gate,
                        only: (!previews.all).then_some(ids.as_slice()),
                    },
                    &mut sink,
                ) {
                    sink.error(IndexerErrorEvent {
                        source_id: id,
                        message: error.to_string(),
                        path: None,
                        recoverable: true,
                        notice_id: None,
                    });
                }
            }
            let stats = match work {
                SourceWork::Preview => Ok(Pass1Stats {
                    cancelled: token.is_cancelled(),
                    ..Pass1Stats::default()
                }),
                SourceWork::Startup {
                    taxonomy,
                    graphics: pending_graphics,
                    cloud_render,
                } => {
                    let classified = if taxonomy {
                        sink.taxonomy_progress = Some((0, 0));
                        let classified =
                            run_pending_taxonomy(&service.db, id, token, &gate, &mut sink);
                        let (units, models) = sink.taxonomy_progress.take().unwrap_or_default();
                        sink.completed.models_indexed += models;
                        sink.completed.files_indexed += units - models;
                        classified.map(|_| ())
                    } else {
                        Ok(())
                    };
                    classified.and_then(|()| {
                        if pending_graphics && !token.is_cancelled() {
                            return run_pending_passes(
                                &service.db,
                                id,
                                &OsMetadataInspector,
                                token,
                                &mut sink,
                                graphics,
                            );
                        }
                        if cloud_render
                            && !token.is_cancelled()
                            && service.cloud_render_enabled.load(Ordering::Acquire)
                        {
                            run_dropbox_pass3(
                                &service.db,
                                id,
                                self.service.dropbox()?,
                                token,
                                &mut sink,
                                graphics,
                                &service.cloud_render_enabled,
                            )?;
                        }
                        Ok(Pass1Stats {
                            cancelled: token.is_cancelled(),
                            ..Pass1Stats::default()
                        })
                    })
                }
                SourceWork::Dropbox => self.service.dropbox().and_then(|connector| {
                    let mut stats =
                        run_dropbox_pass1(&service.db, id, connector, token, &gate, &mut sink)?;
                    if !stats.cancelled && stats.errors_count == 0 {
                        run_dropbox_pass2(
                            &service.db,
                            id,
                            connector,
                            &service.cache,
                            token,
                            &gate,
                            &mut sink,
                        )?;
                        run_dropbox_pass3(
                            &service.db,
                            id,
                            connector,
                            token,
                            &mut sink,
                            graphics,
                            &service.cloud_render_enabled,
                        )?;
                        stats.cancelled = token.is_cancelled();
                    }
                    Ok(stats)
                }),
                SourceWork::DropboxRender => self.service.dropbox().and_then(|connector| {
                    run_dropbox_pass3(
                        &service.db,
                        id,
                        connector,
                        token,
                        &mut sink,
                        graphics,
                        &service.cloud_render_enabled,
                    )?;
                    Ok(Pass1Stats {
                        cancelled: token.is_cancelled(),
                        ..Pass1Stats::default()
                    })
                }),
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
                    notice_id: None,
                }),
            }
            {
                let mut state = self.service.state();
                if let Some(active) = state.reservation(id, token) {
                    active.checking.clear();
                    if active.previews.pending() && !token.is_cancelled() {
                        active.work = SourceWork::Preview;
                        continue;
                    }
                    if active.cloud_render_requested
                        && !token.is_cancelled()
                        && service.cloud_render_enabled.load(Ordering::Acquire)
                    {
                        active.work = SourceWork::DropboxRender;
                        continue;
                    }
                }
                state.release(id, token);
            }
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
    // Committed semantic units and actual model IDs, independent of inventory counts.
    taxonomy_progress: Option<(u64, u64)>,
}

impl<F: FnMut(ScanEvent)> PipelineSink for EventSink<F> {
    fn progress(&mut self, mut event: IndexerProgressEvent) {
        if let Some((units, _)) = &mut self.taxonomy_progress {
            *units = event.processed;
        }
        if let Some(source) = self.service.state().active.get_mut(&event.source_id) {
            event.is_paused = Some(source.gate.is_paused());
            source.progress = Some(event.clone());
        }
        (self.emit)(ScanEvent::Progress(event));
    }

    fn batch_updated(&mut self, event: IndexerBatchUpdatedEvent) {
        if let Some((_, models)) = &mut self.taxonomy_progress {
            *models += event.updated_model_ids.len() as u64;
        }
        (self.emit)(ScanEvent::BatchUpdated(event));
    }

    fn error(&mut self, mut event: IndexerErrorEvent) {
        self.service.state().record_error(&mut event);
        self.completed.errors_count += 1;
        (self.emit)(ScanEvent::Error(event));
    }

    fn notice(
        &mut self,
        mut event: IndexerErrorEvent,
        persist: &mut dyn FnMut() -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        {
            // Same lock order as dismiss: ScanState, then SQLite. Never hold
            // either during an emit; the consumer can read ScanState again.
            let mut state = self.service.state();
            persist()?;
            state.record_error(&mut event);
        }
        self.completed.errors_count += 1;
        (self.emit)(ScanEvent::Error(event));
        Ok(())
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
            None,
            ConfigStore::new(root),
        )
    }

    #[test]
    fn cache_suspects_coalesce_without_requeuing_ids_already_under_check() {
        let first = "1".parse().unwrap();
        let second = "2".parse().unwrap();
        let requested = PreviewRequest {
            all: false,
            suspects: BTreeSet::from([first, second]),
        };
        let checking = BTreeSet::from([first]);
        let mut pending = PreviewRequest::default();
        pending.merge(&requested, &checking);
        pending.merge(&requested, &checking);
        assert_eq!(pending.suspects, BTreeSet::from([second]));
        pending.merge(
            &PreviewRequest {
                all: true,
                ..PreviewRequest::default()
            },
            &checking,
        );
        pending.merge(&requested, &checking);
        assert!(pending.pending() && pending.all && pending.suspects.is_empty());
    }

    #[test]
    fn thumbnail_protocol_failure_schedules_only_known_ids_and_deduplicates_an_active_check() {
        use crate::thumbnail_protocol::{read_and_confirm, ThumbnailCache};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let db = Arc::new(Database::open(&root.join("catalog.db")).unwrap());
        let source = db.add_local_source(&root, None).unwrap();
        let service = test_service(&db, &root);
        let cache = ThumbnailCache::new(db.clone(), service.0.cache.clone());
        db.with_writer(|c| {
            let missing = meshcatalog_core::thumbs::thumbnail_relative_path(b"missing");
            c.execute("INSERT INTO thumbnails VALUES(42,'missing',?1,'creator_image',1,256,256,0)", [missing])?;
            c.execute("INSERT INTO files(source_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id)
                VALUES(?1,'fixture://known','known.png','known.png','png','local_resident',1,42)", [source])?;
            Ok(())
        }).unwrap();
        let known = "42".parse().unwrap();
        let unknown = "999".parse().unwrap();
        assert!(read_and_confirm(&cache, unknown, |id| service
            .request_preview_check(id, |_| panic!("unknown ID enqueued work"))
            .unwrap())
        .is_err());
        assert!(service.state().active.is_empty());
        let (tx, rx) = mpsc::channel();
        db.with_writer(|_| {
            // Hold the writer across both protocol faults. The real worker can
            // start but cannot confirm the fault before the duplicate arrives.
            assert!(read_and_confirm(&cache, known, |id| service
                .request_preview_check(id, move |event| tx.send(event).unwrap())
                .unwrap())
            .is_err());
            let deadline = Instant::now() + Duration::from_secs(5);
            while !service
                .state()
                .active
                .get(&source)
                .is_some_and(|active| active.checking.contains(&known))
            {
                assert!(Instant::now() < deadline, "protocol did not start a check");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(read_and_confirm(&cache, known, |id| service
                .request_preview_check(id, |_| panic!("duplicate job"))
                .unwrap())
            .is_err());
            let state = service.state();
            assert_eq!(state.active.len(), 1);
            assert!(!state.active[&source].previews.pending());
            Ok(())
        })
        .unwrap();
        let mut batches = 0;
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                ScanEvent::BatchUpdated(event) => {
                    assert!(event.preview_only && event.source_id == source);
                    batches += 1;
                }
                ScanEvent::Error(error) => panic!("{error:?}"),
                ScanEvent::Completed(_) => break,
                ScanEvent::Progress(_) => (),
            }
        }
        assert_eq!(batches, 1);
        assert!(service.state().active.is_empty());
        assert!(db.preview_sources_for_thumbnail(known).unwrap().is_empty());
    }

    #[test]
    fn dismiss_clears_live_and_persisted_notices_without_hiding_a_new_identical_event() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let db = Arc::new(Database::open(&root.join("catalog.db")).unwrap());
        let source = db.add_local_source(&root, None).unwrap();
        let service = test_service(&db, &root);
        let mut sink = EventSink {
            service: service.clone(),
            emit: |_| (),
            completed: IndexerCompletedEvent {
                source_id: Some(source),
                cancelled: false,
                duration_ms: 0,
                models_indexed: 0,
                files_indexed: 0,
                errors_count: 0,
            },
            taxonomy_progress: None,
        };
        let event: IndexerErrorEvent = serde_json::from_value(serde_json::json!({
            "sourceId": source, "message": "bad%\nmesh", "path": "box.zip/part.stl", "recoverable": true
        })).unwrap();
        let selector = event.notice_line();
        assert_eq!(selector, "box.zip/part.stl: bad%25%0Amesh");
        let mut persist = || {
            db.mark_source_status(
                source,
                meshcatalog_core::contracts::SourceStatus::Idle,
                Some(&selector),
                false,
            )
        };
        sink.notice(event.clone(), &mut persist).unwrap();
        let before = service.status();
        service
            .dismiss_scan_notices(Some(source), Some(&event.message))
            .unwrap();
        assert_eq!(service.status().recent_errors.len(), 1);
        service
            .dismiss_scan_notices(Some(source), Some(&selector))
            .unwrap();
        let cleared = service.status();
        assert!(cleared.recent_errors.is_empty());
        assert_eq!(cleared.last_notice_id, before.last_notice_id);
        assert_eq!(db.list_sources().unwrap()[0].last_error, None);
        sink.notice(event, &mut persist).unwrap();
        let after = service.status();
        assert!(after.last_notice_id > cleared.last_notice_id);
        assert_eq!(after.recent_errors[0].notice_id, Some(after.last_notice_id));
        assert_eq!(after.recent_errors[0].notice_line(), selector);
        assert_eq!(
            db.list_sources().unwrap()[0].last_error.as_deref(),
            Some(selector.as_str())
        );
    }

    #[test]
    fn enabling_persists_and_queues_only_pass3_for_an_indexed_dropbox_source() {
        use meshcatalog_core::dropbox::{
            reqwest_client::ReqwestDropboxClient, secret_store::InMemorySecretStore,
        };
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let db = Arc::new(Database::open(&root.join("catalog.db")).unwrap());
        let id = db.add_dropbox_source("dbid:test", "/Remote", None).unwrap();
        db.with_writer(|c| {
            c.execute("UPDATE sources SET cursor_token='synced' WHERE id=?1", [id])?;
            c.execute("INSERT INTO models(id,source_id,canonical_uri,container_kind,display_title,raw_name,updated_at) VALUES (10,?1,'dropbox:///Remote/large.stl','single_file','Large','large.stl',0)", [id])?;
            c.execute("INSERT INTO files(model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,dropbox_rev,geometry_state,preview_state) VALUES (10,?1,'dropbox:///Remote/large.stl','large.stl','large.stl','stl','dropbox_remote',104857601,'rev','pending','not_applicable')", [id])?;
            Ok(())
        }).unwrap();
        let service = ScannerService::new(
            db.clone(),
            initialize_cache(&root).unwrap(),
            Arc::new(MockThumbnailRenderer),
            Some(DropboxConnector::new(
                Arc::new(ReqwestDropboxClient::new(None).unwrap()),
                Arc::new(InMemorySecretStore::default()),
            )),
            ConfigStore::new(&root),
        );
        assert!(!service.settings().render_cloud_stl_in_ram);
        let (tx, rx) = mpsc::channel();
        assert!(
            service
                .set_cloud_ram_render_enabled(true, move |event| tx.send(event).unwrap())
                .unwrap()
                .render_cloud_stl_in_ram
        );
        let mut saw_geometry = false;
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                ScanEvent::Progress(event) => {
                    assert_eq!(event.pass, IndexerPass::Geometry);
                    saw_geometry = true;
                }
                ScanEvent::Error(event) => panic!("{}", event.message),
                ScanEvent::Completed(_) => break,
                ScanEvent::BatchUpdated(_) => (),
            }
        }
        assert!(saw_geometry);
        assert!(ConfigStore::new(&root).load().render_cloud_stl_in_ram);
        assert!(db.sources_with_pending_cloud_render().unwrap().is_empty());
        assert!(
            !service
                .set_cloud_ram_render_enabled(false, |_| unreachable!())
                .unwrap()
                .render_cloud_stl_in_ram
        );
        assert!(!ConfigStore::new(&root).load().render_cloud_stl_in_ram);
    }

    #[test]
    fn disconnect_cancels_and_releases_dropbox_work_before_marking_unavailable() {
        use meshcatalog_core::{
            contracts::SourceStatus,
            dropbox::{reqwest_client::ReqwestDropboxClient, secret_store::InMemorySecretStore},
        };
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let db = Arc::new(Database::open(&root.join("catalog.db")).unwrap());
        let id = db.add_dropbox_source("dbid:test", "/Remote", None).unwrap();
        let service = ScannerService::new(
            db.clone(),
            initialize_cache(&root.join("app")).unwrap(),
            Arc::new(MockThumbnailRenderer),
            Some(DropboxConnector::new(
                Arc::new(ReqwestDropboxClient::new(None).unwrap()),
                Arc::new(InMemorySecretStore::default()),
            )),
            ConfigStore::new(&root),
        );
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        service
            .start(Some(id), move |event| match event {
                ScanEvent::Progress(progress) if progress.processed == 0 => {
                    entered_tx.send(progress).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                ScanEvent::Completed(event) => {
                    done_tx.send(event).unwrap();
                }
                _ => (),
            })
            .unwrap();
        let entered = entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(entered.phase_label, DROPBOX_INVENTORY_LABEL);
        let token = service.state().active.get(&id).unwrap().token.clone();
        std::thread::scope(|scope| {
            let disconnect = scope.spawn(|| service.disconnect_dropbox());
            let start = Instant::now();
            while !token.is_cancelled() && start.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(10));
            }
            release_tx.send(()).unwrap();
            disconnect.join().unwrap().unwrap();
        });
        assert!(
            done_rx
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .cancelled
        );
        assert_eq!(
            db.list_sources().unwrap()[0].status,
            SourceStatus::Unavailable
        );
        assert!(!service.status().is_running);
    }

    #[test]
    fn startup_recovers_mixed_and_orphan_only_sources_without_inventory_or_graphics() {
        use meshcatalog_core::taxonomy::TAXONOMY_RULES_VERSION;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let db = Arc::new(Database::open(&root.join("catalog.db")).unwrap());
        let source_root = root.join("removed");
        fs::create_dir(&source_root).unwrap();
        let mixed = db.add_local_source(&source_root, None).unwrap();
        fs::remove_dir(&source_root).unwrap();
        let orphan_only = db
            .add_dropbox_source("dbid:test", "/Offline", None)
            .unwrap();
        db.with_writer(|c| {
            c.execute("INSERT INTO models(id,source_id,canonical_uri,container_kind,display_title,raw_name,updated_at)
                SELECT 10,id,root_uri || '/Amber.stl','single_file','Amber','Amber.stl',0 FROM sources WHERE id=?1", [mixed])?;
            c.execute("INSERT INTO files(id,model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,preview_state,geometry_state)
                SELECT 11,10,id,root_uri || '/Amber.stl','Amber.stl','Amber.stl','stl','cloud_placeholder',1,'not_applicable','not_applicable' FROM sources WHERE id=?1", [mixed])?;
            c.execute("INSERT INTO files(id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,preview_state,geometry_state)
                SELECT id+100,id,root_uri || '/Wall.png','Wall.png','Wall.png','png',
                    CASE kind WHEN 'dropbox' THEN 'dropbox_remote' ELSE 'cloud_placeholder' END,1,'not_applicable','not_applicable'
                FROM sources", [])?;
            Ok(())
        }).unwrap();
        assert!(db.sources_with_pending_graphics().unwrap().is_empty());
        let before = db.list_sources().unwrap();
        let service = test_service(&db, &root); // No Dropbox connector or preview work.
        let observing = db.clone();
        let (tx, rx) = mpsc::channel();
        service.resume_pending_at_startup(move |event| {
            if let ScanEvent::BatchUpdated(batch) = &event {
                observing.with_reader(|c| {
                    let files: i64 = c.query_row("SELECT count(*) FROM files f JOIN files_fts i ON i.rowid=f.id
                        WHERE f.source_id=?1 AND f.search_version=?2", (batch.source_id, TAXONOMY_RULES_VERSION), |r| r.get(0))?;
                    if batch.source_id == mixed {
                        assert_eq!(files, 2);
                        assert_eq!(batch.updated_model_ids, [10]);
                        assert_eq!(c.query_row("SELECT count(*) FROM models m JOIN models_fts i ON i.rowid=m.id WHERE taxonomy_version=?1", [TAXONOMY_RULES_VERSION], |r| r.get::<_, i64>(0))?, 1);
                    } else {
                        assert_eq!(batch.source_id, orphan_only);
                        assert_eq!(files, 1);
                        assert!(batch.updated_model_ids.is_empty());
                    }
                    Ok(())
                }).unwrap();
            }
            tx.send(event).unwrap();
        }).unwrap();
        let mut progress = Vec::new();
        let mut batches = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                ScanEvent::Progress(e) => {
                    assert_eq!(e.phase_label, TAXONOMY_LABEL);
                    progress.push((e.source_id, e.processed, e.total));
                }
                ScanEvent::BatchUpdated(e) => batches.push(e.source_id),
                ScanEvent::Error(e) => panic!("{e:?}"),
                ScanEvent::Completed(e) => {
                    assert!(!e.cancelled);
                    assert_eq!(
                        (e.models_indexed, e.files_indexed, e.errors_count),
                        (1, 2, 0)
                    );
                    break;
                }
            }
        }
        assert_eq!(
            progress,
            [
                (mixed, 0, 2),
                (mixed, 2, 2),
                (orphan_only, 0, 1),
                (orphan_only, 1, 1)
            ]
        );
        assert_eq!(batches, [mixed, orphan_only]);
        assert_eq!(
            serde_json::to_value(db.list_sources().unwrap()).unwrap(),
            serde_json::to_value(before).unwrap()
        );
        assert!(!source_root.exists());
        assert!(db.sources_with_pending_taxonomy().unwrap().is_empty());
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
