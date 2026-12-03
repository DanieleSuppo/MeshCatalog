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
