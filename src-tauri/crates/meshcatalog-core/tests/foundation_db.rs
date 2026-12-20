mod common;

use meshcatalog_core::db::Database;
use rusqlite::{params, Connection, ErrorCode};

fn assert_no_unresolved_table(conn: &Connection) -> rusqlite::Result<()> {
    assert!(!conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='unresolved_model_overrides')",
        [],
        |row| row.get::<_, bool>(0),
    )?);
    Ok(())
}

#[test]
fn initial_schema_enforces_constraints_and_supports_accent_insensitive_search() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    db.execute_batch(include_str!("../migrations/001_initial_schema.sql"))
        .unwrap();
    db.execute_batch(
        "INSERT INTO sources (id, kind, name, root_uri, created_at) VALUES (1, 'local_dir', 'Test', 'local://D:/Test', 1);
         INSERT INTO folders (id, source_id, name, rel_path) VALUES (1, 1, 'Test', '');
         INSERT INTO models (id, source_id, folder_id, container_kind, canonical_uri, display_title, raw_name, updated_at)
             VALUES (1, 1, 1, 'single_file', 'local://D:/Test/model.stl', 'Crème', 'Crème.stl', 1);
         INSERT INTO files (id, model_id, source_id, folder_id, uri, rel_path, filename, ext, storage_state, size_bytes)
             VALUES (1, 1, 1, 1, 'local://D:/Test/model.stl', 'Crème.stl', 'Crème.stl', 'stl', 'local_resident', 7);
         INSERT INTO models_fts (model_id, title) VALUES (1, 'Crème');
         INSERT INTO files_fts (file_id, model_id, filename) VALUES (1, 1, 'Crème.stl');",
    ).unwrap();

    for query in [
        "SELECT count(*) FROM models_fts WHERE models_fts MATCH 'creme'",
        "SELECT count(*) FROM files_fts WHERE files_fts MATCH 'creme'",
    ] {
        assert_eq!(
            db.query_row(query, [], |row| row.get::<_, i64>(0)).unwrap(),
            1
        );
    }
    for sql in [
        "UPDATE sources SET kind = 'remote'",
        "UPDATE sources SET status = 'done'",
        "INSERT INTO sources (kind, name, root_uri, created_at) SELECT kind, name, root_uri, created_at FROM sources",
        "INSERT INTO folders (source_id, name, rel_path) SELECT source_id, name, rel_path FROM folders",
        "UPDATE models SET container_kind = 'archive'",
        "INSERT INTO models (source_id, container_kind, canonical_uri, display_title, raw_name, updated_at) SELECT source_id, container_kind, canonical_uri, display_title, raw_name, updated_at FROM models",
        "UPDATE files SET storage_state = 'remote'",
        "INSERT INTO files (model_id, source_id, uri, rel_path, filename, ext, storage_state, size_bytes) SELECT model_id, source_id, uri, rel_path, filename, ext, storage_state, size_bytes FROM files",
    ] {
        assert_eq!(db.execute(sql, []).unwrap_err().sqlite_error_code(), Some(ErrorCode::ConstraintViolation), "{sql}");
    }

    db.execute("DELETE FROM sources WHERE id = 1", []).unwrap();
    for query in [
        "SELECT count(*) FROM folders",
        "SELECT count(*) FROM models",
        "SELECT count(*) FROM files",
    ] {
        assert_eq!(
            db.query_row(query, [], |row| row.get::<_, i64>(0)).unwrap(),
            0
        );
    }
}

#[test]
fn database_reopens_without_losing_data_and_readers_cannot_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let db = Database::open(&path).unwrap();
    db.with_writer(|writer| {
        assert_eq!(writer.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))?, "wal");
        for (pragma, value) in [("foreign_keys", 1), ("synchronous", 1), ("busy_timeout", 5000), ("temp_store", 2), ("user_version", 13)] {
            assert_eq!(writer.pragma_query_value(None, pragma, |r| r.get::<_, i64>(0))?, value);
        }
        assert_no_unresolved_table(writer)?;
        let tx = writer.transaction()?;
        tx.execute("INSERT INTO sources (kind, name, root_uri, created_at) VALUES ('local_dir', 'Test', ?1, 1)", params!["local://D:/Test"])?;
        // A reader must not wait on the writer lock or observe uncommitted rows.
        db.with_reader(|reader| {
            assert_eq!(reader.query_row("SELECT count(*) FROM sources", [], |r| r.get::<_, i64>(0))?, 0);
            let error = reader.execute("DELETE FROM sources", []).unwrap_err();
            assert_eq!(error.sqlite_error_code(), Some(ErrorCode::ReadOnly));
            for (pragma, value) in [("foreign_keys", 1), ("synchronous", 1), ("busy_timeout", 5000), ("temp_store", 2)] {
                assert_eq!(reader.pragma_query_value(None, pragma, |r| r.get::<_, i64>(0))?, value);
            }
            Ok(())
        })?;
        tx.commit()?;
        Ok(())
    }).unwrap();
    drop(db);
    let db = Database::open(&path).unwrap();
    db.with_reader(|reader| {
        assert_eq!(
            reader.query_row("SELECT status FROM sources", [], |r| r.get::<_, String>(0))?,
            "idle"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn upgrades_v1_preserving_archive_relationships_identities_fts_and_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let v1 = Connection::open(&path).unwrap();
    v1.execute_batch(include_str!("../migrations/001_initial_schema.sql"))
        .unwrap();
    v1.execute_batch("PRAGMA user_version=1;
        INSERT INTO sources (id, kind, name, root_uri, created_at) VALUES (1,'local_dir','Test','local://test',0);
        INSERT INTO folders (id, source_id, rel_path, name) VALUES (7,1,'','Test');
        INSERT INTO models (id, source_id, folder_id, container_kind, canonical_uri, display_title, raw_name, fingerprint, primary_file_id, updated_at)
          VALUES (11,1,7,'zip_archive','local://test/a.zip','Archive','a.zip','fingerprint',21,0);
        INSERT INTO files (id, model_id, source_id, folder_id, uri, rel_path, filename, ext, storage_state, size_bytes)
          VALUES (21,11,1,7,'local://test/a.zip','a.zip','a.zip','zip','local_resident',60),
                 (22,11,1,7,'zip://local://test/a.zip#mesh.stl','mesh.stl','mesh.stl','stl','zip_entry',8);
        UPDATE files SET parent_archive_id=21, zip_entry_method=8, zip_entry_csize=4 WHERE id=22;
        INSERT INTO files_fts (rowid,file_id,model_id,filename) VALUES (22,22,11,'mesh');
        INSERT INTO models_fts (rowid,model_id,title) VALUES (11,11,'Archive');
        INSERT INTO tags VALUES (1,'kind','test','Test','Test');
        INSERT INTO model_tags (model_id,tag_id,origin) VALUES (11,1,'user_override');
        INSERT INTO fingerprint_overrides (fingerprint,tag_id,updated_at) VALUES ('fingerprint',1,0);").unwrap();
    drop(v1);
    let db = Database::open(&path).unwrap();
    db.with_writer(|c| {
        assert_eq!(c.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0))?, 0);
        for sql in [
            "SELECT count(*) FROM folders WHERE id=7 AND is_visible=1",
            "SELECT count(*) FROM files WHERE id=22 AND parent_archive_id=21 AND model_id=11 AND folder_id=7 AND zip_entry_method=8 AND zip_entry_csize=4",
            "SELECT count(*) FROM files_fts WHERE files_fts MATCH 'mesh' AND rowid=22",
            "SELECT count(*) FROM models_fts WHERE models_fts MATCH 'archive' AND rowid=11",
            "SELECT count(*) FROM model_tags WHERE model_id=11 AND origin='user_override'",
            "SELECT count(*) FROM fingerprint_overrides WHERE fingerprint='fingerprint'",
            "SELECT count(*) FROM pragma_index_list('files') WHERE name='idx_files_parent_archive'",
        ] {
            assert_eq!(c.query_row(sql, [], |r|r.get::<_,i64>(0))?, 1, "{sql}");
        }
        c.execute("INSERT INTO files (source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes) VALUES (1,7,'local://test/cover.png','cover.png','cover.png','png','local_resident',8)", [])?;
        assert!(c.execute("UPDATE files SET fileName='solo.stl', ext='stl' WHERE model_id IS NULL", []).is_err());
        c.execute("DELETE FROM files WHERE id=21", [])?;
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE id=22", [], |r|r.get::<_,i64>(0))?, 0);
        Ok(())
    }).unwrap();
    drop(db);
    Database::open(&path).unwrap();
}

#[test]
fn upgrades_v3_without_reassigning_pruned_thumbnail_ids() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let v3 = Connection::open(&path).unwrap();
    for migration in [
        include_str!("../migrations/001_initial_schema.sql"),
        include_str!("../migrations/002_allow_unassociated_images.sql"),
        include_str!("../migrations/003_folder_visibility.sql"),
    ] {
        v3.execute_batch(migration).unwrap();
    }
    v3.execute_batch(
        "PRAGMA user_version=3;
         INSERT INTO sources (id,kind,name,root_uri,created_at) VALUES (1,'local_dir','Test','local://test',0);
         INSERT INTO models (id,source_id,container_kind,canonical_uri,display_title,raw_name,hero_thumb_id,updated_at)
           VALUES (12,1,'single_file','local://test/a.stl','Pony','a.stl',42,0);
         INSERT INTO files (id,model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id)
           VALUES (21,12,1,'local://test/a.stl','a.stl','a.stl','stl','local_resident',8,42),
                  (22,12,1,'local://test/b.stl','b.stl','b.stl','stl','cloud_placeholder',8,NULL),
                  (23,12,1,'zip://test/c.stl','c.stl','c.stl','stl','zip_entry',8,NULL);
         INSERT INTO files_fts (rowid,file_id,model_id,filename) VALUES (21,21,12,'pony');
         INSERT INTO models_fts (rowid,model_id,title) VALUES (12,12,'pony');
         INSERT INTO thumbnails VALUES (42,'old','old.webp','creator_image',1,256,256,0);",
    ).unwrap();
    drop(v3);

    let db = Database::open(&path).unwrap();
    db.with_writer(|c| {
        for sql in [
            "SELECT count(*) FROM models WHERE id=12 AND hero_thumb_id=42",
            "SELECT count(*) FROM files WHERE id=21 AND thumb_id=42 AND preview_state='pending' AND geometry_state='pending'",
            "SELECT count(*) FROM files WHERE id=22 AND index_pass=3 AND preview_state='not_applicable' AND geometry_state='not_applicable'",
            "SELECT count(*) FROM files WHERE id=23 AND preview_state='pending' AND geometry_state='pending'",
            "SELECT count(*) FROM files_fts WHERE files_fts MATCH 'pony' AND rowid=21",
            "SELECT count(*) FROM models_fts WHERE models_fts MATCH 'pony' AND rowid=12",
            "SELECT count(*) FROM thumbnails WHERE id=42 AND rel_webp_path='old.webp'",
        ] {
            assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, 1, "{sql}");
        }
        c.execute("INSERT INTO file_references(file_id,ord,ref_path) VALUES(21,0,'a.stl')", [])?;
        assert!(c.execute("INSERT INTO file_references(file_id,ord,ref_path) VALUES(21,0,'b.stl')", []).is_err());
        assert!(c.execute("UPDATE thumbnails SET rel_webp_path='other.webp' WHERE id=42", []).is_err());
        assert!(c.execute("UPDATE thumbnails SET id=43 WHERE id=42", []).is_err());
        assert!(c.execute("INSERT OR REPLACE INTO thumbnails VALUES (42,'old','other.webp','creator_image',1,256,256,0)", []).is_err());
        c.execute("DELETE FROM thumbnails", [])?;
        Ok(())
    }).unwrap();
    drop(db);

    Database::open(&path).unwrap().with_writer(|c| {
        assert!(c.execute("INSERT INTO thumbnails VALUES (42,'new','new.webp','creator_image',1,256,256,1)", []).is_err());
        c.execute("INSERT INTO thumbnails(cache_key,rel_webp_path,origin,width,height,created_at) VALUES('new','new.webp','creator_image',256,256,1)", [])?;
        assert_eq!(c.last_insert_rowid(), 43);
        Ok(())
    }).unwrap();
}

#[test]
fn upgrades_real_v4_and_resumes_geometry_without_replacing_embedded_thumbnails() {
    use meshcatalog_core::{
        pipeline::{run_pending_passes, GraphicsPasses, PauseGate},
        scanner::attr_guard::{EntryMetadataInspector, OsMetadataInspector},
        thumbs::{initialize_cache, renderer::MockThumbnailRenderer},
    };
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    let fixture = common::Fixture::new();
    let path = fixture.root.with_file_name("v4.db");
    let root_uri = &fixture.db.list_sources().unwrap()[0].root_uri;
    let v4 = Connection::open(&path).unwrap();
    for migration in [
        include_str!("../migrations/001_initial_schema.sql"),
        include_str!("../migrations/002_allow_unassociated_images.sql"),
        include_str!("../migrations/003_folder_visibility.sql"),
        include_str!("../migrations/004_m2_thumbnails_and_geometry.sql"),
    ] {
        v4.execute_batch(migration).unwrap();
    }
    v4.execute(
        "INSERT INTO sources (id,kind,name,root_uri,created_at) VALUES (1,'local_dir','V4',?1,0)",
        [root_uri],
    )
    .unwrap();
    v4.execute_batch(
        "PRAGMA user_version=4;
        INSERT INTO thumbnails VALUES
          (41,'wgpu_v1:old','old.webp','wgpu_render',4,1024,256,0),
          (42,'img:old','creator.webp','creator_image',1,256,256,0),
          (43,'3mf_plate:old','plate.webp','3mf_plate',1,256,256,0),
          (44,'lys_preview:old','lys.webp','lys_preview',1,256,256,0);",
    )
    .unwrap();
    for (model, hero) in [(11, 41), (12, 41), (13, 42), (14, 44), (15, 41), (16, 41)] {
        v4.execute("INSERT INTO models (id,source_id,container_kind,canonical_uri,display_title,raw_name,hero_thumb_id,updated_at)
            VALUES (?1,1,'folder_pack',?2,'Pack','Pack',?3,0)", params![model, format!("{root_uri}/pack{model}"), hero]).unwrap();
    }
    let mut sliced = ZipWriter::new(Cursor::new(Vec::new()));
    sliced
        .start_file("Metadata/plate_1.gcode", SimpleFileOptions::default())
        .unwrap();
    sliced.write_all(b"G0").unwrap();
    let mut png = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut png),
        &[255, 0, 0],
        1,
        1,
        image::ExtendedColorType::Rgb8,
    )
    .unwrap();
    sliced
        .start_file("Metadata/plate_1.png", SimpleFileOptions::default())
        .unwrap();
    sliced.write_all(&png).unwrap();
    let sliced = sliced.finish().unwrap().into_inner();
    let mut no_plate = ZipWriter::new(Cursor::new(Vec::new()));
    no_plate
        .start_file("Metadata/plate_1.gcode", SimpleFileOptions::default())
        .unwrap();
    no_plate.write_all(b"G0").unwrap();
    let no_plate = no_plate.finish().unwrap().into_inner();
    for (id, model, name, ext, thumb, state) in [
        (21, 11, "a.obj", "obj", 41, "done"),
        (22, 12, "b.obj", "obj", 41, "done"),
        (23, 12, "sliced.3mf", "3mf", 43, "failed"),
        (24, 13, "creator.png", "png", 42, "not_applicable"),
        (25, 13, "c.obj", "obj", 41, "done"),
        (26, 14, "preview.lys", "lys", 44, "not_applicable"),
        (27, 15, "recover.gcode.3mf", "3mf", 41, "done"),
        (28, 16, "bare.gcode.3mf", "3mf", 41, "done"),
    ] {
        let bytes: &[u8] = match ext {
            "obj" => b"v 0 0 0\nv 2 0 0\nv 0 3 0\nf 1 2 3\n",
            "3mf" if id == 28 => &no_plate,
            "3mf" => &sliced,
            _ => b"preview already cached",
        };
        fixture.file(name, bytes);
        let metadata = OsMetadataInspector
            .inspect(&fixture.root.join(name))
            .unwrap();
        let preview = if ext == "obj" {
            "not_applicable"
        } else {
            "extracted"
        };
        v4.execute("INSERT INTO files (id,model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,mtime_unix,
            thumb_id,index_pass,geometry_state,preview_state,pass3_error) VALUES
            (?1,?2,1,?3,?4,?4,?5,'local_resident',?6,?7,?8,3,?9,?10,CASE WHEN ?9='failed' THEN 'old error' END)",
            params![id, model, format!("{root_uri}/{name}"), name, ext, metadata.size_bytes as i64, metadata.mtime_unix, thumb, state, preview]).unwrap();
    }
    drop(v4);
    let db = Database::open(&path).unwrap();
    db.with_reader(|c| {
        for (sql, count) in [
            ("SELECT count(*) FROM files WHERE ext='obj' AND thumb_id IS NULL AND geometry_state='pending' AND index_pass=2", 3),
            ("SELECT count(*) FROM files WHERE id=23 AND thumb_id=43 AND preview_state='extracted' AND geometry_state='pending' AND index_pass=2 AND pass3_error IS NULL", 1),
            ("SELECT count(*) FROM files WHERE id IN (27,28) AND thumb_id IS NULL AND preview_state='pending'", 2),
            ("SELECT count(*) FROM models WHERE id IN (15,16) AND hero_thumb_id IS NULL", 2),
            ("SELECT count(*) FROM files WHERE (id=24 AND thumb_id=42 OR id=26 AND thumb_id=44) AND geometry_state='not_applicable' AND index_pass=3", 2),
            ("SELECT count(*) FROM models WHERE (id=11 AND hero_thumb_id IS NULL) OR (id=12 AND hero_thumb_id=43) OR (id=13 AND hero_thumb_id=42) OR (id=14 AND hero_thumb_id=44)", 4),
            ("SELECT count(*) FROM thumbnails WHERE id BETWEEN 41 AND 44", 4),
        ] {
            assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, count, "{sql}");
        }
        Ok(())
    }).unwrap();
    let cache = initialize_cache(&fixture.root.with_file_name("app")).unwrap();
    let sources = db.sources_with_pending_graphics().unwrap();
    assert_eq!(sources, [fixture.source]);
    let mut events = common::Events::default();
    for source in sources {
        run_pending_passes(
            &db,
            source,
            &OsMetadataInspector,
            &tokio_util::sync::CancellationToken::new(),
            &mut events,
            GraphicsPasses {
                cache: &cache,
                renderer: &MockThumbnailRenderer,
                gate: &PauseGate::default(),
            },
        )
        .unwrap();
    }
    assert!(events.errors.is_empty());
    assert!(db.sources_with_pending_graphics().unwrap().is_empty());
    db.with_reader(|c| {
        assert_eq!(c.query_row("SELECT count(*) FROM files f JOIN thumbnails t ON t.id=f.thumb_id
            WHERE ext='obj' AND index_pass=3 AND geometry_state='done' AND t.cache_key GLOB 'wgpu_v2:*' AND t.id>44", [], |r|r.get::<_, i64>(0))?, 3);
        assert_eq!(c.query_row("SELECT count(*) FROM models m WHERE id BETWEEN 11 AND 14
            AND EXISTS(SELECT 1 FROM files f WHERE f.model_id=m.id AND f.thumb_id=m.hero_thumb_id)", [], |r|r.get::<_, i64>(0))?, 4);
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE (id=24 AND thumb_id=42) OR (id=26 AND thumb_id=44)", [], |r|r.get::<_, i64>(0))?, 2);
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE id=23 AND index_pass=3 AND geometry_state='not_applicable' AND pass3_error IS NULL AND thumb_id=43", [], |r|r.get::<_, i64>(0))?, 1);
        assert_eq!(c.query_row("SELECT count(*) FROM files f JOIN models m ON m.id=f.model_id
            JOIN thumbnails t ON t.id=f.thumb_id WHERE f.id=27 AND f.preview_state='extracted'
            AND f.geometry_state='not_applicable' AND t.origin='3mf_plate' AND m.hero_thumb_id=t.id", [], |r|r.get::<_, i64>(0))?, 1);
        assert_eq!(c.query_row("SELECT count(*) FROM files f JOIN models m ON m.id=f.model_id
            WHERE f.id=28 AND f.preview_state='not_applicable' AND f.geometry_state='not_applicable'
            AND f.thumb_id IS NULL AND m.hero_thumb_id IS NULL", [], |r|r.get::<_, i64>(0))?, 1);
        Ok(())
    }).unwrap();
}

#[test]
fn upgrades_v6_without_rewriting_live_or_fingerprint_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let v6 = Connection::open(&path).unwrap();
    for migration in [
        include_str!("../migrations/001_initial_schema.sql"),
        include_str!("../migrations/002_allow_unassociated_images.sql"),
        include_str!("../migrations/003_folder_visibility.sql"),
        include_str!("../migrations/004_m2_thumbnails_and_geometry.sql"),
        include_str!("../migrations/005_m2_zup_and_sliced_3mf.sql"),
        include_str!("../migrations/006_m3_taxonomy_and_smart_folders.sql"),
    ] {
        v6.execute_batch(migration).unwrap();
    }
    v6.execute_batch("PRAGMA user_version=6;
        INSERT INTO sources(id,kind,name,root_uri,created_at) VALUES (3,'local_dir','Test','local://test',0);
        INSERT INTO models(id,source_id,container_kind,canonical_uri,display_title,raw_name,has_cloud_placeholder,updated_at)
            VALUES (11,3,'folder_pack','local://test/pack','Archive','pack',1,0);
        INSERT INTO tags(id,facet,slug,label_it,label_en) VALUES (42,'theme','fantasy','Fantasy','Fantasy');
        INSERT INTO model_tags(model_id,tag_id,origin,confidence,is_excluded,evidence_json)
            VALUES (11,42,'user_override',1,1,'{}');
        INSERT INTO fingerprint_overrides(fingerprint,tag_id,is_excluded,updated_at) VALUES ('old-full-fingerprint',42,0,123);")
        .unwrap();
    drop(v6);
    let db = Database::open(&path).unwrap();
    db.with_reader(|c| {
        assert_eq!(c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?, 13);
        assert_no_unresolved_table(c)?;
        for (sql, expected) in [
            ("SELECT count(*) FROM model_tags WHERE model_id=11 AND tag_id=42 AND origin='user_override' AND is_excluded=1 AND evidence_json='{}'", 1),
            ("SELECT count(*) FROM fingerprint_overrides WHERE fingerprint='old-full-fingerprint' AND tag_id=42 AND NOT is_excluded AND updated_at=123", 1),
        ] {
            assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, expected, "{sql}");
        }
        Ok(())
    }).unwrap();
}

#[test]
fn search_and_model_detail_emit_source_kind_from_catalog() {
    use meshcatalog_core::contracts::{SearchItemDto, SearchQuery};

    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("catalog.db")).unwrap();
    db.with_writer(|c| {
        c.execute_batch("INSERT INTO sources(id,kind,name,root_uri,created_at) VALUES
            (1,'local_dir','Local','local://test',0),(2,'dropbox','Dropbox','dropbox://root',0);
            INSERT INTO models(id,source_id,container_kind,canonical_uri,display_title,raw_name,updated_at) VALUES
            (1,1,'single_file','local://test/local.stl','Local','local.stl',0),
            (2,2,'single_file','dropbox:///remote.stl','Remote','remote.stl',0);
            INSERT INTO models_fts(rowid,model_id,title) VALUES (1,1,'Local Part'),(2,2,'Remote Part');")?;
        Ok(())
    }).unwrap();
    let query: SearchQuery = serde_json::from_value(serde_json::json!({
        "text": "part", "viewMode": "models", "sourceFilter": "all", "folderId": null,
        "facets": {}, "limit": 20, "offset": 0
    }))
    .unwrap();
    let page = db.search_catalog(&query).unwrap();
    assert_eq!(page.items.len(), 2);
    for item in page.items {
        let SearchItemDto::Model(card) = item else {
            panic!("expected model")
        };
        let kind = if card.id == 1 { "local_dir" } else { "dropbox" };
        let detail = db.get_model_detail(card.id).unwrap();
        assert_eq!(serde_json::to_value(card).unwrap()["sourceKind"], kind);
        assert_eq!(serde_json::to_value(detail).unwrap()["sourceKind"], kind);
    }
}

#[test]
fn upgrades_v7_additively_and_preserves_catalog_and_constraints() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let v7 = Connection::open(&path).unwrap();
    for migration in [
        include_str!("../migrations/001_initial_schema.sql"),
        include_str!("../migrations/002_allow_unassociated_images.sql"),
        include_str!("../migrations/003_folder_visibility.sql"),
        include_str!("../migrations/004_m2_thumbnails_and_geometry.sql"),
        include_str!("../migrations/005_m2_zup_and_sliced_3mf.sql"),
        include_str!("../migrations/006_m3_taxonomy_and_smart_folders.sql"),
        include_str!("../migrations/007_unresolved_model_overrides.sql"),
    ] {
        v7.execute_batch(migration).unwrap();
    }
    v7.execute_batch("PRAGMA user_version=7;
        INSERT INTO sources(id,kind,name,root_uri,created_at) VALUES (3,'local_dir','Test','local://test',0);
        INSERT INTO thumbnails VALUES (42,'lys:key','thumb.webp','lys_preview',1,256,256,0);
        INSERT INTO folders(id,source_id,rel_path,name,hero_thumb_id) VALUES (7,3,'','Test',42);
        INSERT INTO models(id,source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,fingerprint,hero_thumb_id,updated_at)
            VALUES (11,3,7,'folder_pack','local://test/pack','Archive','pack','fingerprint',42,0);
        INSERT INTO files(id,model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id)
            VALUES (21,11,3,7,'local://test/part.stl','part.stl','part.stl','stl','local_resident',60,42);
        INSERT INTO tags(id,facet,slug,label_it,label_en) VALUES (43,'theme','fantasy','Fantasy','Fantasy');
        INSERT INTO fingerprint_overrides(fingerprint,tag_id,is_excluded,updated_at) VALUES ('fingerprint',43,1,123);").unwrap();
    drop(v7);

    for _ in 0..2 {
        let db = Database::open(&path).unwrap();
        db.with_reader(|c| {
            assert_eq!(c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?, 13);
            assert_no_unresolved_table(c)?;
            for sql in [
                "SELECT count(*) FROM sources WHERE id=3 AND account_id IS NULL",
                "SELECT count(*) FROM folders WHERE id=7 AND source_id=3 AND hero_thumb_id=42",
                "SELECT count(*) FROM models WHERE id=11 AND folder_id=7 AND hero_thumb_id=42 AND fingerprint='fingerprint'",
                "SELECT count(*) FROM files WHERE id=21 AND model_id=11 AND thumb_id=42 AND dropbox_rev IS NULL AND geometry_state='pending'",
                "SELECT count(*) FROM thumbnails WHERE id=42 AND rel_webp_path='thumb.webp'",
                "SELECT count(*) FROM fingerprint_overrides WHERE fingerprint='fingerprint' AND tag_id=43 AND is_excluded AND updated_at=123",
            ] {
                assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, 1, "{sql}");
            }
            for (index, table, columns, predicate) in [
                ("idx_files_dropbox_pass2_pending", "files", "source_id,preview_state", Some("WHERE storage_state IN ('dropbox_remote', 'zip_entry') AND preview_state = 'pending'")),
                ("idx_files_dropbox_pass3_pending", "files", "source_id,geometry_state", Some("WHERE storage_state IN ('dropbox_remote', 'zip_entry') AND geometry_state = 'pending'")),
                ("idx_sources_kind", "sources", "kind", None),
            ] {
                let actual: String = c.query_row("SELECT group_concat(name) FROM (SELECT name FROM pragma_index_info(?1) ORDER BY seqno)", [index], |r| r.get(0))?;
                assert_eq!(actual, columns);
                let ddl: String = c.query_row("SELECT sql FROM sqlite_schema WHERE name=?1 AND tbl_name=?2", [index, table], |r| r.get(0))?;
                if let Some(predicate) = predicate { assert!(ddl.contains(predicate), "{ddl}"); }
                else { assert!(!ddl.contains("WHERE"), "{ddl}"); }
            }
            Ok(())
        }).unwrap();
        db.with_writer(|c| {
            let tx = c.transaction()?;
            assert!(tx.execute("UPDATE thumbnails SET rel_webp_path='new.webp' WHERE id=42", []).unwrap_err().to_string().contains("records are immutable"));
            let new_id: i64 = tx.query_row("INSERT INTO thumbnails(cache_key,rel_webp_path,origin,frame_count,width,height,created_at) VALUES ('test:key','test.webp','lys_preview',1,256,256,0) RETURNING id", [], |r| r.get(0))?;
            tx.execute("DELETE FROM thumbnails WHERE id=?1", [new_id])?;
            assert!(tx.execute("INSERT INTO thumbnails VALUES (?1,'test:key','test.webp','lys_preview',1,256,256,0)", [new_id]).unwrap_err().to_string().contains("IDs cannot be reused"));
            assert!(tx.execute("UPDATE files SET geometry_state='invalid' WHERE id=21", []).is_err());
            tx.execute("INSERT INTO sources(kind,name,root_uri,created_at,account_id) VALUES ('dropbox','Dropbox','dropbox://root',0,'dbid:test')", [])?;
            tx.execute("INSERT INTO models(source_id,container_kind,canonical_uri,display_title,raw_name,updated_at) VALUES (last_insert_rowid(),'single_file','dropbox:///part.stl','Part','part.stl',0)", [])?;
            tx.execute("INSERT INTO files(model_id,source_id,uri,rel_path,filename,ext,storage_state,geometry_state,dropbox_rev,size_bytes) SELECT id,source_id,canonical_uri,'part.stl','part.stl','stl','dropbox_remote','pending','rev-1',60 FROM models WHERE id=last_insert_rowid()", [])?;
            tx.rollback()?;
            Ok(())
        }).unwrap();
    }
}

#[test]
fn upgrades_v10_requeue_failed_meshes_without_losing_other_notices() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let c = Connection::open(&path).unwrap();
    install_legacy_schema(&c, 10);
    c.execute_batch("INSERT INTO sources(id,kind,name,root_uri,created_at,last_error)
            VALUES(1,'dropbox','Cloud','dropbox://root',0,'a.stl: Geometria non valida.
b.3MF: Il file è cambiato, è corrotto o non può essere letto.
c.zip: Il file è cambiato, è corrotto o non può essere letto.
d.ply: La mesh supera il limite di triangoli (3000001).
e.stl: La mesh supera il limite automatico di 100 MiB.
f.3mf: Il contenuto decompresso supera il limite di sicurezza.
rete');
            INSERT INTO models(id,source_id,container_kind,canonical_uri,display_title,raw_name,updated_at)
            VALUES(1,1,'folder_pack','pack','pack','pack',0);
            INSERT INTO files(model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,index_pass,preview_state,geometry_state,pass3_error)
            VALUES(1,1,'a','a','a.stl','stl','dropbox_remote',12,3,'not_applicable','failed','old'),
                  (1,1,'b','b','b.3MF','3mf','dropbox_remote',12,3,'not_applicable','failed','old'),
                  (1,1,'c','c','c.zip','zip','dropbox_remote',12,2,'failed','not_applicable',NULL),
                  (1,1,'d','d','d.ply','ply','dropbox_remote',12,3,'not_applicable','skipped_triangles',NULL);
            INSERT INTO files(model_id,source_id,parent_archive_id,uri,rel_path,filename,ext,storage_state,size_bytes,index_pass,preview_state,geometry_state)
            SELECT 1,1,id,'nested','nested','nested.3mf','3mf','zip_entry',12,2,'not_applicable','failed' FROM files WHERE uri='c';
            INSERT INTO files(model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,index_pass,preview_state,geometry_state)
            VALUES(1,1,'offline','offline','offline.3mf','3mf','cloud_placeholder',12,3,'not_applicable','not_applicable');").unwrap();
    drop(c);
    let db = Database::open(&path).unwrap();
    db.with_reader(|c| {
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE preview_state='pending' AND index_pass=1 AND uri IN ('b','c')",[], |r| r.get::<_,i64>(0))?, 2);
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE geometry_state='pending' AND pass3_error IS NULL",[], |r| r.get::<_,i64>(0))?, 3);
        assert_eq!(c.query_row("SELECT preview_state FROM files WHERE uri='nested'", [], |r| r.get::<_, String>(0))?, "not_applicable");
        assert_eq!(c.query_row("SELECT preview_state FROM files WHERE uri='offline'", [], |r| r.get::<_, String>(0))?, "not_applicable");
        assert_eq!(c.query_row("SELECT last_error FROM sources",[], |r| r.get::<_,String>(0))?, "c.zip: Il file è cambiato, è corrotto o non può essere letto.\nrete");
        Ok(())
    }).unwrap();
}

#[test]
fn upgrades_v8_with_a_persistent_archive_revision_ledger() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let conn = Connection::open(&path).unwrap();
    install_legacy_schema(&conn, 8);
    conn.execute_batch(
        "INSERT INTO sources(id,kind,name,root_uri,account_id,cursor_token,created_at)
            VALUES(1,'dropbox','Cloud','dropbox://root','account','cursor',0);",
    )
    .unwrap();
    drop(conn);
    let db = Database::open(&path).unwrap();
    db.with_writer(|conn| {
        assert_eq!(
            conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            13
        );
        assert_eq!(
            conn.query_row("SELECT cursor_token FROM sources WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })?,
            "cursor"
        );
        let reserve = "INSERT INTO remote_archive_attempts (account_id,revision,content_hash,size_bytes) VALUES('account','rev','hash',500000000)";
        conn.execute(reserve, [])?;
        assert!(conn
            .execute(reserve, [])
            .is_err());
        Ok(())
    })
    .unwrap();
    drop(db);
    let db = Database::open(&path).unwrap();
    assert_eq!(
        db.with_reader(|conn| Ok(conn.query_row(
            "SELECT count(*) FROM remote_archive_attempts",
            [],
            |r| r.get::<_, i64>(0)
        )?))
        .unwrap(),
        1
    );
}

#[test]
fn upgrades_v5_without_changing_catalog_ids_or_fts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let v5 = Connection::open(&path).unwrap();
    for migration in [
        include_str!("../migrations/001_initial_schema.sql"),
        include_str!("../migrations/002_allow_unassociated_images.sql"),
        include_str!("../migrations/003_folder_visibility.sql"),
        include_str!("../migrations/004_m2_thumbnails_and_geometry.sql"),
        include_str!("../migrations/005_m2_zup_and_sliced_3mf.sql"),
    ] {
        v5.execute_batch(migration).unwrap();
    }
    v5.execute_batch("PRAGMA user_version=5;
        INSERT INTO sources (id,kind,name,root_uri,created_at) VALUES (3,'local_dir','Test','local://test',0);
        INSERT INTO thumbnails VALUES (42,'lys:key','thumb.webp','lys_preview',1,256,256,0);
        INSERT INTO folders (id,source_id,rel_path,name,hero_thumb_id) VALUES (7,3,'','Test',42);
        INSERT INTO models (id,source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,fingerprint,hero_thumb_id,updated_at)
            VALUES (11,3,7,'folder_pack','local://test/pack','Archive','pack','fingerprint',42,0);
        INSERT INTO files (id,model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id)
            VALUES (21,11,3,7,'local://test/pack/scene.lyt','pack/scene.lyt','scene.lyt','lyt','local_resident',60,42);
        INSERT INTO file_references (file_id,ord,ref_path) VALUES (21,0,'mesh.stl');
        INSERT INTO files_fts (rowid,file_id,model_id,filename) VALUES (21,21,11,'scene');
        INSERT INTO models_fts (rowid,model_id,title) VALUES (11,11,'Archive');").unwrap();
    drop(v5);

    let db = Database::open(&path).unwrap();
    db.with_reader(|c| {
        assert_eq!(c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?, 13);
        assert_no_unresolved_table(c)?;
        for sql in [
            "SELECT count(*) FROM sources WHERE id=3 AND root_uri='local://test'",
            "SELECT count(*) FROM folders WHERE id=7 AND source_id=3 AND hero_thumb_id=42 AND scrub_json IS NULL",
            "SELECT count(*) FROM models WHERE id=11 AND folder_id=7 AND hero_thumb_id=42 AND fingerprint='fingerprint' AND taxonomy_version=0",
            "SELECT count(*) FROM files WHERE id=21 AND model_id=11 AND thumb_id=42 AND uri='local://test/pack/scene.lyt'",
            "SELECT count(*) FROM thumbnails WHERE id=42 AND rel_webp_path='thumb.webp'",
            "SELECT count(*) FROM file_references WHERE file_id=21 AND ord=0 AND ref_path='mesh.stl'",
            "SELECT count(*) FROM files_fts WHERE files_fts MATCH 'scene' AND rowid=21 AND file_id=21 AND model_id=11",
            "SELECT count(*) FROM models_fts WHERE models_fts MATCH 'archive' AND rowid=11 AND model_id=11",
        ] {
            assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, 1, "{sql}");
        }
        for (index, columns) in [
            ("idx_models_taxonomy_version", ["taxonomy_version", "source_id"]),
            ("idx_model_tags_model", ["model_id", "is_excluded"]),
        ] {
            let actual = c.prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")?
                .query_map([index], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(actual, columns);
        }
        Ok(())
    }).unwrap();

    use meshcatalog_core::{
        pipeline::{run_pending_taxonomy, PauseGate},
        taxonomy::TAXONOMY_RULES_VERSION,
    };
    use tokio_util::sync::CancellationToken;
    assert_eq!(db.sources_with_pending_taxonomy().unwrap(), [3]);
    assert_eq!(
        run_pending_taxonomy(
            &db,
            3,
            &CancellationToken::new(),
            &PauseGate::default(),
            &mut common::Events::default()
        )
        .unwrap(),
        1
    );
    assert!(db.sources_with_pending_taxonomy().unwrap().is_empty());
    db.with_reader(|c| {
        assert_eq!(c.query_row("SELECT taxonomy_version FROM models WHERE id=11 AND hero_thumb_id=42 AND fingerprint='fingerprint'", [], |r| r.get::<_, i64>(0))?, TAXONOMY_RULES_VERSION);
        for sql in [
            "SELECT count(*) FROM files WHERE id=21 AND model_id=11 AND thumb_id=42",
            "SELECT count(*) FROM file_references WHERE file_id=21 AND ref_path='mesh.stl'",
            "SELECT count(*) FROM files_fts WHERE files_fts MATCH 'scene' AND rowid=21",
            "SELECT count(*) FROM models_fts WHERE models_fts MATCH 'tags_it_en:resina' AND rowid=11",
        ] {
            assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, 1, "{sql}");
        }
        Ok(())
    }).unwrap();
}

#[test]
fn database_syncs_controlled_tags_and_preserves_existing_ids() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let db = Database::open(&path).unwrap();
    let snapshot = |db: &Database| {
        db.with_reader(|c| {
            let tags = c
                .prepare("SELECT id,facet,slug,label_it,label_en FROM tags ORDER BY id")?
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(tags)
        })
        .unwrap()
    };
    let original = snapshot(&db);
    for (facet, count) in [
        ("print_tech", 3),
        ("category", 6),
        ("theme", 8),
        ("support_state", 4),
        ("scale", 6),
    ] {
        assert_eq!(
            original.iter().filter(|tag| tag.1 == facet).count(),
            count,
            "{facet}"
        );
    }
    assert!(original
        .iter()
        .any(|tag| tag.1 == "creator" && tag.2 == "artisan_guild"));
    let resin = original
        .iter()
        .find(|tag| tag.1 == "print_tech" && tag.2 == "resin")
        .unwrap();
    assert_eq!((resin.3.as_str(), resin.4.as_str()), ("Resina", "Resin"));
    db.with_writer(|c| {
        c.execute("UPDATE tags SET label_it='Old IT', label_en='Old EN' WHERE id=?1", [resin.0])?;
        c.execute("INSERT INTO fingerprint_overrides(fingerprint,tag_id,updated_at) VALUES ('fingerprint',?1,0)", [resin.0])?;
        Ok(())
    }).unwrap();
    drop(db);
    for _ in 0..2 {
        let reopened = Database::open(&path).unwrap();
        assert_eq!(snapshot(&reopened), original);
        reopened
            .with_reader(|c| {
                assert_eq!(
                    c.query_row(
                        "SELECT tag_id FROM fingerprint_overrides WHERE fingerprint='fingerprint'",
                        [],
                        |r| r.get::<_, i64>(0)
                    )?,
                    resin.0
                );
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn embedded_taxonomy_references_only_controlled_tags() {
    use meshcatalog_core::{
        contracts::FacetKey,
        taxonomy::{dictionary, TAXONOMY_RULES_VERSION},
    };
    use std::collections::BTreeSet;

    let rules = dictionary();
    assert_eq!(TAXONOMY_RULES_VERSION, 4);
    for (facet, slugs) in [
        (FacetKey::PrintTech, &["resin", "fdm", "unknown"][..]),
        (
            FacetKey::Category,
            &[
                "miniature",
                "scenery",
                "creature_vehicle",
                "bust_statue",
                "base_bit",
                "functional",
            ],
        ),
        (
            FacetKey::Theme,
            &[
                "fantasy",
                "scifi",
                "grimdark",
                "historical",
                "horror",
                "cyberpunk_modern",
                "anime_pop",
                "everyday_tech",
            ],
        ),
        (
            FacetKey::SupportState,
            &["presupported", "unsupported", "mixed", "slicer_project"],
        ),
        (
            FacetKey::Scale,
            &["28mm", "32mm", "75mm", "1_10", "1_6", "terrain_28mm"],
        ),
    ] {
        assert_eq!(
            rules
                .tags(facet)
                .iter()
                .map(|tag| tag.slug.as_str())
                .collect::<Vec<_>>(),
            slugs
        );
    }
    let mut pairs = BTreeSet::new();
    for (facet, tag) in rules.vocabulary() {
        assert!(pairs.insert((facet, tag.slug.as_str())));
        assert!(!tag.label_it.is_empty() && !tag.label_en.is_empty());
    }
    for slug in ["onepagerules", "dragons_rest"] {
        assert!(rules.tag(FacetKey::Creator, slug).is_some());
    }
    let mut aliases = BTreeSet::new();
    for creator in rules.tags(FacetKey::Creator) {
        assert!(!creator.aliases.is_empty());
        for alias in &creator.aliases {
            assert!(alias
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b' '));
            assert!(aliases.insert(alias), "duplicate alias: {alias}");
        }
        for (&facet, slug) in &creator.priors {
            assert!(rules.tag(facet, slug).is_some(), "unknown prior: {slug}");
        }
    }
    assert!(rules
        .tag(FacetKey::Creator, "artisan_guild")
        .unwrap()
        .aliases
        .iter()
        .any(|alias| alias == "ag"));
    assert!(rules.tag(FacetKey::Creator, "unknown_studio").is_none());
    for rule in &rules.query_expansions {
        assert!(rules.tag(rule.facet, &rule.slug).is_some());
        assert!(!rule.phrases.is_empty() && !rule.synonyms.is_empty());
    }
    assert!(rules
        .query_expansions
        .iter()
        .any(|rule| rule.facet == FacetKey::SupportState
            && rule.slug == "presupported"
            && rule.phrases.iter().any(|word| word == "già supportato")));
    let patterns = regex::RegexSet::new(&rules.release_patterns).unwrap();
    for release in [
        "2024-11",
        "2025_03",
        "Nov24",
        "March_2025",
        "Vol.12",
        "Wave_3",
        "Release_04",
    ] {
        assert!(patterns.is_match(release), "{release}");
    }
    assert!(!patterns.is_match("King Thror"));
    assert!(rules.weights.path_ancestor < rules.weights.path_intermediate);
    assert!(rules.weights.path_intermediate < rules.weights.path_leaf);
}

#[test]
fn database_rejects_future_schema_without_changing_its_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", 14).unwrap();
    assert!(matches!(
        Database::open(&path),
        Err(meshcatalog_core::error::IpcError::UnsupportedSchema(14))
    ));
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        14
    );
}

fn install_legacy_schema(conn: &Connection, version: usize) {
    for sql in [
        include_str!("../migrations/001_initial_schema.sql"),
        include_str!("../migrations/002_allow_unassociated_images.sql"),
        include_str!("../migrations/003_folder_visibility.sql"),
        include_str!("../migrations/004_m2_thumbnails_and_geometry.sql"),
        include_str!("../migrations/005_m2_zup_and_sliced_3mf.sql"),
        include_str!("../migrations/006_m3_taxonomy_and_smart_folders.sql"),
        include_str!("../migrations/007_unresolved_model_overrides.sql"),
        include_str!("../migrations/008_m4_dropbox_connector.sql"),
        include_str!("../migrations/009_remote_archive_budget.sql"),
        include_str!("../migrations/010_shared_archive_budget.sql"),
        include_str!("../migrations/011_retry_mesh_previews.sql"),
    ]
    .into_iter()
    .take(version)
    {
        conn.execute_batch(sql).unwrap();
    }
    conn.pragma_update(None, "user_version", version as i64)
        .unwrap();
}

fn seed_legacy_files(conn: &Connection) {
    conn.execute_batch("INSERT INTO sources (id,kind,name,root_uri,created_at,last_error)
        VALUES (1,'local_dir','Missing','local://missing',0,'Geometria non valida.');
        INSERT INTO models (id,source_id,container_kind,canonical_uri,display_title,raw_name,fingerprint,taxonomy_version,updated_at)
        VALUES (7,1,'single_file','local://missing/a.stl','Title','a.stl','fingerprint',3,0);
        INSERT INTO files (id,model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,geometry_state)
        VALUES (10,7,1,'local://missing/a.stl','a.stl','a.stl','stl','local_resident',8,'failed'),
               (11,NULL,1,'local://missing/a.png','a.png','a.png','png','local_resident',3,'not_applicable');
        INSERT INTO models_fts (rowid,model_id,title) VALUES (7,7,'Legacy');
        INSERT INTO files_fts (rowid,file_id,model_id,filename) VALUES (10,10,7,'Legacy'),(11,11,NULL,'Legacy');").unwrap();
}

#[test]
fn upgrades_v12_without_reading_or_replacing_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("v12.db");
    let cache_path = tmp.path().join("old.webp");
    let backup_db = tmp.path().join("backup.db");
    let backup_cache = tmp.path().join("backup.webp");
    let original = b"not decodable; migration must leave it alone";
    std::fs::write(&cache_path, original).unwrap();
    let v12 = Connection::open(&db_path).unwrap();
    install_legacy_schema(&v12, 11);
    seed_legacy_files(&v12);
    v12.execute_batch(include_str!("../migrations/012_file_search_version.sql"))
        .unwrap();
    v12.execute_batch("PRAGMA user_version=12;
        INSERT INTO thumbnails VALUES (42,'wgpu_v2:test','old.webp','wgpu_render',4,1024,256,0);
        UPDATE files SET thumb_id=42 WHERE id=10;
        UPDATE models SET hero_thumb_id=42 WHERE id=7;
        INSERT INTO tags VALUES (1,'category','tag','Tag','Tag');
        INSERT INTO model_tags(model_id,tag_id,origin) VALUES(7,1,'user_override');
        INSERT INTO fingerprint_overrides(fingerprint,tag_id,updated_at) VALUES('fingerprint',1,0);").unwrap();
    drop(v12);
    std::fs::copy(&db_path, &backup_db).unwrap();
    std::fs::copy(&cache_path, &backup_cache).unwrap();

    let db = Database::open(&db_path).unwrap();
    db.with_writer(|c| {
        assert_eq!(c.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))?, "wal");
        for (sql, expected) in [
            ("PRAGMA user_version", 13),
            ("SELECT count(*) FROM thumbnail_analysis", 0),
            ("SELECT count(*) FROM thumbnails WHERE id=42 AND rel_webp_path='old.webp'", 1),
            ("SELECT count(*) FROM files WHERE id=10 AND model_id=7 AND thumb_id=42 AND geometry_state='failed'", 1),
            ("SELECT count(*) FROM models WHERE id=7 AND taxonomy_version=3 AND hero_thumb_id=42 AND cover_rank_version=0", 1),
            ("SELECT count(*) FROM sources WHERE id=1 AND folder_preview_version=0", 1),
            ("SELECT count(*) FROM files_fts WHERE files_fts MATCH 'legacy'", 2),
            ("SELECT count(*) FROM model_tags WHERE model_id=7 AND origin='user_override'", 1),
            ("SELECT count(*) FROM fingerprint_overrides WHERE fingerprint='fingerprint'", 1),
        ] {
            assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, expected, "{sql}");
        }
        for values in ["42,0,'valid',2,1", "42,1,'valid',1.5,1", "42,1,'valid',4,1",
                       "42,1,'invalid',0,1", "42,1,'unavailable',3,1", "42,1,'unknown',NULL,NULL",
                       "42,1,'valid',NULL,0.5", "999,1,'valid',NULL,NULL"] {
            assert_eq!(c.execute(&format!("INSERT INTO thumbnail_analysis VALUES ({values})"), []).unwrap_err().sqlite_error_code(), Some(ErrorCode::ConstraintViolation));
        }
        c.execute("INSERT INTO thumbnail_analysis VALUES (42,1,'valid',2,30)", [])?;
        assert!(c.execute("UPDATE thumbnails SET rel_webp_path='other.webp' WHERE id=42", []).is_err());
        c.execute("DELETE FROM thumbnails WHERE id=42", [])?;
        assert_eq!(c.query_row("SELECT count(*) FROM thumbnail_analysis", [], |r| r.get::<_, i64>(0))?, 0);
        Ok(())
    }).unwrap();
    drop(db);
    assert_eq!(std::fs::read(&cache_path).unwrap(), original);
    let restored = tmp.path().join("restored.db");
    let restored_cache = tmp.path().join("restored.webp");
    std::fs::copy(backup_db, &restored).unwrap();
    std::fs::copy(backup_cache, &restored_cache).unwrap();
    let conn = Connection::open(restored).unwrap();
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        12
    );
    assert_eq!(
        conn.query_row("SELECT thumb_id FROM files WHERE id=10", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        42
    );
    assert_eq!(std::fs::read(restored_cache).unwrap(), original);
}

#[test]
fn upgrades_real_v11_additively_and_does_not_repeat_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v11.db");
    let conn = Connection::open(&path).unwrap();
    install_legacy_schema(&conn, 11);
    seed_legacy_files(&conn);
    drop(conn);
    for (associated, loose) in [(0, 0), (4, 0)] {
        Database::open(&path).unwrap().with_writer(|c| {
            assert_eq!(c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?, 13);
            let files = c.prepare("SELECT id,model_id,search_version FROM files ORDER BY id")?
                .query_map([], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,Option<i64>>(1)?, r.get::<_,i64>(2)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(files, [(10, Some(7), associated), (11, None, loose)]);
            for (sql, count) in [
                ("SELECT count(*) FROM files_fts WHERE files_fts MATCH 'legacy' AND file_id=rowid", 2),
                ("SELECT count(*) FROM models_fts WHERE models_fts MATCH 'legacy' AND model_id=rowid", 1),
                ("SELECT count(*) FROM models WHERE id=7 AND fingerprint='fingerprint' AND taxonomy_version=3", 1),
            ] {
                assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, count);
            }
            c.execute("UPDATE files SET search_version=4 WHERE id=10", [])?;
            Ok(())
        }).unwrap();
    }
}

#[test]
fn v11_existing_catalog_recovers_both_fts_without_reimport() {
    use meshcatalog_core::{
        pipeline::{run_pending_taxonomy, PauseGate},
        taxonomy::TAXONOMY_RULES_VERSION,
    };
    use tokio_util::sync::CancellationToken;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v11.db");
    let conn = Connection::open(&path).unwrap();
    install_legacy_schema(&conn, 11);
    seed_legacy_files(&conn);
    drop(conn);

    let db = Database::open(&path).unwrap();
    assert_eq!(db.sources_with_pending_taxonomy().unwrap(), [1]);
    assert_eq!(
        run_pending_taxonomy(
            &db,
            1,
            &CancellationToken::new(),
            &PauseGate::default(),
            &mut common::Events::default()
        )
        .unwrap(),
        2
    );
    drop(db);
    let db = Database::open(&path).unwrap();
    assert!(db.sources_with_pending_taxonomy().unwrap().is_empty());
    db.with_reader(|c| {
        for (sql, expected) in [
            ("SELECT count(*) FROM files_fts WHERE files_fts MATCH 'legacy'", 0),
            ("SELECT count(*) FROM models_fts WHERE models_fts MATCH 'legacy'", 0),
            ("SELECT count(*) FROM files_fts WHERE files_fts MATCH 'filename:a' AND file_id=rowid", 2),
            ("SELECT count(*) FROM models_fts WHERE models_fts MATCH 'title:a' AND rowid=7", 1),
        ] {
            assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, expected, "{sql}");
        }
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE search_version=?1", [TAXONOMY_RULES_VERSION], |r| r.get::<_, i64>(0))?, 2);
        Ok(())
    }).unwrap();
}

#[test]
fn conflicting_v13_column_rolls_back_new_tables_and_markers() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("blocked-v13.db");
    let conn = Connection::open(&path).unwrap();
    install_legacy_schema(&conn, 11);
    conn.execute_batch(include_str!("../migrations/012_file_search_version.sql"))
        .unwrap();
    conn.execute_batch("PRAGMA user_version=12; ALTER TABLE sources ADD COLUMN folder_preview_version INTEGER DEFAULT 6;").unwrap();
    assert!(Database::open(&path).is_err());
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        12
    );
    assert_eq!(conn.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN ('thumbnail_analysis','thumbnail_retired_blobs','ready_thumbnails')",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM pragma_table_info('models') WHERE name='cover_rank_version'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}

#[test]
fn failing_v12_rolls_back_earlier_pending_migration_in_same_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("blocked.db");
    let conn = Connection::open(&path).unwrap();
    install_legacy_schema(&conn, 10);
    seed_legacy_files(&conn);
    conn.execute(
        "ALTER TABLE files ADD COLUMN search_version INTEGER DEFAULT 6",
        [],
    )
    .unwrap();
    assert!(Database::open(&path).is_err());
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        10
    );
    assert_eq!(
        conn.query_row(
            "SELECT geometry_state,search_version FROM files WHERE id=10",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        )
        .unwrap(),
        ("failed".into(), 6)
    );
}
