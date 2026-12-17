mod common;

use std::{
    fs,
    io::{self, Cursor, Write},
    path::Path,
};

use common::{Events, Fixture};
use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};
use meshcatalog_core::{
    contracts::{ViewerLoadStage, ViewerProgressEvent},
    error::IpcError,
    mesh::viewer_loader::{
        load_mesh_msh1_with_progress, load_resident_image_bytes, load_resident_mesh_msh1,
        ViewerConsent,
    },
    pipeline::{run_pass1, run_scan},
    scanner::attr_guard::{
        EntryMetadata, EntryMetadataInspector, MockMetadataInspector, OsMetadataInspector,
        RawWin32AttrFlags, FILE_ATTRIBUTE_OFFLINE,
    },
};
use tokio_util::sync::CancellationToken;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

const OBJ: &[u8] = b"v 0 0 1\nv 2 0 1\nv 0 4 5\nf 1 2 3\n";

struct NoMetadataAccess;
impl EntryMetadataInspector for NoMetadataAccess {
    fn inspect(&self, path: &Path) -> io::Result<EntryMetadata> {
        panic!("unexpected filesystem access: {}", path.display());
    }
}

fn png() -> Vec<u8> {
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&[7; 12], 2, 2, ExtendedColorType::Rgb8)
        .unwrap();
    png
}

fn id(f: &Fixture, name: &str) -> i64 {
    f.db.with_reader(|db| {
        Ok(
            db.query_row("SELECT id FROM files WHERE filename=?1", [name], |row| {
                row.get(0)
            })?,
        )
    })
    .unwrap()
}

#[test]
fn resident_and_zip_meshes_have_identical_framing_and_write_no_sidecars() {
    let f = Fixture::new();
    f.file("direct.obj", OBJ);
    f.file("corrupt.obj", b"broken");
    f.file("job.gcode", b"G0");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "piece.obj",
        SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
    )
    .unwrap();
    zip.write_all(OBJ).unwrap();
    zip.start_file("photo.png", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&png()).unwrap();
    f.file("pack.zip", &zip.finish().unwrap().into_inner());
    let mut events = Events::default();
    run_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut events,
    )
    .unwrap();
    assert!(events.progress.iter().all(|e| e.phase_label.contains("/2")));
    let load =
        |name| load_resident_mesh_msh1(&f.db, id(&f, name), false, false, &OsMetadataInspector);
    let direct = load("direct.obj").unwrap();
    assert_eq!(direct, load("piece.obj").unwrap());
    assert_eq!(&direct[..12], b"MSH1\x01\0\0\0\x01\0\0\0");
    let floats = |start, end| {
        direct[start..end]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .collect::<Vec<_>>()
    };
    assert_eq!(direct.len(), 100);
    assert_eq!(floats(12, 24), [2.0, 4.0, 4.0]);
    assert_eq!(u32::from_le_bytes(direct[24..28].try_into().unwrap()), 3);
    assert_eq!(floats(28, 64), [-1., -2., -2., 1., -2., -2., -1., 2., 2.]);
    let diagonal = std::f32::consts::FRAC_1_SQRT_2;
    assert_eq!(floats(64, 100), [0., -diagonal, diagonal].repeat(3));
    assert_eq!(
        load_resident_image_bytes(&f.db, id(&f, "photo.png"), &OsMetadataInspector).unwrap(),
        png()
    );
    assert!(matches!(
        load("job.gcode"),
        Err(IpcError::UnsupportedViewerFormat)
    ));
    assert!(matches!(
        load("corrupt.obj"),
        Err(IpcError::CorruptMeshOrAsset)
    ));
    assert_eq!(fs::read_dir(&f.root).unwrap().count(), 4);
}

#[test]
fn viewer_blocks_nonresident_and_hard_limits_and_confirms_soft_limits_before_read() {
    let f = Fixture::new();
    let png = png();
    f.file("images/photo.png", &png);
    f.file("images/online.png", &png);
    f.file("online.obj", OBJ);
    for (filename, size) in [
        ("ask.obj", (1 << 30) + 1),
        ("blocked.obj", (2 << 30) + 1),
        ("images/big.png", 52_428_801),
    ] {
        fs::File::create(f.root.join(filename))
            .unwrap()
            .set_len(size)
            .unwrap();
    }
    let inspector = MockMetadataInspector::new(["images/online.png", "online.obj"].map(|rel| {
        (
            f.root.join(rel),
            RawWin32AttrFlags {
                is_symlink: false,
                file_attributes: FILE_ATTRIBUTE_OFFLINE,
                reparse_tag: None,
            },
        )
    }));
    run_pass1(
        &f.db,
        f.source,
        &inspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    let mesh = |name, confirm| {
        load_resident_mesh_msh1(&f.db, id(&f, name), true, confirm, &NoMetadataAccess)
    };
    let image = |name| load_resident_image_bytes(&f.db, id(&f, name), &NoMetadataAccess);
    let photo = id(&f, "photo.png");
    f.db.with_reader(|db| {
        let model: Option<i64> =
            db.query_row("SELECT model_id FROM files WHERE id = ?1", [photo], |row| {
                row.get(0)
            })?;
        assert_eq!(model, None);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        load_resident_image_bytes(&f.db, photo, &OsMetadataInspector).unwrap(),
        png
    );
    assert!(matches!(
        image("online.png"),
        Err(IpcError::CloudPlaceholderBlocked)
    ));
    assert!(matches!(
        image("big.png"),
        Err(IpcError::MeshTooLargeBlocked)
    ));
    assert!(matches!(
        mesh("online.obj", true),
        Err(IpcError::CloudPlaceholderBlocked)
    ));
    assert!(matches!(
        mesh("blocked.obj", true),
        Err(IpcError::MeshTooLargeBlocked)
    ));
    let IpcError::ConfirmationRequired(details) = mesh("ask.obj", false).unwrap_err() else {
        panic!("missing size confirmation");
    };
    let details: serde_json::Value = serde_json::from_str(&details).unwrap();
    assert_eq!(details["sizeBytes"], (1_u64 << 30) + 1);
    assert_eq!(details["reason"], "large_size");
}

#[test]
fn sliced_three_mf_preserves_plates_and_skips_geometry_but_not_regular_corruption() {
    use meshcatalog_core::{
        pipeline::{run_graphics_scan, GraphicsPasses, PauseGate},
        thumbs::{initialize_cache, renderer::MockThumbnailRenderer},
    };
    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for &(name, bytes) in entries {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }
    let f = Fixture::new();
    let mut plate = Vec::new();
    PngEncoder::new(&mut plate)
        .write_image(&[7; 64 * 64 * 3], 64, 64, ExtendedColorType::Rgb8)
        .unwrap();
    let named = archive(&[("Metadata/plate_1.png", &plate)]);
    let structural = archive(&[
        ("Metadata/plate_1.png", &plate),
        ("Metadata/plate_1.GCODE", b"G0"),
    ]);
    let corrupt = archive(&[
        ("3D/3dmodel.model", b"broken"),
        ("Metadata/plate_1.gcode", b"G0"),
    ]);
    let no_plate = archive(&[("Metadata/plate_1.gcode", b"G0")]);
    let scene_lys = [&b"LYCHEE"[..], &plate].concat();
    f.file("direct.Gcode.3MF", &named);
    f.file("structural.3mf", &structural);
    f.file("no_plate.gcode.3mf", &no_plate);
    f.file("scene.lys", &scene_lys);
    f.file("empty.lys", b"plain-scene");
    f.file("broken.3mf", &corrupt);
    f.file("rootless.3mf", &named);
    f.file(
        "standard.3mf",
        &archive(&[("Metadata/thumbnail.png", &plate)]),
    );
    f.file(
        "bambu.3mf",
        &archive(&[("/Auxiliaries/.thumbnails/thumbnail_3mf.png", &plate)]),
    );
    f.file(
        "pack.zip",
        &archive(&[
            ("inside/nested.3mf", &structural),
            ("inside/named.GCODE.3mf", &named),
        ]),
    );
    let cache = initialize_cache(&f.root.with_file_name("app")).unwrap();
    let mut events = Events::default();
    run_graphics_scan(
        &f.db,
        f.source,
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
    assert_eq!(events.errors.len(), 1);
    for name in [
        "direct.Gcode.3MF",
        "rootless.3mf",
        "standard.3mf",
        "bambu.3mf",
        "structural.3mf",
        "nested.3mf",
        "named.GCODE.3mf",
    ] {
        let file_id = id(&f, name);
        f.db.with_reader(|db| {
            let state: (String, Option<String>, i64, String) = db.query_row(
                "SELECT geometry_state,pass3_error,index_pass,t.origin FROM files f JOIN thumbnails t ON t.id=f.thumb_id WHERE f.id=?1",
                [file_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
            assert_eq!(state, ("not_applicable".into(), None, 3, "3mf_plate".into()));
            Ok(())
        }).unwrap();
        assert!(matches!(
            load_resident_mesh_msh1(&f.db, file_id, false, false, &OsMetadataInspector),
            Err(IpcError::UnsupportedViewerFormat)
        ));
        assert_eq!(
            load_resident_image_bytes(&f.db, file_id, &OsMetadataInspector).unwrap(),
            plate
        );
    }
    assert_eq!(
        load_resident_image_bytes(&f.db, id(&f, "scene.lys"), &OsMetadataInspector).unwrap(),
        plate
    );
    for name in ["no_plate.gcode.3mf", "empty.lys"] {
        assert!(matches!(
            load_resident_image_bytes(&f.db, id(&f, name), &OsMetadataInspector),
            Err(IpcError::UnsupportedViewerFormat)
        ));
    }
    assert!(matches!(
        load_resident_mesh_msh1(
            &f.db,
            id(&f, "broken.3mf"),
            false,
            false,
            &OsMetadataInspector
        ),
        Err(IpcError::CorruptMeshOrAsset)
    ));
    let inspector = MockMetadataInspector::new([(
        f.root.join("pack.zip"),
        RawWin32AttrFlags {
            file_attributes: FILE_ATTRIBUTE_OFFLINE,
            is_symlink: false,
            reparse_tag: None,
        },
    )]);
    for name in ["nested.3mf", "named.GCODE.3mf"] {
        assert!(matches!(
            load_resident_mesh_msh1(&f.db, id(&f, name), false, false, &inspector),
            Err(IpcError::CloudPlaceholderBlocked)
        ));
        assert!(matches!(
            load_resident_image_bytes(&f.db, id(&f, name), &inspector),
            Err(IpcError::CloudPlaceholderBlocked)
        ));
    }
}

#[test]
fn cache_validation_uses_live_mtime_when_catalog_mtime_is_null() {
    use meshcatalog_core::mesh::viewer_loader::validate_viewer_cache;
    let f = Fixture::new();
    f.file("direct.obj", OBJ);
    run_pass1(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    let file = id(&f, "direct.obj");
    f.db.with_writer(|db| {
        db.execute("UPDATE files SET mtime_unix=NULL WHERE id=?1", [file])?;
        Ok(())
    })
    .unwrap();

    let validate = || validate_viewer_cache(&f.db, file, &OsMetadataInspector).unwrap();
    let set_modified = |millis: u64| {
        fs::File::options()
            .write(true)
            .open(f.root.join("direct.obj"))
            .unwrap()
            .set_modified(
                std::time::UNIX_EPOCH
                    + std::time::Duration::from_millis(1_700_000_000_000 + millis),
            )
            .unwrap();
    };
    set_modified(100);
    let before = validate();
    set_modified(900);
    let after = validate();
    assert!(before.is_some() && after.is_some());
    assert_ne!(
        after, before,
        "live subsecond mtime still distinguishes same-size revisions"
    );

    struct NoLiveMtime {
        offline: bool,
    }
    impl EntryMetadataInspector for NoLiveMtime {
        fn inspect(&self, path: &Path) -> io::Result<EntryMetadata> {
            let mut entry = OsMetadataInspector.inspect(path)?;
            if path.ends_with("direct.obj") {
                entry.mtime_unix = None;
                entry.mtime_subsec_nanos = None;
                if self.offline {
                    entry.flags.file_attributes |= FILE_ATTRIBUTE_OFFLINE;
                }
            }
            Ok(entry)
        }
    }
    let resident = NoLiveMtime { offline: false };
    assert_eq!(validate_viewer_cache(&f.db, file, &resident).unwrap(), None);
    assert!(load_resident_mesh_msh1(&f.db, file, false, false, &resident).is_ok());
    let offline = NoLiveMtime { offline: true };
    assert!(matches!(
        validate_viewer_cache(&f.db, file, &offline),
        Err(IpcError::CloudPlaceholderBlocked)
    ));
    assert!(matches!(
        load_resident_mesh_msh1(&f.db, file, false, false, &offline),
        Err(IpcError::CloudPlaceholderBlocked)
    ));
}

#[test]
fn cache_validation_checks_live_metadata_and_zip_ancestors_without_data_reads() {
    use meshcatalog_core::mesh::viewer_loader::validate_viewer_cache;
    let f = Fixture::new();
    let pack_path = "container/pack.zip";
    f.file("direct.obj", OBJ);
    let epoch = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let set_direct_mtime = |millis| {
        fs::File::options()
            .write(true)
            .open(f.root.join("direct.obj"))
            .unwrap()
            .set_modified(epoch + std::time::Duration::from_millis(millis))
            .unwrap()
    };
    set_direct_mtime(100);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("piece.obj", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(OBJ).unwrap();
    f.file(pack_path, &zip.finish().unwrap().into_inner());
    let scan = || {
        run_scan(
            &f.db,
            f.source,
            &OsMetadataInspector,
            &CancellationToken::new(),
            &mut Events::default(),
        )
        .unwrap()
    };
    scan();
    let direct = id(&f, "direct.obj");
    let piece = id(&f, "piece.obj");
    let validate = |id| validate_viewer_cache(&f.db, id, &OsMetadataInspector);
    let direct_stamp = validate(direct).unwrap();
    let zip_stamp = validate(piece).unwrap();
    assert_eq!(validate(piece).unwrap(), zip_stamp);
    assert_ne!(zip_stamp, direct_stamp);

    struct OfflineAncestor;
    impl EntryMetadataInspector for OfflineAncestor {
        fn inspect(&self, path: &Path) -> io::Result<EntryMetadata> {
            assert_ne!(path.file_name().and_then(|x| x.to_str()), Some("pack.zip"));
            let mut m = OsMetadataInspector.inspect(path)?;
            if path.ends_with("container") {
                m.flags.file_attributes |= FILE_ATTRIBUTE_OFFLINE;
            }
            Ok(m)
        }
    }
    let check = |id, inspector: &NoMetadataAccess| validate_viewer_cache(&f.db, id, inspector);
    assert!(matches!(
        validate_viewer_cache(&f.db, piece, &OfflineAncestor),
        Err(IpcError::CloudPlaceholderBlocked)
    ));
    assert!(matches!(
        check(0, &NoMetadataAccess),
        Err(IpcError::FileNotFound)
    ));
    assert!(matches!(
        check(i64::MAX, &NoMetadataAccess),
        Err(IpcError::FileNotFound)
    ));

    set_direct_mtime(800);
    assert_ne!(
        validate(direct).unwrap(),
        direct_stamp,
        "subsecond mtime changes also invalidate RAM"
    );
    let edited = [OBJ, b"# edited"].concat();
    f.file("direct.obj", &edited);
    assert!(matches!(
        validate(direct),
        Err(IpcError::CorruptMeshOrAsset)
    ));
    let pack = f.root.join(pack_path);
    let time = fs::metadata(&pack).unwrap().modified().unwrap();
    fs::File::options()
        .write(true)
        .open(pack)
        .unwrap()
        .set_modified(time + std::time::Duration::from_secs(4))
        .unwrap();
    assert!(matches!(validate(piece), Err(IpcError::CorruptMeshOrAsset)));
    scan();
    assert_ne!(validate(direct).unwrap(), direct_stamp);
    assert_ne!(validate(id(&f, "piece.obj")).unwrap(), zip_stamp);

    // Invalid ZIP bytes verify that a validated hit never reads or parses the archive.
    let metadata = OsMetadataInspector
        .inspect(&f.root.join(pack_path))
        .unwrap();
    f.file(pack_path, &vec![0; metadata.size_bytes as usize]);
    fs::File::options()
        .write(true)
        .open(f.root.join(pack_path))
        .unwrap()
        .set_modified(time + std::time::Duration::from_secs(4))
        .unwrap();
    assert!(validate(id(&f, "piece.obj")).is_ok());
    f.db.with_writer(|db| {
        db.execute(
            "UPDATE files SET storage_state='cloud_placeholder' WHERE filename='pack.zip'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        check(id(&f, "piece.obj"), &NoMetadataAccess),
        Err(IpcError::CloudPlaceholderBlocked)
    ));
}

#[test]
fn viewer_requires_confirmation_for_high_face_count_independently_of_file_size() {
    let f = Fixture::new();
    let mut ply = b"ply\nformat binary_little_endian 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 15000001\nproperty list uchar uchar vertex_indices\nend_header\n".to_vec();
    ply.extend(
        [0_f32, 0., 0., 1., 0., 0., 0., 1., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes),
    );
    ply.extend([3, 0, 1, 2]);
    // Degenerate faces exercise the input cap without allocating a huge MSH1 payload.
    for _ in 0..15_000_000 {
        ply.extend([3, 0, 0, 0]);
    }
    let size = ply.len();
    f.file("heavy.ply", &ply);
    drop(ply);
    run_pass1(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    let file = id(&f, "heavy.ply");
    let load = |confirm| load_resident_mesh_msh1(&f.db, file, false, confirm, &OsMetadataInspector);
    let IpcError::ConfirmationRequired(details) = load(false).unwrap_err() else {
        panic!("missing triangle confirmation");
    };
    let details: serde_json::Value = serde_json::from_str(&details).unwrap();
    assert_eq!(
        details,
        serde_json::json!({"sizeBytes": size, "triangleCount": 15_000_001, "reason": "large_size"})
    );
    assert_eq!(&load(true).unwrap()[..12], b"MSH1\x01\0\0\0\x01\0\0\0");
}

#[test]
fn viewer_reports_monotonic_progress_for_heavy_binary_stl_and_requires_confirmation_first() {
    use std::sync::{Arc, Mutex};

    let f = Fixture::new();
    let count = 66_000_u32;
    let mut stl = Vec::with_capacity(84 + count as usize * 50);
    stl.extend_from_slice(&[b' '; 80]);
    stl.extend_from_slice(&count.to_le_bytes());
    let mut facet = [0u8; 50];
    // One non-degenerate triangle; remaining zero-area facets exercise push() without giant buffers.
    facet[24..28].copy_from_slice(&1.0f32.to_le_bytes());
    facet[40..44].copy_from_slice(&1.0f32.to_le_bytes());
    stl.extend_from_slice(&facet);
    let empty_facet = [0u8; 50];
    for _ in 1..count {
        stl.extend_from_slice(&empty_facet);
    }
    f.file("dense.stl", &stl);
    drop(stl);
    run_pass1(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    let file = id(&f, "dense.stl");
    let events = Arc::new(Mutex::new(Vec::<ViewerProgressEvent>::new()));
    let sink = Arc::clone(&events);
    let bytes = load_mesh_msh1_with_progress(
        &f.db,
        file,
        ViewerConsent::default(),
        false,
        &OsMetadataInspector,
        None,
        &CancellationToken::new(),
        move |event| sink.lock().unwrap().push(event),
    )
    .unwrap();
    assert_eq!(&bytes[..12], b"MSH1\x01\0\0\0\x01\0\0\0");
    let captured = events.lock().unwrap();
    assert!(!captured.is_empty());
    assert!(captured.iter().all(|e| e.file_id == file));
    assert!(captured.windows(2).all(|w| w[0].percent <= w[1].percent));
    assert!(captured.iter().any(|e| e.stage == ViewerLoadStage::Read));
    assert!(captured
        .iter()
        .any(|e| e.stage == ViewerLoadStage::Parse && e.total_triangles == Some(u64::from(count))));
    assert_eq!(captured.last().unwrap().stage, ViewerLoadStage::Prepare);
}
