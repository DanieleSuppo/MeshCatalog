mod common;

use std::{fs, path::Path};

use image::{codecs::webp::WebPEncoder, ExtendedColorType};
use meshcatalog_core::{
    contracts::{IndexerBatchUpdatedEvent, IndexerErrorEvent, IndexerProgressEvent},
    pipeline::{run_preview_refresh, PauseGate, PipelineSink, PreviewRefresh},
    scanner::attr_guard::{EntryMetadata, EntryMetadataInspector, OsMetadataInspector},
    thumbs::{initialize_cache, read_cached_thumbnail, thumbnail_relative_path},
};
use rusqlite::params;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Events(Vec<IndexerBatchUpdatedEvent>);
impl PipelineSink for Events {
    fn batch_updated(&mut self, event: IndexerBatchUpdatedEvent) {
        self.0.push(event);
    }
    fn progress(&mut self, _: IndexerProgressEvent) {}
    fn error(&mut self, event: IndexerErrorEvent) {
        panic!("{event:?}");
    }
}

struct CacheOnly<'a>(&'a Path);
impl EntryMetadataInspector for CacheOnly<'_> {
    fn inspect(&self, path: &Path) -> std::io::Result<EntryMetadata> {
        assert!(
            self.0.starts_with(path) || path.starts_with(self.0),
            "unexpected source lookup {path:?}"
        );
        OsMetadataInspector.inspect(path)
    }
}

#[test]
fn cache_only_refresh_is_idempotent_and_recovers_shared_bytes_without_reimport() {
    let f = common::Fixture::new();
    let cache = initialize_cache(&f.root.with_file_name("cache")).unwrap();
    let mut rgba = [245, 245, 245, 255].repeat(1024 * 256);
    for y in 90..166 {
        for x in 557..723 {
            let p = (y * 1024 + x) * 4;
            rgba[p..p + 4].copy_from_slice(&[48, 78, 104, 255]);
        }
    }
    let mut bytes = Vec::new();
    WebPEncoder::new_lossless(&mut bytes)
        .encode(&rgba, 1024, 256, ExtendedColorType::Rgba8)
        .unwrap();
    let relative = thumbnail_relative_path(&bytes);
    let blob = cache.join(&relative);
    fs::create_dir_all(blob.parent().unwrap()).unwrap();
    fs::write(&blob, &bytes).unwrap();
    f.db.with_writer(|c| {
        c.execute("INSERT INTO thumbnails VALUES(42,'wgpu_v2:test',?1,'wgpu_render',4,1024,256,0)",[&relative])?;
        c.execute("INSERT INTO models(id,source_id,container_kind,canonical_uri,display_title,raw_name,updated_at,hero_thumb_id) VALUES(11,?1,'folder_pack','fixture://test','Knight','Knight',0,42)",[f.source])?;
        c.execute("INSERT INTO files(id,model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id,preview_state,geometry_state) VALUES
            (21,11,?1,'fixture://test/whole','Knight Whole.stl','Knight Whole.stl','stl','cloud_placeholder',104857601,42,'not_applicable','not_applicable'),
            (22,11,?1,'fixture://test/guide','Knight Guide.png','Knight Guide.png','png','cloud_placeholder',1,NULL,'not_applicable','not_applicable'),
            (23,NULL,?1,'fixture://orphan','Orphan.png','Orphan.png','png','cloud_placeholder',1,42,'not_applicable','not_applicable')",params![f.source])?;
        Ok(())
    }).unwrap();
    let other = add_shared_source(&f, 42);
    let mut fallback = Vec::new();
    WebPEncoder::new_lossless(&mut fallback)
        .encode(
            &[10, 55, 87, 255].repeat(256 * 256),
            256,
            256,
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    let fallback_relative = thumbnail_relative_path(&fallback);
    let fallback_blob = cache.join(&fallback_relative);
    fs::create_dir_all(fallback_blob.parent().unwrap()).unwrap();
    fs::write(fallback_blob, fallback).unwrap();
    f.db.with_writer(|c| {
        c.execute("INSERT INTO thumbnails VALUES(43,'fallback',?1,'creator_image',1,256,256,0)", [&fallback_relative])?;
        c.execute("INSERT INTO files(model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id)
            VALUES(111,?1,112,'fixture://fallback','Knight Body.png','Knight Body.png','png','cloud_placeholder',1,43)", [other])?;
        Ok(())
    }).unwrap();
    assert_eq!(
        f.db.preview_sources_for_thumbnail("42".parse().unwrap())
            .unwrap(),
        [f.source, other]
    );
    assert!(f
        .db
        .preview_sources_for_thumbnail("999".parse().unwrap())
        .unwrap()
        .is_empty());
    let gate = PauseGate::default();
    let run = |token: &CancellationToken, events: &mut Events| {
        run_preview_refresh(
            &f.db,
            f.source,
            PreviewRefresh {
                cache: &cache,
                inspector: &CacheOnly(&cache),
                cancel: token,
                gate: &gate,
                only: None,
            },
            events,
        )
        .unwrap()
    };
    let token = CancellationToken::new();
    let mut events = Events::default();
    token.cancel();
    run(&token, &mut events);
    assert!(events.0.is_empty());
    let token = CancellationToken::new();
    run(&token, &mut events);
    assert!(events
        .0
        .iter()
        .any(|e| e.preview_only && e.updated_model_ids == [11]));
    let detail = || f.db.get_model_detail(11).unwrap();
    assert_eq!(detail().hero_thumbnail.unwrap().preferred_frame, Some(2));
    events.0.clear();
    run(&token, &mut events);
    assert!(events.0.is_empty());

    fs::write(&blob, b"damaged").unwrap();
    run(&token, &mut events);
    assert!(detail().hero_thumbnail.is_none());
    assert_shared_views(&f, other, 43, &events);
    assert!(detail()
        .files
        .iter()
        .any(|file| file.filename == "Knight Guide.png"));
    assert!(events
        .0
        .iter()
        .any(|e| e.preview_only && e.updated_model_ids == [11]));
    assert!(
        read_cached_thumbnail(&f.db, &cache, "42".parse().unwrap(), &CacheOnly(&cache)).is_err()
    );
    assert!(f
        .db
        .preview_sources_for_thumbnail("42".parse().unwrap())
        .unwrap()
        .is_empty());
    fs::write(&blob, &bytes).unwrap();
    events.0.clear();
    run(&token, &mut events);
    assert_shared_views(&f, other, 42, &events);
    let recovered = detail().hero_thumbnail.unwrap();
    assert_eq!((recovered.id, recovered.preferred_frame), (42, Some(2)));
    assert_eq!(
        read_cached_thumbnail(&f.db, &cache, "42".parse().unwrap(), &CacheOnly(&cache)).unwrap(),
        bytes
    );
    let blocked = meshcatalog_core::scanner::attr_guard::MockMetadataInspector::new([(
        blob.clone(),
        meshcatalog_core::scanner::attr_guard::RawWin32AttrFlags {
            file_attributes: meshcatalog_core::scanner::attr_guard::FILE_ATTRIBUTE_OFFLINE,
            is_symlink: false,
            reparse_tag: None,
        },
    )]);
    run_preview_refresh(
        &f.db,
        f.source,
        PreviewRefresh {
            cache: &cache,
            inspector: &blocked,
            cancel: &token,
            gate: &gate,
            only: None,
        },
        &mut events,
    )
    .unwrap();
    f.db.with_reader(|c| {
        assert_eq!(
            c.query_row(
                "SELECT status FROM thumbnail_analysis WHERE thumbnail_id=42",
                [],
                |r| r.get::<_, String>(0)
            )?,
            "unavailable"
        );
        Ok(())
    })
    .unwrap();
    assert!(detail().hero_thumbnail.is_none());
    run(&token, &mut events);
    assert_eq!(detail().hero_thumbnail.unwrap().id, 42);

    // Replace the catalog references after taking the worker's snapshot but
    // before it opens the cache. A result for the detached asset must not commit.
    struct DetachWhileReading<'a> {
        db: &'a meshcatalog_core::db::Database,
        cache: &'a Path,
        blob: &'a Path,
    }
    impl EntryMetadataInspector for DetachWhileReading<'_> {
        fn inspect(&self, path: &Path) -> std::io::Result<EntryMetadata> {
            if path == self.blob {
                self.db
                    .with_writer(|c| {
                        c.execute("UPDATE files SET thumb_id=NULL WHERE thumb_id=42", [])?;
                        c.execute("UPDATE models SET cover_rank_version=0 WHERE id=11", [])?;
                        Ok(())
                    })
                    .unwrap();
            }
            CacheOnly(self.cache).inspect(path)
        }
    }
    f.db.with_writer(|c| {
        c.execute("DELETE FROM thumbnail_analysis WHERE thumbnail_id=42", [])?;
        Ok(())
    })
    .unwrap();
    run_preview_refresh(
        &f.db,
        f.source,
        PreviewRefresh {
            cache: &cache,
            inspector: &DetachWhileReading {
                db: &f.db,
                cache: &cache,
                blob: &blob,
            },
            cancel: &token,
            gate: &gate,
            only: None,
        },
        &mut events,
    )
    .unwrap();
    assert!(detail().hero_thumbnail.is_none());
    f.db.with_reader(|c| {
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM thumbnail_analysis WHERE thumbnail_id=42",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn old_worker_result_cannot_commit_after_sprite_key_path_or_analysis_changes() {
    enum Change {
        Key,
        Path,
        Analysis,
    }
    struct PublishWhileReading<'a> {
        fixture: &'a common::Fixture,
        cache: &'a Path,
        blob: &'a Path,
        change: Change,
    }
    impl EntryMetadataInspector for PublishWhileReading<'_> {
        fn inspect(&self, path: &Path) -> std::io::Result<EntryMetadata> {
            if path == self.blob {
                self.fixture
                    .db
                    .with_writer(|c| {
                        match self.change {
                            Change::Key => c.execute(
                                "UPDATE thumbnails SET cache_key='wgpu_v2:new' WHERE id=42",
                                [],
                            )?,
                            Change::Path => c.execute(
                                "UPDATE thumbnails SET rel_webp_path='new.webp' WHERE id=42",
                                [],
                            )?,
                            Change::Analysis => c.execute(
                                "INSERT INTO thumbnail_analysis VALUES(42,1,'valid',3,90)",
                                [],
                            )?,
                        };
                        Ok(())
                    })
                    .unwrap();
            }
            CacheOnly(self.cache).inspect(path)
        }
    }
    let mut outcomes = Vec::new();
    for change in [Change::Key, Change::Path, Change::Analysis] {
        use rusqlite::OptionalExtension;
        let f = common::Fixture::new();
        let cache = initialize_cache(&f.root.with_file_name("cache")).unwrap();
        let mut bytes = Vec::new();
        WebPEncoder::new_lossless(&mut bytes)
            .encode(
                &[245, 245, 245, 255].repeat(1024 * 256),
                1024,
                256,
                ExtendedColorType::Rgba8,
            )
            .unwrap();
        let relative = thumbnail_relative_path(&bytes);
        let blob = cache.join(&relative);
        fs::create_dir_all(blob.parent().unwrap()).unwrap();
        fs::write(&blob, bytes).unwrap();
        f.db.with_writer(|c| {
            c.execute("INSERT INTO thumbnails VALUES(42,'wgpu_v2:old',?1,'wgpu_render',4,1024,256,0)", [&relative])?;
            c.execute("INSERT INTO files(source_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id)
                VALUES(?1,'fixture://old','old.png','old.png','png','cloud_placeholder',1,42)", [f.source])?;
            // Fault injection only: legal writers never mutate an ID's bytes or key.
            c.execute("DROP TRIGGER thumbnails_immutable", [])?;
            Ok(())
        }).unwrap();
        let mut events = Events::default();
        run_preview_refresh(
            &f.db,
            f.source,
            PreviewRefresh {
                cache: &cache,
                inspector: &PublishWhileReading {
                    fixture: &f,
                    cache: &cache,
                    blob: &blob,
                    change,
                },
                cancel: &CancellationToken::new(),
                gate: &PauseGate::default(),
                only: None,
            },
            &mut events,
        )
        .unwrap();
        let analysis = f.db.with_reader(|c| Ok(c.query_row("SELECT analysis_version,preferred_frame FROM thumbnail_analysis WHERE thumbnail_id=42", [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<u8>>(1)?))).optional()?)).unwrap();
        outcomes.push((analysis, events.0.len()));
    }
    assert_eq!(outcomes, [(None, 0), (None, 0), (Some((1, Some(3))), 0)]);
}

fn add_shared_source(f: &common::Fixture, thumb: i64) -> i64 {
    let root = f.root.with_file_name("other");
    fs::create_dir(&root).unwrap();
    let other = f.db.add_local_source(&root, None).unwrap();
    f.db.with_writer(|c| {
        c.execute("INSERT INTO folders(id,source_id,rel_path,name,hero_thumb_id) VALUES(112,?1,'','Other',?2)", params![other, thumb])?;
        c.execute("INSERT INTO models(id,source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,updated_at,hero_thumb_id,cover_rank_version)
            VALUES(111,?1,112,'single_file','fixture://shared','Knight','Knight',0,?2,1)", params![other, thumb])?;
        c.execute("INSERT INTO files(model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id)
            VALUES(111,?1,112,'fixture://shared/file','Knight Whole.stl','Knight Whole.stl','stl','cloud_placeholder',1,?2)", params![other, thumb])?;
        Ok(())
    }).unwrap();
    other
}

fn assert_shared_views(f: &common::Fixture, source: i64, thumb: i64, events: &Events) {
    assert_eq!(
        f.db.get_model_detail(111)
            .unwrap()
            .hero_thumbnail
            .map(|t| t.id),
        Some(thumb)
    );
    let hero =
        f.db.with_reader(|c| {
            Ok(
                c.query_row("SELECT hero_thumb_id FROM folders WHERE id=112", [], |r| {
                    r.get::<_, Option<i64>>(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(hero, Some(thumb));
    assert!(events.0.iter().any(|e| e.source_id == source
        && e.preview_only
        && e.updated_model_ids.contains(&111)
        && e.updated_folder_ids.contains(&112)));
}

#[test]
fn authorized_republication_replaces_a_broken_shared_asset_with_a_new_id() {
    use meshcatalog_core::{
        mesh::NormalizedMesh,
        pipeline::{run_graphics_scan, run_pending_passes, GraphicsPasses},
        thumbs::renderer::{MeshThumbnailRenderer, RenderError},
    };
    use std::sync::atomic::{AtomicU8, Ordering};
    struct Renderer(AtomicU8);
    impl MeshThumbnailRenderer for Renderer {
        fn render_four_angles(&self, _: &NormalizedMesh) -> Result<Vec<u8>, RenderError> {
            Ok([self.0.load(Ordering::Relaxed), 64, 96, 255].repeat(1024 * 256))
        }
    }
    let f = common::Fixture::new();
    for name in ["first.obj", "second.obj"] {
        f.file(name, b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
    }
    let cache = initialize_cache(&f.root.with_file_name("cache")).unwrap();
    let renderer = Renderer(AtomicU8::new(1));
    let gate = PauseGate::default();
    let graphics = || GraphicsPasses {
        cache: &cache,
        gate: &gate,
        renderer: &renderer,
    };
    let token = CancellationToken::new();
    let mut sink = Events::default();
    run_graphics_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &token,
        &mut sink,
        graphics(),
    )
    .unwrap();
    let (old, relative): (i64, String) =
        f.db.with_reader(|c| {
            Ok(
                c.query_row("SELECT id,rel_webp_path FROM thumbnails", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?,
            )
        })
        .unwrap();
    let other = add_shared_source(&f, old);
    sink.0.clear();
    let old_id = old.to_string().parse().unwrap();
    let old_bytes = read_cached_thumbnail(&f.db, &cache, old_id, &OsMetadataInspector).unwrap();
    fs::write(cache.join(relative), b"broken").unwrap();
    f.db.with_writer(|c| {
        c.execute(
            "UPDATE files SET geometry_state='pending' WHERE filename='first.obj'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    renderer.0.store(2, Ordering::Relaxed);
    run_pending_passes(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &token,
        &mut sink,
        graphics(),
    )
    .unwrap();
    let new: i64 =
        f.db.with_reader(|c| {
            let count: i64 =
                c.query_row("SELECT count(DISTINCT thumb_id) FROM files", [], |r| {
                    r.get(0)
                })?;
            assert_eq!(count, 1);
            Ok(c.query_row(
                "SELECT thumb_id FROM files WHERE filename='second.obj'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(new > old);
    assert_shared_views(&f, other, new, &sink);
    assert_eq!(
        sink.0
            .iter()
            .filter(|e| e.source_id == other
                && e.preview_only
                && e.updated_model_ids == [111]
                && e.updated_folder_ids == [112])
            .count(),
        2,
        "both the cache failure and the new ID need an event in the other source"
    );
    assert!(read_cached_thumbnail(&f.db, &cache, old_id, &OsMetadataInspector).is_err());
    assert_ne!(
        read_cached_thumbnail(
            &f.db,
            &cache,
            new.to_string().parse().unwrap(),
            &OsMetadataInspector
        )
        .unwrap(),
        old_bytes
    );
}

fn file_hero(f: &common::Fixture, file: &str) -> (i64, Option<i64>, i64) {
    f.db.with_reader(|c| {
        Ok(c.query_row("SELECT m.id,m.hero_thumb_id,f.thumb_id FROM models m JOIN files f ON f.model_id=m.id WHERE f.filename=?1", [file],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?)
    }).unwrap()
}

fn scan_stl(f: &common::Fixture, files: &[(&str, u8)]) {
    use meshcatalog_core::{
        pipeline::{run_graphics_scan, GraphicsPasses},
        thumbs::renderer::MockThumbnailRenderer,
    };
    for &(name, scale) in files {
        let mesh = format!("solid figure\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex {scale} 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid figure\n");
        f.file(name, mesh.as_bytes());
    }
    let cache = initialize_cache(&f.root.with_file_name("cache")).unwrap();
    run_graphics_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
        GraphicsPasses {
            cache: &cache,
            gate: &PauseGate::default(),
            renderer: &MockThumbnailRenderer,
        },
    )
    .unwrap();
}

#[test]
fn intrinsic_previews_survive_document_names() {
    let f = common::Fixture::new();
    scan_stl(&f, &[("Assembly.stl", 1), ("Logo.stl", 2)]);
    for file in ["Assembly.stl", "Logo.stl"] {
        let (_, hero, thumb) = file_hero(&f, file);
        assert_eq!(hero, Some(thumb), "{file} must retain its own mesh preview");
    }
}

#[test]
fn surviving_pack_reranks_after_hero_file_is_removed() {
    let f = common::Fixture::new();
    scan_stl(
        &f,
        &[
            ("Pack/Figure Whole.stl", 3),
            ("Pack/Figure Body.stl", 4),
            ("Pack/Figure Base.stl", 5),
        ],
    );
    let (pack, hero, removed) = file_hero(&f, "Figure Whole.stl");
    assert_eq!(hero, Some(removed));
    fs::remove_file(f.root.join("Pack/Figure Whole.stl")).unwrap();
    scan_stl(&f, &[]);
    let (remaining, hero, _) = file_hero(&f, "Figure Body.stl");
    assert_eq!(remaining, pack);
    assert!(
        hero.is_some_and(|id| id != removed),
        "removed hero {removed} still chosen: {hero:?}"
    );
}

#[test]
fn only_an_authorized_pending_mesh_replaces_a_mismatched_render_key() {
    use meshcatalog_core::{
        pipeline::{run_graphics_scan, run_pending_passes, GraphicsPasses},
        thumbs::renderer::MockThumbnailRenderer,
    };
    let f = common::Fixture::new();
    f.file("Figure.obj", b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
    let cache = initialize_cache(&f.root.with_file_name("cache")).unwrap();
    let gate = PauseGate::default();
    let token = CancellationToken::new();
    let graphics = || GraphicsPasses {
        cache: &cache,
        gate: &gate,
        renderer: &MockThumbnailRenderer,
    };
    run_graphics_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &token,
        &mut Events::default(),
        graphics(),
    )
    .unwrap();
    let thumb = || {
        f.db.with_reader(|c| {
            Ok(c.query_row("SELECT thumb_id FROM files", [], |r| r.get::<_, i64>(0))?)
        })
        .unwrap()
    };
    let correct = thumb();
    let old = f.db.with_writer(|c| {
        let wrong: i64 = c.query_row("INSERT INTO thumbnails(cache_key,rel_webp_path,origin,frame_count,width,height,created_at)
            SELECT 'wgpu_v2:different',rel_webp_path,origin,frame_count,width,height,created_at FROM thumbnails WHERE id=?1 RETURNING id", [correct], |r| r.get(0))?;
        c.execute("UPDATE files SET thumb_id=?1", [wrong])?;
        c.execute("UPDATE models SET hero_thumb_id=?1", [wrong])?;
        Ok(wrong)
    }).unwrap();
    run_preview_refresh(
        &f.db,
        f.source,
        PreviewRefresh {
            cache: &cache,
            inspector: &CacheOnly(&cache),
            cancel: &token,
            gate: &gate,
            only: None,
        },
        &mut Events::default(),
    )
    .unwrap();
    run_pending_passes(
        &f.db,
        f.source,
        &CacheOnly(&cache),
        &token,
        &mut Events::default(),
        graphics(),
    )
    .unwrap();
    assert_eq!(
        thumb(),
        old,
        "a processed file must not be queued retroactively"
    );
    f.db.with_writer(|c| {
        c.execute("UPDATE files SET geometry_state='pending'", [])?;
        Ok(())
    })
    .unwrap();
    run_pending_passes(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &token,
        &mut Events::default(),
        graphics(),
    )
    .unwrap();
    assert_eq!(
        thumb(),
        correct,
        "a pending file must use its verified byte/axes key"
    );
}

#[test]
fn resident_rename_reuses_verified_zip_members_and_replacement_does_not() {
    use meshcatalog_core::{
        mesh::NormalizedMesh,
        pipeline::{run_graphics_scan, GraphicsPasses},
        thumbs::renderer::{MeshThumbnailRenderer, MockThumbnailRenderer, RenderError},
    };
    use std::{
        io::Write,
        sync::atomic::{AtomicUsize, Ordering},
    };
    struct Renderer(AtomicUsize);
    impl MeshThumbnailRenderer for Renderer {
        fn render_four_angles(&self, mesh: &NormalizedMesh) -> Result<Vec<u8>, RenderError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            MockThumbnailRenderer.render_four_angles(mesh)
        }
    }
    fn zip(scale: u8) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("figure.obj", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(zip, "v 0 0 0\nv {scale} 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        zip.finish().unwrap().into_inner()
    }
    let f = common::Fixture::new();
    let cache = initialize_cache(&f.root.with_file_name("cache")).unwrap();
    f.file("before.zip", &zip(1));
    let renderer = Renderer(AtomicUsize::new(0));
    let scan = || {
        run_graphics_scan(
            &f.db,
            f.source,
            &OsMetadataInspector,
            &CancellationToken::new(),
            &mut common::Events::default(),
            GraphicsPasses {
                cache: &cache,
                gate: &PauseGate::default(),
                renderer: &renderer,
            },
        )
        .unwrap()
    };
    let member = || {
        f.db.with_reader(|c| {
            Ok(c.query_row(
                "SELECT thumb_id FROM files WHERE filename='figure.obj'",
                [],
                |r| r.get::<_, Option<i64>>(0),
            )?)
        })
        .unwrap()
    };
    scan();
    let first = member().unwrap();
    fs::rename(f.root.join("before.zip"), f.root.join("after.zip")).unwrap();
    scan();
    assert_eq!(member(), Some(first));
    assert_eq!(renderer.0.load(Ordering::Relaxed), 1);
    // Use a different archive length to make replacement independent of mtime granularity.
    let mut updated = zip(2);
    let end = updated.len();
    updated[end - 2..].copy_from_slice(&1u16.to_le_bytes());
    updated.push(b'x');
    let changed = f.root.join("after.zip");
    fs::write(&changed, updated).unwrap();
    let placeholder = meshcatalog_core::scanner::attr_guard::MockMetadataInspector::new([(
        changed,
        meshcatalog_core::scanner::attr_guard::RawWin32AttrFlags {
            file_attributes: meshcatalog_core::scanner::attr_guard::FILE_ATTRIBUTE_OFFLINE,
            is_symlink: false,
            reparse_tag: None,
        },
    )]);
    meshcatalog_core::pipeline::run_graphics_scan(
        &f.db,
        f.source,
        &placeholder,
        &CancellationToken::new(),
        &mut common::Events::default(),
        GraphicsPasses {
            cache: &cache,
            gate: &PauseGate::default(),
            renderer: &renderer,
        },
    )
    .unwrap();
    f.db.with_reader(|c| {
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM files WHERE thumb_id=?1",
                [first],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM models WHERE hero_thumb_id=?1",
                [first],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(renderer.0.load(Ordering::Relaxed), 1);
}
