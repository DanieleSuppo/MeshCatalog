use std::{collections::VecDeque, sync::Mutex};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use meshcatalog_core::dropbox::*;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use url::Url;

#[derive(Debug, PartialEq, Eq)]
pub enum Call {
    Link(String),
    Thumbnails(Vec<String>),
    Download(String),
    List(String, bool, bool, u32),
    Continue(String),
    Revoke,
}

#[derive(Default)]
pub struct MockDropboxClient {
    pub pages: Mutex<VecDeque<DropboxResult<DropboxListPage>>>,
    pub calls: Mutex<Vec<Call>>,
    pub challenge: Mutex<Option<String>>,
    pub ranges: Mutex<std::collections::BTreeMap<String, Box<dyn RemoteRangeReader>>>,
    pub missing_links: Mutex<std::collections::BTreeSet<String>>,
    pub downloads: Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    pub previews: Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
}

impl DropboxClient for MockDropboxClient {
    fn exchange_code(
        &self,
        code: &str,
        verifier: &str,
        redirect: &Url,
    ) -> DropboxResult<DropboxToken> {
        assert_eq!(code, "test-code");
        assert_eq!(URL_SAFE_NO_PAD.decode(verifier).unwrap().len(), 64);
        assert_eq!(
            self.challenge.lock().unwrap().as_deref(),
            Some(URL_SAFE_NO_PAD.encode(Sha256::digest(verifier)).as_str())
        );
        assert_eq!(redirect.as_str(), "http://localhost:53682/callback");
        Ok(DropboxToken {
            access_token: "access".into(),
            refresh_token: Some("refresh".into()),
            expires_in: 3600,
        })
    }
    fn refresh_token(&self, _: &str) -> DropboxResult<DropboxToken> {
        Err(DropboxError::InvalidGrant)
    }
    fn revoke_token(&self, _: &str) -> DropboxResult<()> {
        self.calls.lock().unwrap().push(Call::Revoke);
        Err(DropboxError::Unavailable(None))
    }
    fn get_current_account(&self, _: &str) -> DropboxResult<DropboxAccount> {
        Ok(DropboxAccount {
            account_id: "dbid:test".into(),
            email: "test@example.test".into(),
        })
    }
    fn list_folder(
        &self,
        _: &str,
        path: &str,
        recursive: bool,
        deleted: bool,
        limit: u32,
    ) -> DropboxResult<DropboxListPage> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::List(path.into(), recursive, deleted, limit));
        self.pages
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected list request")
    }
    fn list_folder_continue(&self, _: &str, cursor: &str) -> DropboxResult<DropboxListPage> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Continue(cursor.into()));
        self.pages
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected continue request")
    }
    fn get_temporary_link(&self, _: &str, path: &str) -> DropboxResult<DropboxTemporaryLink> {
        self.calls.lock().unwrap().push(Call::Link(path.into()));
        if self.missing_links.lock().unwrap().contains(path) {
            return Err(meshcatalog_core::error::IpcError::FileNotFound.into());
        }
        let mut url = Url::parse("https://example.test/").unwrap();
        url.query_pairs_mut().append_pair("path", path);
        let size = self
            .ranges
            .lock()
            .unwrap()
            .get(path)
            .expect("unexpected link request")
            .content_len();
        Ok(DropboxTemporaryLink {
            url,
            revision: "r1".into(),
            size,
        })
    }
    fn open_range(
        &self,
        link: Url,
        len: u64,
        _: &CancellationToken,
    ) -> Result<Box<dyn RemoteRangeReader>, meshcatalog_core::error::IpcError> {
        let (_, path) = link.query_pairs().next().unwrap();
        let range = self
            .ranges
            .lock()
            .unwrap()
            .remove(path.as_ref())
            .expect("unexpected range request");
        assert_eq!(range.content_len(), len);
        Ok(range)
    }
    fn get_thumbnail_batch(
        &self,
        _: &str,
        paths: &[String],
    ) -> DropboxResult<Vec<DropboxThumbnail>> {
        assert!(paths.len() <= 25);
        self.calls
            .lock()
            .unwrap()
            .push(Call::Thumbnails(paths.to_vec()));
        let previews = self.previews.lock().unwrap();
        Ok(paths
            .iter()
            .filter_map(|path| {
                previews.get(path).map(|bytes| DropboxThumbnail {
                    path_normalized: path.to_lowercase(),
                    bytes: bytes.clone(),
                })
            })
            .collect())
    }
    fn download(
        &self,
        _: &str,
        path: &str,
        limit: u64,
        _: &CancellationToken,
    ) -> DropboxResult<Vec<u8>> {
        self.calls.lock().unwrap().push(Call::Download(path.into()));
        let bytes = self
            .downloads
            .lock()
            .unwrap()
            .get(path)
            .expect("unexpected download")
            .clone();
        assert!(bytes.len() as u64 <= limit);
        Ok(bytes)
    }
}
