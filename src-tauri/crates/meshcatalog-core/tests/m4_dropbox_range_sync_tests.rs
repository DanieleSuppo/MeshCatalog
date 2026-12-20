#[path = "common/dropbox.rs"]
mod mock;

use meshcatalog_core::{
    contracts::*,
    db::Database,
    dropbox::{
        account::DropboxConnector, secret_store::InMemorySecretStore, DropboxEntry,
        DropboxListPage, DropboxPath, DropboxSession,
    },
    pipeline::{
        run_dropbox_pass1, run_dropbox_pass2, run_dropbox_pass3, GraphicsPasses, PauseGate,
        PipelineSink,
    },
    thumbs::{initialize_cache, renderer::MockThumbnailRenderer},
};
use mock::{Call, MockDropboxClient};
use std::{
    io::{Cursor, Write},
    sync::{atomic::AtomicBool, Arc, Mutex},
};
use tokio_util::sync::CancellationToken;

use meshcatalog_core::{
    archive::remote_zip::{extract_remote_zip_entry, RemoteZip, RemoteZipError},
    dropbox::RemoteRangeReader,
    error::IpcError,
};
use zip::{
    write::{FullFileOptions, SimpleFileOptions},
    CompressionMethod, ZipWriter,
};

const MIB: usize = 1024 * 1024;

#[derive(Clone)]
struct InMemoryRangeReader {
    offset: u64,
    bytes: Vec<u8>,
    requests: Arc<Mutex<Vec<(u64, u64)>>>,
}

impl InMemoryRangeReader {
    fn new(bytes: Vec<u8>, offset: u64) -> Self {
        Self {
            offset,
            bytes,
            requests: Arc::default(),
        }
    }

    fn bytes_transferred(&self) -> u64 {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|(start, end)| end - start + 1)
            .sum()
    }

    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

impl RemoteRangeReader for InMemoryRangeReader {
    fn content_len(&self) -> u64 {
        self.offset + self.bytes.len() as u64
    }

    fn read_range(&self, start: u64, end: u64) -> Result<Vec<u8>, IpcError> {
        assert!(start <= end && end < self.content_len());
        self.requests.lock().unwrap().push((start, end));
        Ok((start..=end)
            .map(|pos| {
                if pos < self.offset {
                    0
                } else {
                    self.bytes[(pos - self.offset) as usize]
                }
            })
            .collect())
    }
}

struct RangeUnsupported;
impl RemoteRangeReader for RangeUnsupported {
    fn content_len(&self) -> u64 {
        100_000
    }
    fn read_range(&self, _: u64, _: u64) -> Result<Vec<u8>, IpcError> {
        Err(IpcError::RemoteRangeUnsupported)
    }
}

fn archive(members: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data, method) in members {
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(*method),
        )
        .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn remote_members_reach_integrity_checks_at_each_automatic_byte_boundary() {
    let reader = sparse(archive(&[(
        "member.dat",
        b"short",
        CompressionMethod::Stored,
    )]));
    let mut zip = RemoteZip::for_indexing(&reader);
    let mut entries = zip.inspect().unwrap();
    let entry = entries.first_mut().unwrap();
    let before = reader.requests.lock().unwrap().len();
    for limit in [32u64 << 20, 50u64 << 20, 100u64 << 20] {
        for size in [limit - 1, limit, limit + 1] {
            entry.size = size;
            let error = zip.extract(entry, limit).unwrap_err();
            if size > limit {
                assert!(matches!(error, RemoteZipError::EntryTooLarge));
            } else {
                assert!(
                    matches!(error, RemoteZipError::Asset(IpcError::CorruptMeshOrAsset)),
                    "{error:?}"
                );
            }
        }
    }
    assert_eq!(
        reader.requests.lock().unwrap().len(),
        before,
        "size probes must not download archive bodies"
    );
}

fn eocd(bytes: &[u8]) -> usize {
    bytes.windows(4).rposition(|w| w == b"PK\x05\x06").unwrap()
}

// Model a 500 MiB archive with the actual metadata and members at the end of a sparse prefix.
fn sparse(mut bytes: Vec<u8>) -> InMemoryRangeReader {
    let prefix = (500 * MIB - bytes.len()) as u32;
    let eocd = eocd(&bytes);
    let cd = u32::from_le_bytes(bytes[eocd + 16..eocd + 20].try_into().unwrap());
    bytes[eocd + 16..eocd + 20].copy_from_slice(&(cd + prefix).to_le_bytes());
    let mut pos = cd as usize;
    while pos < eocd {
        assert_eq!(&bytes[pos..pos + 4], b"PK\x01\x02");
        let local = u32::from_le_bytes(bytes[pos + 42..pos + 46].try_into().unwrap());
        bytes[pos + 42..pos + 46].copy_from_slice(&(local + prefix).to_le_bytes());
        pos += 46
            + [28, 30, 32]
                .iter()
                .map(|i| {
                    u16::from_le_bytes(bytes[pos + i..pos + i + 2].try_into().unwrap()) as usize
                })
                .sum::<usize>();
    }
    InMemoryRangeReader::new(bytes, u64::from(prefix))
}

pub(crate) fn file(display: &str, size_bytes: u64, hash: &str) -> DropboxEntry {
    DropboxEntry::File {
        path: path(display),
        size_bytes,
        content_hash: Some(hash.into()),
        rev: "r1".into(),
        modified_at_unix: None,
    }
}

pub(crate) fn path(display: &str) -> DropboxPath {
    DropboxPath {
        name: display.rsplit('/').next().unwrap().into(),
        path_display: display.into(),
        path_normalized: display.to_lowercase(),
    }
}

#[derive(Default)]
pub(crate) struct Sink {
    errors: Vec<IndexerErrorEvent>,
    passes: Vec<IndexerPass>,
}
impl PipelineSink for Sink {
    fn error(&mut self, event: IndexerErrorEvent) {
        self.errors.push(event);
    }
    fn progress(&mut self, event: IndexerProgressEvent) {
        self.passes.push(event.pass);
    }
    fn batch_updated(&mut self, _: IndexerBatchUpdatedEvent) {}
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut image = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(width, height)
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    image.into_inner()
}

#[test]
fn pass2_keeps_twenty_distinct_rows_and_reports_each_failed_entry_live() {
    use meshcatalog_core::pipeline::RECENT_ERROR_LIMIT;
    let app = tempfile::tempdir().unwrap();
    let root = app.path().canonicalize().unwrap();
    let db = Database::open(&root.join("catalog.db")).unwrap();
    let cache = initialize_cache(&root).unwrap();
    let client = Arc::new(MockDropboxClient::default());
    let connector = DropboxConnector::new(client.clone(), Arc::new(InMemorySecretStore::default()));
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
    let source = connector.add_source(&db, "/Remote", None).unwrap();
    let paths = ["/Remote/A-broken.zip", "/Remote/B-parts.zip"];
    let names: Vec<_> = (0..RECENT_ERROR_LIMIT + 2)
        .map(|i| format!("covers/img{i:02}.png"))
        .collect();
    let entries: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), &b"abc"[..], CompressionMethod::Stored))
        .collect();
    let mut broken = archive(&entries);
    // Damage stored payloads, leaving the central directory and local headers intact.
    let offsets: Vec<_> = broken
        .windows(3)
        .enumerate()
        .filter_map(|(i, bytes)| (bytes == b"abc").then_some(i))
        .collect();
    assert_eq!(offsets.len(), names.len());
    for i in offsets {
        broken[i] = b'x';
    }
    let invalid_header = vec![0; 32];
    let size = broken.len() as u64;
    client.ranges.lock().unwrap().extend([
        (
            paths[0].into(),
            Box::new(InMemoryRangeReader::new(invalid_header, 0)) as Box<dyn RemoteRangeReader>,
        ),
        (
            paths[1].into(),
            Box::new(InMemoryRangeReader::new(broken, 0)),
        ),
    ]);
    client.pages.lock().unwrap().push_back(Ok(DropboxListPage {
        entries: vec![
            file(paths[0], 32, &"a".repeat(64)),
            file(paths[1], size, &"b".repeat(64)),
        ],
        cursor: "cursor".into(),
        has_more: false,
    }));
    let cancel = CancellationToken::new();
    let pause = PauseGate::default();
    let mut sink = Sink::default();
    run_dropbox_pass1(&db, source, &connector, &cancel, &pause, &mut sink).unwrap();
    run_dropbox_pass2(&db, source, &connector, &cache, &cancel, &pause, &mut sink).unwrap();
    assert_eq!(sink.errors.len(), names.len() + 1);
    assert!(sink
        .errors
        .iter()
        .any(|e| e.path.as_deref() == Some("A-broken.zip")));
    for name in names {
        assert!(sink
            .errors
            .iter()
            .any(|e| e.path.as_deref() == Some(&format!("B-parts.zip/{name}"))));
    }
    let persisted = db.list_sources().unwrap().remove(0).last_error.unwrap();
    let mut expected: Vec<_> = sink
        .errors
        .iter()
        .take(RECENT_ERROR_LIMIT)
        .map(IndexerErrorEvent::notice_line)
        .collect();
    expected.push("Altri avvisi: 3".into());
    assert_eq!(persisted.lines().collect::<Vec<_>>(), expected);
}

#[test]
fn pass3_shares_pass2_range_budget_after_database_reopen() {
    let app = tempfile::tempdir().unwrap();
    let root = app.path().canonicalize().unwrap();
    let db_path = root.join("catalog.db");
    let db = Database::open(&db_path).unwrap();
    let cache = initialize_cache(&root).unwrap();
    let client = Arc::new(MockDropboxClient::default());
    let connector = DropboxConnector::new(client.clone(), Arc::new(InMemorySecretStore::default()));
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
    let source = connector.add_source(&db, "/Remote", None).unwrap();
    let stl = b"solid test\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid test\n";
    let zip = || sparse(archive(&[("body.stl", stl, CompressionMethod::Stored)]));
    let (a, b) = (zip(), zip());
    let paths = ["/Remote/Enough.zip", "/Remote/Short.zip"];
    let hashes = ["a".repeat(64), "b".repeat(64)];
    let seed_ranges = || {
        client.ranges.lock().unwrap().extend([
            (
                paths[0].into(),
                Box::new(a.clone()) as Box<dyn RemoteRangeReader>,
            ),
            (paths[1].into(), Box::new(b.clone())),
        ])
    };
    seed_ranges();
    client.pages.lock().unwrap().push_back(Ok(DropboxListPage {
        entries: paths
            .iter()
            .zip(&hashes)
            .map(|(path, hash)| file(path, a.content_len(), hash))
            .collect(),
        cursor: "cursor".into(),
        has_more: false,
    }));
    let cancel = CancellationToken::new();
    let pause = PauseGate::default();
    let mut sink = Sink::default();
    run_dropbox_pass1(&db, source, &connector, &cancel, &pause, &mut sink).unwrap();
    run_dropbox_pass2(&db, source, &connector, &cache, &cancel, &pause, &mut sink).unwrap();
    let spent = |db: &Database, hash: &str| {
        db.with_reader(|c| {
            Ok(c.query_row(
                "SELECT spent_bytes FROM remote_archive_attempts WHERE content_hash=?1",
                [hash],
                |r| r.get::<_, i64>(0),
            )?)
        })
        .unwrap() as u64
    };
    let capped = (a.content_len() - 1) / 50;
    assert_eq!(spent(&db, &hashes[0]), a.bytes_transferred());
    assert_eq!(spent(&db, &hashes[1]), b.bytes_transferred());
    // Simulate prior charged (potentially interrupted) automatic intervals leaving one byte.
    db.with_writer(|c| {
        c.execute("UPDATE remote_archive_attempts SET spent_bytes=(size_bytes-1)/50-1 WHERE content_hash=?1", [&hashes[1]])?;
        Ok(())
    }).unwrap();
    let (a_before, b_before) = (a.bytes_transferred(), b.bytes_transferred());
    drop(db);
    let db = Database::open(&db_path).unwrap();
    seed_ranges();
    run_dropbox_pass3(
        &db,
        source,
        &connector,
        &cancel,
        &mut sink,
        GraphicsPasses {
            cache: &cache,
            renderer: &MockThumbnailRenderer,
            gate: &pause,
        },
        &AtomicBool::new(true),
    )
    .unwrap();
    assert!(a.bytes_transferred() > a_before);
    assert_eq!(spent(&db, &hashes[0]), a.bytes_transferred());
    assert!(a.bytes_transferred() <= capped);
    assert_eq!(b.bytes_transferred(), b_before);
    assert_eq!(spent(&db, &hashes[1]), capped - 1);
    assert!(sink
        .errors
        .iter()
        .any(|e| e.recoverable && e.message.contains("limite di banda automatica")));
    assert!(client
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|c| !matches!(c, Call::Download(_))));
    let heroes = db
        .with_reader(|c| {
            Ok(c.query_row(
                "SELECT sum(hero_thumb_id IS NOT NULL),count(*) FROM models",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(heroes, (1, 2));
}

#[test]
fn pass2_indexes_and_caches_remote_assets_without_downloading_meshes() {
    let app = tempfile::tempdir().unwrap();
    let root = app.path().canonicalize().unwrap();
    let db = Database::open(&root.join("catalog.db")).unwrap();
    let cache = initialize_cache(&root).unwrap();
    let client = Arc::new(MockDropboxClient::default());
    let connector = DropboxConnector::new(client.clone(), Arc::new(InMemorySecretStore::default()));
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
    let source = connector.add_source(&db, "/Remote", None).unwrap();
    let cover = png(96, 80);
    let lys = archive(&[("preview.png", &cover, CompressionMethod::Stored)]);
    let zip = sparse(archive(&[
        ("body.stl", b"mesh", CompressionMethod::Stored),
        ("figure.lys", &lys, CompressionMethod::Deflated),
        (
            "figure.lyt",
            br#"["part.stl", "second.obj"]"#,
            CompressionMethod::Stored,
        ),
        ("cover.png", &cover, CompressionMethod::Deflated),
        ("banner.png", &cover, CompressionMethod::Stored),
    ]));
    let three_mf = archive(&[("Metadata/plate_1.png", &cover, CompressionMethod::Stored)]);
    let corrupt = b"not an archive".to_vec();
    let over_budget = over_budget_directory();
    let changed = archive(&[("body.stl", b"now changed", CompressionMethod::Stored)]);
    let mut files = vec![
        file("/Remote/Pack.zip", zip.content_len(), &"a".repeat(64)),
        file(
            "/Remote/Build/Plate.3mf",
            three_mf.len() as u64,
            &"b".repeat(64),
        ),
        file("/Remote/Bad.zip", corrupt.len() as u64, &"c".repeat(64)),
        file(
            "/Remote/OverBudget.zip",
            over_budget.content_len(),
            &"e".repeat(64),
        ),
        file("/Remote/PhotoOnly/banner.png", 32, &"f".repeat(64)),
        file(
            "/Remote/Build/attached.png",
            cover.len() as u64,
            &"2".repeat(64),
        ),
        file(
            "/Remote/Unsupported.zip",
            RangeUnsupported.content_len(),
            &"5".repeat(64),
        ),
        file(
            "/Remote/Encrypted.zip",
            encrypted_archive().len() as u64,
            &"6".repeat(64),
        ),
        file("/Remote/Loose.lys", lys.len() as u64, &"3".repeat(64)),
        file("/Remote/Loose.lyt", 12, &"4".repeat(64)),
        file("/Remote/Changed.zip", 10, &"1".repeat(64)),
        file("/Remote/Missing.zip", 10, &"7".repeat(64)),
    ];
    client
        .missing_links
        .lock()
        .unwrap()
        .insert("/Remote/Missing.zip".into());
    let requests = zip.requests.clone();
    client.ranges.lock().unwrap().extend([
        (
            "/Remote/Pack.zip".into(),
            Box::new(zip) as Box<dyn RemoteRangeReader>,
        ),
        (
            "/Remote/Build/Plate.3mf".into(),
            Box::new(InMemoryRangeReader::new(three_mf, 0)),
        ),
        (
            "/Remote/Bad.zip".into(),
            Box::new(InMemoryRangeReader::new(corrupt, 0)),
        ),
        ("/Remote/OverBudget.zip".into(), Box::new(over_budget)),
        ("/Remote/Unsupported.zip".into(), Box::new(RangeUnsupported)),
        (
            "/Remote/Encrypted.zip".into(),
            Box::new(InMemoryRangeReader::new(encrypted_archive(), 0)),
        ),
        (
            "/Remote/Loose.lys".into(),
            Box::new(InMemoryRangeReader::new(lys, 0)),
        ),
        (
            "/Remote/Changed.zip".into(),
            Box::new(InMemoryRangeReader::new(changed, 0)),
        ),
    ]);
    client
        .previews
        .lock()
        .unwrap()
        .insert("/Remote/Build/attached.png".into(), cover.clone());
    client
        .downloads
        .lock()
        .unwrap()
        .insert("/Remote/Loose.lyt".into(), br#"["part.stl"]"#.to_vec());
    for i in 0..27 {
        let path = format!("/Remote/PhotoOnly/photo_{i}.png");
        files.push(file(&path, cover.len() as u64, &"d".repeat(64)));
        client.previews.lock().unwrap().insert(
            path,
            match i {
                0 => png(32, 32),
                1 => png(400, 60),
                _ => cover.clone(),
            },
        );
    }
    client.pages.lock().unwrap().push_back(Ok(DropboxListPage {
        entries: files,
        cursor: "cursor".into(),
        has_more: false,
    }));
    let (pause, cancel, mut sink) = (
        PauseGate::default(),
        CancellationToken::new(),
        Sink::default(),
    );
    run_dropbox_pass1(&db, source, &connector, &cancel, &pause, &mut sink).unwrap();
    run_dropbox_pass2(&db, source, &connector, &cache, &cancel, &pause, &mut sink).unwrap();
    assert_eq!(sink.errors.len(), 6);
    let persisted = db.list_sources().unwrap().remove(0).last_error.unwrap();
    let expected: Vec<_> = sink
        .errors
        .iter()
        .map(|event| format!("{}: {}", event.path.as_deref().unwrap(), event.message))
        .collect();
    assert_eq!(persisted.lines().collect::<Vec<_>>(), expected);
    assert!(sink
        .errors
        .iter()
        .any(|err| err.path.as_deref() == Some("Missing.zip")
            && err.message == IpcError::FileNotFound.to_string()));
    assert!(sink
        .errors
        .iter()
        .any(|err| err.path.as_deref() == Some("Unsupported.zip")
            && err.message == IpcError::RemoteRangeUnsupported.to_string()));
    assert!(sink.errors.iter().all(|err| err.recoverable));
    assert!(client
        .ranges
        .lock()
        .unwrap()
        .contains_key("/Remote/Changed.zip"));
    assert!(sink
        .errors
        .iter()
        .any(|err| err.path.as_deref() == Some("OverBudget.zip")
            && err.message.contains("limite di banda")));
    assert!(sink.passes.contains(&IndexerPass::Metadata));
    assert_eq!(requests.lock().unwrap().len(), 1);
    let calls = client.calls.lock().unwrap();
    let batches = calls
        .iter()
        .filter_map(|call| {
            if let Call::Thumbnails(paths) = call {
                Some(paths)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(
        batches.iter().map(|paths| paths.len()).collect::<Vec<_>>(),
        [25, 3]
    );
    assert!(batches
        .iter()
        .all(|paths| paths.iter().all(|path| !path.ends_with("banner.png"))));
    assert_eq!(
        calls
            .iter()
            .filter(|call| matches!(call, Call::Download(_)))
            .collect::<Vec<_>>(),
        [&Call::Download("/Remote/Loose.lyt".into())]
    );
    drop(calls);
    db.with_reader(|conn| {
        let count = |sql: &str| conn.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT count(*) FROM files WHERE storage_state='zip_entry' AND zip_entry_offset IS NOT NULL AND zip_entry_csize IS NOT NULL AND zip_entry_method IS NOT NULL AND index_pass=2"), 5);
        assert_eq!(count("SELECT count(*) FROM files WHERE filename IN ('Bad.zip','Missing.zip') AND model_id IS NOT NULL AND index_pass=2 AND preview_state='failed'"), 2);
        assert_eq!(count("SELECT count(*) FROM files WHERE filename='OverBudget.zip' AND model_id IS NOT NULL AND index_pass=2 AND preview_state='skipped'"), 1);
        assert_eq!(count("SELECT count(*) FROM files WHERE filename='Plate.3mf' AND index_pass=2"), 1);
        assert_eq!(count("SELECT count(*) FROM files f JOIN thumbnails t ON f.thumb_id=t.id WHERE t.origin='dropbox_thumb' AND f.model_id IS NULL"), 25);
        assert_eq!(count("SELECT count(*) FROM files f JOIN model_tags mt ON mt.model_id=f.model_id JOIN tags t ON t.id=mt.tag_id WHERE f.filename='Plate.3mf' AND t.facet='print_tech' AND t.slug='fdm' AND mt.origin='auto' AND mt.is_excluded=0"), 1);
        assert_eq!(count("SELECT count(*) FROM files WHERE filename IN ('Unsupported.zip','Encrypted.zip') AND model_id IS NOT NULL AND index_pass=2 AND preview_state='failed'"), 2);
        assert_eq!(count("SELECT count(*) FROM thumbnails WHERE origin IN ('creator_image','3mf_plate','lys_preview','dropbox_thumb')"), 4);
        assert_eq!(count("SELECT count(*) FROM file_references WHERE ref_path IN ('part.stl','second.obj')"), 3);
        assert_eq!(count("SELECT count(*) FROM files f JOIN models m ON m.id=f.model_id JOIN thumbnails t ON t.id=m.hero_thumb_id WHERE f.filename='Plate.3mf' AND t.origin='3mf_plate'"), 1);
        assert_eq!(count("SELECT count(*) FROM folders f JOIN thumbnails t ON t.id=f.hero_thumb_id WHERE f.rel_path='PhotoOnly' AND t.origin='dropbox_thumb'"), 1);
        assert_eq!(count("SELECT count(*) FROM files WHERE filename='banner.png' AND thumb_id IS NOT NULL"), 0);
        Ok(())
    }).unwrap();
    for (view, expected) in [("files", 1), ("models", 0)] {
        let query = serde_json::from_value(serde_json::json!({"text":"photo_0", "viewMode":view, "sourceFilter":"all", "folderId":null, "facets":{}, "limit":50, "offset":0})).unwrap();
        assert_eq!(db.search_catalog(&query).unwrap().items.len(), expected);
    }
    let model: i64 = db
        .with_reader(|conn| {
            Ok(conn.query_row(
                "SELECT id FROM models WHERE raw_name='Pack.zip'",
                [],
                |row| row.get(0),
            )?)
        })
        .unwrap();
    let detail = db.get_model_detail(model).unwrap();
    assert!(detail
        .files
        .iter()
        .any(|child| child.parent_archive_id.is_some()));
    assert!(detail
        .files
        .iter()
        .all(|child| child.storage_state == StorageState::DropboxRemote));
    let mut pending = vec![cache.clone()];
    let mut cached = 0;
    while let Some(dir) = pending.pop() {
        for path in std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
        {
            if path.is_dir() {
                pending.push(path);
            } else {
                assert_eq!(path.extension().unwrap(), "webp");
                cached += 1;
            }
        }
    }
    // Identical RGBA output shares one immutable WebP across the four thumbnail origins.
    assert_eq!(cached, 1);
    let calls = client.calls.lock().unwrap().len();
    run_dropbox_pass2(&db, source, &connector, &cache, &cancel, &pause, &mut sink).unwrap();
    assert_eq!(client.calls.lock().unwrap().len(), calls);

    // Exhaust the revision's shared allowance. Catalog deletion must not replenish it.
    db.with_writer(|conn| {
        assert_eq!(conn.execute("UPDATE remote_archive_attempts SET spent_bytes=(size_bytes-1)/50 WHERE content_hash=?1", [&"a".repeat(64)])?, 1);
        Ok(())
    }).unwrap();
    for (entry, cursor) in [
        (DropboxEntry::Deleted(path("/Remote/Pack.zip")), "deleted"),
        (
            file("/Remote/Pack.zip", (500 * MIB) as u64, &"a".repeat(64)),
            "reappeared",
        ),
    ] {
        client.pages.lock().unwrap().push_back(Ok(DropboxListPage {
            entries: vec![entry],
            cursor: cursor.into(),
            has_more: false,
        }));
        run_dropbox_pass1(&db, source, &connector, &cancel, &pause, &mut sink).unwrap();
    }
    let calls = client.calls.lock().unwrap().len();
    run_dropbox_pass2(&db, source, &connector, &cache, &cancel, &pause, &mut sink).unwrap();
    assert_eq!(client.calls.lock().unwrap().len(), calls);
    assert_eq!(sink.errors.len(), 7);
    assert!(sink.errors[6].message.contains("limite di banda"));
}

// Sparse prefix makes the cover's local header fall outside the cached ZIP tail.
struct InterruptedRange {
    reader: InMemoryRangeReader,
    after: usize,
    error: fn() -> IpcError,
    cancel: Option<CancellationToken>,
    crash: bool,
}

impl RemoteRangeReader for InterruptedRange {
    fn content_len(&self) -> u64 {
        self.reader.content_len()
    }

    fn read_range(&self, start: u64, end: u64) -> Result<Vec<u8>, IpcError> {
        let count = self.reader.request_count();
        let bytes = self.reader.read_range(start, end)?;
        if count == self.after {
            if let Some(cancel) = &self.cancel {
                cancel.cancel();
            }
            assert!(!self.crash, "simulated process interruption");
            return Err((self.error)());
        }
        Ok(bytes)
    }
}

#[test]
fn archive_recovery_keeps_members_and_persistent_range_charges() {
    for (ext, error, after, interruption) in [
        (
            "zip",
            (|| IpcError::DropboxNetworkError) as fn() -> IpcError,
            0,
            "network",
        ),
        ("zip", || IpcError::InternalError, 1, "cancel"),
        ("zip", || IpcError::InternalError, 1, "crash"),
        ("3mf", || IpcError::DropboxRateLimited, 1, "rate_limit"),
        ("zip", || IpcError::DropboxAuthRequired, 0, "auth"),
    ] {
        let app = tempfile::tempdir().unwrap();
        let root = app.path().canonicalize().unwrap();
        let db_path = root.join("catalog.db");
        let mut db = Database::open(&db_path).unwrap();
        let cache = initialize_cache(&root).unwrap();
        let client = Arc::new(MockDropboxClient::default());
        let connector =
            DropboxConnector::new(client.clone(), Arc::new(InMemorySecretStore::default()));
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
        let source = connector.add_source(&db, "/Remote", None).unwrap();
        let cover = png(96, 80);
        let preview = if ext == "zip" {
            "cover.png"
        } else {
            "Metadata/plate_1.png"
        };
        let padding = [0; 80_000];
        let bytes = archive(&[
            (preview, &cover, CompressionMethod::Stored),
            ("body.stl", &padding, CompressionMethod::Stored),
        ]);
        let reader = sparse(bytes);
        let remote = format!("/Remote/Pack.{ext}");
        client.pages.lock().unwrap().push_back(Ok(DropboxListPage {
            entries: vec![file(&remote, reader.content_len(), &"a".repeat(64))],
            cursor: "initial".into(),
            has_more: false,
        }));
        let pause = PauseGate::default();
        let cancel = CancellationToken::new();
        let mut sink = Sink::default();
        run_dropbox_pass1(&db, source, &connector, &cancel, &pause, &mut sink).unwrap();
        client.ranges.lock().unwrap().insert(
            remote.clone(),
            Box::new(InterruptedRange {
                reader: reader.clone(),
                after,
                error,
                cancel: (interruption == "cancel").then(|| cancel.clone()),
                crash: interruption == "crash",
            }),
        );
        let mut run = || {
            run_dropbox_pass2(&db, source, &connector, &cache, &cancel, &pause, &mut sink).unwrap()
        };
        if interruption == "crash" {
            let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_err();
            assert_eq!(
                panic.downcast_ref::<&str>(),
                Some(&"simulated process interruption")
            );
        } else {
            run();
        }
        assert_eq!(reader.request_count(), after + 1);
        if interruption == "auth" {
            let notice = sink.errors.last().unwrap();
            // Same marker consumed by the frontend, without the triggering archive path.
            let marker = "Riautorizza Dropbox per accedere ai file remoti.";
            assert_eq!(notice.path, None);
            assert_eq!(notice.notice_line(), marker);
            db.dismiss_scan_notices(Some(source), Some(marker)).unwrap();
            assert_eq!(
                db.list_sources().unwrap()[0].last_error.as_deref(),
                Some(marker)
            );
            assert!(connector.status(&db).unwrap().needs_reauth);
            continue;
        }
        let state = |db: &Database| {
            db.with_reader(|c| {
                Ok(c.query_row(
            "SELECT index_pass,preview_state FROM files WHERE storage_state='dropbox_remote'", [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )?)
            })
            .unwrap()
        };
        let spent = |db: &Database| {
            db.with_reader(|c| {
                Ok(
                    c.query_row("SELECT spent_bytes FROM remote_archive_attempts", [], |r| {
                        r.get::<_, i64>(0)
                    })?,
                )
            })
            .unwrap() as u64
        };
        let members = |db: &Database| {
            db.with_reader(|c| {
                let mut query = c.prepare(
                    "SELECT id FROM files WHERE parent_archive_id IS NOT NULL ORDER BY id",
                )?;
                let rows = query.query_map([], |r| r.get::<_, i64>(0))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .unwrap()
        };
        assert_eq!(
            state(&db),
            (1, "pending".into()),
            "{ext}, after Range {after}"
        );
        assert_eq!(spent(&db), reader.bytes_transferred());
        let prior_members = members(&db);
        if ext == "zip" && after == 1 {
            assert_eq!(prior_members.len(), 2);
        }
        if ext == "3mf" {
            // An in-flight 3MF left by a crash before this fix is also eligible on the next scan.
            db.with_writer(|c| {
                c.execute(
                    "UPDATE files SET index_pass=2 WHERE storage_state='dropbox_remote'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        }
        if interruption == "crash" || ext == "3mf" {
            drop(db);
            db = Database::open(&db_path).unwrap();
        }
        client
            .ranges
            .lock()
            .unwrap()
            .insert(remote, Box::new(reader.clone()));
        run_dropbox_pass2(
            &db,
            source,
            &connector,
            &cache,
            &CancellationToken::new(),
            &pause,
            &mut sink,
        )
        .unwrap();
        let expected = if ext == "zip" {
            "not_applicable"
        } else {
            "extracted"
        };
        assert_eq!(state(&db), (2, expected.into()));
        if !prior_members.is_empty() {
            assert_eq!(members(&db), prior_members);
        }
        assert_eq!(spent(&db), reader.bytes_transferred());
        assert!(spent(&db) * 50 < reader.content_len());
        db.with_reader(|c| {
            assert_eq!(
                c.query_row(
                    "SELECT count(*) FROM files WHERE thumb_id IS NOT NULL",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                1
            );
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn sparse_inspection_and_selective_extraction_reuse_tail() {
    let reader = sparse(archive(&[
        ("body.stl", b"mesh", CompressionMethod::Stored),
        ("prepared.lys", b"scene", CompressionMethod::Deflated),
        ("layout.lyt", b"layout", CompressionMethod::Stored),
        ("cover.png", b"cover", CompressionMethod::Deflated),
        ("banner.png", b"banner", CompressionMethod::Stored),
    ]));
    let mut remote = RemoteZip::for_indexing(&reader);
    let entries = remote.inspect().unwrap();
    assert_eq!(entries.len(), 5);
    assert!(entries.iter().all(|e| e.offset >= reader.offset));
    assert!(reader.request_count() <= 3);
    let cover = entries.iter().find(|e| e.path == "cover.png").unwrap();
    assert_eq!(remote.extract(cover, 50 * MIB as u64).unwrap(), b"cover");
    assert_eq!(reader.request_count(), 1);
    assert!(reader.bytes_transferred() * 50 < reader.content_len());
}

#[test]
fn zip64_with_maximum_comment_uses_three_ranges_and_preserves_coordinates() {
    for sector in [b"".as_slice(), b"\xfe\xfe\x04\0\0\0data"] {
        check_zip64_with_maximum_comment(sector);
    }
}

fn check_zip64_with_maximum_comment(sector: &[u8]) {
    let mut reader = sparse(archive(&[(
        "mesh.stl",
        b"mesh",
        CompressionMethod::Deflated,
    )]));
    let idx = eocd(&reader.bytes);
    let mut eocd = reader.bytes.split_off(idx);
    let cd_len = u32::from_le_bytes(eocd[12..16].try_into().unwrap());
    let cd_start = u32::from_le_bytes(eocd[16..20].try_into().unwrap());
    let zip64_start = reader.offset + idx as u64;
    for value in [
        b"PK\x06\x06".as_slice(),
        &(44 + sector.len() as u64).to_le_bytes(),
        &45_u16.to_le_bytes(),
        &45_u16.to_le_bytes(),
        &[0; 8],
        &1_u64.to_le_bytes(),
        &1_u64.to_le_bytes(),
        &u64::from(cd_len).to_le_bytes(),
        &u64::from(cd_start).to_le_bytes(),
        sector,
        b"PK\x06\x07",
        &[0; 4],
        &zip64_start.to_le_bytes(),
        &1_u32.to_le_bytes(),
    ] {
        reader.bytes.extend_from_slice(value);
    }
    eocd[8..20].fill(0xff);
    eocd[20..22].copy_from_slice(&u16::MAX.to_le_bytes());
    reader.bytes.extend(eocd);
    reader
        .bytes
        .extend(std::iter::repeat_n(b' ', u16::MAX.into()));
    let entries = RemoteZip::for_indexing(&reader).inspect().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(reader.request_count(), 3);
    let entry = &entries[0];
    assert_eq!(
        extract_remote_zip_entry(
            &reader,
            entry.offset,
            entry.compressed_size,
            entry.method,
            4
        )
        .unwrap(),
        b"mesh"
    );
    assert!(extract_remote_zip_entry(
        &reader,
        entry.offset,
        entry.compressed_size,
        entry.method,
        3
    )
    .is_err());
    reader.bytes[idx + 4..idx + 12].copy_from_slice(&(45 + sector.len() as u64).to_le_bytes());
    assert!(matches!(
        RemoteZip::for_indexing(&reader).inspect(),
        Err(RemoteZipError::Asset(IpcError::CorruptMeshOrAsset))
    ));
}

fn over_budget_directory() -> InMemoryRangeReader {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut options = FullFileOptions::default().compression_method(CompressionMethod::Stored);
    options
        .add_extra_field(0xfefe, vec![0; 60 * 1024], true)
        .unwrap();
    for i in 0..180 {
        zip.start_file(format!("part_{i}.stl"), options.clone())
            .unwrap();
        zip.write_all(b"mesh").unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let cd = eocd(&bytes);
    assert!(u32::from_le_bytes(bytes[cd + 12..cd + 16].try_into().unwrap()) > (10 * MIB) as u32);
    sparse(bytes)
}

#[test]
fn directory_over_budget_is_partial_without_requesting_it() {
    let reader = over_budget_directory();
    let result = RemoteZip::for_indexing(&reader).inspect();
    assert!(matches!(result, Err(RemoteZipError::BudgetExceeded)));
    assert_eq!(reader.request_count(), 1);
    assert_eq!(reader.bytes_transferred(), 65_578);
}

#[test]
fn expensive_cover_is_skipped_without_losing_index_or_budget_for_small_cover() {
    let mut raw = vec![0; 3072 * 2048 * 3];
    blake3::Hasher::new().finalize_xof().fill(&mut raw);
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(3072, 2048, raw).unwrap())
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    assert!(png.len() > 10 * MIB && png.len() <= 50 * MIB);
    let reader = sparse(archive(&[
        ("large.png", &png, CompressionMethod::Stored),
        ("small.png", b"cover", CompressionMethod::Stored),
    ]));
    let mut remote = RemoteZip::for_indexing(&reader);
    let entries = remote.inspect().unwrap();
    assert!(matches!(
        remote.extract(&entries[0], 50 * MIB as u64),
        Err(RemoteZipError::BudgetExceeded)
    ));
    assert_eq!(reader.request_count(), 1);
    assert_eq!(
        remote.extract(&entries[1], 50 * MIB as u64).unwrap(),
        b"cover"
    );
    assert_eq!(reader.bytes_transferred(), 65_578);
}

fn encrypted_archive() -> Vec<u8> {
    let mut bytes = archive(&[("body.stl", b"mesh", CompressionMethod::Stored)]);
    let cd = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    bytes[cd + 8] |= 1;
    bytes
}

#[test]
fn encrypted_and_corrupt_archives_are_not_budget_errors() {
    for bytes in [encrypted_archive(), b"not an archive".to_vec()] {
        let reader = InMemoryRangeReader::new(bytes, 0);
        assert!(matches!(
            RemoteZip::for_indexing(&reader).inspect(),
            Err(RemoteZipError::Asset(IpcError::CorruptMeshOrAsset))
        ));
    }
}
