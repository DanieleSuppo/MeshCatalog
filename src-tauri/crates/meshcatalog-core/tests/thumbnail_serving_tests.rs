use std::{fs, path::PathBuf, str::FromStr};

use image::{codecs::webp::WebPEncoder, ExtendedColorType};
use meshcatalog_core::{
    db::Database,
    scanner::attr_guard::{
        MockMetadataInspector, OsMetadataInspector, RawWin32AttrFlags, FILE_ATTRIBUTE_OFFLINE,
    },
    thumbs::{read_cached_thumbnail, ThumbnailId},
};

#[test]
fn only_canonical_positive_js_safe_ids_are_accepted() {
    for input in [
        "",
        "0",
        "01",
        "-1",
        "+1",
        " 1",
        "1 ",
        "1/",
        "1/2",
        "1?",
        "%31",
        "１",
        "9007199254740992",
        "18446744073709551616",
    ] {
        assert!(ThumbnailId::from_str(input).is_err(), "{input:?}");
    }
    for input in ["1", "42", "9007199254740991"] {
        assert!(ThumbnailId::from_str(input).is_ok(), "{input:?}");
    }
}

struct CacheFixture {
    _temp: tempfile::TempDir,
    db: Database,
    root: PathBuf,
    leaf: PathBuf,
    bytes: Vec<u8>,
}

impl CacheFixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().canonicalize().unwrap();
        let db = Database::open(&data.join("catalog.db")).unwrap();
        let root = data.join("cache/thumbs");
        let mut bytes = Vec::new();
        WebPEncoder::new_lossless(&mut bytes)
            .encode(&[110; 256 * 256 * 4], 256, 256, ExtendedColorType::Rgba8)
            .unwrap();
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let relative = format!("{}/{hash}.webp", &hash[..2]);
        let leaf = root.join(&relative);
        fs::create_dir_all(leaf.parent().unwrap()).unwrap();
        fs::write(&leaf, &bytes).unwrap();
        insert_record(&db, &relative, &relative);
        Self {
            _temp: temp,
            db,
            root,
            leaf,
            bytes,
        }
    }
}

fn insert_record(db: &Database, key: &str, path: &str) {
    db.with_writer(|conn| {
        conn.execute("INSERT INTO thumbnails(cache_key,rel_webp_path,origin,width,height,created_at) VALUES(?1,?2,'creator_image',256,256,0)", [key, path])?;
        Ok(())
    }).unwrap();
}

#[test]
fn serves_only_matching_immutable_webp_bytes() {
    let cache = CacheFixture::new();
    let id = "1".parse().unwrap();
    assert_eq!(
        read_cached_thumbnail(&cache.db, &cache.root, id, &OsMetadataInspector).unwrap(),
        cache.bytes
    );
    assert!(read_cached_thumbnail(
        &cache.db,
        &cache.root,
        "2".parse().unwrap(),
        &OsMetadataInspector
    )
    .is_err());
    let mut other = Vec::new();
    WebPEncoder::new_lossless(&mut other)
        .encode(&[0; 256 * 256 * 4], 256, 256, ExtendedColorType::Rgba8)
        .unwrap();
    fs::write(&cache.leaf, other).unwrap();
    assert!(read_cached_thumbnail(&cache.db, &cache.root, id, &OsMetadataInspector).is_err());
    fs::File::create(&cache.leaf)
        .unwrap()
        .set_len(2 * 1024 * 1024 + 1)
        .unwrap();
    assert!(read_cached_thumbnail(&cache.db, &cache.root, id, &OsMetadataInspector).is_err());
}

#[test]
fn rejects_dimensions_that_disagree_with_the_immutable_record() {
    let cache = CacheFixture::new();
    let path = meshcatalog_core::thumbs::thumbnail_relative_path(&cache.bytes);
    cache
        .db
        .with_writer(|c| {
            c.execute(
                "INSERT INTO thumbnails VALUES (2,'atlas',?1,'wgpu_render',4,1024,256,0)",
                [path],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(read_cached_thumbnail(
        &cache.db,
        &cache.root,
        "2".parse().unwrap(),
        &OsMetadataInspector
    )
    .is_err());
}

#[test]
fn rejects_malformed_record_paths_before_inspecting_any_file() {
    struct NoFilesystem;
    use meshcatalog_core::scanner::attr_guard::{EntryMetadata, EntryMetadataInspector};
    impl EntryMetadataInspector for NoFilesystem {
        fn inspect(&self, path: &std::path::Path) -> std::io::Result<EntryMetadata> {
            panic!("unexpected filesystem lookup: {path:?}")
        }
    }
    let cache = CacheFixture::new();
    let hash = "a".repeat(64);
    for (i, path) in [
        "../private.webp".into(),
        format!("ab/{hash}.webp"),
        format!("AA/{hash}.webp"),
        format!("aa/{hash}.WEBP"),
        format!("aa\\{hash}.webp"),
        format!("/aa/{hash}.webp"),
    ]
    .iter()
    .enumerate()
    {
        let key = (i + 2).to_string();
        insert_record(&cache.db, &key, path);
        assert!(
            read_cached_thumbnail(&cache.db, &cache.root, key.parse().unwrap(), &NoFilesystem)
                .is_err()
        );
    }
}

#[test]
fn rejects_placeholder_on_cache_ancestor_root_shard_or_leaf() {
    let cache = CacheFixture::new();
    for blocked in [
        cache.root.parent().unwrap(),
        &cache.root,
        cache.leaf.parent().unwrap(),
        &cache.leaf,
    ] {
        let inspector = MockMetadataInspector::new([(
            blocked.to_owned(),
            RawWin32AttrFlags {
                file_attributes: FILE_ATTRIBUTE_OFFLINE,
                is_symlink: false,
                reparse_tag: None,
            },
        )]);
        assert!(
            read_cached_thumbnail(&cache.db, &cache.root, "1".parse().unwrap(), &inspector)
                .is_err()
        );
    }
}
