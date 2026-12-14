use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use tokio_util::sync::CancellationToken;

use super::{
    unix_now, DropboxClient, DropboxEntry, DropboxError, DropboxResult, DropboxSession,
    SecretStore, TokenCoordinator,
};
use crate::{
    contracts::{DropboxAccountStatusDto, DropboxRemoteFolderDto},
    db::{
        sources::{dropbox_under, normalize_dropbox_path},
        Database,
    },
    error::IpcError,
};

pub struct DropboxConnector {
    pub(crate) client: Arc<dyn DropboxClient>,
    pub(crate) tokens: TokenCoordinator,
    changes: Mutex<()>,
}

impl DropboxConnector {
    pub fn new(client: Arc<dyn DropboxClient>, store: Arc<dyn SecretStore>) -> Self {
        Self {
            client,
            tokens: TokenCoordinator::new(store),
            changes: Mutex::new(()),
        }
    }

    pub fn client(&self) -> &dyn DropboxClient {
        &*self.client
    }

    pub fn status(&self, db: &Database) -> Result<DropboxAccountStatusDto, IpcError> {
        let session = self.tokens.session()?;
        let account_id = db.dropbox_account_id()?;
        let persisted_auth_error = account_id.is_some() && db.with_reader(|conn| Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sources WHERE kind='dropbox' AND status='unavailable' AND last_error=?1)",
            [IpcError::DropboxAuthRequired.to_string()], |r| r.get::<_, bool>(0),
        )?))?;
        let connected = session
            .as_ref()
            .is_some_and(|s| account_id.as_ref().is_none_or(|id| id == &s.account_id))
            && !self.tokens.needs_reauth()
            && !persisted_auth_error;
        let needs_reauth = !connected && (session.is_some() || account_id.is_some());
        Ok(DropboxAccountStatusDto {
            connected,
            account_id: account_id.or_else(|| session.as_ref().map(|s| s.account_id.clone())),
            account_email: session.as_ref().map(|s| s.account_email.clone()),
            needs_reauth,
        })
    }

    pub fn save_authorization(
        &self,
        db: &Database,
        session: &DropboxSession,
    ) -> Result<(), IpcError> {
        let _lock = self.changes.lock().map_err(|_| IpcError::InternalError)?;
        if db
            .dropbox_account_id()?
            .is_some_and(|id| id != session.account_id)
        {
            // Do not store or revoke this grant: Dropbox may share authorization with another installation.
            return Err(IpcError::DropboxAuthFailed);
        }
        self.tokens.replace_session(session)?;
        db.set_dropbox_sources_status(true)
    }

    pub fn add_source(
        &self,
        db: &Database,
        remote_path: &str,
        name: Option<&str>,
    ) -> Result<i64, IpcError> {
        let _lock = self.changes.lock().map_err(|_| IpcError::InternalError)?;
        let status = self.status(db)?;
        if !status.connected {
            return Err(IpcError::DropboxAuthRequired);
        }
        db.add_dropbox_source(
            &status.account_id.ok_or(IpcError::DropboxAuthRequired)?,
            remote_path,
            name,
        )
    }

    pub fn remove_source(&self, db: &Database, source_id: i64) -> Result<bool, IpcError> {
        let _lock = self.changes.lock().map_err(|_| IpcError::InternalError)?;
        let last = db.remove_source(source_id)?;
        if last {
            self.wipe_session()?;
        }
        Ok(last)
    }

    pub fn disconnect(&self, db: &Database) -> Result<(), IpcError> {
        let _lock = self.changes.lock().map_err(|_| IpcError::InternalError)?;
        let wipe = self.wipe_session();
        let status = db.set_dropbox_sources_status(false);
        wipe.and(status)
    }

    fn wipe_session(&self) -> Result<(), IpcError> {
        if let Some(session) = self.tokens.take_session()? {
            let revoked = self.client.revoke_token(&session.access_token);
            if matches!(revoked, Err(DropboxError::ExpiredAccessToken))
                || (revoked.is_err() && session.expires_at_unix <= unix_now())
            {
                if let Ok(token) = self.client.refresh_token(&session.refresh_token) {
                    let _ = self.client.revoke_token(&token.access_token);
                }
            }
        }
        Ok(())
    }

    pub fn browse(
        &self,
        parent: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<DropboxRemoteFolderDto>, IpcError> {
        let parent = normalize_dropbox_path(parent)?;
        let key = parent.to_lowercase();
        let account = self
            .tokens
            .session()?
            .ok_or(IpcError::DropboxAuthRequired)?
            .account_id;
        let request = |cursor: Option<&str>| -> DropboxResult<_> {
            self.tokens.account_request(
                &account,
                &*self.client,
                cancel,
                None,
                |access| match cursor {
                    None => self.client.list_folder(access, &parent, false, false, 2000),
                    Some(cursor) => self.client.list_folder_continue(access, cursor),
                },
            )
        };
        let mut page = request(None).map_err(IpcError::from)?;
        let mut folders = BTreeMap::new();
        loop {
            if cancel.is_cancelled() {
                return Err(IpcError::InternalError);
            }
            for entry in page.entries {
                if let DropboxEntry::Folder(path) = entry {
                    let normalized = normalize_dropbox_path(&path.path_normalized)?.to_lowercase();
                    if normalized
                        .rsplit_once('/')
                        .is_some_and(|(prefix, _)| prefix == key)
                        && dropbox_under(&normalized, &key)
                    {
                        folders.insert(
                            normalized.clone(),
                            DropboxRemoteFolderDto {
                                name: path.name,
                                path_display: path.path_display,
                                path_normalized: normalized,
                            },
                        );
                    }
                }
            }
            if !page.has_more {
                return Ok(folders.into_values().collect());
            }
            page = request(Some(&page.cursor)).map_err(IpcError::from)?;
        }
    }
}
