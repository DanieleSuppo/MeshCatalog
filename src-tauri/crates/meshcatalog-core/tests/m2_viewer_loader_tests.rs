mod common;

use std::{
    fs,
    io::{self, Cursor, Write},
    path::Path,
};

use common::{Events, Fixture};
use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};
use meshcatalog_core::{
    error::IpcError,
    mesh::viewer_loader::{load_resident_image_bytes, load_resident_mesh_msh1},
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
    run_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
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
        ("ask.obj", 104_857_601),
        ("blocked.obj", 524_288_001),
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
    assert_eq!(details["sizeBytes"], 104_857_601);
    assert_eq!(details["reason"], "large_size");
}

#[test]
fn viewer_requires_confirmation_for_high_face_count_independently_of_file_size() {
    let f = Fixture::new();
    let mut ply = b"ply\nformat binary_little_endian 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 3000001\nproperty list uchar uchar vertex_indices\nend_header\n".to_vec();
    ply.extend(
        [0_f32, 0., 0., 1., 0., 0., 0., 1., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes),
    );
    ply.extend([3, 0, 1, 2]);
    // Degenerate faces exercise the input cap without allocating a huge MSH1 payload.
    ply.extend([3, 0, 0, 0].repeat(3_000_000));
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
        serde_json::json!({"sizeBytes": size, "triangleCount": 3_000_001, "reason": "high_triangle_count"})
    );
    assert_eq!(&load(true).unwrap()[..12], b"MSH1\x01\0\0\0\x01\0\0\0");
}
