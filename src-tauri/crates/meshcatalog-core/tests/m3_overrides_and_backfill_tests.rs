mod common;

use common::{Events, Fixture};
use meshcatalog_core::{
    contracts::{
        IndexerBatchUpdatedEvent, IndexerErrorEvent, IndexerProgressEvent, SearchQuery,
        SourceFilter, TagOrigin, TagOverrideAction::*, ViewMode,
    },
    db::Database,
    error::IpcError,
    pipeline::{run_pending_taxonomy, run_scan, PauseGate, PipelineSink},
    scanner::attr_guard::{
        EntryMetadata, EntryMetadataInspector, MockMetadataInspector, OsMetadataInspector,
        RawWin32AttrFlags,
    },
    taxonomy::TAXONOMY_RULES_VERSION,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::SystemTime,
};
use tokio_util::sync::CancellationToken;
use zip::{write::SimpleFileOptions, ZipWriter};

fn scan(f: &Fixture, inspector: &(impl EntryMetadataInspector + Sync)) {
    let mut events = Events::default();
    let stats = run_scan(
        &f.db,
        f.source,
        inspector,
        &CancellationToken::new(),
        &mut events,
    )
    .unwrap();
    assert!(
        !stats.cancelled && events.errors.is_empty(),
        "{:?}",
        events.errors
    );
}

fn backfill(f: &Fixture) -> u64 {
    run_pending_taxonomy(
        &f.db,
        f.source,
        &CancellationToken::new(),
        &PauseGate::default(),
        &mut Events::default(),
    )
    .unwrap()
}

fn model(f: &Fixture, name: &str) -> (i64, Option<String>) {
    f.db.with_reader(|c| {
        Ok(c.query_row(
            "SELECT id,fingerprint FROM models WHERE raw_name=?1",
            [name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .unwrap()
}

fn correction(f: &Fixture, model: i64, slug: &str, excluded: bool) {
    f.db.with_reader(|c| {
        let (origin, confidence, is_excluded, evidence): (String, f64, bool, String) = c.query_row(
            "SELECT origin,confidence,is_excluded,evidence_json FROM model_tags mt JOIN tags t ON t.id=mt.tag_id WHERE model_id=?1 AND slug=?2",
            params![model, slug], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        assert_eq!((origin.as_str(), confidence, is_excluded), ("user_override", 1.0, excluded));
        let evidence: serde_json::Value = serde_json::from_str(&evidence).unwrap();
        assert_eq!(evidence["source"], "user_override");
        assert_eq!(evidence["weight"], 1.0);
        assert_eq!(evidence["version"], TAXONOMY_RULES_VERSION);
        assert_eq!(evidence["motivationIt"], if excluded { "Escluso dall'utente" } else { "Aggiunto manualmente dall'utente" });
        Ok(())
    }).unwrap();
    let detail = f.db.get_model_detail(model).unwrap();
    let shown = detail.tags.iter().find(|t| t.slug == slug);
    if excluded {
        assert!(shown.is_none());
    } else {
        assert_eq!(shown.unwrap().origin, TagOrigin::UserOverride);
        assert_eq!(
            shown.unwrap().motivation_it,
            "Aggiunto manualmente dall'utente"
        );
    }
}

fn registry(f: &Fixture, hash: &str, slug: &str) -> Option<(bool, i64)> {
    f.db.with_reader(|c| Ok(c.query_row(
        "SELECT is_excluded,updated_at FROM fingerprint_overrides fo JOIN tags t ON t.id=fo.tag_id WHERE fingerprint=?1 AND slug=?2",
        params![hash, slug], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)).unwrap()
}

fn assert_registered(f: &Fixture, hash: &str, slug: &str, excluded: bool) {
    let (actual, updated_at) = registry(f, hash, slug).unwrap();
    assert_eq!(actual, excluded);
    assert!(updated_at > 0);
}

type SnapshotEntry = (PathBuf, Option<(SystemTime, Vec<u8>)>);

fn snapshot(root: &Path) -> Vec<SnapshotEntry> {
    fn visit(path: &Path, snapshot: &mut Vec<SnapshotEntry>) {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let meta = entry.metadata().unwrap();
            let path = entry.path();
            // NTFS can update the directory timestamp after fixture creation has returned.
            let file = meta
                .is_file()
                .then(|| (meta.modified().unwrap(), fs::read(&path).unwrap()));
            snapshot.push((path.clone(), file));
            if meta.is_dir() {
                visit(&path, snapshot);
            }
        }
    }
    let mut result = Vec::new();
    visit(root, &mut result);
    result.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    result
}

fn indexed(f: &Fixture, id: i64, term: &str) -> bool {
    f.db.with_reader(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM models_fts WHERE rowid=?1 AND models_fts MATCH ?2)",
            params![id, format!("tags_it_en:\"{term}\"")],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

fn facet_matches(f: &Fixture, slug: &str) -> usize {
    let query = SearchQuery {
        view_mode: ViewMode::Models,
        limit: 10,
        facets: [("print_tech".into(), vec![slug.into()])].into(),
        text: String::new(),
        source_filter: SourceFilter::All,
        source_id: None,
        folder_id: None,
        offset: 0,
    };
    let page = f.db.search_catalog(&query).unwrap();
    let matches = page.items.len();
    assert_eq!(
        page.facet_counts["print_tech"]
            .iter()
            .find(|count| count.slug == slug)
            .unwrap()
            .count,
        matches as i64
    );
    matches
}

fn folder_counts(f: &Fixture) -> Vec<(i64, i64)> {
    f.db.with_reader(|c| {
        let mut stmt = c.prepare("SELECT json_extract(summary_json,'$.resin'),json_extract(summary_json,'$.fdm') FROM folders ORDER BY rel_path")?;
        let result = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(result)
    }).unwrap()
}

#[test]
fn override_rejects_bad_pairs_missing_models_and_retired_tags_without_deleting_legacy_data() {
    let f = Fixture::new();
    f.file("Model.stl", b"mesh");
    scan(&f, &OsMetadataInspector);
    let (id, hash) = model(&f, "Model.stl");
    f.db.with_writer(|c| {
        c.execute(
            "INSERT INTO tags VALUES(900,'creator','retired_creator','Vecchio','Retired')",
            [],
        )?;
        c.execute(
            "INSERT INTO model_tags VALUES(?1,900,'user_override',1,0,'legacy evidence')",
            [id],
        )?;
        c.execute(
            "INSERT INTO fingerprint_overrides VALUES(?1,900,0,123)",
            [&hash.unwrap()],
        )?;
        Ok(())
    })
    .unwrap();
    for (facet, slug) in [
        ("invalid", "resin"),
        ("theme", "resin"),
        ("theme", "freetext"),
        ("creator", "retired_creator"),
        ("creator", "Artisan Guild"),
    ] {
        for action in [Add, Exclude] {
            let err =
                f.db.override_model_tag(id, facet, slug, action)
                    .unwrap_err();
            assert!(matches!(err, IpcError::InvalidTag));
            assert_eq!(serde_json::to_value(err).unwrap()["code"], "INVALID_TAG");
        }
    }
    let err =
        f.db.override_model_tag(-1, "print_tech", "resin", Add)
            .unwrap_err();
    assert!(matches!(err, IpcError::ModelNotFound));
    assert_eq!(
        serde_json::to_value(err).unwrap()["code"],
        "MODEL_NOT_FOUND"
    );
    f.db.with_reader(|c| {
        assert_eq!(
            c.query_row(
                "SELECT evidence_json FROM model_tags WHERE tag_id=900",
                [],
                |r| r.get::<_, String>(0)
            )?,
            "legacy evidence"
        );
        assert_eq!(
            c.query_row(
                "SELECT updated_at FROM fingerprint_overrides WHERE tag_id=900",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            123
        );
        assert_eq!(
            c.query_row("SELECT count(*) FROM fingerprint_overrides", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn add_and_exclude_sync_search_facets_folders_and_fingerprint_before_returning() {
    let f = Fixture::new();
    f.file("Shelf/Group/Model.stl", b"mesh");
    scan(&f, &OsMetadataInspector);
    let before = snapshot(&f.root);
    let (id, hash) = model(&f, "Model.stl");
    let hash = hash.unwrap();
    assert!(indexed(&f, id, "unknown"));
    assert_eq!(folder_counts(&f), vec![(0, 0); 3]);
    for (slug, opposite, label, counts) in [
        ("resin", "fdm", "Resina", (1, 0)),
        ("fdm", "resin", "Filamento", (0, 1)),
    ] {
        f.db.override_model_tag(id, "print_tech", slug, Add)
            .unwrap();
        correction(&f, id, slug, false);
        assert!(!indexed(&f, id, "unknown"));
        assert!(indexed(&f, id, label));
        assert_eq!(facet_matches(&f, slug), 1);
        assert_eq!(facet_matches(&f, opposite), 0);
        assert_eq!(folder_counts(&f), vec![counts; 3]);
        assert_registered(&f, &hash, slug, false);
        f.db.override_model_tag(id, "print_tech", slug, Exclude)
            .unwrap();
        correction(&f, id, slug, true);
        assert!(!indexed(&f, id, label));
        assert!(indexed(&f, id, "unknown"));
        assert_eq!(facet_matches(&f, "unknown"), 1);
        assert_eq!(facet_matches(&f, slug), 0);
        assert_eq!(folder_counts(&f), vec![(0, 0); 3]);
        assert_registered(&f, &hash, slug, true);
    }
    assert_eq!(snapshot(&f.root), before);
}

#[test]
fn duplicate_copies_keep_local_intents_and_stale_exports_cannot_win() {
    let f = Fixture::new();
    let rescan = || scan(&f, &OsMetadataInspector);
    f.file("A/First.stl", b"verified shared mesh");
    rescan();
    let (a, hash) = model(&f, "First.stl");
    let hash = hash.unwrap();
    let edit = |id, action| {
        f.db.override_model_tag(id, "print_tech", "resin", action)
            .unwrap()
    };
    edit(a, Add);
    f.file("B/Second.stl", b"verified shared mesh");
    rescan();
    let (b, copy_hash) = model(&f, "Second.stl");
    assert_eq!(copy_hash.as_deref(), Some(hash.as_str()));
    assert!(!indexed(&f, b, "resina"));
    edit(b, Exclude);
    correction(&f, a, "resin", false);
    correction(&f, b, "resin", true);

    let offline_a = MockMetadataInspector::new([(
        f.root.join("A/First.stl"),
        RawWin32AttrFlags {
            file_attributes: 0x1000,
            reparse_tag: None,
            is_symlink: false,
        },
    )]);
    scan(&f, &offline_a);
    assert!(model(&f, "First.stl").1.is_none());
    rescan();
    assert_registered(&f, &hash, "resin", true);
    assert!(indexed(&f, a, "resina"));
    assert!(indexed(&f, b, "unknown"));
    assert_eq!(facet_matches(&f, "resin"), 1);

    edit(a, Exclude);
    edit(b, Add);
    scan(&f, &offline_a);
    rescan();
    assert_registered(&f, &hash, "resin", false);
    assert!(indexed(&f, a, "unknown"));
    assert!(indexed(&f, b, "resina"));
    assert_eq!(facet_matches(&f, "resin"), 1);
    for path in ["A/First.stl", "B/Second.stl"] {
        fs::remove_file(f.root.join(path)).unwrap();
    }
    rescan();
    f.file("Returned.stl", b"verified shared mesh");
    rescan();
    let (returned, _) = model(&f, "Returned.stl");
    correction(&f, returned, "resin", false);
    assert_eq!(facet_matches(&f, "resin"), 1);

    // A replayed record is not a new edit, even after losing its verified identity.
    f.file("D/Fourth.stl", b"verified shared mesh");
    rescan();
    let (fourth, _) = model(&f, "Fourth.stl");
    edit(fourth, Exclude);
    let offline_returned = MockMetadataInspector::new([(
        f.root.join("Returned.stl"),
        RawWin32AttrFlags {
            file_attributes: 0x1000,
            reparse_tag: None,
            is_symlink: false,
        },
    )]);
    scan(&f, &offline_returned);
    rescan();
    assert_registered(&f, &hash, "resin", true);
    correction(&f, returned, "resin", false);
    correction(&f, fourth, "resin", true);
}

#[test]
fn deferred_edit_order_uses_edit_time_not_scan_order_and_ambiguous_moves_do_not_replay() {
    let f = Fixture::new();
    let rescan = || scan(&f, &OsMetadataInspector);
    f.file("A/First.stl", b"verified shared mesh");
    f.file("B/Second.stl", b"verified shared mesh");
    let offline_b = MockMetadataInspector::new([(
        f.root.join("B/Second.stl"),
        RawWin32AttrFlags {
            file_attributes: 0x1000,
            reparse_tag: None,
            is_symlink: false,
        },
    )]);
    scan(&f, &offline_b);
    let (a, hash) = model(&f, "First.stl");
    let hash = hash.unwrap();
    let (b, deferred) = model(&f, "Second.stl");
    assert!(deferred.is_none());
    let edit = |id, action| {
        f.db.override_model_tag(id, "print_tech", "fdm", action)
            .unwrap()
    };
    edit(a, Exclude);
    edit(b, Add);
    assert_registered(&f, &hash, "fdm", true);
    assert_eq!(facet_matches(&f, "fdm"), 1);
    rescan();
    assert_registered(&f, &hash, "fdm", false);
    correction(&f, a, "fdm", true);
    correction(&f, b, "fdm", false);

    // Two disappeared copies and only one destination cannot establish model continuity.
    fs::remove_file(f.root.join("A/First.stl")).unwrap();
    fs::rename(f.root.join("B/Second.stl"), f.root.join("Returned.stl")).unwrap();
    rescan();
    let (returned, same_hash) = model(&f, "Returned.stl");
    assert_eq!(same_hash.as_deref(), Some(hash.as_str()));
    assert_ne!(returned, a);
    assert_ne!(returned, b);
    assert!(indexed(&f, returned, "unknown"));
    assert_eq!(facet_matches(&f, "fdm"), 0);
    assert_registered(&f, &hash, "fdm", false);
}

#[test]
fn matched_move_does_not_import_a_deleted_copys_correction() {
    let f = Fixture::new();
    let rescan = || scan(&f, &OsMetadataInspector);
    f.file("A/First.stl", b"verified shared mesh");
    f.file("B/Second.stl", b"verified shared mesh");
    rescan();
    let (a, hash) = model(&f, "First.stl");
    let (b, copy_hash) = model(&f, "Second.stl");
    assert_eq!(copy_hash, hash);
    f.db.override_model_tag(b, "print_tech", "fdm", Add)
        .unwrap();
    fs::remove_file(f.root.join("B/Second.stl")).unwrap();
    rescan();
    fs::rename(f.root.join("A/First.stl"), f.root.join("Moved.stl")).unwrap();
    rescan();
    assert_eq!(model(&f, "Moved.stl"), (a, hash.clone()));
    assert!(indexed(&f, a, "unknown"));
    assert_eq!(facet_matches(&f, "fdm"), 0);
    assert_registered(&f, &hash.unwrap(), "fdm", false);
}

#[derive(Default)]
struct SemanticEvents {
    events: Events,
    batches: Vec<IndexerBatchUpdatedEvent>,
}

impl PipelineSink for SemanticEvents {
    fn error(&mut self, e: IndexerErrorEvent) {
        self.events.error(e);
    }
    fn progress(&mut self, e: IndexerProgressEvent) {
        self.events.progress(e);
    }
    fn batch_updated(&mut self, e: IndexerBatchUpdatedEvent) {
        self.batches.push(e);
    }
}

#[test]
fn semantic_batches_are_atomic_resumable_and_use_only_catalog_metadata() {
    let mut f = Fixture::new();
    f.file("Fantasy/Quartz.stl", b"mesh");
    f.file("Neutral/Amber.stl", b"other mesh");
    scan(&f, &OsMetadataInspector);
    let quartz = model(&f, "Quartz.stl").0;
    let orphan_root = f.root.with_file_name("orphan-source");
    fs::create_dir(&orphan_root).unwrap();
    let orphan_source = f.db.add_local_source(&orphan_root, None).unwrap();
    fs::remove_dir(&orphan_root).unwrap();
    let parked = f.root.with_file_name("parked-source");
    fs::rename(&f.root, &parked).unwrap();
    let before = snapshot(&parked);
    f.db.with_writer(|c| {
        c.execute_batch(
            "UPDATE models SET taxonomy_version=CASE WHEN raw_name='Quartz.stl' THEN 3 ELSE 0 END;
             DELETE FROM models_fts WHERE rowid IN (SELECT id FROM models WHERE taxonomy_version=0);
             UPDATE models_fts SET tags_it_en='fantasy dragon wizard';
             UPDATE files SET search_version=0;
             UPDATE files_fts SET filename='obsolete';",
        )?;
        c.execute(
            "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<250)
             INSERT INTO files(source_id,uri,rel_path,filename,ext,storage_state,size_bytes)
             SELECT ?1,s.root_uri || '/Wall' || i || '.png','Wall' || i || '.png',
                    'Wall' || i || '.png','png','local_resident',1 FROM n,sources s WHERE s.id=?1",
            [f.source],
        )?;
        c.execute(
            "INSERT INTO files(source_id,uri,rel_path,filename,ext,storage_state,size_bytes)
             SELECT id,root_uri || '/Dragon''s Rest/Wall.png','Dragon''s Rest/Wall.png',
                    'Wall.png','png','cloud_placeholder',1 FROM sources WHERE id=?1",
            [orphan_source],
        )?;
        c.execute_batch(
            "CREATE TEMP TRIGGER fail_semantic BEFORE UPDATE OF search_version ON files
             WHEN OLD.model_id IS NULL BEGIN SELECT RAISE(ABORT,'test semantic failure'); END;
             CREATE TEMP TRIGGER preserve_folder_covers BEFORE UPDATE OF hero_thumb_id,preview_json,scrub_json ON folders
             BEGIN SELECT RAISE(ABORT,'semantic work must not touch folder covers'); END;"
        )?;
        Ok(())
    })
    .unwrap();
    let path_db = f.root.with_file_name("catalog.db");
    let cancel = CancellationToken::new();
    let gate = PauseGate::default();
    let mut events = SemanticEvents::default();
    let source = f.source;
    let run = |db: &Database,
               cancel: &CancellationToken,
               gate: &PauseGate,
               events: &mut SemanticEvents| {
        run_pending_taxonomy(db, source, cancel, gate, events)
    };
    assert!(run(&f.db, &cancel, &gate, &mut events).is_err());
    assert!(events.batches.is_empty());
    assert!(indexed(&f, quartz, "dragon"));
    let reader = Connection::open(&path_db).unwrap();
    let versions = |reader: &Connection| {
        reader
            .query_row(
                "SELECT (SELECT sum(taxonomy_version) FROM models),
                    (SELECT count(*) FROM files WHERE search_version=?1),
                    (SELECT count(*) FROM files_fts WHERE files_fts MATCH 'filename:obsolete')",
                [TAXONOMY_RULES_VERSION],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )
            .unwrap()
    };
    assert_eq!(versions(&reader), (3, 0, 2));
    assert_eq!(
        f.db.sources_with_pending_taxonomy().unwrap(),
        [f.source, orphan_source]
    );
    f.db.with_writer(|c| Ok(c.execute_batch("DROP TRIGGER fail_semantic")?))
        .unwrap();
    reader.execute_batch("BEGIN").unwrap();
    assert_eq!(versions(&reader), (3, 0, 2));

    struct Interrupt<'a> {
        f: &'a Fixture,
        quartz: i64,
        gate: &'a PauseGate,
        paused: std::sync::mpsc::Sender<()>,
        batches: usize,
    }
    impl PipelineSink for Interrupt<'_> {
        fn error(&mut self, e: IndexerErrorEvent) {
            panic!("{e:?}");
        }
        fn progress(&mut self, e: IndexerProgressEvent) {
            assert_eq!(e.total, 252);
            if e.processed > 0 {
                assert_eq!(e.processed, 250);
                assert!(self.gate.is_paused());
                self.paused.send(()).unwrap();
            }
        }
        fn batch_updated(&mut self, e: IndexerBatchUpdatedEvent) {
            self.batches += 1;
            assert_eq!(e.updated_model_ids.len(), 2);
            assert!(!indexed(self.f, self.quartz, "dragon"));
            self.f
                .db
                .override_model_tag(self.quartz, "theme", "horror", Add)
                .unwrap();
            self.f
                .db
                .override_model_tag(self.quartz, "theme", "fantasy", Exclude)
                .unwrap();
            self.gate.set_paused(true);
        }
    }
    std::thread::scope(|scope| {
        use std::{sync::mpsc, time::Duration};
        let (paused, waiting) = mpsc::channel();
        let (done, result) = mpsc::channel();
        let fixture = &f;
        let cancel_token = &cancel;
        let pause_gate = &gate;
        let worker = scope.spawn(move || {
            let mut sink = Interrupt {
                f: fixture,
                quartz,
                gate: pause_gate,
                paused,
                batches: 0,
            };
            done.send(run_pending_taxonomy(
                &fixture.db,
                fixture.source,
                cancel_token,
                pause_gate,
                &mut sink,
            ))
            .unwrap();
            sink.batches
        });
        let reached = waiting.recv_timeout(Duration::from_secs(5));
        let stopped = result.recv_timeout(Duration::from_millis(50));
        cancel.cancel();
        reached.unwrap();
        assert!(matches!(stopped, Err(mpsc::RecvTimeoutError::Timeout)));
        assert_eq!(
            result
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap(),
            250
        );
        assert_eq!(worker.join().unwrap(), 1);
    });
    assert_eq!(versions(&reader), (3, 0, 2));
    reader.execute_batch("COMMIT").unwrap();
    assert_eq!(versions(&reader), (2 * TAXONOMY_RULES_VERSION, 250, 0));
    assert_theme_search(&f, "horror", 1);
    assert_theme_search(&f, "fantasy", 0);

    drop(f.db);
    f.db = Database::open(&path_db).unwrap();
    assert_eq!(backfill(&f), 2);
    let mut events = SemanticEvents::default();
    assert_eq!(
        run_pending_taxonomy(
            &f.db,
            orphan_source,
            &CancellationToken::new(),
            &PauseGate::default(),
            &mut events
        )
        .unwrap(),
        1
    );
    assert_eq!(events.batches.len(), 1);
    assert!(events.batches[0].updated_model_ids.is_empty());
    assert!(events.batches[0].updated_folder_ids.is_empty());
    assert_eq!(events.events.progress.last().unwrap().processed, 1);
    for (text, expected) in [("Dragon’s Rest", 1), ("dragon", 0)] {
        let page =
            f.db.search_catalog(&SearchQuery {
                text: text.into(),
                view_mode: ViewMode::Files,
                source_filter: SourceFilter::All,
                source_id: Some(orphan_source),
                folder_id: None,
                facets: Default::default(),
                limit: 10,
                offset: 0,
            })
            .unwrap();
        assert_eq!((page.total_models, page.total_files), (0, expected));
        assert!(page.facet_counts["creator"].is_empty());
    }
    assert_theme_search(&f, "horror", 1);
    assert_theme_search(&f, "fantasy", 0);
    assert_eq!(versions(&reader), (2 * TAXONOMY_RULES_VERSION, 253, 0));
    assert_eq!(snapshot(&parked), before);
    assert!(!f.root.exists() && !orphan_root.exists());
    drop(f.db);
    let db = Database::open(&path_db).unwrap();
    assert!(db.sources_with_pending_taxonomy().unwrap().is_empty());
    assert_eq!(
        run(
            &db,
            &CancellationToken::new(),
            &PauseGate::default(),
            &mut SemanticEvents::default()
        )
        .unwrap(),
        0
    );
}

fn assert_theme_search(f: &Fixture, slug: &str, expected: i64) {
    for view_mode in [ViewMode::Models, ViewMode::Files] {
        for (text, facets) in [
            (slug, Default::default()),
            ("", [("theme".into(), vec![slug.into()])].into()),
        ] {
            let page =
                f.db.search_catalog(&SearchQuery {
                    view_mode,
                    text: text.into(),
                    facets,
                    source_filter: SourceFilter::All,
                    source_id: None,
                    folder_id: None,
                    limit: 10,
                    offset: 0,
                })
                .unwrap();
            assert_eq!((page.total_models, page.total_files), (expected, expected));
            assert_eq!(
                page.facet_counts["theme"]
                    .iter()
                    .find(|c| c.slug == slug)
                    .map_or(0, |c| c.count),
                expected
            );
        }
    }
}

#[test]
fn known_manual_technology_blocks_only_automatic_unknown_during_backfill() {
    let f = Fixture::new();
    f.file("Model.stl", b"mesh");
    scan(&f, &OsMetadataInspector);
    let (id, hash) = model(&f, "Model.stl");
    assert!(indexed(&f, id, "unknown"));
    f.db.override_model_tag(id, "print_tech", "fdm", Add)
        .unwrap();
    let rerun = || {
        f.db.with_writer(|c| {
            c.execute(
                "UPDATE models SET taxonomy_version=?1",
                [TAXONOMY_RULES_VERSION - 1],
            )?;
            Ok(())
        })
        .unwrap();
        assert_eq!(backfill(&f), 1);
    };
    rerun();
    assert!(!indexed(&f, id, "unknown"));
    f.db.override_model_tag(id, "print_tech", "unknown", Exclude)
        .unwrap();
    f.db.override_model_tag(id, "print_tech", "resin", Add)
        .unwrap();
    rerun();
    correction(&f, id, "unknown", true);
    assert_registered(&f, &hash.unwrap(), "unknown", true);
}

#[test]
fn folder_refresh_failure_rolls_back_override_fingerprint_and_fts() {
    let f = Fixture::new();
    f.file("Shelf/Model.stl", b"mesh");
    scan(&f, &OsMetadataInspector);
    let (id, hash) = model(&f, "Model.stl");
    f.db.with_writer(|c| {
        c.execute_batch("CREATE TEMP TRIGGER fail_summary BEFORE UPDATE OF summary_json ON folders BEGIN SELECT RAISE(ABORT,'test refresh failure'); END")?;
        Ok(())
    }).unwrap();
    assert!(f
        .db
        .override_model_tag(id, "print_tech", "resin", Add)
        .is_err());
    assert!(indexed(&f, id, "unknown"));
    assert!(!indexed(&f, id, "resina"));
    assert_eq!(facet_matches(&f, "resin"), 0);
    assert_eq!(registry(&f, &hash.unwrap(), "resin"), None);
    assert_eq!(folder_counts(&f), vec![(0, 0); 2]);
}

fn correct_model(f: &Fixture, id: i64) {
    f.db.override_model_tag(id, "theme", "fantasy", Exclude)
        .unwrap();
    f.db.override_model_tag(id, "creator", "artisan_guild", Add)
        .unwrap();
}

fn check_corrections(f: &Fixture, id: i64) {
    correction(f, id, "fantasy", true);
    correction(f, id, "artisan_guild", false);
    assert!(!indexed(f, id, "fantasy"));
    assert!(indexed(f, id, "artisan guild"));
}

#[test]
fn pack_and_zip_corrections_survive_reevaluation_move_deletion_and_reinsertion() {
    let f = Fixture::new();
    f.file("Fantasy/Obsidian/head.stl", b"head");
    f.file("Fantasy/Obsidian/body.stl", b"body");
    let archive_path = f.root.join("Fantasy/Garnet.zip");
    let mut zip = ZipWriter::new(fs::File::create(&archive_path).unwrap());
    zip.start_file("head.stl", SimpleFileOptions::default())
        .unwrap();
    zip.finish().unwrap();
    scan(&f, &OsMetadataInspector);
    let pack = model(&f, "Obsidian");
    let archive = model(&f, "Garnet.zip");
    for id in [pack.0, archive.0] {
        assert!(indexed(&f, id, "fantasy"));
        correct_model(&f, id);
    }
    let before = snapshot(&f.root);
    scan(&f, &OsMetadataInspector);
    assert_eq!(snapshot(&f.root), before);
    f.db.with_writer(|c| {
        c.execute(
            "UPDATE models SET taxonomy_version=?1",
            [TAXONOMY_RULES_VERSION - 1],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(backfill(&f), 2);
    for id in [pack.0, archive.0] {
        check_corrections(&f, id);
    }
    let folder = f.root.join("Fantasy");
    fs::rename(folder.join("Obsidian"), folder.join("Emerald")).unwrap();
    fs::rename(archive_path, folder.join("Sapphire.zip")).unwrap();
    let before = snapshot(&f.root);
    scan(&f, &OsMetadataInspector);
    assert_eq!(snapshot(&f.root), before);
    assert_eq!(model(&f, "Emerald"), pack);
    assert_eq!(model(&f, "Sapphire.zip"), archive);
    for id in [pack.0, archive.0] {
        check_corrections(&f, id);
    }

    let parked = tempfile::tempdir_in(f.root.parent().unwrap()).unwrap();
    for path in ["Emerald", "Sapphire.zip"] {
        fs::rename(folder.join(path), parked.path().join(path)).unwrap();
    }
    scan(&f, &OsMetadataInspector);
    for (id, hash) in [pack, archive] {
        assert!(matches!(
            f.db.get_model_detail(id),
            Err(IpcError::ModelNotFound)
        ));
        let hash = hash.unwrap();
        assert_registered(&f, &hash, "fantasy", true);
        assert_registered(&f, &hash, "artisan_guild", false);
    }
    fs::rename(parked.path().join("Emerald"), folder.join("Ivory")).unwrap();
    fs::rename(parked.path().join("Sapphire.zip"), folder.join("Topaz.zip")).unwrap();
    let before = snapshot(&f.root);
    scan(&f, &OsMetadataInspector);
    assert_eq!(snapshot(&f.root), before);
    for name in ["Ivory", "Topaz.zip"] {
        check_corrections(&f, model(&f, name).0);
    }
}

#[test]
fn deferred_cloud_override_stays_metadata_only_until_resident_and_survives_reinsert() {
    struct CountPlaceholder {
        path: PathBuf,
        flags: MockMetadataInspector,
        probes: AtomicUsize,
    }
    impl EntryMetadataInspector for CountPlaceholder {
        fn inspect(&self, path: &Path) -> io::Result<EntryMetadata> {
            if path == self.path {
                self.probes.fetch_add(1, Relaxed);
            }
            self.flags.inspect(path)
        }
    }
    let f = Fixture::new();
    f.file("Fantasy/Model.stl", b"mesh");
    let path = f.root.join("Fantasy/Model.stl");
    let placeholder = CountPlaceholder {
        path: path.clone(),
        flags: MockMetadataInspector::new([(
            path.clone(),
            RawWin32AttrFlags {
                file_attributes: 0x1000,
                reparse_tag: None,
                is_symlink: false,
            },
        )]),
        probes: AtomicUsize::new(0),
    };
    let before = snapshot(&f.root);
    scan(&f, &placeholder);
    let (id, fingerprint) = model(&f, "Model.stl");
    assert_eq!(fingerprint, None);
    correct_model(&f, id);
    scan(&f, &placeholder);
    assert_eq!(
        placeholder.probes.load(Relaxed),
        2,
        "one metadata inspection per scan, no guarded data open"
    );
    assert_eq!(model(&f, "Model.stl"), (id, None));
    check_corrections(&f, id);
    f.db.with_reader(|c| {
        assert_eq!(
            c.query_row("SELECT storage_state, content_hash FROM files", [], |r| Ok(
                (r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)
            ))?,
            ("cloud_placeholder".into(), None)
        );
        assert_eq!(
            c.query_row("SELECT count(*) FROM fingerprint_overrides", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(snapshot(&f.root), before);

    scan(&f, &OsMetadataInspector);
    let (resident_id, hash) = model(&f, "Model.stl");
    assert_eq!(resident_id, id);
    let hash = hash.unwrap();
    assert_registered(&f, &hash, "fantasy", true);
    assert_registered(&f, &hash, "artisan_guild", false);
    let parked = f.root.parent().unwrap().join("parked.stl");
    fs::rename(&path, &parked).unwrap();
    scan(&f, &OsMetadataInspector);
    fs::rename(&parked, path.with_file_name("Moved.stl")).unwrap();
    scan(&f, &OsMetadataInspector);
    assert_eq!(model(&f, "Moved.stl").1.as_deref(), Some(hash.as_str()));
    check_corrections(&f, model(&f, "Moved.stl").0);
}

#[test]
fn mixed_pack_does_not_export_partial_fingerprint_and_keeps_corrections_after_content_change() {
    let f = Fixture::new();
    f.file("Obsidian/head.stl", b"head");
    f.file("Obsidian/body.stl", b"body");
    let inspector = MockMetadataInspector::new([(
        f.root.join("Obsidian/head.stl"),
        RawWin32AttrFlags {
            file_attributes: 0x1000,
            reparse_tag: None,
            is_symlink: false,
        },
    )]);
    scan(&f, &inspector);
    let (id, fingerprint) = model(&f, "Obsidian");
    assert_eq!(
        fingerprint, None,
        "resident subset cannot identify a mixed pack"
    );
    correct_model(&f, id);
    scan(&f, &OsMetadataInspector);
    let hash = model(&f, "Obsidian").1.unwrap();
    assert_registered(&f, &hash, "fantasy", true);

    f.file("Obsidian/body.stl", b"changed body bytes");
    let before = snapshot(&f.root);
    scan(&f, &OsMetadataInspector);
    let (after_id, after_hash) = model(&f, "Obsidian");
    assert_eq!(after_id, id);
    let after_hash = after_hash.unwrap();
    assert_ne!(after_hash, hash);
    check_corrections(&f, id);
    for hash in [hash, after_hash] {
        assert_registered(&f, &hash, "fantasy", true);
        assert_registered(&f, &hash, "artisan_guild", false);
    }
    assert_eq!(snapshot(&f.root), before);
}

// On Windows exercise the production Win32 guard on a synthetic NTFS OFFLINE file.
#[cfg(windows)]
fn set_fixture_offline(path: &Path, offline: bool) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        SetFileAttributesW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE,
    };

    let attributes = if offline {
        FILE_ATTRIBUTE_OFFLINE
    } else {
        FILE_ATTRIBUTE_NORMAL
    };

    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), attributes) },
        0,
        "{}: {}",
        path.display(),
        io::Error::last_os_error()
    );
}

fn scan_with_synthetic_offline(f: &Fixture, paths: &[PathBuf]) {
    use meshcatalog_core::scanner::attr_guard::FILE_ATTRIBUTE_OFFLINE;
    #[cfg(windows)]
    {
        for path in paths {
            let flags = OsMetadataInspector.inspect(path).unwrap().flags;
            assert_ne!(flags.file_attributes & FILE_ATTRIBUTE_OFFLINE, 0);
        }
        scan(f, &OsMetadataInspector);
    }
    #[cfg(not(windows))]
    scan(
        f,
        &MockMetadataInspector::new(paths.iter().cloned().map(|path| {
            (
                path,
                RawWin32AttrFlags {
                    file_attributes: FILE_ATTRIBUTE_OFFLINE,
                    reparse_tag: None,
                    is_symlink: false,
                },
            )
        })),
    );
}

#[test]
fn unresolved_renames_do_not_restore_corrections_to_a_copy_or_replacement() {
    use std::io::Write;

    for (old, renamed, placeholder) in [
        ("Obsidian", "Ivory", "/head.stl"),
        ("Obsidian.zip", "Ivory.zip", ""),
    ] {
        let f = Fixture::new();
        let write_original_path = |body: &[u8]| {
            if placeholder.is_empty() {
                fs::create_dir_all(f.root.join("Fantasy")).unwrap();
                let mut zip =
                    ZipWriter::new(fs::File::create(f.root.join("Fantasy").join(old)).unwrap());
                zip.start_file(
                    "head.stl",
                    SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
                )
                .unwrap();
                zip.write_all(body).unwrap();
                zip.finish().unwrap();
            } else {
                f.file(&format!("Fantasy/{old}{placeholder}"), body);
                f.file("Fantasy/Obsidian/body.stl", b"same resident member");
            }
        };
        write_original_path(b"original bytes");
        let folder = f.root.join("Fantasy");
        let original_file = folder.join(format!("{old}{placeholder}"));
        let renamed_file = folder.join(format!("{renamed}{placeholder}"));
        #[cfg(windows)]
        set_fixture_offline(&original_file, true);
        scan_with_synthetic_offline(&f, std::slice::from_ref(&original_file));
        let (original, hash) = model(&f, old);
        assert_eq!(hash, None);
        assert!(indexed(&f, original, "fantasy"));
        correct_model(&f, original);
        check_corrections(&f, original);
        if !placeholder.is_empty() {
            // A live copy with the exact same bytes is not evidence of a move.
            f.file("Fantasy/Copy/head.stl", b"original bytes");
            f.file("Fantasy/Copy/body.stl", b"same resident member");
        }
        fs::rename(folder.join(old), folder.join(renamed)).unwrap();
        scan_with_synthetic_offline(&f, std::slice::from_ref(&renamed_file));
        let (destination, hash) = model(&f, renamed);
        assert_eq!(hash, None);
        if !placeholder.is_empty() {
            assert!(model(&f, "Copy").1.is_some());
        }
        // Recreate the original URI with different bytes of the same length.
        write_original_path(b"replaced bytes");
        #[cfg(windows)]
        set_fixture_offline(&original_file, true);
        scan_with_synthetic_offline(&f, &[original_file.clone(), renamed_file.clone()]);
        let (replacement, hash) = model(&f, old);
        assert_eq!(hash, None);

        // The files become resident outside the scanner. Rescan through the real pipeline.
        #[cfg(windows)]
        for path in [&original_file, &renamed_file] {
            set_fixture_offline(path, false);
        }
        let before = snapshot(&f.root);
        for _ in 0..2 {
            scan(&f, &OsMetadataInspector);
            let (id, hash) = model(&f, renamed);
            assert_eq!(id, destination);
            let hash = hash.unwrap();
            let (id, other_hash) = model(&f, old);
            assert_eq!(id, replacement);
            assert_ne!(other_hash.unwrap(), hash);
            if !placeholder.is_empty() {
                assert_eq!(model(&f, "Copy").1.as_deref(), Some(hash.as_str()));
            }
            for id in [destination, replacement] {
                let detail = f.db.get_model_detail(id).unwrap();
                assert!(detail
                    .tags
                    .iter()
                    .any(|tag| tag.slug == "fantasy" && tag.origin == TagOrigin::Auto));
                assert!(!detail.tags.iter().any(|tag| tag.slug == "artisan_guild"));
                assert!(indexed(&f, id, "fantasy"));
            }
        }
        assert_eq!(snapshot(&f.root), before);
        f.db.with_reader(|c| {
            // Check exclusions too; visible tags alone cannot detect misapplied exclusions.
            assert_eq!(
                c.query_row(
                    "SELECT count(*) FROM model_tags WHERE origin='user_override'",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                0
            );
            assert_eq!(
                c.query_row("SELECT count(*) FROM fingerprint_overrides", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            assert_no_unresolved_table(c)?;
            Ok(())
        })
        .unwrap();
    }
}

fn assert_no_unresolved_table(c: &Connection) -> Result<(), IpcError> {
    assert!(!c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='unresolved_model_overrides')",
        [],
        |row| row.get::<_, bool>(0),
    )?);
    Ok(())
}

fn legacy_rows(c: &Connection, expected_version: i64) -> rusqlite::Result<Vec<String>> {
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
        expected_version
    );
    let mut stmt = c.prepare(
        "SELECT sql FROM sqlite_schema WHERE name='unresolved_model_overrides'
         UNION ALL SELECT json_array(id,canonical_uri,former_model_id,tag_id,is_excluded,evidence_json,archived_at)
         FROM unresolved_model_overrides ORDER BY 1",
    )?;
    let rows = stmt.query_map([], |r| r.get(0))?.collect();
    rows
}

#[test]
fn legacy_v7_schema_and_rows_survive_reopen_rescan_and_source_removal() {
    let mut expected = Vec::new();
    let f = Fixture::with_catalog(|path, root| {
        let c = Connection::open(path).unwrap();
        for migration in [
            include_str!("../migrations/001_initial_schema.sql"),
            include_str!("../migrations/002_allow_unassociated_images.sql"),
            include_str!("../migrations/003_folder_visibility.sql"),
            include_str!("../migrations/004_m2_thumbnails_and_geometry.sql"),
            include_str!("../migrations/005_m2_zup_and_sliced_3mf.sql"),
            include_str!("../migrations/006_m3_taxonomy_and_smart_folders.sql"),
            include_str!("fixtures/legacy_v7_unresolved_model_overrides.sql"),
        ] {
            c.execute_batch(migration).unwrap();
        }
        c.execute_batch(
            "PRAGMA user_version=7;
             PRAGMA foreign_keys=ON;
             INSERT INTO tags(id,facet,slug,label_it,label_en) VALUES
             (41,'theme','fantasy','Fantasy','Fantasy'),
             (42,'creator','artisan_guild','Artisan Guild','Artisan Guild');",
        )
        .unwrap();
        let root = root.to_str().unwrap();
        #[cfg(windows)]
        let root = root.trim_start_matches(r"\\?\").replace('\\', "/");
        c.execute(
            "INSERT INTO unresolved_model_overrides VALUES
             (7,?1,1,41,1,'{\"source\":\"user_override\"}',123),
             (8,?1,1,42,0,'{\"source\":\"user_override\"}',124)",
            [format!("local://{root}/Fantasy/Placeholder.stl")],
        )
        .unwrap();
        expected = legacy_rows(&c, 7).unwrap();
        assert_eq!(expected.len(), 3); // DDL plus a historical exclusion and addition.
    });
    check_removal_and_rescan(f, |c| {
        assert_eq!(legacy_rows(c, 13)?, expected);
        Ok(())
    });
}

#[test]
fn removing_and_readding_source_only_replays_verified_fingerprint_corrections() {
    check_removal_and_rescan(Fixture::new(), assert_no_unresolved_table);
}

fn check_removal_and_rescan(
    mut f: Fixture,
    check_schema: impl Fn(&Connection) -> Result<(), IpcError>,
) {
    f.db.with_reader(&check_schema).unwrap();
    f.file("Fantasy/Placeholder.stl", b"placeholder");
    f.file("Resident.stl", b"resident");
    let path = f.root.join("Fantasy/Placeholder.stl");
    let before = snapshot(&f.root);
    #[cfg(windows)]
    set_fixture_offline(&path, true);
    scan_with_synthetic_offline(&f, std::slice::from_ref(&path));
    let (placeholder, hash) = model(&f, "Placeholder.stl");
    assert_eq!(hash, None);
    let (resident, hash) = model(&f, "Resident.stl");
    let hash = hash.unwrap();
    assert!(indexed(&f, placeholder, "fantasy"));
    assert!(!indexed(&f, placeholder, "artisan guild"));
    correct_model(&f, placeholder);
    correct_model(&f, resident);
    let absent = f.root.with_file_name("temporarily-outside-source.stl");
    fs::rename(&path, &absent).unwrap();
    scan(&f, &OsMetadataInspector);
    f.db.with_reader(&check_schema).unwrap();
    fs::rename(absent, &path).unwrap();
    scan_with_synthetic_offline(&f, std::slice::from_ref(&path));
    let (placeholder, no_hash) = model(&f, "Placeholder.stl");
    assert_eq!(no_hash, None);
    assert!(indexed(&f, placeholder, "fantasy"));
    assert!(!indexed(&f, placeholder, "artisan guild"));
    correct_model(&f, placeholder);

    f.db.remove_source(f.source).unwrap();
    assert!(f.db.list_sources().unwrap().is_empty());
    assert!(!indexed(&f, resident, "artisan guild"));
    assert!(matches!(
        f.db.get_model_detail(placeholder),
        Err(IpcError::ModelNotFound)
    ));
    f.db.with_reader(&check_schema).unwrap();
    let path_db = f.root.with_file_name("catalog.db");
    drop(f.db);
    f.db = Database::open(&path_db).unwrap();
    f.db.with_reader(&check_schema).unwrap();
    assert_registered(&f, &hash, "fantasy", true);

    f.source = f.db.add_local_source(&f.root, None).unwrap();
    scan_with_synthetic_offline(&f, std::slice::from_ref(&path));
    #[cfg(windows)]
    set_fixture_offline(&path, false);
    scan(&f, &OsMetadataInspector);
    let (placeholder, new_hash) = model(&f, "Placeholder.stl");
    assert!(new_hash.is_some());
    assert!(indexed(&f, placeholder, "fantasy"));
    assert!(!indexed(&f, placeholder, "artisan guild"));
    let new_hash = new_hash.unwrap();
    assert_eq!(registry(&f, &new_hash, "fantasy"), None);
    assert_eq!(registry(&f, &new_hash, "artisan_guild"), None);
    f.db.with_reader(&check_schema).unwrap();
    check_corrections(&f, model(&f, "Resident.stl").0);
    assert_eq!(snapshot(&f.root), before);
}

#[test]
fn provisional_destination_correction_survives_move_reconciliation() {
    let f = Fixture::new();
    f.file("Old.stl", b"mesh");
    scan(&f, &OsMetadataInspector);
    let (old_id, hash) = model(&f, "Old.stl");
    f.db.override_model_tag(old_id, "theme", "fantasy", Add)
        .unwrap();
    fs::rename(f.root.join("Old.stl"), f.root.join("Moved.stl")).unwrap();
    struct EditProvisional<'a> {
        fixture: &'a Fixture,
        old_id: i64,
        edited: bool,
    }
    impl PipelineSink for EditProvisional<'_> {
        fn progress(&mut self, _: IndexerProgressEvent) {}
        fn error(&mut self, event: IndexerErrorEvent) {
            panic!("{event:?}");
        }
        fn batch_updated(&mut self, event: IndexerBatchUpdatedEvent) {
            if !self.edited {
                if let Some(&id) = event
                    .updated_model_ids
                    .iter()
                    .find(|&&id| id != self.old_id)
                {
                    assert_eq!(model(self.fixture, "Moved.stl"), (id, None));
                    correct_model(self.fixture, id);
                    self.fixture
                        .db
                        .override_model_tag(id, "print_tech", "resin", Add)
                        .unwrap();
                    self.edited = true;
                }
            } else if event.updated_model_ids == [self.old_id]
                && !event.updated_folder_ids.is_empty()
            {
                // The finish_scan event is visible before the taxonomy batch runs.
                assert!(!indexed(self.fixture, self.old_id, "unknown"));
                assert_eq!(folder_counts(self.fixture), vec![(1, 0)]);
            }
        }
    }
    let mut sink = EditProvisional {
        fixture: &f,
        old_id,
        edited: false,
    };
    run_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut sink,
    )
    .unwrap();
    assert!(sink.edited);
    assert_eq!(model(&f, "Moved.stl"), (old_id, hash.clone()));
    check_corrections(&f, old_id);
    let hash = hash.unwrap();
    assert_registered(&f, &hash, "fantasy", true);
    assert_registered(&f, &hash, "resin", false);
}
