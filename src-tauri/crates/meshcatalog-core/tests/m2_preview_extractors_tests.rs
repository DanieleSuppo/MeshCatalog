mod common;

use std::{
    fs,
    io::{Cursor, Write},
};

use common::{Events, Fixture};
use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};
use meshcatalog_core::{
    contracts::{
        SearchItemDto, SearchQuery, SourceFilter, StorageState, ThumbnailOrigin, ViewMode,
    },
    pipeline::run_scan_with_previews,
    scanner::attr_guard::{MockMetadataInspector, RawWin32AttrFlags, FILE_ATTRIBUTE_OFFLINE},
    thumbs::initialize_cache,
};
use tokio_util::sync::CancellationToken;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

#[test]
fn resident_pass2_checks_bytes_before_opening_over_budget_files() {
    use meshcatalog_core::{
        pipeline::{run_pending_passes, GraphicsPasses, PauseGate},
        scanner::attr_guard::{EntryMetadata, EntryMetadataInspector, OsMetadataInspector},
        thumbs::renderer::MockThumbnailRenderer,
    };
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
    f.db.with_writer(|c| {
        c.execute("INSERT INTO models(id,source_id,container_kind,canonical_uri,display_title,raw_name,updated_at) VALUES(90,?1,'folder_pack','fixture://test','Pack','Pack',0)",[f.source])?;
        for (ext,limit) in [("png",50i64<<20),("lys",32i64<<20),("lyt",32i64<<20)] {
            for (i,size) in [limit-1,limit,limit+1].into_iter().enumerate() {
                let name=format!("edge-{i}.{ext}");
                f.file(&name,b"small stand-in; intentional metadata drift");
                c.execute("INSERT INTO files(model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,preview_state,geometry_state)
                    SELECT 90,id,root_uri || '/' || ?2,?2,?2,?3,'local_resident',?4,'pending','not_applicable' FROM sources WHERE id=?1",rusqlite::params![f.source,name,ext,size])?;
            }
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
    let inspected = guard.0.into_inner();
    assert_eq!(
        inspected.into_iter().collect::<Vec<_>>(),
        [
            "edge-0.lys",
            "edge-0.lyt",
            "edge-0.png",
            "edge-1.lys",
            "edge-1.lyt",
            "edge-1.png"
        ]
    );
}

fn png(color: u8, width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(
            &vec![color; (width * height * 3) as usize],
            width,
            height,
            ExtendedColorType::Rgb8,
        )
        .unwrap();
    bytes
}

fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn lychee_fallbacks_and_jpeg_webp_are_indexed_and_orphan_pruning_never_recycles_ids() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use image::codecs::{jpeg::JpegEncoder, webp::WebPEncoder};
    use meshcatalog_core::{
        scanner::attr_guard::OsMetadataInspector, thumbs::read_cached_thumbnail,
    };

    let fixture = Fixture::new();
    let cache = initialize_cache(&fixture.root.with_file_name("app")).unwrap();
    let embedded = png(127, 64, 64);
    fixture.file(
        "photos/base64.lys",
        format!(r#"{{"preview":"{}"}}"#, STANDARD.encode(&embedded)).as_bytes(),
    );
    fixture.file(
        "photos/chunk.lys",
        &[b"header".as_slice(), &embedded, b"tail"].concat(),
    );
    let mut jpeg = Vec::new();
    JpegEncoder::new(&mut jpeg)
        .encode(&[28; 64 * 64 * 3], 64, 64, ExtendedColorType::Rgb8)
        .unwrap();
    fixture.file("images/one.jpg", &jpeg);
    fixture.file("images/two.jpeg", &jpeg);
    let mut webp = Vec::new();
    WebPEncoder::new_lossless(&mut webp)
        .encode(&[42; 64 * 64 * 3], 64, 64, ExtendedColorType::Rgb8)
        .unwrap();
    fixture.file("images/three.webp", &webp);
    let scan = || {
        run_scan_with_previews(
            &fixture.db,
            fixture.source,
            &cache,
            &OsMetadataInspector,
            &CancellationToken::new(),
            &mut Events::default(),
        )
        .unwrap()
    };
    scan();
    let lookup = |filename: &str| {
        fixture.db.with_reader(|conn| Ok(conn.query_row("SELECT f.thumb_id,t.rel_webp_path FROM files f JOIN thumbnails t ON t.id=f.thumb_id WHERE f.filename=?1", [filename], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?)).unwrap()
    };
    assert_eq!(lookup("base64.lys"), lookup("chunk.lys"));
    assert_eq!(lookup("one.jpg"), lookup("two.jpeg"));
    let (old, relative) = lookup("three.webp");
    fs::remove_file(fixture.root.join("images/three.webp")).unwrap();
    scan();
    assert!(!cache.join(relative).exists());
    assert!(read_cached_thumbnail(
        &fixture.db,
        &cache,
        old.to_string().parse().unwrap(),
        &OsMetadataInspector
    )
    .is_err());
    fixture.file("images/three.webp", &webp);
    scan();
    assert!(lookup("three.webp").0 > old);
}

#[test]
fn online_only_zip_exposes_parent_storage_for_entries_still_in_the_catalog() {
    use meshcatalog_core::{pipeline::run_pass1, scanner::attr_guard::OsMetadataInspector};

    let fixture = Fixture::new();
    let cache = initialize_cache(&fixture.root.with_file_name("app")).unwrap();
    fixture.file("pack.zip", &archive(&[("piece.png", &png(92, 64, 64))]));
    let cancel = CancellationToken::new();
    run_scan_with_previews(
        &fixture.db,
        fixture.source,
        &cache,
        &OsMetadataInspector,
        &cancel,
        &mut Events::default(),
    )
    .unwrap();
    let item = || {
        let page = fixture
            .db
            .search_catalog(&SearchQuery {
                text: "piece".into(),
                view_mode: ViewMode::Files,
                source_filter: SourceFilter::All,
                source_id: None,
                folder_id: None,
                facets: Default::default(),
                limit: 10,
                offset: 0,
            })
            .unwrap();
        let SearchItemDto::File(file) = page.items.into_iter().next().unwrap() else {
            panic!("expected ZIP entry")
        };
        file
    };
    let resident = item();
    assert_eq!(resident.storage_state, StorageState::ZipEntry);
    let resident_detail = fixture
        .db
        .get_model_detail(resident.model_id.unwrap())
        .unwrap();
    assert_eq!(
        resident_detail
            .files
            .iter()
            .find(|f| f.id == resident.id)
            .unwrap()
            .storage_state,
        StorageState::ZipEntry
    );
    let inspector = MockMetadataInspector::new([(
        fixture.root.join("pack.zip"),
        RawWin32AttrFlags {
            file_attributes: FILE_ATTRIBUTE_OFFLINE,
            is_symlink: false,
            reparse_tag: None,
        },
    )]);
    // Inventory can commit before Pass 2 removes the old archive entries.
    run_pass1(
        &fixture.db,
        fixture.source,
        &inspector,
        &cancel,
        &mut Events::default(),
    )
    .unwrap();
    let offline = item();
    assert_eq!(offline.storage_state, StorageState::CloudPlaceholder);
    assert_eq!(offline.id, resident.id);
    assert_eq!(
        offline.thumbnail.unwrap().id,
        resident.thumbnail.unwrap().id
    );
    assert!(fixture
        .db
        .sources_with_pending_graphics()
        .unwrap()
        .is_empty());
    let detail = fixture
        .db
        .get_model_detail(offline.model_id.unwrap())
        .unwrap();
    assert_eq!(
        detail
            .files
            .iter()
            .find(|f| f.id == offline.id)
            .unwrap()
            .storage_state,
        StorageState::CloudPlaceholder
    );
}

#[test]
fn previously_resident_image_keeps_its_cache_id_through_offline_scans() {
    use meshcatalog_core::{
        scanner::attr_guard::OsMetadataInspector, thumbs::read_cached_thumbnail,
    };

    let fixture = Fixture::new();
    let cache = initialize_cache(&fixture.root.with_file_name("app")).unwrap();
    fixture.file("solo.png", &png(80, 64, 64));
    let scan = |offline: bool| {
        let inspector = MockMetadataInspector::new(offline.then(|| {
            (
                fixture.root.join("solo.png"),
                RawWin32AttrFlags {
                    file_attributes: FILE_ATTRIBUTE_OFFLINE,
                    is_symlink: false,
                    reparse_tag: None,
                },
            )
        }));
        run_scan_with_previews(
            &fixture.db,
            fixture.source,
            &cache,
            &inspector,
            &CancellationToken::new(),
            &mut Events::default(),
        )
        .unwrap();
    };
    let state = || {
        fixture
            .db
            .with_reader(|conn| {
                Ok(conn.query_row(
        "SELECT storage_state,thumb_id,preview_rank FROM files WHERE filename='solo.png'", [],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, i64>(2)?)),
    )?)
            })
            .unwrap()
    };
    scan(false);
    let (_, original_id, rank) = state();
    assert_eq!(rank, 4096);
    let id = original_id.unwrap().to_string().parse().unwrap();
    let bytes = read_cached_thumbnail(&fixture.db, &cache, id, &OsMetadataInspector).unwrap();
    for _ in 0..2 {
        scan(true);
        assert_eq!(state(), ("cloud_placeholder".into(), original_id, rank));
        assert_eq!(
            read_cached_thumbnail(&fixture.db, &cache, id, &OsMetadataInspector).unwrap(),
            bytes
        );
    }
    fixture.file("solo.png", &png(90, 72, 72));
    scan(false);
    let (storage, updated, rank) = state();
    assert_eq!(storage, "local_resident");
    assert!(updated.unwrap() > original_id.unwrap());
    assert_eq!(rank, 5184);
}

#[test]
fn previews_are_guarded_deduplicated_and_visible_without_cache_paths() {
    let fixture = Fixture::new();
    let cache = initialize_cache(&fixture.root.with_file_name("app")).unwrap();
    let hero = png(100, 64, 64);
    let plate = png(50, 64, 64);
    let second_plate = png(60, 64, 64);
    let three_mf = archive(&[
        ("Metadata/plate_2.png", &second_plate),
        ("Metadata/plate_1.png", &plate),
    ]);
    let lys = archive(&[("preview.png", &plate)]);
    let lyt = br#"{"files":["missing/model.stl","outside.obj","item.3mf"]}"#;
    fixture.file("images/solo.png", &hero);
    fixture.file("pack/cover.png", &hero);
    fixture.file("pack/aaa.png", &png(140, 48, 48));
    fixture.file("pack/banner.png", &png(10, 200, 48));
    fixture.file("pack/too-small.png", &png(10, 32, 64));
    fixture.file("pack/wide.png", &png(10, 320, 64));
    fixture.file("pack/project.3mf", &three_mf);
    fixture.file("pack/project.lys", &lys);
    fixture.file("pack/layout.lyt", lyt);
    fixture.file(
        "group.zip",
        &archive(&[
            ("zphoto.png", &hero),
            ("zproject.3mf", &three_mf),
            ("zproject.lys", &lys),
            ("zlayout.lyt", lyt),
        ]),
    );
    fixture.file("offline.png", &hero);
    fixture.file("offline.3mf", &three_mf);
    fixture.file("offline.lys", &lys);
    fixture.file("offline.lyt", lyt);
    fixture.file("offline.zip", &archive(&[("photo.png", &hero)]));
    let inspector = MockMetadataInspector::new(
        [
            "offline.png",
            "offline.3mf",
            "offline.lys",
            "offline.lyt",
            "offline.zip",
        ]
        .map(|name| {
            (
                fixture.root.join(name),
                RawWin32AttrFlags {
                    file_attributes: FILE_ATTRIBUTE_OFFLINE,
                    is_symlink: false,
                    reparse_tag: None,
                },
            )
        }),
    );
    let mut events = Events::default();
    run_scan_with_previews(
        &fixture.db,
        fixture.source,
        &cache,
        &inspector,
        &CancellationToken::new(),
        &mut events,
    )
    .unwrap();
    assert!(events.errors.is_empty(), "{:?}", events.errors);
    fixture.db.with_reader(|conn| {
        let count = |sql| conn.query_row(sql, [], |r| r.get::<_, i64>(0));
        assert_eq!(count("SELECT count(DISTINCT thumb_id) FROM files WHERE filename IN ('solo.png','cover.png','zphoto.png') AND preview_state='extracted' AND thumb_id IS NOT NULL")?, 1);
        assert_eq!(count("SELECT count(*) FROM files WHERE filename IN ('solo.png','cover.png','zphoto.png') AND preview_state='extracted' AND thumb_id IS NOT NULL")?, 3);
        assert_eq!(count("SELECT count(*) FROM files WHERE filename IN ('banner.png','wide.png','too-small.png') AND preview_state='skipped' AND thumb_id IS NULL")?, 3);
        assert_eq!(count("SELECT count(*) FROM files WHERE filename LIKE 'offline.%' AND preview_state='not_applicable' AND thumb_id IS NULL")?, 5);
        assert_eq!(count("SELECT count(*) FROM file_references")?, 6);
        assert_eq!(count("SELECT count(*) FROM files WHERE filename='cover.png' AND preview_rank=4096 AND thumb_id IS NOT NULL")?, 1);
        for relative in conn.prepare("SELECT rel_webp_path FROM thumbnails")?.query_map([], |r| r.get::<_, String>(0))? {
            let relative = relative?;
            assert_eq!(&relative[..2], &relative[3..5]);
            let bytes = fs::read(cache.join(relative)).unwrap();
            let webp = image::load_from_memory(&bytes).unwrap();
            assert_eq!((webp.width(), webp.height()), (256, 256));
        }
        let plate_path: String = conn.query_row("SELECT rel_webp_path FROM thumbnails WHERE origin='3mf_plate'", [], |r| r.get(0))?;
        assert_eq!(image::open(cache.join(plate_path)).unwrap().to_rgb8().get_pixel(0, 0).0, [50; 3]);
        Ok(())
    }).unwrap();
    let query = |text: &str, view_mode| SearchQuery {
        text: text.to_owned(),
        view_mode,
        source_filter: SourceFilter::All,
        source_id: None,
        folder_id: None,
        facets: Default::default(),
        limit: 20,
        offset: 0,
    };
    let page = fixture
        .db
        .search_catalog(&query("solo", ViewMode::Files))
        .unwrap();
    let SearchItemDto::File(file) = &page.items[0] else {
        panic!("expected standalone image")
    };
    assert!(file.model_id.is_none());
    assert_eq!(
        file.thumbnail.as_ref().unwrap().origin,
        ThumbnailOrigin::CreatorImage
    );
    let page = fixture
        .db
        .search_catalog(&query("group", ViewMode::Models))
        .unwrap();
    let SearchItemDto::Model(pack) = &page.items[0] else {
        panic!("expected pack")
    };
    assert_eq!(
        pack.hero_thumbnail.as_ref().unwrap().origin,
        ThumbnailOrigin::ThreeMfPlate
    );
    let detail = fixture.db.get_model_detail(pack.id).unwrap();
    let layout = detail.files.iter().find(|file| file.ext == "lyt").unwrap();
    assert_eq!(
        layout.lyt_references.as_deref().unwrap(),
        ["missing/model.stl", "outside.obj", "item.3mf"]
    );
    assert!(fixture
        .db
        .search_catalog(&query("zlayout", ViewMode::Files))
        .unwrap()
        .items
        .into_iter()
        .all(|item| matches!(item, SearchItemDto::File(file) if file.lyt_references.is_none())));
}
