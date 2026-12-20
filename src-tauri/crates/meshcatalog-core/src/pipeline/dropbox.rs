use crate::{
    archive::remote_zip::{RemoteZip, RemoteZipError},
    db::{
        assets::{remote_zip_error, CatalogAsset},
        writer::{
            finish_remote_archive, prepare_remote_archive, refresh_source_folders,
            write_dropbox_delta, write_previews, write_remote_entry_preview,
            write_remote_zip_entries, ArchiveAttempt,
        },
    },
    dropbox::{account::DropboxConnector, DropboxError, DropboxResult, RemoteRangeReader},
    scanner::grouping::is_image,
    thumbs::{
        extractors::{
            ignored_name, preview_rank, remote_preview, remote_thumbnail, Preview, PreviewRank,
            IMAGE_LIMIT, LYCHEE_LIMIT,
        },
        ThumbnailLookup,
    },
};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

use super::*;

pub const DROPBOX_INVENTORY_LABEL: &str = "Passata 1/3 — Sincronizzazione Dropbox";
const DROPBOX_ARCHIVE_LABEL: &str = "Passata 2/3 — Analisi archivi cloud e copertine";

pub(super) struct RemoteContent<'a> {
    pub connector: &'a DropboxConnector,
    pub account: &'a str,
    pub root: &'a str,
    pub cancel: &'a CancellationToken,
    pub pause: &'a PauseGate,
    pub enabled: Option<&'a AtomicBool>,
}

impl RemoteContent<'_> {
    pub fn enabled(&self) -> bool {
        !self.cancel.is_cancelled()
            && self
                .enabled
                .is_none_or(|enabled| enabled.load(Ordering::Acquire))
    }

    pub fn ready(&self) -> bool {
        self.enabled() && self.pause.wait(self.cancel) && self.enabled()
    }

    fn path(&self, asset: &CatalogAsset) -> String {
        format!("{}/{}", self.root.trim_end_matches('/'), asset.local_path)
    }

    pub fn request<T>(
        &self,
        mut action: impl FnMut(&str) -> DropboxResult<T>,
    ) -> Result<T, IpcError> {
        if !self.ready() {
            return Err(IpcError::InternalError);
        }
        self.connector
            .tokens
            .account_request(
                self.account,
                &*self.connector.client,
                self.cancel,
                Some(self.pause),
                |access| {
                    if self.enabled() {
                        action(access)
                    } else {
                        Err(DropboxError::Cancelled)
                    }
                },
            )
            .map_err(Into::into)
    }

    pub fn reader(&self, asset: &CatalogAsset) -> Result<ControlledRange<'_>, IpcError> {
        let path = self.path(asset);
        let link =
            self.request(|access| self.connector.client.get_temporary_link(access, &path))?;
        if link.size != asset.remote_container_size()
            || Some(link.revision.as_str()) != asset.dropbox_rev.as_deref()
        {
            return Err(IpcError::CorruptMeshOrAsset);
        }
        let reader = self
            .connector
            .client
            .open_range(link.url, link.size, self.cancel)?;
        Ok(ControlledRange {
            reader,
            content: self,
        })
    }

    fn lychee(
        &self,
        cache: &mut ThumbnailLookup<'_>,
        asset: &CatalogAsset,
    ) -> Result<Preview, IpcError> {
        if asset.size > LYCHEE_LIMIT {
            return Ok(Preview::Skipped);
        }
        if asset.ext == "lys" {
            let reader = self.reader(asset)?;
            let mut archive = RemoteZip::for_indexing(&reader);
            match archive.inspect() {
                Ok(entries) => {
                    let Some(entry) = entries
                        .iter()
                        .find(|entry| entry.path.rsplit('/').next() == Some("preview.png"))
                    else {
                        return Ok(Preview::NotApplicable);
                    };
                    if entry.size > LYCHEE_LIMIT {
                        return Ok(Preview::Skipped);
                    }
                    let png = archive
                        .extract(entry, LYCHEE_LIMIT)
                        .map_err(preview_error)?;
                    return remote_preview(cache, "lys_png", &png, false);
                }
                // A Lychee file can be a non-ZIP scene; its bounded RAM fallback is not used for ZIP/3MF.
                Err(RemoteZipError::Asset(
                    IpcError::CorruptMeshOrAsset | IpcError::RemoteRangeUnsupported,
                )) => (),
                Err(error) => return Err(preview_error(error)),
            }
        }
        let path = self.path(asset);
        let bytes = self.request(|access| {
            self.connector
                .client
                .download(access, &path, LYCHEE_LIMIT, self.cancel)
        })?;
        remote_preview(cache, &asset.ext, &bytes, false)
    }
}

pub(super) struct ControlledRange<'a> {
    reader: Box<dyn RemoteRangeReader>,
    content: &'a RemoteContent<'a>,
}

impl RemoteRangeReader for ControlledRange<'_> {
    fn content_len(&self) -> u64 {
        self.reader.content_len()
    }
    fn read_range(&self, start: u64, end: u64) -> Result<Vec<u8>, IpcError> {
        if !self.content.ready() {
            return Err(IpcError::InternalError);
        }
        self.reader.read_range(start, end)
    }
}

fn preview_error(error: RemoteZipError) -> IpcError {
    match error {
        RemoteZipError::BudgetExceeded
        | RemoteZipError::BudgetAlreadyReserved
        | RemoteZipError::DirectoryTooLarge => IpcError::InternalError, // Only for Lychee files capped below the archive budget threshold.
        other => remote_zip_error(other),
    }
}

#[derive(Default)]
struct Pass2Warnings {
    notices: Notices,
    auth_failed: bool,
}

impl Pass2Warnings {
    fn report(
        &mut self,
        db: &Database,
        source_id: i64,
        path: Option<String>,
        warning: &RemoteZipError,
        sink: &mut impl PipelineSink,
    ) -> Result<(), IpcError> {
        let event = IndexerErrorEvent {
            source_id,
            message: warning.to_string(),
            path,
            recoverable: true,
            notice_id: None,
        };
        if matches!(
            warning,
            RemoteZipError::Asset(IpcError::DropboxAuthRequired)
        ) {
            self.auth_failed = true;
            persist_auth_notice(db, event, sink)
        } else {
            self.notices.report(db, event, sink)
        }
    }
}

pub(super) fn persist_auth_notice(
    db: &Database,
    mut event: IndexerErrorEvent,
    sink: &mut impl PipelineSink,
) -> Result<(), IpcError> {
    // Reauthorization applies to the whole source, not the file that triggered it.
    event.path = None;
    let source_id = event.source_id;
    let line = event.notice_line();
    sink.notice(event, &mut || {
        db.mark_source_status(source_id, SourceStatus::Unavailable, Some(&line), false)
    })
}

pub fn run_dropbox_pass2(
    db: &Database,
    source_id: i64,
    connector: &DropboxConnector,
    cache: &Path,
    cancel: &CancellationToken,
    pause: &PauseGate,
    sink: &mut impl PipelineSink,
) -> Result<(), IpcError> {
    let (root, account, _) = db.dropbox_scan_state(source_id)?;
    let content = RemoteContent {
        connector,
        account: &account,
        root: &root,
        cancel,
        pause,
        enabled: None,
    };
    let archives = db.pending_dropbox_archives(source_id)?;
    let lychee = db.pending_dropbox_previews(source_id)?;
    let photos = db.pending_dropbox_thumbnails(source_id)?;
    let total = (archives.len() + lychee.len() + photos.len()) as u64;
    let mut processed = 0;
    let mut warnings = Pass2Warnings::default();
    let progress = |processed, current_item| IndexerProgressEvent {
        source_id,
        pass: IndexerPass::Metadata,
        phase_label: DROPBOX_ARCHIVE_LABEL.into(),
        processed,
        total,
        current_item,
        is_paused: None,
    };
    if total > 0 && pause.wait(cancel) {
        db.finish_source_scan(source_id, SourceStatus::Scanning, false)?;
        sink.progress(progress(0, String::new()));
        for asset in archives {
            if warnings.auth_failed || !pause.wait(cancel) {
                break;
            }
            inspect_archive(db, cache, &content, &asset, &mut warnings, sink)?;
            processed += 1;
            sink.progress(progress(processed, asset.local_path));
        }
        for asset in lychee {
            if warnings.auth_failed || !pause.wait(cancel) {
                break;
            }
            let mut lookup = ThumbnailLookup::new(db, cache);
            let preview = content.lychee(&mut lookup, &asset);
            for event in lookup.events {
                sink.batch_updated(event);
            }
            if !pause.wait(cancel) {
                break;
            }
            if let Err(error) = &preview {
                let warning = RemoteZipError::Asset(match error {
                    IpcError::DropboxAuthRequired => IpcError::DropboxAuthRequired,
                    IpcError::DropboxNetworkError => IpcError::DropboxNetworkError,
                    IpcError::DropboxRateLimited => IpcError::DropboxRateLimited,
                    _ => IpcError::CorruptMeshOrAsset,
                });
                warnings.report(
                    db,
                    source_id,
                    Some(asset.local_path.clone()),
                    &warning,
                    sink,
                )?;
            }
            if warnings.auth_failed {
                break;
            }
            let path = asset.local_path.clone();
            for event in write_previews(db, source_id, &[(asset, preview)])? {
                sink.batch_updated(event);
            }
            processed += 1;
            sink.progress(progress(processed, path));
        }
        let (ignored, photos): (Vec<_>, Vec<_>) = photos
            .into_iter()
            .partition(|asset| ignored_name(&asset.filename) || asset.size > IMAGE_LIMIT);
        if !ignored.is_empty() && pause.wait(cancel) {
            let batch: Vec<_> = ignored
                .into_iter()
                .map(|asset| (asset, Ok(Preview::Skipped)))
                .collect();
            processed += batch.len() as u64;
            for event in write_previews(db, source_id, &batch)? {
                sink.batch_updated(event);
            }
        }
        let mut photos = photos.into_iter();
        while !warnings.auth_failed && pause.wait(cancel) {
            let batch: Vec<_> = photos.by_ref().take(25).collect();
            if batch.is_empty() {
                break;
            }
            let paths: Vec<_> = batch.iter().map(|asset| content.path(asset)).collect();
            let replies = if paths.is_empty() {
                Vec::new()
            } else {
                match content
                    .request(|access| content.connector.client.get_thumbnail_batch(access, &paths))
                {
                    Ok(replies) => replies,
                    Err(error) => {
                        if !cancel.is_cancelled() {
                            warnings.report(db, source_id, None, &error.into(), sink)?;
                        }
                        break;
                    }
                }
            };
            if !pause.wait(cancel) {
                break;
            }
            let mut replies: BTreeMap<_, _> = replies
                .into_iter()
                .map(|reply| (reply.path_normalized, reply.bytes))
                .collect();
            let mut lookup = ThumbnailLookup::new(db, cache);
            let batch: Vec<_> = batch
                .into_iter()
                .map(|asset| {
                    let preview = replies
                        .remove(&content.path(&asset).to_lowercase())
                        .map_or(Ok(Preview::Skipped), |bytes| {
                            remote_thumbnail(&mut lookup, &bytes)
                        });
                    (asset, preview)
                })
                .collect();
            for event in lookup.events {
                sink.batch_updated(event);
            }
            processed += batch.len() as u64;
            for event in write_previews(db, source_id, &batch)? {
                sink.batch_updated(event);
            }
            sink.progress(progress(processed, String::new()));
        }
        sink.batch_updated(IndexerBatchUpdatedEvent {
            source_id,
            updated_model_ids: Vec::new(),
            updated_folder_ids: refresh_source_folders(db, source_id)?,
            preview_only: false,
        });
        if !warnings.auth_failed {
            db.finish_source_scan(source_id, SourceStatus::Idle, false)?;
        }
    }
    run_taxonomy(
        db,
        source_id,
        FlowControl {
            gate: Some(pause),
            cancel,
        },
        TAXONOMY_LABEL,
        true,
        sink,
    )?;
    Ok(())
}

fn inspect_archive(
    db: &Database,
    cache: &Path,
    content: &RemoteContent<'_>,
    asset: &CatalogAsset,
    warnings: &mut Pass2Warnings,
    sink: &mut impl PipelineSink,
) -> Result<(), IpcError> {
    if !content.pause.wait(content.cancel) {
        return Ok(());
    }
    let mut finish_error = |error, sink: &mut _| {
        if !archive_interrupted(content, &error) {
            let preview = match &error {
                RemoteZipError::BudgetExceeded | RemoteZipError::BudgetAlreadyReserved => {
                    Ok(Preview::Skipped)
                }
                _ => Err(IpcError::CorruptMeshOrAsset),
            };
            sink_archive_outcome(db, asset, preview, sink)?;
        }
        if !content.cancel.is_cancelled() {
            warnings.report(
                db,
                asset.source_id,
                Some(asset.local_path.clone()),
                &error,
                sink,
            )?;
        }
        Ok(())
    };
    match prepare_remote_archive(db, asset)? {
        ArchiveAttempt::NotPending => return Ok(()),
        ArchiveAttempt::QuotaSpent => {
            return finish_error(RemoteZipError::BudgetAlreadyReserved, sink)
        }
        ArchiveAttempt::Start => (),
    }
    let reader = match content.reader(asset) {
        Ok(reader) => reader,
        Err(error) => return finish_error(error.into(), sink),
    };
    let charge = |bytes| asset.charge_archive_bytes(db, bytes);
    let mut zip = RemoteZip::for_indexing(&reader).with_charge(&charge);
    let entries = match zip.inspect() {
        Ok(entries) => entries,
        Err(error) => return finish_error(error, sink),
    };
    let mut budget_exceeded = false;
    let mut report_member = |entry_path: &str, error: &RemoteZipError, sink: &mut _| {
        budget_exceeded |= matches!(error, RemoteZipError::BudgetExceeded);
        if !content.cancel.is_cancelled() {
            warnings.report(
                db,
                asset.source_id,
                Some(archive_member_path(&asset.local_path, entry_path)),
                error,
                sink,
            )?;
        }
        Ok::<_, IpcError>(archive_interrupted(content, error))
    };
    if asset.ext == "3mf" {
        let mut plates: Vec<_> = entries
            .iter()
            .filter_map(|entry| preview_rank(&entry.path).map(|rank| (rank, entry)))
            .collect();
        plates.sort_by_key(|(rank, _)| *rank);
        let mut preview = if plates.is_empty() {
            Ok(Preview::NotApplicable)
        } else {
            Ok(Preview::Skipped)
        };
        for (rank, entry) in plates {
            if !content.pause.wait(content.cancel) {
                return Ok(());
            }
            if entry.size > IMAGE_LIMIT {
                continue;
            }
            match zip.extract(entry, IMAGE_LIMIT) {
                Ok(bytes) => {
                    let mut lookup = ThumbnailLookup::new(db, cache);
                    preview =
                        remote_preview(&mut lookup, "3mf", &bytes, rank == PreviewRank::FirstPlate);
                    for event in lookup.events {
                        sink.batch_updated(event);
                    }
                    if preview.is_ok() {
                        break;
                    }
                }
                Err(error) => {
                    if report_member(&entry.path, &error, sink)? {
                        return Ok(());
                    }
                }
            }
        }
        if budget_exceeded && !matches!(preview, Ok(Preview::Thumbnail { .. })) {
            preview = Ok(Preview::Skipped);
        }
        if content.cancel.is_cancelled() {
            return Ok(());
        }
        sink_archive_outcome(db, asset, preview, sink)?;
    } else {
        let members = write_remote_zip_entries(db, asset, &entries)?;
        for (entry, member) in entries.iter().zip(members) {
            if !content.pause.wait(content.cancel) {
                return Ok(());
            }
            let Some((id, ext)) = member else { continue };
            let limit = if is_image(&ext)
                && !ignored_name(entry.path.rsplit('/').next().unwrap_or(&entry.path))
            {
                IMAGE_LIMIT
            } else if matches!(ext.as_str(), "lys" | "lyt") {
                LYCHEE_LIMIT
            } else {
                continue;
            };
            if entry.size > limit {
                continue;
            }
            match zip.extract(entry, limit) {
                Ok(bytes) => {
                    let mut lookup = ThumbnailLookup::new(db, cache);
                    let preview = remote_preview(&mut lookup, &ext, &bytes, false);
                    for event in lookup.events {
                        sink.batch_updated(event);
                    }
                    for event in write_remote_entry_preview(db, asset, id, &ext, preview)? {
                        sink.batch_updated(event);
                    }
                }
                Err(error) => {
                    if report_member(&entry.path, &error, sink)? {
                        return Ok(());
                    }
                }
            }
        }
        if content.cancel.is_cancelled() {
            return Ok(());
        }
        let preview = if budget_exceeded {
            Preview::Skipped
        } else {
            Preview::NotApplicable
        };
        sink_archive_outcome(db, asset, Ok(preview), sink)?;
    }
    Ok(())
}

fn archive_interrupted(content: &RemoteContent<'_>, error: &RemoteZipError) -> bool {
    content.cancel.is_cancelled()
        || matches!(
            error,
            RemoteZipError::Asset(
                IpcError::DropboxAuthRequired
                    | IpcError::DropboxNetworkError
                    | IpcError::DropboxRateLimited
            )
        )
}

fn sink_archive_outcome(
    db: &Database,
    asset: &CatalogAsset,
    preview: Result<Preview, IpcError>,
    sink: &mut impl PipelineSink,
) -> Result<(), IpcError> {
    for event in finish_remote_archive(db, asset, preview)? {
        sink.batch_updated(event);
    }
    Ok(())
}

pub fn run_dropbox_pass1(
    db: &Database,
    source_id: i64,
    connector: &DropboxConnector,
    cancel: &CancellationToken,
    pause: &PauseGate,
    sink: &mut impl PipelineSink,
) -> Result<Pass1Stats, IpcError> {
    if !pause.wait(cancel) {
        return Ok(Pass1Stats {
            cancelled: true,
            ..Pass1Stats::default()
        });
    }
    let (path, account, saved_cursor) = db.dropbox_scan_state(source_id)?;
    db.finish_source_scan(source_id, SourceStatus::Scanning, false)?;
    let mut progress = |processed, total| {
        sink.progress(IndexerProgressEvent {
            source_id,
            pass: IndexerPass::Inventory,
            phase_label: DROPBOX_INVENTORY_LABEL.into(),
            processed,
            total,
            current_item: String::new(),
            is_paused: None,
        })
    };
    progress(0, 0);
    let result = (|| -> DropboxResult<_> {
        let request = |cursor: Option<&str>| {
            connector.tokens.account_request(
                &account,
                &*connector.client,
                cancel,
                Some(pause),
                |access| match cursor {
                    Some(cursor) => connector.client.list_folder_continue(access, cursor),
                    None => connector
                        .client
                        .list_folder(access, &path, true, true, 2000),
                },
            )
        };
        let mut initial = saved_cursor.as_deref();
        'rescan: loop {
            let mut cursor = initial.map(str::to_owned);
            let mut delta = Vec::new();
            loop {
                match request(cursor.as_deref()) {
                    Ok(page) => {
                        if page.cursor.is_empty() {
                            return Err(IpcError::DropboxNetworkError.into());
                        }
                        delta.extend(page.entries);
                        progress(
                            delta.len() as u64,
                            if page.has_more { 0 } else { delta.len() as u64 },
                        );
                        if !page.has_more {
                            if !pause.wait(cancel) {
                                return Err(DropboxError::Cancelled);
                            }
                            return write_dropbox_delta(
                                db,
                                source_id,
                                &path,
                                &page.cursor,
                                initial.is_none(),
                                delta,
                                cancel,
                            );
                        }
                        cursor = Some(page.cursor);
                    }
                    Err(DropboxError::CursorReset) if initial.is_some() => {
                        if cancel.is_cancelled() {
                            return Err(DropboxError::Cancelled);
                        }
                        db.with_writer(|conn| {
                            conn.execute(
                                "UPDATE sources SET cursor_token=NULL WHERE id=?1",
                                [source_id],
                            )?;
                            Ok(())
                        })?;
                        initial = None;
                        continue 'rescan;
                    }
                    Err(error) => return Err(error),
                }
            }
        }
    })();
    match result {
        Ok((event, files)) => {
            let models = event.updated_model_ids.len() as u64;
            sink.batch_updated(event);
            db.finish_source_scan(source_id, SourceStatus::Idle, true)?;
            Ok(Pass1Stats {
                files_indexed: files,
                models_indexed: models,
                ..Pass1Stats::default()
            })
        }
        Err(DropboxError::Cancelled) => {
            db.finish_source_scan(source_id, SourceStatus::Idle, false)?;
            Ok(Pass1Stats {
                cancelled: true,
                ..Pass1Stats::default()
            })
        }
        Err(error) => {
            let error = IpcError::from(error);
            let unavailable = matches!(error, IpcError::DropboxAuthRequired);
            let recoverable = unavailable
                || matches!(
                    error,
                    IpcError::DropboxRateLimited
                        | IpcError::DropboxNetworkError
                        | IpcError::DropboxAuthFailed
                );
            let event = IndexerErrorEvent {
                source_id,
                message: error.to_string(),
                path: None,
                recoverable,
                notice_id: None,
            };
            if unavailable {
                persist_auth_notice(db, event, sink)?;
            } else {
                let line = event.notice_line();
                let mut persist = || {
                    db.finish_source_scan(source_id, SourceStatus::Error, false)?;
                    db.append_scan_notice(source_id, &line, false)?;
                    Ok(())
                };
                if !recoverable {
                    persist()?;
                    return Err(error);
                }
                sink.notice(event, &mut persist)?;
            }
            Ok(Pass1Stats {
                errors_count: 1,
                ..Pass1Stats::default()
            })
        }
    }
}
