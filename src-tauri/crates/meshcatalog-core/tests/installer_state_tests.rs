use meshcatalog_core::{
    config::{ConfigStore, IndexerSettings},
    contracts::{TagOrigin, TagOverrideAction},
    db::Database,
};

#[test]
fn reopening_schema_13_retains_catalog_override_and_settings_without_scanning() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().canonicalize().unwrap();
    let path = directory.join("catalog.db");
    let schema = |db: &Database| {
        db.with_reader(|conn| {
            Ok(conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?)
        })
        .unwrap()
    };
    {
        let db = Database::open(&path).unwrap();
        assert_eq!(schema(&db), 13);
        db.with_writer(|conn| {
            conn.execute_batch(
                "INSERT INTO sources (id, kind, name, root_uri, created_at)
                     VALUES (1, 'local_dir', 'Fixture', 'local://D:/Fixture', 1);
                 INSERT INTO folders (id, source_id, name, rel_path) VALUES (1, 1, 'Fixture', '');
                 INSERT INTO models (id, source_id, folder_id, container_kind, canonical_uri,
                     display_title, raw_name, updated_at, fingerprint)
                     VALUES (1, 1, 1, 'single_file', 'local://D:/Fixture/model.stl',
                         'Tetraedro', 'Tetraedro.stl', 1, 'fixture-hash');
                 INSERT INTO files (source_id, folder_id, uri, rel_path, filename, ext, storage_state, size_bytes)
                     VALUES (1, 1, 'local://D:/Fixture/loose.png', 'loose.png', 'loose.png', 'png', 'local_resident', 4);",
            )?;
            assert_eq!(conn.query_row("SELECT search_version FROM files", [], |r| r.get::<_, i64>(0))?, 0);
            Ok(())
        })
        .unwrap();
        db.override_model_tag(1, "print_tech", "resin", TagOverrideAction::Add)
            .unwrap();
        ConfigStore::new(&directory)
            .save(IndexerSettings {
                render_cloud_stl_in_ram: true,
            })
            .unwrap();
    }

    let db = Database::open(&path).unwrap();
    assert_eq!(schema(&db), 13);
    let detail = db.get_model_detail(1).unwrap();
    assert_eq!(detail.display_title, "Tetraedro");
    assert!(detail
        .tags
        .iter()
        .any(|tag| tag.slug == "resin" && tag.origin == TagOrigin::UserOverride));
    assert!(ConfigStore::new(&directory).load().render_cloud_stl_in_ram);
}
