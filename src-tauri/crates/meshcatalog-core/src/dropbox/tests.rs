use super::*;
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Barrier,
    },
};

#[derive(Default)]
struct Store(Mutex<Option<DropboxSession>>);
impl SecretStore for Store {
    fn load(&self) -> Result<Option<DropboxSession>, IpcError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save(&self, session: &DropboxSession) -> Result<(), IpcError> {
        *self.0.lock().unwrap() = Some(session.clone());
        Ok(())
    }
    fn clear(&self) -> Result<(), IpcError> {
        *self.0.lock().unwrap() = None;
        Ok(())
    }
}

fn session(expires_at_unix: u64) -> DropboxSession {
    DropboxSession {
        account_id: "dbid:test".into(),
        account_email: "user@example.test".into(),
        access_token: "old".into(),
        refresh_token: "refresh".into(),
        expires_at_unix,
    }
}

fn refreshed() -> DropboxToken {
    DropboxToken {
        access_token: "new".into(),
        refresh_token: None,
        expires_in: 3600,
    }
}

#[test]
fn session_is_camel_case_for_the_secret_store() {
    let encoded = serde_json::json!({"accountId":"dbid:test","accountEmail":"user@example.test","accessToken":"old","refreshToken":"refresh","expiresAtUnix":123});
    assert_eq!(serde_json::to_value(session(123)).unwrap(), encoded);
    let decoded: DropboxSession = serde_json::from_value(encoded.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), encoded);
}

#[test]
fn retry_stops_after_four_calls_and_prefers_retry_after_without_real_waits() {
    let token = CancellationToken::new();
    for rate_limited in [true, false] {
        let mut calls = 0;
        let mut delays = Vec::new();
        let result = retry::<()>(
            Flow::new(&token, None),
            false,
            || {
                calls += 1;
                let retry_after = (rate_limited && calls == 2).then(|| Duration::from_secs(12));
                Err(if rate_limited {
                    DropboxError::RateLimited(retry_after)
                } else {
                    DropboxError::Unavailable(retry_after)
                })
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
            |base| base + Duration::from_millis(100),
        );
        assert_eq!(calls, 4);
        assert_eq!(
            delays,
            [
                Duration::from_millis(1100),
                if rate_limited {
                    Duration::from_secs(12)
                } else {
                    Duration::from_millis(2100)
                },
                Duration::from_millis(4100)
            ]
        );
        assert_eq!(
            IpcError::from(result.unwrap_err()).code(),
            if rate_limited {
                crate::error::IpcErrorCode::DropboxRateLimited
            } else {
                crate::error::IpcErrorCode::DropboxNetworkError
            }
        );
    }
}

#[test]
fn cancellation_during_backoff_prevents_the_next_request() {
    let token = CancellationToken::new();
    let mut calls = 0;
    let result = retry::<()>(
        Flow::new(&token, None),
        false,
        || {
            calls += 1;
            Err(DropboxError::RateLimited(None))
        },
        |_| {
            token.cancel();
            Ok(())
        },
        |base| base,
    );
    assert!(matches!(result, Err(DropboxError::Cancelled)));
    assert_eq!(calls, 1);
}

#[test]
fn paused_operation_can_be_cancelled_before_contacting_dropbox() {
    let token = CancellationToken::new();
    let gate = PauseGate::default();
    gate.set_paused(true);
    let (waiting, started) = std::sync::mpsc::channel();
    let (called, operation) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let runner = scope.spawn(|| {
            waiting.send(()).unwrap();
            retry(
                Flow::new(&token, Some(&gate)),
                false,
                || {
                    called.send(()).unwrap();
                    Ok(())
                },
                |_| panic!("no retry expected"),
                |base| base,
            )
        });
        started.recv().unwrap();
        let while_paused = operation.recv_timeout(Duration::from_millis(20));
        token.cancel();
        gate.wake();
        assert!(matches!(
            while_paused,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(matches!(
            runner.join().unwrap(),
            Err(DropboxError::Cancelled)
        ));
    });
}

#[test]
fn concurrent_operations_share_one_refresh_when_expiry_is_within_a_minute() {
    let store = Arc::new(Store(Mutex::new(Some(session(unix_now() + 55)))));
    let coordinator = TokenCoordinator::new(store.clone());
    let token = CancellationToken::new();
    let calls = AtomicUsize::new(0);
    let start = Barrier::new(4);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                start.wait();
                coordinator
                    .request_with(
                        Flow::new(&token, None),
                        |refresh| {
                            assert_eq!(refresh, "refresh");
                            calls.fetch_add(1, Ordering::SeqCst);
                            Ok(refreshed())
                        },
                        |access| {
                            assert_eq!(access, "new");
                            Ok(())
                        },
                    )
                    .unwrap();
            });
        }
    });
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let saved = store.load().unwrap().unwrap();
    assert_eq!(saved.access_token, "new");
    assert_eq!(saved.refresh_token, "refresh");
    assert!(saved.expires_at_unix > unix_now() + 60);
}

#[test]
fn rejected_access_token_refreshes_only_once_and_persists_rotation() {
    let store = Arc::new(Store(Mutex::new(Some(session(unix_now() + 3600)))));
    let coordinator = TokenCoordinator::new(store.clone());
    let token = CancellationToken::new();
    let seen = RefCell::new(Vec::new());
    let result = coordinator.request_with(
        Flow::new(&token, None),
        |refresh| {
            assert_eq!(refresh, "refresh");
            Ok(DropboxToken {
                refresh_token: Some("rotated".into()),
                ..refreshed()
            })
        },
        |access| {
            seen.borrow_mut().push(access.to_owned());
            Err::<(), _>(DropboxError::ExpiredAccessToken)
        },
    );
    assert_eq!(seen.into_inner(), ["old", "new"]);
    assert!(matches!(
        IpcError::from(result.unwrap_err()),
        IpcError::DropboxAuthRequired
    ));
    assert_eq!(store.load().unwrap().unwrap().refresh_token, "rotated");
}

#[test]
fn an_unauthorized_request_must_not_be_replayed_on_a_different_account() {
    let expires = unix_now() + 3600;
    let coordinator = TokenCoordinator::new(Arc::new(Store(Mutex::new(Some(session(expires))))));
    let mut calls = 0;
    let result = coordinator.request_with(
        Flow::new(&CancellationToken::new(), None),
        |_| panic!("do not refresh another account"),
        |access| {
            assert_eq!(access, "old");
            calls += 1;
            coordinator
                .replace_session(&DropboxSession {
                    account_id: "dbid:different".into(),
                    access_token: "different".into(),
                    ..session(expires)
                })
                .unwrap();
            Err::<(), _>(DropboxError::ExpiredAccessToken)
        },
    );
    assert!(matches!(
        IpcError::from(result.unwrap_err()),
        IpcError::DropboxAuthRequired
    ));
    assert_eq!(calls, 1);
    coordinator.clear_session().unwrap();
    assert!(coordinator.session().unwrap().is_none());
}

#[test]
fn invalid_grant_stops_without_sending_the_protected_request() {
    let store = Arc::new(Store(Mutex::new(Some(session(0)))));
    let coordinator = TokenCoordinator::new(store.clone());
    let result = coordinator.request_with(
        Flow::new(&CancellationToken::new(), None),
        |_| Err(DropboxError::InvalidGrant),
        |_| panic!("expired token must not be used"),
    );
    let result: Result<(), _> = result;
    assert!(matches!(
        IpcError::from(result.unwrap_err()),
        IpcError::DropboxAuthRequired
    ));
    assert_eq!(store.load().unwrap().unwrap().access_token, "old");
}

struct OAuthMock {
    key: &'static str,
    challenge: Mutex<String>,
    exchanges: AtomicUsize,
    refreshes: AtomicUsize,
}

impl DropboxClient for OAuthMock {
    fn exchange_code(
        &self,
        code: &str,
        verifier: &str,
        redirect: &Url,
    ) -> DropboxResult<DropboxToken> {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        use sha2::{Digest, Sha256};
        assert_eq!(code, "fixture-code");
        assert_eq!(redirect.as_str(), oauth::REDIRECT_URI);
        assert_eq!(
            *self.challenge.lock().unwrap(),
            URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
        );
        if self.exchanges.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(DropboxError::Unavailable(None));
        }
        Ok(DropboxToken {
            access_token: "fixture-access".into(),
            refresh_token: Some("fixture-refresh".into()),
            expires_in: 1,
        })
    }

    fn refresh_token(&self, refresh_token: &str) -> DropboxResult<DropboxToken> {
        assert_eq!(self.key, "fixture-app-key");
        assert_eq!(refresh_token, "fixture-refresh");
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        Ok(refreshed())
    }

    fn get_current_account(&self, token: &str) -> DropboxResult<DropboxAccount> {
        assert_eq!(token, "fixture-access");
        Ok(DropboxAccount {
            account_id: "fixture-account".into(),
            email: "fixture@example.test".into(),
        })
    }

    fn list_folder(
        &self,
        token: &str,
        _: &str,
        _: bool,
        _: bool,
        _: u32,
    ) -> DropboxResult<DropboxListPage> {
        assert_eq!(token, "new");
        Ok(DropboxListPage {
            entries: vec![],
            cursor: "done".into(),
            has_more: false,
        })
    }

    fn revoke_token(&self, _: &str) -> DropboxResult<()> {
        unreachable!()
    }
    fn list_folder_continue(&self, _: &str, _: &str) -> DropboxResult<DropboxListPage> {
        unreachable!()
    }
    fn get_temporary_link(&self, _: &str, _: &str) -> DropboxResult<DropboxTemporaryLink> {
        unreachable!()
    }
    fn open_range(
        &self,
        _: Url,
        _: u64,
        _: &CancellationToken,
    ) -> Result<Box<dyn RemoteRangeReader>, IpcError> {
        unreachable!()
    }
    fn get_thumbnail_batch(&self, _: &str, _: &[String]) -> DropboxResult<Vec<DropboxThumbnail>> {
        unreachable!()
    }
    fn download(&self, _: &str, _: &str, _: u64, _: &CancellationToken) -> DropboxResult<Vec<u8>> {
        unreachable!()
    }
}

#[test]
fn oauth_denial_and_offline_do_not_save_then_retry_uses_the_same_client_for_refresh() {
    use std::{
        io::{Read, Write},
        net::TcpStream,
    };
    let tmp = tempfile::tempdir().unwrap();
    let db =
        crate::db::Database::open(&tmp.path().canonicalize().unwrap().join("catalog.db")).unwrap();
    let key = oauth::resolve_client_id(None, Some("fixture-app-key")).unwrap();
    let client = Arc::new(OAuthMock {
        key: "fixture-app-key",
        challenge: Mutex::default(),
        exchanges: AtomicUsize::default(),
        refreshes: AtomicUsize::default(),
    });
    let store = Arc::new(Store::default());
    let connector = account::DropboxConnector::new(client.clone(), store.clone());
    for (query, expected) in [
        ("error=access_denied", Some("DROPBOX_AUTH_FAILED")),
        ("code=fixture-code", Some("DROPBOX_NETWORK_ERROR")),
        ("code=fixture-code", None),
    ] {
        let cancel = CancellationToken::new();
        std::thread::scope(|scope| {
            let callback = |url: &Url| {
                let params: std::collections::BTreeMap<_, _> = url.query_pairs().collect();
                assert_eq!(params["client_id"], client.key);
                assert_eq!(params["code_challenge_method"], "S256");
                assert_eq!(
                    params["scope"],
                    "account_info.read files.metadata.read files.content.read"
                );
                *client.challenge.lock().unwrap() = params["code_challenge"].to_string();
                let state = params["state"].to_string();
                scope.spawn(move || {
                    let mut stream = TcpStream::connect(("127.0.0.1", 53682)).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    write!(stream, "GET /callback?{query}&state={state} HTTP/1.1\r\nHost: localhost:53682\r\n\r\n").unwrap();
                    // Send the complete request before reading the reply. Keep the
                    // exclusive Windows callback port reusable across the three attempts.
                    stream.shutdown(std::net::Shutdown::Write).unwrap();
                    let mut reply = String::new();
                    stream.read_to_string(&mut reply).unwrap();
                    assert!(reply.starts_with(if expected.is_some() { "HTTP/1.1 400" } else { "HTTP/1.1 200" }));
                    for value in ["fixture-code", "fixture-app-key", "fixture-access", "fixture@example.test", &state] {
                        assert!(!reply.contains(value));
                    }
                });
                Ok(())
            };
            let session = oauth::authorize(connector.client(), &key, &cancel, callback);
            assert!(store.load().unwrap().is_none());
            assert!(!connector.status(&db).unwrap().connected);
            if let Some(expected) = expected {
                let error = serde_json::to_string(&session.err().unwrap()).unwrap();
                assert!(error.contains(expected));
                assert!(!error.contains("fixture-"));
            } else {
                connector
                    .save_authorization(&db, &session.unwrap())
                    .unwrap();
                assert!(connector.status(&db).unwrap().connected);
                connector.browse("", &cancel).unwrap();
            }
        });
    }
    assert_eq!(client.exchanges.load(Ordering::SeqCst), 2);
    assert_eq!(client.refreshes.load(Ordering::SeqCst), 1);
    assert_eq!(store.load().unwrap().unwrap().access_token, "new");
}

#[test]
fn partial_ranges_require_exact_206_metadata_before_reading_any_body() {
    for (status, range) in [
        (200, None),
        (206, None),
        (206, Some("bytes 2-6/10")),
        (206, Some("bytes 2-5/11")),
        (206, Some("bytes 2-5/*")),
    ] {
        assert!(matches!(
            validate_range_response(10, 2, 5, status, range),
            Err(IpcError::RemoteRangeUnsupported)
        ));
    }
    assert_eq!(
        validate_range_response(10, 2, 5, 206, Some("bytes 2-5/10")).unwrap(),
        4
    );
    assert_eq!(validate_range_response(10, 0, 9, 200, None).unwrap(), 10);
    assert!(validate_range_response(10, 0, 10, 200, None).is_err());
    assert!(validate_range_response(10, 5, 2, 206, None).is_err());
}
