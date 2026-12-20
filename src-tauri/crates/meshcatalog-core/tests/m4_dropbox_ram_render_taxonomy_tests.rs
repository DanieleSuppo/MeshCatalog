#[path = "common/dropbox.rs"]
mod mock;

use std::{
    io::{Cursor, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use image::{DynamicImage, ImageFormat};
use meshcatalog_core::{
    contracts::*,
    db::Database,
    dropbox::{account::DropboxConnector, secret_store::InMemorySecretStore, *},
    error::IpcError,
    hasher::dropbox_fingerprint,
    pipeline::{
        run_dropbox_pass1, run_dropbox_pass2, run_dropbox_pass3, GraphicsPasses, PauseGate,
        PipelineSink,
    },
    thumbs::{initialize_cache, renderer::MockThumbnailRenderer},
};
use mock::{Call, MockDropboxClient};
use rusqlite::params;
use tokio_util::sync::CancellationToken;
use zip::{write::SimpleFileOptions, ZipWriter};

#[derive(Default)]
struct Sink(Vec<IndexerErrorEvent>);
impl PipelineSink for Sink {
    fn error(&mut self, err: IndexerErrorEvent) {
        self.0.push(err);
    }
    fn progress(&mut self, _: IndexerProgressEvent) {}
    fn batch_updated(&mut self, _: IndexerBatchUpdatedEvent) {}
}

struct Range(Vec<u8>);
impl RemoteRangeReader for Range {
    fn content_len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_range(&self, start: u64, end: u64) -> Result<Vec<u8>, IpcError> {
        Ok(self.0[start as usize..=end as usize].to_vec())
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    db: Database,
    cache: std::path::PathBuf,
    source: i64,
    client: Arc<MockDropboxClient>,
    connector: DropboxConnector,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let db = Database::open(&root.join("catalog.db")).unwrap();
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
        Self {
            _dir: dir,
            db,
            cache,
            source,
            client,
            connector,
        }
    }

    fn inventory(&self, source: i64, entries: Vec<DropboxEntry>) {
        self.client
            .pages
            .lock()
            .unwrap()
            .push_back(Ok(DropboxListPage {
                entries,
                cursor: "cursor".into(),
                has_more: false,
            }));
        run_dropbox_pass1(
            &self.db,
            source,
            &self.connector,
            &CancellationToken::new(),
            &PauseGate::default(),
            &mut Sink::default(),
        )
        .unwrap();
    }

    fn metadata(&self) {
        let mut sink = Sink::default();
        run_dropbox_pass2(
            &self.db,
            self.source,
            &self.connector,
            &self.cache,
            &CancellationToken::new(),
            &PauseGate::default(),
            &mut sink,
        )
        .unwrap();
        assert!(sink.0.is_empty(), "{:?}", sink.0);
    }

    fn zip(&self, path: &str, members: &[(&str, &[u8])], hash: &str) -> DropboxEntry {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in members {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        let range = Range(zip.finish().unwrap().into_inner());
        let size = range.content_len();
        self.client
            .ranges
            .lock()
            .unwrap()
            .insert(path.into(), Box::new(range));
        file(path, size, Some(hash))
    }

    fn model(&self, name: &str) -> (i64, Option<String>, Option<i64>) {
        self.db.with_reader(|conn| Ok(conn.query_row("SELECT id,fingerprint,hero_thumb_id FROM models WHERE source_id=?1 AND raw_name=?2", params![self.source, name], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?)).unwrap()
    }

    fn tags(&self, model: i64, origin: &str) -> Vec<(String, String, bool)> {
        self.db.with_reader(|conn| {
            let mut query = conn.prepare("SELECT t.facet,t.slug,mt.is_excluded FROM model_tags mt JOIN tags t ON mt.tag_id=t.id WHERE mt.model_id=?1 AND mt.origin=?2 ORDER BY t.facet,t.slug")?;
            let rows = query.query_map(params![model, origin], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        }).unwrap()
    }
}

fn path(display: &str) -> DropboxPath {
    DropboxPath {
        name: display.rsplit('/').next().unwrap().into(),
        path_display: display.into(),
        path_normalized: display.to_lowercase(),
    }
}

fn file(display: &str, size_bytes: u64, hash: Option<&str>) -> DropboxEntry {
    DropboxEntry::File {
        path: path(display),
        size_bytes,
        content_hash: hash.map(str::to_owned),
        rev: "r1".into(),
        modified_at_unix: None,
    }
}

const STL: &[u8] = b"solid test\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid test\n";

fn render_cloud(f: &Fixture, enabled: &AtomicBool, sink: &mut impl PipelineSink) {
    run_dropbox_pass3(
        &f.db,
        f.source,
        &f.connector,
        &CancellationToken::new(),
        sink,
        GraphicsPasses {
            cache: &f.cache,
            gate: &PauseGate::default(),
            renderer: &MockThumbnailRenderer,
        },
        enabled,
    )
    .unwrap();
}

#[test]
fn standard_and_bambu_previews_are_extracted_before_cloud_rendering() {
    for name in [
        "Metadata/thumbnail.png",
        "/Auxiliaries/.thumbnails/thumbnail_3mf.png",
        "metadata/THUMBNAIL.jpeg",
    ] {
        let f = Fixture::new();
        let mut image = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(96, 96)
            .write_to(&mut image, ImageFormat::Jpeg)
            .unwrap();
        let entry = f.zip("/Remote/Test.3mf", &[(name, image.get_ref())], "preview");
        f.inventory(f.source, vec![entry]);
        f.metadata();
        f.db.with_reader(|c| {
            assert!(c.query_row("SELECT thumb_id IS NOT NULL AND preview_state='extracted' FROM files WHERE ext='3mf'", [], |row| row.get::<_,bool>(0))?);
            Ok(())
        }).unwrap();
    }
}

#[test]
fn opt_in_renders_one_uncovered_mesh_per_model_and_persists_only_sprites() {
    let f = Fixture::new();
    let zip_path = "/Remote/Pack.zip";
    // The service piece is larger; size ordering alone must not select it.
    let pieces: &[(&str, &[u8])] = &[("main.stl", STL), ("service.stl", &[0; 512])];
    let zip = f.zip(zip_path, pieces, "zip");
    let loose = file(
        "/Remote/Uncovered/Figure.stl",
        STL.len() as u64,
        Some("figure"),
    );
    let oversized = file("/Remote/Oversized/Large.stl", 104_857_601, Some("large"));
    let photo_path = "/Remote/Covered/cover.png";
    let mut png = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(96, 96)
        .write_to(&mut png, ImageFormat::Png)
        .unwrap();
    let cover = png.into_inner();
    let creator = f.zip(
        "/Remote/Creator.zip",
        &[("cover.png", &cover), ("creator_part.stl", STL)],
        "creator",
    );
    let plate = f.zip(
        "/Remote/Plate.3mf",
        &[("Metadata/plate_1.png", &cover)],
        "plate",
    );
    let lychee = f.zip(
        "/Remote/Resin_Figure/scene.lys",
        &[("preview.png", &cover)],
        "lychee",
    );
    f.client
        .previews
        .lock()
        .unwrap()
        .insert(photo_path.into(), cover);
    f.inventory(
        f.source,
        vec![
            zip,
            loose,
            oversized,
            creator,
            plate,
            lychee,
            file(
                "/Remote/Resin_Figure/lychee_part.stl",
                STL.len() as u64,
                Some("lychee-mesh"),
            ),
            file(
                "/Remote/Covered/body.stl",
                STL.len() as u64,
                Some("photo-mesh"),
            ),
            file(photo_path, 200, Some("photo")),
        ],
    );
    f.metadata();
    f.client.calls.lock().unwrap().clear();
    let enabled = AtomicBool::default();
    render_cloud(&f, &enabled, &mut Sink::default());
    assert!(f.client.calls.lock().unwrap().is_empty());
    // Pass 3 opens a new reader of the exact archived revision, not the original ZIP.
    let _ = f.zip(zip_path, pieces, "zip");
    f.client
        .downloads
        .lock()
        .unwrap()
        .insert("rev:r1".into(), STL.to_vec());
    enabled.store(true, Ordering::SeqCst);
    render_cloud(&f, &enabled, &mut Sink::default());
    render_cloud(&f, &enabled, &mut Sink::default());
    let calls = f.client.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, Call::Download(_)))
            .count(),
        1
    );
    assert_eq!(
        calls.iter().filter(|c| matches!(c, Call::Link(_))).count(),
        1
    );
    f.db.with_reader(|conn| {
        let file_state = |name| conn.query_row("SELECT geometry_state FROM files WHERE filename=?1", [name], |r| r.get::<_, String>(0));
        for (name, state) in [("main.stl", "done"), ("service.stl", "pending"), ("Large.stl", "skipped_size"), ("body.stl", "pending"), ("creator_part.stl", "pending"), ("Plate.3mf", "pending"), ("lychee_part.stl", "pending"), ("Figure.stl", "done")] {
            assert_eq!(file_state(name)?, state);
        }
        assert_eq!(conn.query_row("SELECT count(*) FROM files f JOIN thumbnails t ON t.id=f.thumb_id WHERE f.triangle_count=1 AND t.origin='wgpu_render' AND t.frame_count=4", [], |r| r.get::<_, i64>(0))?, 2);
        Ok(())
    }).unwrap();
    assert!(f.model("Pack.zip").2.is_some());
    for e in std::fs::read_dir(f._dir.path()).unwrap() {
        let path = e.unwrap().path();
        assert_ne!(path.extension().and_then(|ext| ext.to_str()), Some("stl"));
    }
}

#[test]
fn loose_dropbox_automatic_byte_limits_are_inclusive_at_the_network_port() {
    let f = Fixture::new();
    let mut entries = Vec::new();
    for (ext, limit) in [
        ("png", 50u64 << 20),
        ("lyt", 32u64 << 20),
        ("stl", 100u64 << 20),
    ] {
        for (i, size) in [limit - 1, limit, limit + 1].into_iter().enumerate() {
            entries.push(file(
                &format!("/Remote/{ext}-{i}.{ext}"),
                size,
                Some(&format!("{ext}{i}")),
            ));
        }
    }
    f.client.downloads.lock().unwrap().extend([
        ("/Remote/lyt-0.lyt".into(), b"{}".to_vec()),
        ("/Remote/lyt-1.lyt".into(), b"{}".to_vec()),
        ("rev:r1".into(), Vec::new()),
    ]);
    f.inventory(f.source, entries);
    f.metadata();
    let calls = f.client.calls.lock().unwrap();
    let thumbnails = calls
        .iter()
        .filter_map(|call| match call {
            Call::Thumbnails(paths) => Some(paths),
            _ => None,
        })
        .flatten()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(thumbnails, ["/Remote/png-0.png", "/Remote/png-1.png"]);
    let downloads = calls
        .iter()
        .filter_map(|call| match call {
            Call::Download(path) => Some(path.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(downloads, ["/Remote/lyt-0.lyt", "/Remote/lyt-1.lyt"]);
    drop(calls);
    f.client.calls.lock().unwrap().clear();
    // Transfer failure is expected: the fake supplies no giant body.
    render_cloud(&f, &AtomicBool::new(true), &mut Sink::default());
    f.db.with_reader(|c| {
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE filename='stl-2.stl' AND geometry_state='skipped_size'",[],|r|r.get::<_,i64>(0))?,1);
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE filename IN ('stl-0.stl','stl-1.stl') AND cloud_geometry_selected=1",[],|r|r.get::<_,i64>(0))?,2);
        Ok(())
    }).unwrap();
}

#[test]
fn cloud_eligibility_does_not_depend_on_the_selected_or_cached_cover() {
    let f = Fixture::new();
    let zip = f.zip(
        "/Remote/Pack.zip",
        &[("main.stl", STL), ("service.stl", &[0; 512])],
        "gate",
    );
    f.inventory(f.source, vec![zip]);
    f.metadata();
    for (name, ext, state) in [
        ("Guide.png", "png", "not_applicable"),
        ("Embedded.3mf", "3mf", "extracted"),
        ("Unknown.3mf", "3mf", "failed"),
        ("TooBig.lys", "lys", "skipped"),
    ] {
        f.db.with_writer(|c| {
            c.execute("INSERT INTO files(model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes,dropbox_rev,index_pass,preview_state,geometry_state)
                SELECT id,source_id,folder_id,'fixture://' || ?1,?1,?1,?2,'dropbox_remote',1,'r1',2,?3,'not_applicable' FROM models",rusqlite::params![name,ext,state])?;
            Ok(())
        }).unwrap();
        f.client.calls.lock().unwrap().clear();
        assert!(
            f.db.sources_with_pending_cloud_render().unwrap().is_empty(),
            "{name}"
        );
        render_cloud(&f, &AtomicBool::new(true), &mut Sink::default());
        assert!(f.client.calls.lock().unwrap().is_empty(), "{name}");
        f.db.with_writer(|c| {
            c.execute("DELETE FROM files WHERE filename=?1", [name])?;
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(
        f.db.sources_with_pending_cloud_render().unwrap(),
        [f.source]
    );
}

#[test]
fn pass3_persists_distinct_archive_member_notices_alongside_pass2_notices() {
    let f = Fixture::new();
    let pieces: &[(&str, &[u8])] = &[("parts/body.stl", b"broken")];
    let one = f.zip("/Remote/One.zip", pieces, "one");
    let two = f.zip("/Remote/Two.zip", pieces, "two");
    let broken = file("/Remote/Broken.zip", 30, Some("broken"));
    f.client
        .missing_links
        .lock()
        .unwrap()
        .insert("/Remote/Broken.zip".into());
    f.inventory(f.source, vec![one, two, broken]);
    let mut sink = Sink::default();
    run_dropbox_pass2(
        &f.db,
        f.source,
        &f.connector,
        &f.cache,
        &CancellationToken::new(),
        &PauseGate::default(),
        &mut sink,
    )
    .unwrap();
    let _ = f.zip("/Remote/One.zip", pieces, "one");
    let _ = f.zip("/Remote/Two.zip", pieces, "two");
    render_cloud(&f, &AtomicBool::new(true), &mut sink);
    assert_eq!(sink.0.len(), 3);
    assert_eq!(sink.0[1].message, sink.0[2].message);
    let persisted = f.db.list_sources().unwrap().remove(0).last_error.unwrap();
    assert_eq!(
        sink.0
            .iter()
            .filter_map(|event| event.path.as_deref())
            .collect::<Vec<_>>(),
        [
            "Broken.zip",
            "One.zip/parts/body.stl",
            "Two.zip/parts/body.stl"
        ]
    );
    assert_eq!(
        persisted.lines().collect::<Vec<_>>(),
        sink.0
            .iter()
            .map(IndexerErrorEvent::notice_line)
            .collect::<Vec<_>>()
    );
}

#[test]
fn triangle_limit_does_not_download_a_second_part_on_resume() {
    let f = Fixture::new();
    let mut ply = b"ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 3000001\nproperty list uchar int vertex_indices\nend_header\n".to_vec();
    ply.resize(3_000_001, 0);
    f.inventory(
        f.source,
        vec![
            file("/Remote/Figure/body.ply", ply.len() as u64, Some("body")),
            file("/Remote/Figure/stand.stl", STL.len() as u64, Some("stand")),
        ],
    );
    f.metadata();
    f.client
        .downloads
        .lock()
        .unwrap()
        .insert("rev:r1".into(), ply);
    let enabled = AtomicBool::new(true);
    let mut sink = Sink::default();
    render_cloud(&f, &enabled, &mut sink);
    render_cloud(&f, &enabled, &mut sink);
    assert!(sink.0.is_empty());
    assert!(f.db.list_sources().unwrap()[0].last_error.is_none());
    assert_eq!(
        f.client
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, Call::Download(_)))
            .count(),
        1
    );
    let (state, thumb): (String, Option<i64>) =
        f.db.with_reader(|c| {
            Ok(c.query_row(
                "SELECT geometry_state,thumb_id FROM files WHERE filename='body.ply'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!((state.as_str(), thumb), ("skipped_triangles", None));
}

#[test]
fn stopping_from_progress_prevents_the_next_request_and_reenable_resumes() {
    struct StopAfterFirst<'a>(&'a AtomicBool);
    impl PipelineSink for StopAfterFirst<'_> {
        fn progress(&mut self, p: IndexerProgressEvent) {
            assert_eq!(p.pass, IndexerPass::Geometry);
            if p.processed == 1 {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        fn batch_updated(&mut self, _: IndexerBatchUpdatedEvent) {}
        fn error(&mut self, err: IndexerErrorEvent) {
            panic!("{}", err.message);
        }
    }
    let f = Fixture::new();
    f.inventory(
        f.source,
        vec![
            file("/Remote/A/One.stl", STL.len() as u64, Some("one")),
            file("/Remote/B/Two.stl", STL.len() as u64, Some("two")),
        ],
    );
    f.metadata();
    f.client
        .downloads
        .lock()
        .unwrap()
        .insert("rev:r1".into(), STL.to_vec());
    let enabled = AtomicBool::new(true);
    let downloads = || {
        f.client
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, Call::Download(_)))
            .count()
    };
    render_cloud(&f, &enabled, &mut StopAfterFirst(&enabled));
    assert_eq!(downloads(), 1);
    enabled.store(true, Ordering::SeqCst);
    render_cloud(&f, &enabled, &mut Sink::default());
    assert_eq!(downloads(), 2);
}

#[test]
fn fingerprint_is_deterministic_namespaced_and_requires_all_members() {
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    for kind in ["zip_archive", "single_file"] {
        assert_eq!(
            dropbox_fingerprint(kind, [(Some(a.clone()), 1)]),
            Some(format!("dropbox:{a}"))
        );
    }
    let left =
        dropbox_fingerprint("folder_pack", [(Some(a.clone()), 1), (Some(b.clone()), 2)]).unwrap();
    let right = dropbox_fingerprint("folder_pack", [(Some(b), 2), (Some(a.clone()), 1)]).unwrap();
    assert_eq!(left, right);
    assert!(left.starts_with("dropbox:") && left.len() == 72);
    assert_eq!(
        dropbox_fingerprint("folder_pack", [(Some(a), 1), (None, 2)]),
        None
    );
}

#[test]
fn range_zip_move_preserves_file_ids_previews_references_and_both_tag_edits() {
    let f = Fixture::new();
    let hash = "a".repeat(64);
    let mut image = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(96, 96)
        .write_to(&mut image, ImageFormat::Png)
        .unwrap();
    let before = "/Remote/Resina/Artisan_Guild/King_Thror_32mm_Presupported.zip";
    let initial = f.zip(
        before,
        &[
            ("presupported/figure.lys", b"{}"),
            ("unsupported/body.stl", b"mesh"),
            ("scene.lyt", br#"["body.stl"]"#),
            ("cover.png", image.get_ref()),
        ],
        &hash,
    );
    let DropboxEntry::File { size_bytes, .. } = &initial else {
        unreachable!()
    };
    let size_bytes = *size_bytes;
    f.inventory(f.source, vec![initial]);
    f.metadata();
    let (model, fingerprint, thumb) = f.model("King_Thror_32mm_Presupported.zip");
    assert_eq!(
        fingerprint.as_deref(),
        Some(format!("dropbox:{hash}").as_str())
    );
    assert!(thumb.is_some());
    let tags = f.tags(model, "auto");
    for (facet, slug) in [
        ("print_tech", "resin"),
        ("support_state", "mixed"),
        ("scale", "32mm"),
        ("creator", "artisan_guild"),
    ] {
        assert!(
            tags.iter()
                .any(|(f, s, excluded)| f == facet && s == slug && !excluded),
            "{tags:?}"
        );
    }
    f.db.override_model_tag(model, "print_tech", "resin", TagOverrideAction::Exclude)
        .unwrap();
    f.db.override_model_tag(model, "category", "miniature", TagOverrideAction::Add)
        .unwrap();
    let overrides = f.tags(model, "user_override");
    let ids = || {
        f.db.with_reader(|conn| {
            let mut query = conn.prepare("SELECT id FROM files WHERE model_id=?1 ORDER BY id")?;
            let rows = query.query_map([model], |r| r.get::<_, i64>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .unwrap()
    };
    let original_ids = ids();
    f.client.calls.lock().unwrap().clear();
    f.inventory(
        f.source,
        vec![
            DropboxEntry::Deleted(path(before)),
            file("/Remote/Alt/Renamed.zip", size_bytes, Some(&hash)),
        ],
    );
    f.metadata();
    assert_eq!(f.model("Renamed.zip"), (model, fingerprint, thumb));
    assert_eq!(ids(), original_ids);
    assert_eq!(f.tags(model, "user_override"), overrides);
    for view_mode in [ViewMode::Models, ViewMode::Files] {
        for (text, totals) in [("miniature", (1, 5)), ("resin", (0, 0))] {
            let page =
                f.db.search_catalog(&SearchQuery {
                    text: text.into(),
                    view_mode,
                    source_filter: SourceFilter::Dropbox,
                    source_id: Some(f.source),
                    folder_id: None,
                    facets: Default::default(),
                    limit: 10,
                    offset: 0,
                })
                .unwrap();
            assert_eq!((page.total_models, page.total_files), totals);
        }
    }
    f.db.with_reader(|conn| {
        let refs: i64 = conn.query_row("SELECT count(*) FROM file_references r JOIN files f ON f.id=r.file_id WHERE f.model_id=?1", [model], |r| r.get(0))?;
        assert_eq!(refs, 1);
        let updated_uris: i64 = conn.query_row("SELECT count(*) FROM files WHERE model_id=?1 AND uri LIKE '%/Alt/Renamed.zip#%'", [model], |r| r.get(0))?;
        assert_eq!(updated_uris, 4);
        Ok(())
    }).unwrap();
    assert_eq!(
        *f.client.calls.lock().unwrap(),
        [Call::Continue("cursor".into())]
    );
}

#[test]
fn empty_dropbox_delta_repairs_historical_resin_category_pack() {
    let f = Fixture::new();
    let category = "/Remote/02 - Resina";
    f.inventory(
        f.source,
        vec![
            DropboxEntry::Folder(path(category)),
            DropboxEntry::Folder(path("/Remote/02 - Resina/Collections")),
        ],
    );
    let models = [
        ("Elven_Knight.3mf", "a", "fantasy", Some(false)),
        ("Space_Mech.3mf", "b", "scifi", Some(true)),
        ("Zombie_Horror.3mf", "c", "horror", None),
    ];
    // Seed the historical grouping directly, so setup cannot depend on the current heuristic.
    let pack_fingerprint = dropbox_fingerprint(
        "folder_pack",
        models.map(|(_, hash, ..)| (Some(hash.repeat(64)), 100)),
    )
    .unwrap();
    let original_files = f.db.with_writer(|conn| {
        let folder: i64 = conn.query_row("SELECT id FROM folders WHERE source_id=?1 AND rel_path='02 - Resina'", [f.source], |r| r.get(0))?;
        let pack: i64 = conn.query_row(
            "INSERT INTO models(source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,
                                fingerprint,primary_ext,file_count,total_bytes,updated_at)
             VALUES (?1,?2,'folder_pack',?3,'02 - Resina','02 - Resina',?4,'3mf',3,300,1)
             RETURNING id", params![f.source, folder, format!("dropbox://{category}"), pack_fingerprint], |r| r.get(0))?;
        conn.execute(
            "INSERT INTO fingerprint_overrides(fingerprint,tag_id,updated_at)
             SELECT ?1 || ':' || json_array(s.account_id,lower(s.root_uri)),t.id,1 FROM tags t CROSS JOIN sources s WHERE s.id=?2 AND t.facet='category' AND t.slug='miniature'", params![pack_fingerprint, f.source])?;
        let mut files = Vec::new();
        for (name, hash, _, override_value) in models {
            let hash = hash.repeat(64);
            let thumb: i64 = conn.query_row(
                "INSERT INTO thumbnails(cache_key,rel_webp_path,origin,width,height,created_at)
                 VALUES (?1,?1 || '.webp','3mf_plate',256,256,1) RETURNING id", [&hash], |r| r.get(0))?;
            let rev = format!("rev-{name}");
            let id: i64 = conn.query_row(
                "INSERT INTO files(model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,
                                   size_bytes,content_hash,dropbox_rev,thumb_id,index_pass,preview_state)
                 VALUES (?1,?2,?3,?4,?5,?5,'3mf','dropbox_remote',100,?6,?7,?8,2,'extracted') RETURNING id",
                params![pack, f.source, folder, format!("dropbox://{category}/{name}"), name, hash, rev, thumb], |r| r.get(0))?;
            if let Some(excluded) = override_value {
                assert_eq!(conn.execute(
                    "INSERT INTO fingerprint_overrides(fingerprint,tag_id,is_excluded,updated_at)
                     SELECT ?1 || ':' || json_array(s.account_id,lower(s.root_uri)),t.id,?2,2 FROM tags t CROSS JOIN sources s WHERE s.id=?3 AND t.facet='category' AND t.slug='functional'",
                    params![format!("dropbox:{hash}"), excluded, f.source],
                )?, 1);
            }
            files.push((id, thumb, hash, rev, 2_i64, "extracted".to_owned()));
        }
        conn.execute("UPDATE models SET primary_file_id=?2,hero_thumb_id=?3 WHERE id=?1", params![pack, files[0].0, files[0].1])?;
        Ok(files)
    }).unwrap();
    let overrides = || {
        f.db.with_reader(|conn| {
            let mut query = conn.prepare(
                "SELECT fingerprint,tag_id,is_excluded,updated_at FROM fingerprint_overrides
                 ORDER BY fingerprint,tag_id",
            )?;
            let rows = query.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .unwrap()
    };
    let original_overrides = overrides();
    assert_eq!(original_overrides.len(), 3);

    f.client.calls.lock().unwrap().clear();
    f.client
        .pages
        .lock()
        .unwrap()
        .push_back(Ok(DropboxListPage {
            entries: vec![],
            cursor: "empty-delta".into(),
            has_more: false,
        }));
    let mut sink = Sink::default();
    run_dropbox_pass1(
        &f.db,
        f.source,
        &f.connector,
        &CancellationToken::new(),
        &PauseGate::default(),
        &mut sink,
    )
    .unwrap();
    assert!(sink.0.is_empty(), "{:?}", sink.0);
    let cursor =
        f.db.with_reader(|conn| {
            Ok(conn.query_row(
                "SELECT cursor_token FROM sources WHERE id=?1",
                [f.source],
                |r| r.get::<_, String>(0),
            )?)
        })
        .unwrap();
    assert_eq!(cursor, "empty-delta");

    let current_files = || {
        f.db.with_reader(|conn| {
            let mut query = conn.prepare(
                "SELECT id,thumb_id,content_hash,dropbox_rev,index_pass,preview_state FROM files
                 WHERE source_id=?1 ORDER BY filename",
            )?;
            let rows = query.query_map([f.source], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .unwrap()
    };
    assert_eq!(current_files(), original_files);
    f.db.with_reader(|conn| {
        let mut query = conn.prepare(
            "SELECT m.raw_name,m.container_kind,d.rel_path,f.id,m.hero_thumb_id
             FROM models m LEFT JOIN folders d ON d.id=m.folder_id
             LEFT JOIN files f ON f.model_id=m.id AND f.id=m.primary_file_id
             WHERE m.source_id=?1 ORDER BY m.raw_name",
        )?;
        let rows = query.query_map([f.source], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ))
        })?;
        let actual = rows.collect::<Result<Vec<_>, _>>()?;
        let expected = models
            .iter()
            .zip(&original_files)
            .map(|(&(name, ..), file)| {
                (
                    name.into(),
                    "single_file".into(),
                    Some("02 - Resina".into()),
                    Some(file.0),
                    Some(file.1),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        Ok(())
    })
    .unwrap();

    f.metadata();
    assert_eq!(current_files(), original_files);
    assert_eq!(overrides(), original_overrides);
    for ((name, hash, theme, override_value), original) in models.into_iter().zip(&original_files) {
        let (model, fingerprint, hero) = f.model(name);
        assert_eq!(fingerprint, Some(format!("dropbox:{}", hash.repeat(64))));
        assert_eq!(hero, Some(original.1));
        let actual_themes: Vec<_> = f
            .tags(model, "auto")
            .into_iter()
            .filter(|(facet, _, _)| facet == "theme")
            .collect();
        assert_eq!(
            actual_themes,
            [("theme".into(), theme.into(), false)],
            "{name}"
        );
        let expected_overrides: Vec<_> = override_value
            .into_iter()
            .map(|excluded| ("category".into(), "functional".into(), excluded))
            .collect();
        assert_eq!(f.tags(model, "user_override"), expected_overrides, "{name}");
    }
    assert_eq!(
        *f.client.calls.lock().unwrap(),
        [Call::Continue("cursor".into())]
    );
}

#[test]
fn folder_pack_move_reuses_the_loose_dropbox_thumbnail() {
    let f = Fixture::new();
    let mut image = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(96, 80)
        .write_to(&mut image, ImageFormat::Png)
        .unwrap();
    let photo = image.into_inner();
    let body_hash = "1".repeat(64);
    let cover_hash = "2".repeat(64);
    let entries = |folder: &str| {
        [
            file(&format!("/Remote/{folder}/body.stl"), 4, Some(&body_hash)),
            file(
                &format!("/Remote/{folder}/cover.png"),
                photo.len() as u64,
                Some(&cover_hash),
            ),
        ]
    };
    f.client
        .previews
        .lock()
        .unwrap()
        .insert("/Remote/Old/cover.png".into(), photo.clone());
    f.inventory(f.source, entries("Old").into());
    f.metadata();
    let original = f.model("Old");
    assert!(original.2.is_some());
    assert_eq!(
        original.1,
        dropbox_fingerprint(
            "folder_pack",
            [
                (Some(body_hash.clone()), 4),
                (Some(cover_hash.clone()), photo.len() as i64)
            ]
        )
    );
    f.client.calls.lock().unwrap().clear();
    let mut delta = vec![DropboxEntry::Deleted(path("/Remote/Old"))];
    delta.extend(entries("Moved"));
    f.inventory(f.source, delta);
    f.metadata();
    assert_eq!(f.model("Moved"), original);
    assert_eq!(
        *f.client.calls.lock().unwrap(),
        [Call::Continue("cursor".into())]
    );
}

#[test]
fn indexed_dropbox_corpus_has_at_least_ninety_percent_accuracy_on_main_facets() {
    let f = Fixture::new();
    let corpus: &[(&str, &[&str], [&str; 3])] = &[
        (
            "Artisan_Guild/Elven_Ranger_32mm.zip",
            &["Torso.stl", "cape.stl"],
            ["resin", "miniature", "fantasy"],
        ),
        (
            "Archvillain_Games/The_Ferryman.zip",
            &["presupported/figure.lys", "pedestal.stl"],
            ["resin", "bust_statue", "horror"],
        ),
        (
            "StationForge/Orbital_Yard.zip",
            &["Mech.stl", "project.lyt"],
            ["resin", "creature_vehicle", "scifi"],
        ),
        (
            "Resina/Grimdark/Ash_Company.zip",
            &["Squad.stl", "Torso.stl"],
            ["resin", "miniature", "grimdark"],
        ),
        (
            "FDm/Cyberpunk/Skyline.zip",
            &["Roof.stl", "Wall.stl"],
            ["fdm", "scenery", "cyberpunk_modern"],
        ),
        (
            "MakerWorld/Medieval_Stone_Bridge.zip",
            &["plate.gcode", "tiles.stl"],
            ["fdm", "scenery", "historical"],
        ),
        (
            "Workshop/Hardware_Drawer.zip",
            &["Gridfinity_Tray.stl", "Gridfinity_Insert.gcode"],
            ["fdm", "functional", "everyday_tech"],
        ),
        (
            "Loot_Studios/Zombie_Graveyard.zip",
            &["ruin.stl", "fence.stl"],
            ["resin", "scenery", "horror"],
        ),
        (
            "Resin/Manga/Sailor_Chibi.zip",
            &["plinth.stl", "bust.stl"],
            ["resin", "bust_statue", "anime_pop"],
        ),
        (
            "Resina/Fantasy/Tournament_Bases.zip",
            &["basetta.stl", "topper.stl"],
            ["resin", "base_bit", "fantasy"],
        ),
    ];
    let inventory = corpus
        .iter()
        .map(|(name, members, _)| {
            let entries = members
                .iter()
                .map(|name| (*name, b"{}".as_slice()))
                .collect::<Vec<_>>();
            f.zip(
                &format!("/Remote/{name}"),
                &entries,
                &blake3::hash(name.as_bytes()).to_hex(),
            )
        })
        .collect();
    f.inventory(f.source, inventory);
    f.metadata();
    let correct = corpus
        .iter()
        .filter(|(name, _, want)| {
            let (id, _, _) = f.model(name.rsplit('/').next().unwrap());
            let tags = f.tags(id, "auto");
            let actual: std::collections::BTreeSet<_> = tags
                .iter()
                .filter(|(facet, _, excluded)| {
                    !excluded && matches!(facet.as_str(), "print_tech" | "category" | "theme")
                })
                .map(|(facet, slug, _)| (facet.as_str(), slug.as_str()))
                .collect();
            let expected = ["print_tech", "category", "theme"]
                .into_iter()
                .zip(*want)
                .collect();
            actual == expected
        })
        .count();
    assert!(
        correct * 100 >= 90 * corpus.len(),
        "{correct}/{} correctly classified",
        corpus.len()
    );
}

#[test]
fn deferred_edit_binds_to_the_cloud_fingerprint_without_crossing_roots() {
    let f = Fixture::new();
    let hash = "b".repeat(64);
    let location = "/Remote/Loose.stl";
    f.inventory(f.source, vec![file(location, 32, None)]);
    let (model, fp, _) = f.model("Loose.stl");
    assert_eq!(fp, None);
    f.db.override_model_tag(model, "category", "miniature", TagOverrideAction::Add)
        .unwrap();
    let unresolved = "/Remote/Unresolved.stl";
    f.inventory(f.source, vec![file(unresolved, 32, None)]);
    f.db.override_model_tag(
        f.model("Unresolved.stl").0,
        "theme",
        "horror",
        TagOverrideAction::Add,
    )
    .unwrap();
    f.inventory(f.source, vec![DropboxEntry::Deleted(path(unresolved))]);
    f.inventory(f.source, vec![file(unresolved, 32, Some(&"c".repeat(64)))]);
    assert!(f
        .tags(f.model("Unresolved.stl").0, "user_override")
        .is_empty());

    f.inventory(f.source, vec![file(location, 32, Some(&hash))]);
    assert_eq!(f.model("Loose.stl").1, Some(format!("dropbox:{hash}")));
    let other = f.connector.add_source(&f.db, "/Other", None).unwrap();
    let local = f._dir.path().join("LocalUserFiles");
    std::fs::create_dir(&local).unwrap();
    let local = f.db.add_local_source(&local, None).unwrap();
    let local_model = f.db.with_writer(|conn| {
        let root: String = conn.query_row("SELECT root_uri FROM sources WHERE id=?1", [local], |r| r.get(0))?;
        let uri = format!("{root}/Copy.stl");
        let id = conn.query_row("INSERT INTO models(source_id,container_kind,canonical_uri,display_title,raw_name,has_cloud_placeholder,updated_at) VALUES(?1,'single_file',?2,'Copy','Copy.stl',1,0) RETURNING id", params![local,uri], |r| r.get::<_, i64>(0))?;
        conn.execute("INSERT INTO files(model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,content_hash) VALUES(?1,?2,?3,'Copy.stl','Copy.stl','stl','cloud_placeholder',32,?4)", params![id,local,uri,hash])?;
        Ok(id)
    }).unwrap();
    f.inventory(f.source, vec![DropboxEntry::Deleted(path(location))]);
    f.inventory(other, vec![file("/Other/Copy.stl", 32, Some(&hash))]);
    f.inventory(
        f.source,
        vec![file("/Remote/Restored.stl", 32, Some(&hash))],
    );
    let other_id =
        f.db.with_reader(|conn| {
            Ok(
                conn.query_row("SELECT id FROM models WHERE source_id=?1", [other], |row| {
                    row.get::<_, i64>(0)
                })?,
            )
        })
        .unwrap();
    assert!(f.tags(other_id, "user_override").is_empty());
    assert!(f.tags(local_model, "user_override").is_empty());
    assert_eq!(
        f.tags(f.model("Restored.stl").0, "user_override"),
        [("category".into(), "miniature".into(), false)]
    );
}
