use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, TryLockError,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{error::IpcError, pipeline::PauseGate};

pub mod account;
pub mod oauth;
pub mod reqwest_client;
pub mod secret_store;

#[cfg(test)]
mod tests;

// Deliberately neither Debug nor an IPC DTO: serialize only through SecretStore.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropboxSession {
    pub account_id: String,
    pub account_email: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_unix: u64,
}

pub struct DropboxToken {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: u64,
}

pub struct DropboxAccount {
    pub account_id: String,
    pub email: String,
}

pub struct DropboxPath {
    pub name: String,
    pub path_display: String,
    pub path_normalized: String,
}

pub enum DropboxEntry {
    Folder(DropboxPath),
    File {
        path: DropboxPath,
        size_bytes: u64,
        content_hash: Option<String>,
        rev: String,
        modified_at_unix: Option<i64>,
    },
    Deleted(DropboxPath),
}

pub struct DropboxListPage {
    pub entries: Vec<DropboxEntry>,
    pub cursor: String,
    pub has_more: bool,
}

pub struct DropboxTemporaryLink {
    pub url: Url,
    pub revision: String,
    pub size: u64,
}

pub struct DropboxThumbnail {
    pub path_normalized: String,
    pub bytes: Vec<u8>,
}

/// Errors that callers must distinguish without retaining raw Dropbox response bodies.
#[derive(Debug, thiserror::Error)]
pub enum DropboxError {
    #[error("Il token di accesso Dropbox è scaduto.")]
    ExpiredAccessToken,
    #[error("Dropbox ha rifiutato il rinnovo della sessione.")]
    InvalidGrant,
    #[error("Dropbox richiede una nuova scansione completa.")]
    CursorReset,
    #[error("Dropbox ha limitato la frequenza delle richieste.")]
    RateLimited(Option<Duration>),
    #[error("Dropbox non è temporaneamente disponibile.")]
    Unavailable(Option<Duration>),
    #[error("Operazione Dropbox annullata.")]
    Cancelled,
    #[error(transparent)]
    Ipc(#[from] IpcError),
}

impl From<DropboxError> for IpcError {
    fn from(error: DropboxError) -> Self {
        match error {
            DropboxError::ExpiredAccessToken | DropboxError::InvalidGrant => {
                Self::DropboxAuthRequired
            }
            DropboxError::RateLimited(_) => Self::DropboxRateLimited,
            DropboxError::Unavailable(_) | DropboxError::CursorReset => Self::DropboxNetworkError,
            DropboxError::Cancelled => Self::InternalError,
            DropboxError::Ipc(error) => error,
        }
    }
}

pub type DropboxResult<T> = Result<T, DropboxError>;

pub trait DropboxClient: Send + Sync {
    fn exchange_code(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &Url,
    ) -> DropboxResult<DropboxToken>;
    fn refresh_token(&self, refresh_token: &str) -> DropboxResult<DropboxToken>;
    fn revoke_token(&self, access_token: &str) -> DropboxResult<()>;
    fn get_current_account(&self, access_token: &str) -> DropboxResult<DropboxAccount>;
    fn list_folder(
        &self,
        access_token: &str,
        path: &str,
        recursive: bool,
        include_deleted: bool,
        limit: u32,
    ) -> DropboxResult<DropboxListPage>;
    fn list_folder_continue(
        &self,
        access_token: &str,
        cursor: &str,
    ) -> DropboxResult<DropboxListPage>;
    fn get_temporary_link(
        &self,
        access_token: &str,
        path: &str,
    ) -> DropboxResult<DropboxTemporaryLink>;
    fn open_range(
        &self,
        link: Url,
        len: u64,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn RemoteRangeReader>, IpcError>;
    fn get_thumbnail_batch(
        &self,
        access_token: &str,
        paths: &[String],
    ) -> DropboxResult<Vec<DropboxThumbnail>>;
    /// Enforce max_bytes while streaming to RAM, and check cancellation between reads.
    fn download(
        &self,
        access_token: &str,
        path: &str,
        max_bytes: u64,
        cancel: &CancellationToken,
    ) -> DropboxResult<Vec<u8>>;
    fn download_with_progress(
        &self,
        access_token: &str,
        path: &str,
        max_bytes: u64,
        cancel: &CancellationToken,
        on_progress: &(dyn Fn(u64) + Send + Sync),
    ) -> DropboxResult<Vec<u8>> {
        let bytes = self.download(access_token, path, max_bytes, cancel)?;
        on_progress(bytes.len() as u64);
        Ok(bytes)
    }
}

pub trait RemoteRangeReader: Send + Sync {
    fn content_len(&self) -> u64;
    /// Return exactly this inclusive range. HTTP transports must validate headers before reading
    /// and bound the read to the expected length; a partial request must never consume a full body.
    fn read_range(&self, start: u64, end_inclusive: u64) -> Result<Vec<u8>, IpcError>;
}

/// Validate the HTTP response before consuming its body and return the exact allowed length.
pub fn validate_range_response(
    content_len: u64,
    start: u64,
    end_inclusive: u64,
    status: u16,
    content_range: Option<&str>,
) -> Result<u64, IpcError> {
    if start > end_inclusive || end_inclusive >= content_len {
        return Err(IpcError::RemoteRangeUnsupported);
    }
    let whole_file = start == 0 && end_inclusive == content_len - 1;
    let valid = match status {
        206 => {
            content_range == Some(format!("bytes {start}-{end_inclusive}/{content_len}").as_str())
        }
        200 => whole_file && content_range.is_none(),
        _ => false,
    };
    if !valid {
        return Err(IpcError::RemoteRangeUnsupported);
    }
    Ok(end_inclusive - start + 1)
}

pub trait SecretStore: Send + Sync {
    fn load(&self) -> Result<Option<DropboxSession>, IpcError>;
    fn save(&self, session: &DropboxSession) -> Result<(), IpcError>;
    fn clear(&self) -> Result<(), IpcError>;
}

pub struct TokenCoordinator {
    store: Arc<dyn SecretStore>,
    session_lock: Mutex<()>,
    needs_reauth: AtomicBool,
}

impl TokenCoordinator {
    pub fn new(store: Arc<dyn SecretStore>) -> Self {
        Self {
            store,
            session_lock: Mutex::new(()),
            needs_reauth: AtomicBool::new(false),
        }
    }

    pub fn session(&self) -> Result<Option<DropboxSession>, IpcError> {
        self.store.load()
    }

    pub fn replace_session(&self, session: &DropboxSession) -> Result<(), IpcError> {
        let _lock = self
            .session_lock
            .lock()
            .map_err(|_| IpcError::InternalError)?;
        self.store.save(session)?;
        self.needs_reauth.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn needs_reauth(&self) -> bool {
        self.needs_reauth.load(Ordering::Relaxed)
    }

    pub fn clear_session(&self) -> Result<(), IpcError> {
        let _lock = self
            .session_lock
            .lock()
            .map_err(|_| IpcError::InternalError)?;
        self.store.clear()
    }

    fn take_session(&self) -> Result<Option<DropboxSession>, IpcError> {
        let _lock = self
            .session_lock
            .lock()
            .map_err(|_| IpcError::InternalError)?;
        let session = self.store.load();
        self.store.clear()?;
        // A corrupt or undecryptable session can still be removed.
        Ok(session.unwrap_or_default())
    }

    pub fn request<T>(
        &self,
        client: &dyn DropboxClient,
        cancel: &CancellationToken,
        pause: Option<&PauseGate>,
        operation: impl FnMut(&str) -> DropboxResult<T>,
    ) -> DropboxResult<T> {
        self.request_with(
            Flow::new(cancel, pause),
            |token| client.refresh_token(token),
            operation,
        )
    }

    pub(crate) fn account_request<T>(
        &self,
        account_id: &str,
        client: &dyn DropboxClient,
        cancel: &CancellationToken,
        pause: Option<&PauseGate>,
        operation: impl FnMut(&str) -> DropboxResult<T>,
    ) -> DropboxResult<T> {
        self.request_bound(
            Flow::new(cancel, pause),
            Some(account_id.to_owned()),
            |token| client.refresh_token(token),
            operation,
        )
    }

    fn request_with<T>(
        &self,
        flow: Flow<'_>,
        refresh: impl FnMut(&str) -> DropboxResult<DropboxToken>,
        operation: impl FnMut(&str) -> DropboxResult<T>,
    ) -> DropboxResult<T> {
        self.request_bound(flow, None, refresh, operation)
    }

    fn request_bound<T>(
        &self,
        flow: Flow<'_>,
        mut account_id: Option<String>,
        mut refresh: impl FnMut(&str) -> DropboxResult<DropboxToken>,
        mut operation: impl FnMut(&str) -> DropboxResult<T>,
    ) -> DropboxResult<T> {
        let mut rejected = None;
        retry(
            flow,
            true,
            || {
                let session = self
                    .access_session(
                        flow,
                        account_id.as_deref(),
                        rejected.as_deref(),
                        &mut refresh,
                    )
                    // A failed refresh has already used its own retry budget.
                    .map_err(|error| match error {
                        DropboxError::Cancelled => error,
                        other => DropboxError::Ipc(other.into()),
                    })?;
                account_id.get_or_insert(session.account_id);
                flow.check()?;
                let result = operation(&session.access_token);
                if matches!(
                    result,
                    Err(DropboxError::Ipc(IpcError::DropboxAuthRequired)
                        | DropboxError::InvalidGrant)
                ) {
                    let _lock = self.lock_session(flow)?;
                    if self.store.load()?.is_some_and(|active| {
                        Some(active.account_id.as_str()) == account_id.as_deref()
                            && active.access_token == session.access_token
                    }) {
                        self.needs_reauth.store(true, Ordering::Relaxed);
                    }
                }
                rejected = if matches!(result, Err(DropboxError::ExpiredAccessToken)) {
                    Some(session.access_token)
                } else {
                    None
                };
                result
            },
            |delay| flow.wait(delay),
            jitter,
        )
    }

    fn access_session(
        &self,
        flow: Flow<'_>,
        account_id: Option<&str>,
        rejected: Option<&str>,
        refresh: &mut impl FnMut(&str) -> DropboxResult<DropboxToken>,
    ) -> DropboxResult<DropboxSession> {
        let _lock = self.lock_session(flow)?;
        let mut session = self.store.load()?.ok_or(IpcError::DropboxAuthRequired)?;
        if account_id.is_some_and(|id| id != session.account_id) {
            return Err(IpcError::DropboxAuthRequired.into());
        }
        if session.expires_at_unix <= unix_now().saturating_add(60)
            || rejected.is_some_and(|token| token == session.access_token)
        {
            let result = retry(
                flow,
                false,
                || refresh(&session.refresh_token),
                |delay| flow.wait(delay),
                jitter,
            );
            if matches!(result, Err(DropboxError::InvalidGrant)) {
                self.needs_reauth.store(true, Ordering::Relaxed);
            }
            let tokens = result?;
            if tokens.access_token.is_empty()
                || tokens.expires_in == 0
                || tokens.refresh_token.as_ref().is_some_and(String::is_empty)
            {
                return Err(IpcError::DropboxAuthFailed.into());
            }
            session.access_token = tokens.access_token;
            session.expires_at_unix = unix_now().saturating_add(tokens.expires_in);
            if let Some(refresh_token) = tokens.refresh_token {
                session.refresh_token = refresh_token;
            }
            // Commit a rotated refresh token even if the request was cancelled in flight.
            self.store.save(&session)?;
            self.needs_reauth.store(false, Ordering::Relaxed);
        }
        Ok(session)
    }

    fn lock_session(&self, flow: Flow<'_>) -> DropboxResult<MutexGuard<'_, ()>> {
        loop {
            flow.check()?;
            match self.session_lock.try_lock() {
                Ok(lock) => return Ok(lock),
                Err(TryLockError::WouldBlock) => flow.wait(POLL_INTERVAL)?,
                Err(TryLockError::Poisoned(_)) => return Err(IpcError::InternalError.into()),
            }
        }
    }
}

/// Retry transient Dropbox responses for operations that do not use a coordinated access token.
pub fn retry_request<T>(
    cancel: &CancellationToken,
    pause: Option<&PauseGate>,
    operation: impl FnMut() -> DropboxResult<T>,
) -> DropboxResult<T> {
    let flow = Flow::new(cancel, pause);
    retry(flow, false, operation, |delay| flow.wait(delay), jitter)
}

const MAX_ATTEMPTS: u32 = 4;
const POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Clone, Copy)]
struct Flow<'a> {
    cancel: &'a CancellationToken,
    pause: Option<&'a PauseGate>,
}

impl<'a> Flow<'a> {
    fn new(cancel: &'a CancellationToken, pause: Option<&'a PauseGate>) -> Self {
        Self { cancel, pause }
    }

    fn check(self) -> DropboxResult<()> {
        if self.pause.map_or_else(
            || !self.cancel.is_cancelled(),
            |gate| gate.wait(self.cancel),
        ) {
            Ok(())
        } else {
            Err(DropboxError::Cancelled)
        }
    }

    fn wait(self, delay: Duration) -> DropboxResult<()> {
        let start = Instant::now();
        loop {
            self.check()?;
            let remaining = delay.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Ok(());
            }
            thread::sleep(remaining.min(POLL_INTERVAL));
        }
    }
}

fn retry<T>(
    flow: Flow<'_>,
    mut allow_auth_retry: bool,
    mut operation: impl FnMut() -> DropboxResult<T>,
    mut wait: impl FnMut(Duration) -> DropboxResult<()>,
    jitter_delay: impl Fn(Duration) -> Duration,
) -> DropboxResult<T> {
    let mut transient_retries = 0;
    for _ in 1..MAX_ATTEMPTS {
        flow.check()?;
        match operation() {
            Err(DropboxError::ExpiredAccessToken) if allow_auth_retry => allow_auth_retry = false,
            Err(DropboxError::RateLimited(after) | DropboxError::Unavailable(after)) => {
                wait(
                    after.unwrap_or_else(|| {
                        jitter_delay(Duration::from_secs(1 << transient_retries))
                    }),
                )?;
                transient_retries += 1;
            }
            result => return result,
        }
    }
    flow.check()?;
    operation()
}

fn jitter(base: Duration) -> Duration {
    let extra_ms = RandomState::new().hash_one(base) % 251;
    base + Duration::from_millis(extra_ms)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
