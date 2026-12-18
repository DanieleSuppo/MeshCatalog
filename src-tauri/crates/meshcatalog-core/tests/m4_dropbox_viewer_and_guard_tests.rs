mod common;
#[path = "common/dropbox.rs"]
mod mock;

use std::{
    io::{self, Cursor, Write},
    path::Path,
    sync::{Arc, Mutex},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

use common::{Events, Fixture};
use meshcatalog_core::{
    config::{ConfigStore, IndexerSettings},
    contracts::{FolderOriginKind, SearchItemDto, SearchQuery, SourceFilter, SourceKind, ViewMode},
    dropbox::{account::DropboxConnector, secret_store::InMemorySecretStore, DropboxSession},
    dropbox::{DropboxEntry, DropboxListPage, DropboxPath, RemoteRangeReader},
    error::IpcError,
    mesh::viewer_loader::{load_image_bytes, load_mesh_msh1, validate_viewer_cache, ViewerConsent},
    pipeline::{run_dropbox_pass1, run_pass1, run_pending_taxonomy, PauseGate},
    scanner::attr_guard::{EntryMetadata, EntryMetadataInspector},
    scanner::attr_guard::{MockMetadataInspector, RawWin32AttrFlags, FILE_ATTRIBUTE_OFFLINE},
};
use mock::{Call, MockDropboxClient};
use tokio_util::sync::CancellationToken;

const OBJ: &[u8] = b"v 0 0 1\nv 2 0 1\nv 0 4 5\nf 1 2 3\n";

fn assert_prompt(result: Result<Vec<u8>, IpcError>, size: u64, reason: &str) {
    let Err(IpcError::ConfirmationRequired(details)) = result else {
        panic!("expected {reason}, got {result:?}");
    };
    let json: serde_json::Value = serde_json::from_str(&details).unwrap();
    assert_eq!(json["sizeBytes"], size);
    assert_eq!(json["reason"], reason);
}

const GIB: u64 = 1 << 30;

#[test]
fn explicit_mesh_load_downloads_200_mib_without_remote_consent() {
    let f = Fixture::new();
    let (connector, client, source) = connect(&f);
    let size = 200 * 1024 * 1024;
    let id = asset(&f, source, "large.ply", size, "dropbox_remote", None);
    let mut ply = b"ply\nformat binary_little_endian 1.0\nelement vertex 3\nproperty uchar x\nproperty uchar y\nproperty uchar z\nelement face 1\nproperty list uchar uchar vertex_indices\nend_header\n".to_vec();
    ply.extend([0, 0, 0, 2, 0, 0, 0, 4, 0, 3, 0, 1, 2]);
    ply.resize(size as usize, 0);
    client
        .downloads
        .lock()
        .unwrap()
        .insert("rev:r1".into(), ply);
    let bytes = load_mesh_msh1(
        &f.db,
        id,
        ViewerConsent::default(),
        false,
        &NoFilesystem,
        Some(&connector),
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!(&bytes[..12], b"MSH1\x01\0\0\0\x01\0\0\0");
    assert_eq!(
        *client.calls.lock().unwrap(),
        [Call::Download("rev:r1".into())]
    );
}

#[test]
fn mesh_load_is_independent_of_background_setting_and_respects_size_bounds() {
    let f = Fixture::new();
    let (connector, client, source) = connect(&f);
    let mesh = asset(
        &f,
        source,
        "loose.obj",
        OBJ.len() as u64,
        "dropbox_remote",
        None,
    );
    let direct = asset(&f, source, "direct.obj", GIB, "dropbox_remote", None);
    let big = asset(&f, source, "ask.obj", GIB + 1, "dropbox_remote", None);
    let max = asset(&f, source, "max.obj", 2 * GIB, "dropbox_remote", None);
    let huge = asset(&f, source, "huge.obj", 2 * GIB + 1, "dropbox_remote", None);
    let sliced = asset(&f, source, "sliced.gcode.3mf", 1, "dropbox_remote", None);
    let oversized_png = asset(&f, source, "huge.png", 52_428_801, "dropbox_remote", None);
    let parent = asset(
        &f,
        f.source,
        "placeholder.zip",
        100,
        "cloud_placeholder",
        None,
    );
    let entry = asset(
        &f,
        f.source,
        "placeholder.obj",
        1,
        "zip_entry",
        Some(parent),
    );
    let cancel = CancellationToken::new();
    let load = |id, remote: bool, large| {
        load_mesh_msh1(
            &f.db,
            id,
            remote.into(),
            large,
            &NoFilesystem,
            Some(&connector),
            &cancel,
        )
    };
    client
        .downloads
        .lock()
        .unwrap()
        .insert("rev:r1".into(), OBJ.to_vec());
    let config_dir = tempfile::tempdir().unwrap();
    let config = ConfigStore::new(&config_dir.path().canonicalize().unwrap());
    for enabled in [true, false] {
        config
            .save(IndexerSettings {
                render_cloud_stl_in_ram: enabled,
            })
            .unwrap();
        assert_eq!(
            &load(mesh, false, false).unwrap()[..12],
            b"MSH1\x01\0\0\0\x01\0\0\0"
        );
    }
    assert_prompt(load(big, false, false), GIB + 1, "large_size");
    assert_prompt(load(max, false, false), 2 * GIB, "large_size");
    assert_prompt(
        load_mesh_msh1(
            &f.db,
            max,
            ViewerConsent {
                allow_remote_fetch: false,
                expected_size_bytes: Some(GIB + 1),
            },
            true,
            &NoFilesystem,
            Some(&connector),
            &cancel,
        ),
        2 * GIB,
        "large_size",
    );
    assert_prompt(load(huge, false, false), 2 * GIB + 1, "large_size");
    assert!(matches!(
        load(sliced, false, false),
        Err(IpcError::UnsupportedViewerFormat)
    ));
    assert!(matches!(
        load(entry, true, true),
        Err(IpcError::CloudPlaceholderBlocked)
    ));
    let image = |consent: bool| {
        load_image_bytes(
            &f.db,
            oversized_png,
            consent.into(),
            &NoFilesystem,
            Some(&connector),
            &cancel,
        )
    };
    assert_prompt(image(false), 52_428_801, "remote_fetch");
    assert!(matches!(
        validate_viewer_cache(&f.db, entry, &NoFilesystem),
        Err(IpcError::CloudPlaceholderBlocked)
    ));
    assert_eq!(client.calls.lock().unwrap().len(), 2);
    client.calls.lock().unwrap().clear();
    // The tiny mock body fails the revision's size check after download starts.
    for (id, confirm) in [(direct, false), (big, true), (max, true), (huge, true)] {
        assert!(matches!(
            load(id, false, confirm),
            Err(IpcError::CorruptMeshOrAsset)
        ));
    }
    assert!(matches!(image(true), Err(IpcError::CorruptMeshOrAsset)));
    assert_eq!(client.calls.lock().unwrap().len(), 5);
    cancel.cancel();
    assert!(load(mesh, false, false).is_err());
    assert_eq!(client.calls.lock().unwrap().len(), 5);
    assert_eq!(std::fs::read_dir(&f.root).unwrap().count(), 0);
}

#[test]
fn exact_remote_length_does_not_replace_a_catalogued_content_hash() {
    use sha2::{Digest, Sha256};
    let f = Fixture::new();
    let (connector, client, source) = connect(&f);
    let id = asset(
        &f,
        source,
        "hashed.obj",
        OBJ.len() as u64,
        "dropbox_remote",
        None,
    );
    let hash = format!("{:x}", Sha256::digest(Sha256::digest(OBJ)));
    f.db.with_writer(|conn| {
        conn.execute(
            "UPDATE files SET content_hash=?2 WHERE id=?1",
            rusqlite::params![id, hash],
        )?;
        Ok(())
    })
    .unwrap();
    let load = || {
        load_mesh_msh1(
            &f.db,
            id,
            ViewerConsent::default(),
            false,
            &NoFilesystem,
            Some(&connector),
            &CancellationToken::new(),
        )
    };
    let mut changed = OBJ.to_vec();
    changed[2] = b'1';
    client
        .downloads
        .lock()
        .unwrap()
        .insert("rev:r1".into(), changed);
    assert!(matches!(load(), Err(IpcError::CorruptMeshOrAsset)));
    client
        .downloads
        .lock()
        .unwrap()
        .insert("rev:r1".into(), OBJ.to_vec());
    assert!(load().is_ok());
}

struct NoFilesystem;
impl EntryMetadataInspector for NoFilesystem {
    fn inspect(&self, path: &Path) -> io::Result<EntryMetadata> {
        panic!("unexpected filesystem access: {}", path.display());
    }
}

#[test]
fn browsing_uses_source_kind_and_recursive_origin_separate_from_placeholder_flag() {
    let f = Fixture::new();
    let (connector, client, source) = connect(&f);
    f.file("Plain/Dragon.obj", OBJ);
    f.file("Cached/Wizard.obj", OBJ);
    f.file("Cached/Dragon.obj", OBJ);
    let inspector = MockMetadataInspector::new([(
        f.root.join("Cached/Dragon.obj"),
        RawWin32AttrFlags {
            is_symlink: false,
            file_attributes: FILE_ATTRIBUTE_OFFLINE,
            reparse_tag: None,
        },
    )]);
    let cancel = CancellationToken::new();
    run_pass1(&f.db, f.source, &inspector, &cancel, &mut Events::default()).unwrap();
    let path = |name: &str| DropboxPath {
        name: name.into(),
        path_display: format!("/Remote/{name}"),
        path_normalized: format!("/remote/{}", name.to_lowercase()),
    };
    client.pages.lock().unwrap().push_back(Ok(DropboxListPage {
        entries: vec![DropboxEntry::File {
            path: path("Dragon.obj"),
            size_bytes: OBJ.len() as u64,
            content_hash: Some("hash".into()),
            rev: "r1".into(),
            modified_at_unix: None,
        }],
        cursor: "cursor".into(),
        has_more: false,
    }));
    run_dropbox_pass1(
        &f.db,
        source,
        &connector,
        &cancel,
        &PauseGate::default(),
        &mut Events::default(),
    )
    .unwrap();
    client.calls.lock().unwrap().clear();
    let parked = f.root.with_file_name("unavailable-local-source");
    std::fs::rename(&f.root, &parked).unwrap();
    f.db.with_writer(|c| {
        Ok(c.execute_batch(
            "UPDATE models SET taxonomy_version=3;
        UPDATE files SET search_version=0; DELETE FROM models_fts; DELETE FROM files_fts;",
        )?)
    })
    .unwrap();
    for (id, count) in [(f.source, 2), (source, 1)] {
        assert_eq!(
            run_pending_taxonomy(
                &f.db,
                id,
                &cancel,
                &PauseGate::default(),
                &mut Events::default()
            )
            .unwrap(),
            count
        );
    }
    assert!(!f.root.exists());
    assert_eq!(
        std::fs::read(parked.join("Cached/Dragon.obj")).unwrap(),
        OBJ
    );
    let mut query = SearchQuery {
        text: String::new(),
        view_mode: ViewMode::Models,
        source_filter: SourceFilter::All,
        source_id: None,
        folder_id: None,
        facets: Default::default(),
        limit: 32,
        offset: 0,
    };
    let root = f.db.search_catalog(&query).unwrap();
    let folder = |id| {
        root.subfolders
            .iter()
            .find(|folder| folder.source_id == id)
            .unwrap()
    };
    assert_eq!(folder(f.source).origin_kind, FolderOriginKind::Mixed);
    assert!(folder(f.source).has_cloud_placeholder);
    assert_eq!(folder(source).origin_kind, FolderOriginKind::Cloud);
    assert!(!folder(source).has_cloud_placeholder);
    query.folder_id = Some(folder(f.source).id);
    let children = f.db.search_catalog(&query).unwrap();
    let plain = children
        .subfolders
        .iter()
        .find(|folder| folder.name == "Plain")
        .unwrap();
    assert_eq!(plain.origin_kind, FolderOriginKind::Local);
    assert!(!plain.has_cloud_placeholder);
    query.folder_id = None;
    query.text = "dragon".into();
    for (filter, expected_sources, expected_count) in [
        (SourceFilter::All, vec![f.source, source], 3),
        (SourceFilter::Local, vec![f.source], 2),
        (SourceFilter::Dropbox, vec![source], 1),
    ] {
        query.source_filter = filter;
        let mut roots: Vec<_> =
            f.db.get_folder_tree(filter)
                .unwrap()
                .iter()
                .map(|root| root.source_id)
                .collect();
        roots.sort_unstable();
        assert_eq!(roots, expected_sources);
        let found = f.db.search_catalog(&query).unwrap();
        assert_eq!(found.items.len(), expected_count);
        for item in found.items {
            let SearchItemDto::Model(card) = item else {
                panic!("expected model")
            };
            assert!(roots.contains(&card.source_id));
            let kind = if card.source_id == source {
                SourceKind::Dropbox
            } else {
                SourceKind::LocalDir
            };
            assert_eq!(card.source_kind, kind);
            let detail = f.db.get_model_detail(card.id).unwrap();
            assert_eq!(detail.source_kind, kind);
            assert_eq!(card.has_cloud_placeholder, detail.has_cloud_placeholder);
            if kind == SourceKind::Dropbox {
                assert!(!card.has_cloud_placeholder);
            }
        }
    }
    assert!(client.calls.lock().unwrap().is_empty());
}

struct Range {
    bytes: Vec<u8>,
    reads: Arc<Mutex<Vec<(u64, u64)>>>,
    cancel_during_read: Option<CancellationToken>,
}
impl RemoteRangeReader for Range {
    fn content_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_range(&self, start: u64, end: u64) -> Result<Vec<u8>, IpcError> {
        self.reads.lock().unwrap().push((start, end));
        if let Some(cancel) = &self.cancel_during_read {
            cancel.cancel();
        }
        Ok(self.bytes[start as usize..=end as usize].to_vec())
    }
}

fn png(width: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(width, 1)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn viewer_extracts_only_the_requested_zip_member_and_rejects_a_cancelled_result() {
    let f = Fixture::new();
    let (connector, client, source) = connect(&f);
    let photo = png(80);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("part.obj", OBJ),
        ("photo.png", photo.as_slice()),
        ("padding", &[0; 8192]),
    ] {
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(data).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let parent = asset(
        &f,
        source,
        "Pack.zip",
        bytes.len() as u64,
        "dropbox_remote",
        None,
    );
    let add_member = |zip: &mut ZipArchive<_>, name| {
        let member = zip.by_name(name).unwrap();
        let id = asset(&f, source, name, member.size(), "zip_entry", Some(parent));
        f.db.with_writer(|conn| {
            conn.execute(
                "UPDATE files SET zip_entry_offset=?2,zip_entry_csize=?3 WHERE id=?1",
                rusqlite::params![
                    id,
                    member.header_start() as i64,
                    member.compressed_size() as i64
                ],
            )?;
            Ok(())
        })
        .unwrap();
        id
    };
    let mesh = add_member(&mut zip, "part.obj");
    let image = add_member(&mut zip, "photo.png");
    let reads = Arc::new(Mutex::new(Vec::new()));
    let cancel = CancellationToken::new();
    let register = |cancel_during_read| {
        client.ranges.lock().unwrap().insert(
            "/Remote/Pack.zip".into(),
            Box::new(Range {
                bytes: bytes.clone(),
                reads: reads.clone(),
                cancel_during_read,
            }),
        );
    };
    let load_mesh = |cancel: &CancellationToken| {
        load_mesh_msh1(
            &f.db,
            mesh,
            ViewerConsent::default(),
            false,
            &NoFilesystem,
            Some(&connector),
            cancel,
        )
    };
    let load_image = |allow: bool| {
        load_image_bytes(
            &f.db,
            image,
            allow.into(),
            &NoFilesystem,
            Some(&connector),
            &cancel,
        )
    };
    assert_prompt(load_image(false), photo.len() as u64, "remote_fetch");
    let stale = || ViewerConsent {
        allow_remote_fetch: true,
        expected_size_bytes: Some(1),
    };
    assert_prompt(
        load_image_bytes(
            &f.db,
            image,
            stale(),
            &NoFilesystem,
            Some(&connector),
            &cancel,
        ),
        photo.len() as u64,
        "remote_fetch",
    );
    assert!(client.calls.lock().unwrap().is_empty());
    register(None);
    assert_eq!(&load_mesh(&cancel).unwrap()[..4], b"MSH1");
    register(None);
    assert_eq!(load_image(true).unwrap(), photo);
    assert_eq!(reads.lock().unwrap().len(), 2);
    assert!(reads
        .lock()
        .unwrap()
        .iter()
        .all(|(start, end)| end - start < 1024));
    let mesh_cancel = CancellationToken::new();
    register(Some(mesh_cancel.clone()));
    assert!(load_mesh(&mesh_cancel).is_err());
    assert!(mesh_cancel.is_cancelled());
    register(Some(cancel.clone()));
    assert!(load_image(true).is_err());
    assert!(cancel.is_cancelled());
    assert_eq!(reads.lock().unwrap().len(), 4);
    assert_eq!(std::fs::read_dir(&f.root).unwrap().count(), 0);
}

#[test]
fn loose_three_mf_reads_geometry_or_plate_without_reading_unrelated_asset() {
    use image::ImageFormat::{Jpeg, Png, WebP};
    for (path, format) in [
        ("Metadata/plate_1.png", Png),
        ("Metadata/thumbnail.png", Png),
        ("/Auxiliaries/.thumbnails/thumbnail_3mf.png", WebP),
        ("Metadata/thumbnail.jpg", Jpeg),
    ] {
        check_loose_three_mf(path, format);
    }
}

fn check_loose_three_mf(path: &str, format: image::ImageFormat) {
    let f = Fixture::new();
    let (connector, client, source) = connect(&f);
    let mut image = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(80, 1)
        .write_to(&mut image, format)
        .unwrap();
    let photo = image.into_inner();
    let geometry =
        br#"<model unit="millimeter"><resources><object id="1" type="model"><mesh><vertices>
      <vertex x="0" y="0" z="0"/><vertex x="2" y="0" z="0"/><vertex x="0" y="4" z="0"/>
      </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources>
      <build><item objectid="1"/></build></model>"#;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("3D/3dmodel.model", geometry.as_slice()),
        ("padding", &[0; 128 * 1024]),
        (path, photo.as_slice()),
    ] {
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(data).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let model = asset(
        &f,
        source,
        "Part.3mf",
        bytes.len() as u64,
        "dropbox_remote",
        None,
    );
    let sliced = asset(
        &f,
        source,
        "Part.gcode.3mf",
        bytes.len() as u64,
        "dropbox_remote",
        None,
    );
    let reads = Arc::new(Mutex::new(Vec::new()));
    for (path, file) in [
        ("/Remote/Part.3mf", model),
        ("/Remote/Part.gcode.3mf", sliced),
    ] {
        client.ranges.lock().unwrap().insert(
            path.into(),
            Box::new(Range {
                bytes: bytes.clone(),
                reads: reads.clone(),
                cancel_during_read: None,
            }),
        );
        let cancel = CancellationToken::new();
        let result = if file == model {
            load_mesh_msh1(
                &f.db,
                file,
                ViewerConsent::default(),
                false,
                &NoFilesystem,
                Some(&connector),
                &cancel,
            )
        } else {
            load_image_bytes(
                &f.db,
                file,
                true.into(),
                &NoFilesystem,
                Some(&connector),
                &cancel,
            )
        }
        .unwrap();
        if file == model {
            assert_eq!(&result[..12], b"MSH1\x01\0\0\0\x01\0\0\0");
        } else {
            assert_eq!(result, photo);
        }
        let len = reads
            .lock()
            .unwrap()
            .iter()
            .map(|(start, end)| end - start + 1)
            .sum::<u64>();
        assert!(len < bytes.len() as u64);
        reads.lock().unwrap().clear();
    }
    assert_eq!(
        *client.calls.lock().unwrap(),
        [
            Call::Link("/Remote/Part.3mf".into()),
            Call::Link("/Remote/Part.gcode.3mf".into())
        ]
    );
}

#[test]
fn known_remote_triangles_gate_the_transfer_once_without_the_old_cap() {
    let f = Fixture::new();
    let (connector, client, source) = connect(&f);
    let size = OBJ.len() as u64;
    client
        .downloads
        .lock()
        .unwrap()
        .insert("rev:r1".into(), OBJ.to_vec());
    for count in [15_000_000, 15_000_001, 25_000_001] {
        let id = asset(
            &f,
            source,
            &format!("{count}.obj"),
            size,
            "dropbox_remote",
            None,
        );
        f.db.with_writer(|conn| {
            conn.execute(
                "UPDATE files SET triangle_count=?2 WHERE id=?1",
                rusqlite::params![id, count],
            )?;
            Ok(())
        })
        .unwrap();
        let load = |confirm| {
            load_mesh_msh1(
                &f.db,
                id,
                ViewerConsent::default(),
                confirm,
                &NoFilesystem,
                Some(&connector),
                &CancellationToken::new(),
            )
        };
        let before = client.calls.lock().unwrap().len();
        let bytes = if count == 15_000_000 {
            load(false).unwrap()
        } else {
            let IpcError::ConfirmationRequired(details) = load(false).unwrap_err() else {
                panic!("expected triangle consent");
            };
            let details: serde_json::Value = serde_json::from_str(&details).unwrap();
            assert_eq!(details["sizeBytes"], size);
            assert_eq!(details["triangleCount"], count);
            assert_eq!(details["reason"], "large_size");
            assert_eq!(client.calls.lock().unwrap().len(), before);
            load(true).unwrap()
        };
        assert_eq!(&bytes[..4], b"MSH1");
        assert_eq!(client.calls.lock().unwrap().len(), before + 1);
    }
}

#[test]
fn loose_remote_image_accepts_width_above_old_cap_after_consent() {
    let f = Fixture::new();
    let (connector, client, source) = connect(&f);
    let too_wide = png(8193);
    let id = asset(
        &f,
        source,
        "large.png",
        too_wide.len() as u64,
        "dropbox_remote",
        None,
    );
    client
        .downloads
        .lock()
        .unwrap()
        .insert("rev:r1".into(), too_wide.clone());
    assert_eq!(
        load_image_bytes(
            &f.db,
            id,
            true.into(),
            &NoFilesystem,
            Some(&connector),
            &CancellationToken::new()
        )
        .unwrap(),
        too_wide
    );
}

fn connect(f: &Fixture) -> (DropboxConnector, Arc<MockDropboxClient>, i64) {
    let client = Arc::new(MockDropboxClient::default());
    let connector = DropboxConnector::new(client.clone(), Arc::new(InMemorySecretStore::default()));
    connector
        .save_authorization(
            &f.db,
            &DropboxSession {
                account_id: "account".into(),
                account_email: "account@example.test".into(),
                access_token: "access".into(),
                refresh_token: "refresh".into(),
                expires_at_unix: u64::MAX,
            },
        )
        .unwrap();
    let source = connector.add_source(&f.db, "/Remote", None).unwrap();
    (connector, client, source)
}

fn asset(
    f: &Fixture,
    source: i64,
    name: &str,
    size: u64,
    storage: &str,
    parent: Option<i64>,
) -> i64 {
    let (_, ext) = name.rsplit_once('.').unwrap();
    let size = i64::try_from(size).unwrap();
    let uri = format!("dropbox:///Remote/{name}");
    f.db.with_writer(|conn| {
        conn.execute("INSERT INTO models(source_id,container_kind,canonical_uri,display_title,raw_name,updated_at) VALUES(?1,'single_file',?2,?3,?3,0)", rusqlite::params![source,uri,name])?;
        let model = conn.last_insert_rowid();
        conn.execute("INSERT INTO files(source_id,uri,rel_path,filename,ext,size_bytes,storage_state,parent_archive_id,content_hash,dropbox_rev,zip_entry_offset,zip_entry_csize,zip_entry_method,model_id)
          VALUES(?1,?2,?3,?3,?4,?5,?6,?7,'hash','r1',CASE WHEN ?7 IS NOT NULL THEN 0 END,CASE WHEN ?7 IS NOT NULL THEN ?5 END,CASE WHEN ?7 IS NOT NULL THEN 0 END,?8)",
          rusqlite::params![source,uri,name,ext,size,storage,parent,model])?;
        Ok(conn.last_insert_rowid())
    }).unwrap()
}

#[test]
fn remote_stamp_is_offline_and_binds_entries_to_their_parent_revision() {
    let f = Fixture::new();
    let (_, client, source) = connect(&f);
    let loose = asset(&f, source, "loose.obj", 10, "dropbox_remote", None);
    let zip = asset(&f, source, "remote.zip", 100, "dropbox_remote", None);
    let entry = asset(&f, source, "entry.obj", 10, "zip_entry", Some(zip));
    let stamp = |id| {
        validate_viewer_cache(&f.db, id, &NoFilesystem)
            .unwrap()
            .unwrap()
    };
    let before = stamp(entry);
    assert_eq!(stamp(entry), before);
    assert_ne!(stamp(loose), before);
    f.db.with_writer(|conn| {
        conn.execute("UPDATE files SET dropbox_rev='r2' WHERE id=?1", [zip])?;
        Ok(())
    })
    .unwrap();
    assert_ne!(stamp(entry), before);
    assert!(client.calls.lock().unwrap().is_empty());
}
