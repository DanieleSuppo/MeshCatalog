#[path = "common/dropbox.rs"]
mod dropbox;

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    time::Instant,
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use dropbox::{Call, MockDropboxClient};
use meshcatalog_core::{
    contracts::*,
    db::Database,
    dropbox::{
        account::DropboxConnector,
        oauth::{authorize, resolve_client_id, REDIRECT_URI},
        secret_store::InMemorySecretStore,
        *,
    },
    error::IpcError,
    pipeline::{run_dropbox_pass1, PauseGate, PipelineSink, DROPBOX_INVENTORY_LABEL},
};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

fn callback(auth: &url::Url, path: &str, state: &str) -> String {
    let redirect = auth
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri")
        .unwrap()
        .1;
    let redirect = url::Url::parse(&redirect).unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", redirect.port().unwrap())).unwrap();
    write!(
        stream,
        "GET {path}?code=test-code&state={state} HTTP/1.1\r\nHost: localhost:53682\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

#[test]
fn desktop_pkce_accepts_only_matching_state_and_exchanges_code() {
    for value in [None, Some(""), Some("  ")] {
        assert!(matches!(
            resolve_client_id(value, None),
            Err(IpcError::DropboxAuthFailed)
        ));
    }
    let client = MockDropboxClient::default();
    {
        let _occupied = TcpListener::bind(("127.0.0.1", 53682)).unwrap();
        let result = authorize(&client, "public-client", &CancellationToken::new(), |_| {
            panic!("must bind before launching the browser")
        });
        assert!(matches!(result, Err(IpcError::DropboxAuthFailed)));
    }
    let cancel = CancellationToken::new();
    let mut launched = false;
    let result = authorize(&client, "public-client", &cancel, |_| {
        launched = true;
        cancel.cancel();
        Ok(())
    });
    assert!(launched && matches!(result, Err(IpcError::DropboxAuthFailed)));
    std::thread::scope(|scope| {
        let session = authorize(
            &client,
            "public-client",
            &CancellationToken::new(),
            |auth| {
                let auth = auth.clone();
                let client = &client;
                scope.spawn(move || {
                        let params: std::collections::BTreeMap<_, _> = auth.query_pairs().collect();
                        assert_eq!(params["code_challenge_method"], "S256");
                        assert_eq!(params["token_access_type"], "offline");
                        assert_eq!(
                            URL_SAFE_NO_PAD
                                .decode(params["code_challenge"].as_bytes())
                                .unwrap()
                                .len(),
                            Sha256::output_size()
                        );
                        *client.challenge.lock().unwrap() =
                            Some(params["code_challenge"].to_string());
                        assert_eq!(params["redirect_uri"], REDIRECT_URI);
                        assert_eq!(REDIRECT_URI, "http://localhost:53682/callback");
                        assert!(
                            callback(&auth, "/wrong", &params["state"]).starts_with("HTTP/1.1 400")
                        );
                        assert!(callback(&auth, "/callback", "wrong").starts_with("HTTP/1.1 400"));
                        assert!(callback(&auth, "/callback", &params["state"])
                            .contains("Autorizzazione completata"));
                    });
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(session.account_id, "dbid:test");
        assert_eq!(session.refresh_token, "refresh");
    });
}

fn session(id: &str) -> DropboxSession {
    DropboxSession {
        account_id: id.into(),
        account_email: "test@example.test".into(),
        access_token: "access".into(),
        refresh_token: "refresh".into(),
        expires_at_unix: u64::MAX,
    }
}

fn fixture() -> (
    tempfile::TempDir,
    Database,
    Arc<MockDropboxClient>,
    DropboxConnector,
) {
    let app = tempfile::tempdir().unwrap();
    let db = Database::open(&app.path().canonicalize().unwrap().join("catalog.db")).unwrap();
    let client = Arc::new(MockDropboxClient::default());
    let connector = DropboxConnector::new(client.clone(), Arc::new(InMemorySecretStore::default()));
    connector
        .save_authorization(&db, &session("dbid:test"))
        .unwrap();
    (app, db, client, connector)
}

fn path(display: &str) -> DropboxPath {
    DropboxPath {
        name: display.rsplit('/').next().unwrap().into(),
        path_display: display.into(),
        path_normalized: display.to_lowercase(),
    }
}

fn file(display: &str, rev: &str) -> DropboxEntry {
    DropboxEntry::File {
        path: path(display),
        size_bytes: 123,
        content_hash: Some("a".repeat(64)),
        rev: rev.into(),
        modified_at_unix: None,
    }
}

fn page(
    entries: Vec<DropboxEntry>,
    cursor: &str,
    has_more: bool,
) -> DropboxResult<DropboxListPage> {
    Ok(DropboxListPage {
        entries,
        cursor: cursor.into(),
        has_more,
    })
}

#[test]
fn account_and_sources_share_one_session_without_browse_writes() {
    let (_app, db, client, connector) = fixture();
    let roots = |s: &str| connector.add_source(&db, s, None);
    for root in ["", "/"] {
        let id = roots(root).unwrap();
        assert_eq!(db.list_sources().unwrap()[0].root_uri, "dropbox://root");
        assert!(matches!(roots("/Resina"), Err(IpcError::SourceOverlap)));
        assert!(db.remove_source(id).unwrap());
    }
    let a = roots(" /A/ ").unwrap();
    assert!(matches!(roots("/a/B"), Err(IpcError::SourceOverlap)));
    let b = roots("/ab").unwrap();
    let nested = roots(r"\Stampa3D\\Resina\").unwrap();
    let sources = db.list_sources().unwrap();
    assert_eq!(sources[2].root_uri, "dropbox:///Stampa3D/Resina");
    assert_eq!(sources[2].root_display_path, "/Stampa3D/Resina");
    assert!(matches!(
        connector.save_authorization(&db, &session("dbid:other")),
        Err(IpcError::DropboxAuthFailed)
    ));
    let changes = || db.with_writer(|conn| Ok(conn.total_changes())).unwrap();
    let before = changes();
    client.pages.lock().unwrap().extend([
        page(
            vec![
                DropboxEntry::Folder(path("/A/Parts")),
                file("/A/file.stl", "r1"),
            ],
            "browse",
            true,
        ),
        page(
            vec![DropboxEntry::Folder(path("/A/Figures"))],
            "done",
            false,
        ),
    ]);
    let folders = connector.browse("/A/", &CancellationToken::new()).unwrap();
    assert_eq!(
        folders.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
        ["Figures", "Parts"]
    );
    assert_eq!(changes(), before);
    assert_eq!(
        &*client.calls.lock().unwrap(),
        &[
            Call::List("/A".into(), false, false, 2000),
            Call::Continue("browse".into())
        ]
    );
    client
        .pages
        .lock()
        .unwrap()
        .push_back(Err(IpcError::DropboxAuthRequired.into()));
    assert!(matches!(
        connector.browse("/A", &CancellationToken::new()),
        Err(IpcError::DropboxAuthRequired)
    ));
    assert!(connector.status(&db).unwrap().needs_reauth);
    assert_eq!(changes(), before);
    connector
        .save_authorization(&db, &session("dbid:test"))
        .unwrap();
    connector.remove_source(&db, a).unwrap();
    connector.remove_source(&db, nested).unwrap();
    assert!(connector.status(&db).unwrap().connected);
    connector.remove_source(&db, b).unwrap();
    assert!(!connector.status(&db).unwrap().connected);
    assert_eq!(client.calls.lock().unwrap().last(), Some(&Call::Revoke));
}

#[derive(Default)]
struct Sink(Vec<IndexerErrorEvent>);
#[test]
fn dismiss_scan_notices_matches_exact_rows_and_preserves_auth_after_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().canonicalize().unwrap().join("catalog.db");
    let db = Database::open(&path).unwrap();
    let store = Arc::new(InMemorySecretStore::default());
    let client = Arc::new(MockDropboxClient::default());
    let connector = DropboxConnector::new(client.clone(), store.clone());
    connector
        .save_authorization(
            &db,
            &DropboxSession {
                account_id: "account".into(),
                account_email: "account@example.test".into(),
                access_token: "access".into(),
                refresh_token: "refresh".into(),
                expires_at_unix: u64::MAX,
            },
        )
        .unwrap();
    let auth = connector.add_source(&db, "/Auth", None).unwrap();
    let first = connector.add_source(&db, "/First", None).unwrap();
    let second = connector.add_source(&db, "/Second", None).unwrap();
    let marker = IpcError::DropboxAuthRequired.to_string();
    db.mark_source_status(
        auth,
        meshcatalog_core::contracts::SourceStatus::Unavailable,
        Some(&marker),
        false,
    )
    .unwrap();
    for id in [first, second] {
        db.mark_source_status(
            id,
            meshcatalog_core::contracts::SourceStatus::Idle,
            Some("a.zip: same\nb.zip: same\nno path"),
            false,
        )
        .unwrap();
    }
    let last = |db: &Database, id| {
        db.list_sources()
            .unwrap()
            .into_iter()
            .find(|row| row.id == id)
            .unwrap()
            .last_error
    };
    db.dismiss_scan_notices(Some(first), Some("same")).unwrap();
    assert_eq!(
        last(&db, first).as_deref(),
        Some("a.zip: same\nb.zip: same\nno path")
    );
    db.dismiss_scan_notices(Some(first), Some("a.zip: same"))
        .unwrap();
    assert_eq!(last(&db, first).as_deref(), Some("b.zip: same\nno path"));
    assert_eq!(
        last(&db, second).as_deref(),
        Some("a.zip: same\nb.zip: same\nno path")
    );
    db.dismiss_scan_notices(None, Some("no path")).unwrap();
    assert_eq!(last(&db, first).as_deref(), Some("b.zip: same"));
    assert_eq!(
        last(&db, second).as_deref(),
        Some("a.zip: same\nb.zip: same")
    );
    db.dismiss_scan_notices(Some(first), None).unwrap();
    assert_eq!(last(&db, first), None);
    db.dismiss_scan_notices(Some(auth), Some(&marker)).unwrap();
    assert_eq!(last(&db, auth).as_deref(), Some(marker.as_str()));
    db.dismiss_scan_notices(None, None).unwrap();
    assert_eq!(last(&db, second), None);

    // Cancel after the scan has entered Pass 1, before the next page can commit.
    let cancel = CancellationToken::new();
    struct CancelAtStart<'a>(&'a CancellationToken);
    impl PipelineSink for CancelAtStart<'_> {
        fn progress(&mut self, _: IndexerProgressEvent) {
            self.0.cancel();
        }
        fn batch_updated(&mut self, _: IndexerBatchUpdatedEvent) {
            unreachable!();
        }
        fn error(&mut self, _: IndexerErrorEvent) {
            unreachable!();
        }
    }
    client
        .pages
        .lock()
        .unwrap()
        .push_back(page(vec![], "cursor", false));
    let result = run_dropbox_pass1(
        &db,
        auth,
        &connector,
        &cancel,
        &PauseGate::default(),
        &mut CancelAtStart(&cancel),
    )
    .unwrap();
    assert!(result.cancelled);
    drop(db);
    let db = Database::open(&path).unwrap();
    let status = DropboxConnector::new(client, store).status(&db).unwrap();
    assert!(status.needs_reauth);
    assert!(!status.connected);
    assert_eq!(last(&db, auth), Some(marker));
}

impl PipelineSink for Sink {
    fn progress(&mut self, e: IndexerProgressEvent) {
        assert_eq!(e.phase_label, DROPBOX_INVENTORY_LABEL);
    }
    fn batch_updated(&mut self, _: IndexerBatchUpdatedEvent) {}
    fn error(&mut self, e: IndexerErrorEvent) {
        assert!(e.recoverable);
        self.0.push(e);
    }
}

#[test]
fn pass1_failures_append_to_existing_notices() {
    let (_app, db, client, connector) = fixture();
    let source = connector.add_source(&db, "/Collection", None).unwrap();
    db.mark_source_status(
        source,
        SourceStatus::Idle,
        Some("Pack.zip: bad header"),
        false,
    )
    .unwrap();
    let mut sink = Sink::default();
    let mut run = || {
        run_dropbox_pass1(
            &db,
            source,
            &connector,
            &CancellationToken::new(),
            &PauseGate::default(),
            &mut sink,
        )
    };
    client
        .pages
        .lock()
        .unwrap()
        .push_back(page(vec![], "", false));
    assert_eq!(run().unwrap().errors_count, 1);
    let network = IpcError::DropboxNetworkError.to_string();
    let last = || db.list_sources().unwrap().remove(0);
    assert_eq!(last().status, SourceStatus::Error);
    assert_eq!(
        last().last_error,
        Some(format!("Pack.zip: bad header\n{network}"))
    );
    client
        .pages
        .lock()
        .unwrap()
        .push_back(Err(IpcError::InternalError.into()));
    assert!(matches!(run(), Err(IpcError::InternalError)));
    assert_eq!(
        last().last_error,
        Some(format!(
            "Pack.zip: bad header\n{network}\n{}",
            IpcError::InternalError
        ))
    );
}

#[test]
fn pass1_initial_delta_rollback_reset_and_offline_catalog() {
    let (_app, db, client, connector) = fixture();
    let user = tempfile::tempdir().unwrap();
    let source = connector.add_source(&db, "/Collection", None).unwrap();
    let cursor = || {
        db.with_reader(|conn| {
            Ok(conn.query_row(
                "SELECT cursor_token FROM sources WHERE id=?1",
                [source],
                |r| r.get::<_, Option<String>>(0),
            )?)
        })
        .unwrap()
    };
    let run = |sink: &mut Sink| {
        run_dropbox_pass1(
            &db,
            source,
            &connector,
            &CancellationToken::new(),
            &PauseGate::default(),
            sink,
        )
    };
    let mut sink = Sink::default();
    let mut entries = vec![
        DropboxEntry::Folder(path("/collection/Fig")),
        DropboxEntry::Folder(path("/collection/Fig/STLs")),
        file("/collection/Fig/STLs/body.stl", "v1"),
        file("/collection/Fig/full.stl", "v1"),
        file("/collection/.git/hidden.stl", "v1"),
    ];
    entries.extend((0..10_010).map(|i| file(&format!("/collection/Box{i}.zip"), "v1")));
    client.pages.lock().unwrap().extend([
        page(entries, "page-2", true),
        page(vec![], "initial", false),
    ]);
    let first = run(&mut sink).unwrap();
    assert_eq!(first.files_indexed, 10_012);
    assert_eq!(cursor().as_deref(), Some("initial"));
    db.with_reader(|conn| {
        let packs: i64 = conn.query_row(
            "SELECT count(*) FROM models WHERE container_kind='folder_pack'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(packs, 1);
        Ok(())
    })
    .unwrap();
    let changes = || {
        (0..50)
            .map(|i| file(&format!("/collection/box{i}.zip"), "v2"))
            .collect()
    };
    client
        .pages
        .lock()
        .unwrap()
        .push_back(page(changes(), "delta", false));
    db.with_writer(|conn| { conn.execute_batch("CREATE TRIGGER reject_cursor BEFORE UPDATE OF cursor_token ON sources WHEN NEW.cursor_token='delta' BEGIN SELECT RAISE(ABORT,'test rollback'); END;")?; Ok(()) }).unwrap();
    assert!(run(&mut sink).is_err());
    assert_eq!(cursor().as_deref(), Some("initial"));
    let revised = || {
        db.with_reader(|conn| {
            Ok(conn.query_row(
                "SELECT count(*) FROM files WHERE dropbox_rev='v2'",
                [],
                |r| r.get::<_, i64>(0),
            )?)
        })
        .unwrap()
    };
    assert_eq!(revised(), 0);
    db.with_writer(|conn| {
        conn.execute_batch("DROP TRIGGER reject_cursor")?;
        Ok(())
    })
    .unwrap();
    client
        .pages
        .lock()
        .unwrap()
        .push_back(page(changes(), "delta", false));
    let start = Instant::now();
    run(&mut sink).unwrap();
    let elapsed = start.elapsed();
    eprintln!("SC-003: 50 changes / 10,012 files: {elapsed:?}");
    assert!(elapsed.as_secs_f64() < 10.0, "delta took {elapsed:?}");
    assert_eq!(revised(), 50);
    client.pages.lock().unwrap().extend([
        page(
            vec![DropboxEntry::Deleted(path("/collection/FIG"))],
            "deleted",
            false,
        ),
        Err(DropboxError::CursorReset),
        page(vec![file("/collection/final.stl", "v3")], "reset", false),
    ]);
    // The recursive sync explicitly requests deletions; a delta must remove the whole branch.
    assert_eq!(run(&mut sink).unwrap().files_indexed, 10_010);
    assert_eq!(cursor().as_deref(), Some("deleted"));
    assert_eq!(
        client.calls.lock().unwrap().last(),
        Some(&Call::Continue("delta".into()))
    );
    db.with_reader(|conn| {
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM files WHERE uri LIKE 'dropbox:///collection/fig/%'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(run(&mut sink).unwrap().files_indexed, 1);
    assert_eq!(cursor().as_deref(), Some("reset"));
    assert_eq!(
        client.calls.lock().unwrap().last(),
        Some(&Call::List("/Collection".into(), true, true, 2000))
    );
    assert_eq!(
        &client.calls.lock().unwrap()[..2],
        &[
            Call::List("/Collection".into(), true, true, 2000),
            Call::Continue("page-2".into())
        ]
    );
    connector.disconnect(&db).unwrap();
    let status = connector.status(&db).unwrap();
    assert!(!status.connected && status.needs_reauth);
    let sources = db.list_sources().unwrap();
    assert_eq!(sources[0].status, SourceStatus::Unavailable);
    assert_eq!(sources[0].file_count, 1);
    run(&mut sink).unwrap();
    assert!(sink
        .0
        .iter()
        .any(|e| e.message == IpcError::DropboxAuthRequired.to_string()));
    connector
        .save_authorization(&db, &session("dbid:test"))
        .unwrap();
    assert_eq!(db.list_sources().unwrap()[0].status, SourceStatus::Idle);
    assert!(user.path().read_dir().unwrap().next().is_none());
}

#[test]
fn reset_preserves_unchanged_files_and_offline_delta_does_not_publish() {
    use std::time::Duration;
    let (_app, db, client, connector) = fixture();
    let user = tempfile::tempdir().unwrap();
    let user_file = user.path().join("Anchor.png");
    std::fs::write(&user_file, b"untouched").unwrap();
    let local = db.add_local_source(user.path(), None).unwrap();
    let source = connector.add_source(&db, "/Collection", None).unwrap();
    let run = |sink: &mut Sink| {
        run_dropbox_pass1(
            &db,
            source,
            &connector,
            &CancellationToken::new(),
            &PauseGate::default(),
            sink,
        )
    };
    let mut sink = Sink::default();
    client.pages.lock().unwrap().push_back(page(
        vec![
            file("/Collection/Anchor.png", "r1"),
            file("/Collection/X.stl", "r1"),
        ],
        "initial",
        false,
    ));
    run(&mut sink).unwrap();
    let thumb: (i64, i64) = db.with_writer(|conn| {
        let id = conn.query_row("INSERT INTO thumbnails(cache_key,rel_webp_path,origin,width,height,created_at)
            VALUES ('anchor','anchor.webp','dropbox_thumb',256,256,1) RETURNING id", [], |r| r.get::<_, i64>(0))?;
        let file = conn.query_row("UPDATE files SET thumb_id=?1,preview_state='extracted' WHERE ext='png' RETURNING id", [id], |r| r.get::<_, i64>(0))?;
        conn.execute("INSERT INTO fingerprint_overrides(fingerprint,tag_id,updated_at) SELECT 'dropbox:history',min(id),1 FROM tags", [])?;
        Ok((file, id))
    }).unwrap();
    client.pages.lock().unwrap().extend(
        std::iter::once(page(
            vec![DropboxEntry::Deleted(path("/Collection/Anchor.png"))],
            "not-published",
            true,
        ))
        .chain((0..4).map(|_| Err(DropboxError::Unavailable(Some(Duration::ZERO))))),
    );
    let failed = run(&mut sink).unwrap();
    assert_eq!(failed.errors_count, 1);
    assert_eq!(
        sink.0.last().unwrap().message,
        IpcError::DropboxNetworkError.to_string()
    );
    client.pages.lock().unwrap().extend([
        Err(DropboxError::CursorReset),
        page(
            vec![
                file("/collection/Anchor.png", "r1"),
                file("/Collection/Added.stl", "r2"),
            ],
            "reset",
            false,
        ),
    ]);
    run(&mut sink).unwrap();
    assert!(
        client
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| **call == Call::Continue("initial".into()))
            .count()
            >= 2
    );
    db.with_reader(|conn| {
        let after = conn.query_row("SELECT id,thumb_id FROM files WHERE preview_state='extracted'", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        assert_eq!(thumb, after);
        let saved: i64 = conn.query_row("SELECT count(*) FROM fingerprint_overrides WHERE fingerprint='dropbox:history'", [], |r| r.get(0))?;
        assert_eq!(saved, 1);
        let new: i64 = conn.query_row("SELECT count(*) FROM files WHERE filename='Added.stl' AND geometry_state='pending' AND storage_state='dropbox_remote'", [], |r| r.get(0))?;
        assert_eq!(new, 1);
        Ok(())
    }).unwrap();
    assert_eq!(
        db.list_sources()
            .unwrap()
            .iter()
            .find(|s| s.id == local)
            .unwrap()
            .file_count,
        0
    );
    assert_eq!(std::fs::read(&user_file).unwrap(), b"untouched");
    assert_eq!(user.path().read_dir().unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn dpapi_keeps_only_ciphertext_on_disk_and_wipes_it() {
    use meshcatalog_core::dropbox::secret_store::DpapiSecretStore;
    let app = tempfile::tempdir().unwrap();
    let dir = app.path().canonicalize().unwrap();
    let store = DpapiSecretStore::new(&dir);
    let session = session("dbid:test");
    let path = dir.join("dropbox-session.dpapi");
    assert!(store.load().unwrap().is_none());
    store.save(&session).unwrap();
    let encrypted = std::fs::read(&path).unwrap();
    assert!(serde_json::from_slice::<DropboxSession>(&encrypted).is_err());
    assert!(!encrypted
        .windows(session.refresh_token.len())
        .any(|window| window == session.refresh_token.as_bytes()));
    assert_eq!(
        store.load().unwrap().unwrap().refresh_token,
        session.refresh_token
    );
    store
        .save(&DropboxSession {
            refresh_token: "rotated".into(),
            ..session
        })
        .unwrap();
    assert_eq!(store.load().unwrap().unwrap().refresh_token, "rotated");
    assert_eq!(dir.read_dir().unwrap().count(), 1);
    store.clear().unwrap();
    store.clear().unwrap();
    assert!(!path.exists());
}
