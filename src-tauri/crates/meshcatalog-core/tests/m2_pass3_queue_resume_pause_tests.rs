mod common;

use common::{Events, Fixture};
use meshcatalog_core::{
    contracts::IndexerPass,
    pipeline::{run_graphics_scan, run_pending_passes, GraphicsPasses, PauseGate},
    scanner::attr_guard::OsMetadataInspector,
    thumbs::{initialize_cache, renderer::MockThumbnailRenderer},
};
use tokio_util::sync::CancellationToken;

#[test]
fn pass3_byte_boundary_is_inclusive_for_loose_and_indexed_members() {
    use meshcatalog_core::scanner::attr_guard::{EntryMetadata, EntryMetadataInspector};
    use std::{cell::RefCell, collections::BTreeSet, path::Path};
    #[derive(Default)]
    struct Seen(RefCell<BTreeSet<String>>);
    impl EntryMetadataInspector for Seen {
        fn inspect(&self, path: &Path) -> std::io::Result<EntryMetadata> {
            if let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| n.starts_with("edge-"))
            {
                self.0.borrow_mut().insert(name.to_owned());
            }
            OsMetadataInspector.inspect(path)
        }
    }
    let f = Fixture::new();
    let limit = 100i64 << 20;
    f.db.with_writer(|c| {
        c.execute("INSERT INTO models(id,source_id,container_kind,canonical_uri,display_title,raw_name,updated_at) VALUES(90,?1,'folder_pack','fixture://test','Pack','Pack',0)",[f.source])?;
        for (i,size) in [limit-1,limit,limit+1].into_iter().enumerate() {
            let loose=format!("edge-{i}.obj"); let zip=format!("edge-{i}.zip");
            f.file(&loose,b"obj"); f.file(&zip,b"zip");
            for (file,ext,length,state) in [(&loose,"obj",size,"pending"),(&zip,"zip",3,"not_applicable")] {
                c.execute("INSERT INTO files(model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,preview_state,geometry_state)
                    SELECT 90,id,root_uri || '/' || ?2,?2,?2,?3,'local_resident',?4,'not_applicable',?5 FROM sources WHERE id=?1",rusqlite::params![f.source,file,ext,length,state])?;
            }
            let parent=c.last_insert_rowid(); let uri=format!("fixture://{zip}/obj");
            c.execute("INSERT INTO files(model_id,source_id,parent_archive_id,uri,rel_path,filename,ext,storage_state,size_bytes,zip_entry_csize,zip_entry_offset,zip_entry_method,preview_state,geometry_state)
                VALUES(90,?1,?2,?3,'mesh.obj','mesh.obj','obj','zip_entry',?4,3,0,0,'not_applicable','pending')",rusqlite::params![f.source,parent,uri,size])?;
        }
        Ok(())
    }).unwrap();
    let guard = Seen::default();
    let cache = initialize_cache(&f.root.with_file_name("app")).unwrap();
    run_pending_passes(
        &f.db,
        f.source,
        &guard,
        &CancellationToken::new(),
        &mut Events::default(),
        GraphicsPasses {
            cache: &cache,
            gate: &PauseGate::default(),
            renderer: &MockThumbnailRenderer,
        },
    )
    .unwrap();
    assert_eq!(
        guard.0.into_inner().into_iter().collect::<Vec<_>>(),
        ["edge-0.obj", "edge-0.zip", "edge-1.obj", "edge-1.zip"]
    );
    f.db.with_reader(|c| {
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM files WHERE geometry_state='skipped_size'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            2
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn automatic_triangle_budget_accepts_the_declared_boundary_before_integrity_checks() {
    use meshcatalog_core::mesh::{parse_mesh, MeshError, AUTOMATIC_TRIANGLE_LIMIT};
    let limit = 3_000_000;
    assert_eq!(AUTOMATIC_TRIANGLE_LIMIT, limit);
    for count in [limit - 1, limit, limit + 1] {
        let mut ply=format!("ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face {count}\nproperty list uchar int vertex_indices\nend_header\n").into_bytes();
        // Satisfy the declaration sanity check, but fail immediately when the
        // parser reads the first vertex. No full-size geometry is allocated.
        ply.resize(count as usize, 0);
        let result = parse_mesh("ply", &ply, AUTOMATIC_TRIANGLE_LIMIT);
        if count > limit {
            assert!(matches!(result,Err(MeshError::TriangleLimit(n)) if n==count));
        } else {
            assert!(matches!(result, Err(MeshError::Corrupt)));
        }
    }
}

#[test]
fn paused_work_wakes_on_resume_and_cancel() {
    use std::{sync::mpsc, time::Duration};
    let gate = PauseGate::default();
    let cancel = CancellationToken::new();
    for cancelled in [false, true] {
        gate.set_paused(true);
        let (send, recv) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| send.send(gate.wait(&cancel)).unwrap());
            assert!(recv.recv_timeout(Duration::from_millis(20)).is_err());
            if cancelled {
                cancel.cancel();
                gate.wake();
            } else {
                gate.set_paused(false);
            }
            assert_eq!(
                recv.recv_timeout(Duration::from_secs(2)).unwrap(),
                !cancelled
            );
        });
    }
}

#[test]
fn phase_three_skips_large_missing_adapter_and_nonresident_assets_without_retry() {
    use meshcatalog_core::{
        mesh::NormalizedMesh,
        pipeline::run_pass1,
        scanner::attr_guard::{MockMetadataInspector, RawWin32AttrFlags, FILE_ATTRIBUTE_OFFLINE},
        thumbs::renderer::{MeshThumbnailRenderer, RenderError},
    };
    struct NoAdapter;
    impl MeshThumbnailRenderer for NoAdapter {
        fn render_four_angles(&self, _: &NormalizedMesh) -> Result<Vec<u8>, RenderError> {
            Err(RenderError::NoAdapter)
        }
    }
    let fixture = Fixture::new();
    let cache = initialize_cache(&fixture.root.with_file_name("app")).unwrap();
    let mesh = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    fixture.file("usable.obj", mesh);
    fixture.file("offline.obj", mesh);
    std::fs::File::create(fixture.root.join("bytes.obj"))
        .unwrap()
        .set_len(104_857_601)
        .unwrap();
    let mut oversized = b"ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 3000001\nproperty list uchar int vertex_indices\nend_header\n".to_vec();
    oversized.resize(3_000_100, b' ');
    fixture.file("faces.ply", &oversized);
    let inspector = MockMetadataInspector::new([(
        fixture.root.join("offline.obj"),
        RawWin32AttrFlags {
            file_attributes: FILE_ATTRIBUTE_OFFLINE,
            is_symlink: false,
            reparse_tag: None,
        },
    )]);
    let token = CancellationToken::new();
    run_pass1(
        &fixture.db,
        fixture.source,
        &inspector,
        &token,
        &mut Events::default(),
    )
    .unwrap();
    let gate = PauseGate::default();
    let options = || GraphicsPasses {
        cache: &cache,
        renderer: &NoAdapter,
        gate: &gate,
    };
    run_pending_passes(
        &fixture.db,
        fixture.source,
        &inspector,
        &token,
        &mut Events::default(),
        options(),
    )
    .unwrap();
    fixture
        .db
        .with_reader(|conn| {
            for (name, state, triangles) in [
                ("usable.obj", "skipped_no_adapter", Some(1)),
                ("offline.obj", "not_applicable", None),
                ("bytes.obj", "skipped_size", None),
                ("faces.ply", "skipped_triangles", None),
            ] {
                let actual = conn.query_row(
                    "SELECT geometry_state,triangle_count,index_pass FROM files WHERE filename=?1",
                    [name],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<i64>>(1)?,
                            row.get::<_, i64>(2)?,
                        ))
                    },
                )?;
                assert_eq!(actual, (state.to_owned(), triangles, 3));
            }
            Ok(())
        })
        .unwrap();
    assert!(fixture
        .db
        .sources_with_pending_graphics()
        .unwrap()
        .is_empty());
}

#[test]
fn local_pass3_keeps_archive_member_paths_and_caps_persisted_notices() {
    use meshcatalog_core::pipeline::RECENT_ERROR_LIMIT;
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    let fixture = Fixture::new();
    let cache = initialize_cache(&fixture.root.with_file_name("app")).unwrap();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..RECENT_ERROR_LIMIT + 2 {
        zip.start_file(format!("parts/{i:02}.stl"), SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"broken").unwrap();
    }
    fixture.file("Box.zip", &zip.finish().unwrap().into_inner());
    let mut events = Events::default();
    run_graphics_scan(
        &fixture.db,
        fixture.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut events,
        GraphicsPasses {
            cache: &cache,
            renderer: &MockThumbnailRenderer,
            gate: &PauseGate::default(),
        },
    )
    .unwrap();
    assert_eq!(events.errors.len(), RECENT_ERROR_LIMIT + 2);
    assert!(events
        .errors
        .iter()
        .all(|e| e.path.as_deref().unwrap().starts_with("Box.zip/parts/")));
    let persisted = fixture
        .db
        .list_sources()
        .unwrap()
        .remove(0)
        .last_error
        .unwrap();
    let mut expected: Vec<_> = events
        .errors
        .iter()
        .take(RECENT_ERROR_LIMIT)
        .map(|event| event.notice_line())
        .collect();
    expected.push("Altri avvisi: 2".into());
    assert_eq!(persisted.lines().collect::<Vec<_>>(), expected);
}

#[test]
#[ignore = "requires a working native wgpu adapter"]
fn headless_renderer_returns_four_rgba_views() {
    use meshcatalog_core::{
        mesh::parse_mesh,
        thumbs::renderer::{MeshThumbnailRenderer, ThumbnailAxes, WgpuThumbnailRenderer},
    };
    let mesh = parse_mesh(
        "obj",
        b"v 0 0 0\nv 2 0 0\nv 0 2 0\nv 0 0 3\nf 1 2 3\nf 1 4 2\nf 1 3 4\nf 2 4 3\n",
        4,
    )
    .unwrap();
    let gpu = WgpuThumbnailRenderer::default();
    let bytes = gpu
        .render_four_angles_with_axes(&mesh, ThumbnailAxes::ZUp)
        .unwrap();
    let rotated = parse_mesh(
        "obj",
        b"v 0 0 0\nv 2 0 0\nv 0 0 -2\nv 0 3 0\nf 1 2 3\nf 1 4 2\nf 1 3 4\nf 2 4 3\n",
        4,
    )
    .unwrap();
    assert_eq!(bytes, gpu.render_four_angles(&rotated).unwrap());
    assert_ne!(bytes, gpu.render_four_angles(&mesh).unwrap());
    assert_eq!(mesh.bbox_mm(), [2., 2., 3.]);
    assert_eq!(bytes.len(), 1024 * 256 * 4);
    for frame in 0..4 {
        assert!((0..256)
            .any(|y| (frame * 256..(frame + 1) * 256).any(|x| bytes[(y * 1024 + x) * 4] > 70)));
    }
}

#[test]
fn uncovered_pack_falls_back_before_secondary_meshes_and_move_reuses_render() {
    use meshcatalog_core::{
        mesh::NormalizedMesh,
        thumbs::renderer::{MeshThumbnailRenderer, RenderError},
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Counting(AtomicUsize);
    impl MeshThumbnailRenderer for Counting {
        fn render_four_angles(&self, mesh: &NormalizedMesh) -> Result<Vec<u8>, RenderError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            MockThumbnailRenderer.render_four_angles(mesh)
        }
    }
    let fixture = Fixture::new();
    let cache = initialize_cache(&fixture.root.with_file_name("app")).unwrap();
    fixture.file("pack/a-broken.obj", &[b'x'; 128]);
    fixture.file(
        "pack/b-hero.obj",
        b"v 0 0 0\nv 12.00 0 0\nv 0 4 0\nf 1 2 3\n",
    );
    fixture.file("pack/c-small.obj", b"v 0 0 0\nv 1 0 0\nv 0 2 0\nf 1 2 3\n");
    fixture.file("single.obj", b"v 0 0 0\nv 2 0 0\nv 0 8 0\nf 1 2 3\n");
    let renderer = Counting(AtomicUsize::new(0));
    let gate = PauseGate::default();
    let scan = |events: &mut Events| {
        run_graphics_scan(
            &fixture.db,
            fixture.source,
            &OsMetadataInspector,
            &CancellationToken::new(),
            events,
            GraphicsPasses {
                cache: &cache,
                renderer: &renderer,
                gate: &gate,
            },
        )
        .unwrap()
    };
    let mut events = Events::default();
    scan(&mut events);
    let positions = |path| {
        events
            .progress
            .iter()
            .position(|event| event.pass == IndexerPass::Geometry && event.current_item == path)
            .unwrap()
    };
    assert!(positions("a-broken.obj") < positions("b-hero.obj"));
    assert!(positions("b-hero.obj") < positions("c-small.obj"));
    assert!(positions("single.obj") < positions("c-small.obj"));
    let geometry: Vec<_> = events
        .progress
        .iter()
        .filter(|e| e.pass == IndexerPass::Geometry)
        .collect();
    assert_eq!(geometry.len(), 8);
    for (i, pair) in geometry.as_chunks::<2>().0.iter().enumerate() {
        assert_eq!(pair[0].current_item, pair[1].current_item);
        assert_eq!(
            (pair[0].processed, pair[1].processed),
            (i as u64, i as u64 + 1)
        );
    }
    assert!(events
        .progress
        .iter()
        .filter(|e| e.pass != IndexerPass::Geometry)
        .all(|e| e.phase_label.contains("/3")));
    assert_eq!(renderer.0.load(Ordering::SeqCst), 3);
    let id = || {
        fixture
            .db
            .with_reader(|c| {
                Ok(c.query_row(
                    "SELECT thumb_id FROM files WHERE filename LIKE '%hero.obj'",
                    [],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .unwrap()
    };
    let previous = id();
    std::fs::rename(
        fixture.root.join("pack/b-hero.obj"),
        fixture.root.join("pack/d-hero.obj"),
    )
    .unwrap();
    scan(&mut Events::default());
    assert_eq!(previous, id());
    assert_eq!(renderer.0.load(Ordering::SeqCst), 3);
}

#[test]
fn resume_defers_metadata_drift_until_next_scan_but_reports_real_corruption() {
    use meshcatalog_core::pipeline::run_pass1;

    let fixture = Fixture::new();
    let cache = initialize_cache(&fixture.root.with_file_name("app")).unwrap();
    let obj = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    fixture.file("mesh.obj", obj);
    fixture.file("layout.lyt", br#"{"files":["old.obj"]}"#);
    fixture.file("broken.obj", b"invalid");
    let cancel = CancellationToken::new();
    run_pass1(
        &fixture.db,
        fixture.source,
        &OsMetadataInspector,
        &cancel,
        &mut Events::default(),
    )
    .unwrap();
    fixture.file("mesh.obj", &[obj.as_slice(), b"# edited\n"].concat());
    fixture.file("layout.lyt", br#"{"files":["new-name.obj"]}"#);
    let gate = PauseGate::default();
    let options = || GraphicsPasses {
        cache: &cache,
        renderer: &MockThumbnailRenderer,
        gate: &gate,
    };
    let states = |name| {
        fixture
            .db
            .with_reader(|db| {
                Ok(db.query_row(
                    "SELECT preview_state,geometry_state FROM files WHERE filename=?1",
                    [name],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )?)
            })
            .unwrap()
    };
    let mut events = Events::default();
    run_pending_passes(
        &fixture.db,
        fixture.source,
        &OsMetadataInspector,
        &cancel,
        &mut events,
        options(),
    )
    .unwrap();
    assert_eq!(states("mesh.obj").1, "pending");
    assert_eq!(states("layout.lyt").0, "pending");
    assert_eq!(states("broken.obj").1, "failed");
    assert_eq!(events.errors.len(), 1);
    run_graphics_scan(
        &fixture.db,
        fixture.source,
        &OsMetadataInspector,
        &cancel,
        &mut Events::default(),
        options(),
    )
    .unwrap();
    assert_eq!(states("mesh.obj").1, "done");
    assert_eq!(states("layout.lyt").0, "extracted");
}

#[test]
fn complete_graphics_scan_indexes_meshes_and_resumes_only_pending_rows() {
    let fixture = Fixture::new();
    let cache = initialize_cache(&fixture.root.with_file_name("app")).unwrap();
    let mesh = b"v 0 0 0\nv 2 0 0\nv 0 4 0\nf 1 2 3\n";
    fixture.file("pack/large.obj", mesh);
    fixture.file("pack/small.obj", b"v 0 0 0\nv 1 0 0\nv 0 2 0\nf 1 2 3\n");
    fixture.file("corrupt/broken.obj", b"bad");
    let gate = PauseGate::default();
    let token = CancellationToken::new();
    let renderer = MockThumbnailRenderer;
    let options = || GraphicsPasses {
        cache: &cache,
        renderer: &renderer,
        gate: &gate,
    };
    let mut events = Events::default();
    run_graphics_scan(
        &fixture.db,
        fixture.source,
        &OsMetadataInspector,
        &token,
        &mut events,
        options(),
    )
    .unwrap();
    assert!(events
        .progress
        .iter()
        .any(|event| event.pass == IndexerPass::Geometry));
    fixture.db.with_writer(|conn| {
        assert_eq!(conn.query_row("SELECT count(*) FROM files WHERE geometry_state='done' AND triangle_count=1 AND index_pass=3", [], |r| r.get::<_, i64>(0))?, 2);
        assert_eq!(conn.query_row("SELECT count(*) FROM files WHERE geometry_state='failed' AND pass3_error IS NOT NULL AND index_pass=3", [], |r| r.get::<_, i64>(0))?, 1);
        assert_eq!(conn.query_row("SELECT f.filename FROM files f JOIN models m ON f.model_id=m.id AND f.thumb_id=m.hero_thumb_id", [], |r| r.get::<_, String>(0))?, "large.obj");
        conn.execute("UPDATE files SET geometry_state='pending', index_pass=2 WHERE filename='small.obj'", [])?;
        Ok(())
    }).unwrap();
    let mut events = Events::default();
    run_pending_passes(
        &fixture.db,
        fixture.source,
        &OsMetadataInspector,
        &token,
        &mut events,
        options(),
    )
    .unwrap();
    assert!(!events
        .progress
        .iter()
        .any(|event| event.pass == IndexerPass::Inventory));
    assert_eq!(
        events
            .progress
            .iter()
            .filter(|event| event.pass == IndexerPass::Geometry && !event.current_item.is_empty())
            .map(|event| (event.current_item.as_str(), event.processed))
            .collect::<Vec<_>>(),
        [("small.obj", 0), ("small.obj", 1)]
    );
}
