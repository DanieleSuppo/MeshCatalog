mod common;

use std::{
    fs,
    io::Write,
    time::{Duration, Instant},
};

use common::{Events, Fixture};
use meshcatalog_core::{pipeline::run_scan, scanner::attr_guard::OsMetadataInspector};
use tokio_util::sync::CancellationToken;
use zip::{write::SimpleFileOptions, ZipWriter};

use meshcatalog_core::{
    contracts::{
        SearchItemDto, SearchQuery, SearchResultPage, SourceFilter, SourceKind, TagOrigin, ViewMode,
    },
    db::Database,
};

fn query(text: &str) -> SearchQuery {
    SearchQuery {
        text: text.into(),
        view_mode: ViewMode::Models,
        source_filter: SourceFilter::All,
        source_id: None,
        folder_id: None,
        facets: Default::default(),
        limit: 96,
        offset: 0,
    }
}

fn catalog(bulk: bool) -> (tempfile::TempDir, Database) {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("catalog.db")).unwrap();
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "INSERT INTO sources (id,kind,name,root_uri,created_at) VALUES
                (1,'local_dir','Library','local://library',0),(2,'dropbox','Cloud','dropbox://cloud',0);
             INSERT INTO folders (id,source_id,parent_id,rel_path,name) VALUES
                (1,1,NULL,'','Library'),(2,1,1,'UnknownStudio','UnknownStudio'),
                (3,1,2,'UnknownStudio/Wave','Wave'),(4,1,1,'Other','Other'),(5,2,NULL,'','Cloud');
             INSERT INTO models (id,source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,file_count,updated_at) VALUES
                (1,1,3,'folder_pack','local://library/UnknownStudio/Wave/Ranger','Elven Ranger','Elven_Ranger',2,0),
                (2,1,3,'single_file','local://library/UnknownStudio/Wave/Corridor','SciFi Corridor Wall','SciFi_Corridor_Wall.stl',1,0),
                (3,1,3,'single_file','local://library/UnknownStudio/Wave/Bust','Dwarf Bust','Dwarf_Bust_Presupported.lys',1,0),
                (4,1,4,'single_file','local://library/Other/Gridfinity','Gridfinity Tray','Gridfinity_Tray.3mf',1,0),
                (5,1,3,'folder_pack','local://library/UnknownStudio/Wave/Town','Citta Medieval Gate','Citta_Medieval_Gate',2,0),
                (6,2,5,'single_file','dropbox://cloud/Marine','Sci-Fi Marine','Sci-Fi_Marine.stl',1,0),
                (7,1,4,'single_file','local://library/Other/Thror','King-Thror','King-Thror.stl',1,0);
             INSERT INTO files (id,model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes) VALUES
                (11,1,1,3,'local://library/Ranger/replacement.stl','replacement.stl','replacement.stl','stl','local_resident',32),
                (12,1,1,3,'local://library/Ranger/sword.stl','sword.stl','sword.stl','stl','local_resident',32),
                (21,2,1,3,'local://library/Corridor/wall.stl','wall.stl','wall.stl','stl','local_resident',32),
                (31,3,1,3,'local://library/Bust/dwarf.lys','dwarf.lys','dwarf.lys','lys','local_resident',32),
                (41,4,1,4,'local://library/Gridfinity/tray.3mf','tray.3mf','tray.3mf','3mf','local_resident',32),
                (51,5,1,3,'local://library/Town/gate.stl','gate.stl','gate.stl','stl','local_resident',32),
                (52,5,1,3,'local://library/Town/arch.stl','arch.stl','arch.stl','stl','local_resident',32),
                (61,6,2,5,'dropbox://cloud/Marine','Marine.stl','Marine.stl','stl','dropbox_remote',32),
                (71,7,1,4,'local://library/Other/Thror','King-Thror.stl','King-Thror.stl','stl','local_resident',32),
                (81,NULL,1,3,'local://library/UnknownStudio/Wave/cover.png','cover.png','cover.png','png','local_resident',32);
             WITH assignments(model_id,slug) AS (VALUES
                (1,'resin'),(1,'miniature'),(1,'fantasy'),(1,'32mm'),(1,'artisan_guild'),
                (2,'fdm'),(2,'scenery'),(2,'scifi'),
                (3,'resin'),(3,'bust_statue'),(3,'presupported'),
                (4,'fdm'),(4,'functional'),(5,'resin'),(5,'scenery'),(6,'resin'),(6,'miniature'),(6,'scifi'))
             INSERT INTO model_tags(model_id,tag_id,origin,confidence,evidence_json)
             SELECT model_id,id,'auto',0.85,'{\"motivationIt\":\"Rilevato dal percorso\"}' FROM assignments JOIN tags USING(slug);
             INSERT INTO model_tags(model_id,tag_id,origin,confidence,is_excluded)
             SELECT 1,id,'user_override',1,1 FROM tags WHERE slug='horror';
             INSERT INTO model_tags(model_id,tag_id,origin,confidence,evidence_json)
             SELECT 1,id,'user_override',1,'{\"motivationIt\":\"Aggiunto manualmente dall''utente\"}' FROM tags WHERE slug='28mm';",
        )?;
        if bulk {
            // 10,240 packs across branches and both source kinds, 5 files per pack,
            // with common and selective matches and overlapping tags across all six facets.
            tx.execute_batch(
                "WITH RECURSIVE n(x) AS (VALUES(100) UNION ALL SELECT x+1 FROM n WHERE x<227)
                 INSERT INTO folders(id,source_id,parent_id,rel_path,name)
                 SELECT x, CASE WHEN x%4=0 THEN 2 ELSE 1 END,
                    CASE WHEN x%4=0 THEN 5 WHEN x%4=1 THEN 2 ELSE 4 END,
                    'Wave ' || x,'Wave ' || x FROM n;
                 WITH RECURSIVE n(x) AS (VALUES(1000) UNION ALL SELECT x+1 FROM n WHERE x<11239)
                 INSERT INTO models(id,source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,file_count,updated_at)
                 SELECT x,f.source_id,f.id,'folder_pack', s.root_uri || '/' || f.rel_path || '/' || x,
                    CASE x%5 WHEN 0 THEN 'Elven Hero Fantasy'
                    WHEN 1 THEN 'SciFi Corridor Wall' WHEN 2 THEN 'Dwarf Bust Presupported'
                    WHEN 3 THEN 'Gridfinity Tray' ELSE 'Citta Medieval Gate' END || ' ' || x,
                    'Pack_' || x,5,0 FROM n JOIN folders f ON f.id=100+x%128 JOIN sources s ON s.id=f.source_id;
                 WITH parts(n,name,ext) AS (VALUES (1,'Body.stl','stl'),(2,'Base.stl','stl'),
                    (3,'Supported.stl','stl'),(4,'Plate.3mf','3mf'),(5,'Cover.png','png'))
                 INSERT INTO files(id,model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes)
                 SELECT id*10+n,id,source_id,folder_id,canonical_uri || '/' || name,name,name,ext,
                    CASE source_id WHEN 1 THEN 'local_resident' ELSE 'dropbox_remote' END,2048
                 FROM models CROSS JOIN parts WHERE id>=1000;
                 INSERT INTO model_tags(model_id,tag_id,origin,confidence)
                 SELECT m.id,t.id,'auto',0.85 FROM models m CROSS JOIN tags t WHERE m.id>=1000 AND t.slug IN (
                    CASE WHEN m.id%5 IN (1,3,4) THEN 'fdm' ELSE 'resin' END,
                    CASE m.id%5 WHEN 0 THEN 'miniature' WHEN 2 THEN 'bust_statue' WHEN 3 THEN 'functional' ELSE 'scenery' END,
                    CASE m.id%5 WHEN 0 THEN 'fantasy' WHEN 1 THEN 'scifi' WHEN 2 THEN 'grimdark' WHEN 3 THEN 'everyday_tech' ELSE 'historical' END,
                    CASE WHEN m.id%5 IN (0,2) THEN 'presupported' ELSE 'unsupported' END,
                    CASE WHEN m.id%3=0 THEN '28mm' ELSE '32mm' END,
                    CASE WHEN m.id%3=0 THEN 'artisan_guild' ELSE 'onepagerules' END);",
            )?;
        }
        tx.execute_batch(
            "INSERT INTO models_fts (rowid,model_id,title,path_tokens,file_tokens,tags_it_en)
             SELECT m.id,m.id,m.display_title || ' ' || m.raw_name,m.canonical_uri,
                (SELECT group_concat(f.filename || ' ' || f.ext,' ') FROM files f WHERE f.model_id=m.id),
                (SELECT group_concat(t.label_it || ' ' || t.label_en || ' ' || t.slug,' ')
                 FROM model_tags mt JOIN tags t ON t.id=mt.tag_id WHERE mt.model_id=m.id AND mt.is_excluded=0)
             FROM models m;
             INSERT INTO files_fts (rowid,file_id,model_id,filename,rel_path,ext)
             SELECT id,id,model_id,filename,rel_path,ext FROM files;",
        )?;
        tx.commit()?;
        Ok(())
    }).unwrap();
    (tmp, db)
}

fn ids(page: &SearchResultPage) -> Vec<i64> {
    let mut ids: Vec<_> = page
        .items
        .iter()
        .map(|item| match item {
            SearchItemDto::Model(m) => m.id,
            SearchItemDto::File(f) => f.id,
        })
        .collect();
    ids.sort_unstable();
    ids
}

fn counts<'a>(page: &'a SearchResultPage, facet: &str) -> Vec<(&'a str, i64)> {
    page.facet_counts[facet]
        .iter()
        .map(|c| (c.slug.as_str(), c.count))
        .collect()
}

fn subject_catalog() -> (tempfile::TempDir, Database) {
    let (tmp, db) = catalog(false);
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "INSERT INTO folders (id,source_id,parent_id,rel_path,name) VALUES
                (8,1,1,'Cases','Cases'),(9,1,8,'Cases/Knight','Knight');
             INSERT INTO models (id,source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,updated_at) VALUES
                (101,1,8,'folder_pack','local://library/Cases/Z','Zulu Dragon','BlueDragon32mm_AB007',0),
                (102,1,8,'folder_pack','local://library/Cases/B','Beta Dragon','BLUE-DRAGON_32mm_AB008',0),
                (103,1,8,'folder_pack','local://library/Cases/G','Gamma Dragon','Blue_Dragon_75mm_AB0071',0),
                (104,1,8,'folder_pack','local://library/Cases/K','Alpha Kit','Kit',0),
                (105,1,8,'folder_pack','local://library/Cases/T','Aardvark Tower','Tower',0),
                (106,1,9,'folder_pack','local://library/Cases/Knight','Knight','Knight',0),
                (107,1,8,'folder_pack','local://library/Cases/W','Wall','Wall',0),
                (108,1,8,'folder_pack','local://library/Cases/I','Ice Wizard','IceWizard',0),
                (109,1,8,'folder_pack','local://library/Cases/D','Dwarf King','DwarfKing',0),
                (110,1,8,'folder_pack','local://library/Cases/S','Goblin Scout','GoblinScout',0),
                (111,1,8,'folder_pack','local://library/Cases/C','Code','AB7',0);
             WITH names(id,model,name) AS (VALUES (1011,101,'Z body'),(1021,102,'B body'),(1031,103,'G body'),
                (1041,104,'A Dragon Wing'),(1042,104,'Cross'),(1043,104,'Member'),(1051,105,'A tower'),
                (1061,106,'Knight'),(1071,107,'Wall'),(1081,108,'Wizard'),(1091,109,'Dwarf'),(1101,110,'Goblin'),(1111,111,'AB7'))
             INSERT INTO files(id,model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes)
             SELECT n.id,m.id,1,m.folder_id,m.canonical_uri || '/' || n.name || '.stl',n.name || '.stl',n.name || '.stl','stl','local_resident',32
             FROM names n JOIN models m ON m.id=n.model;
             INSERT INTO files_fts(rowid,file_id,model_id,filename,ext,rel_path)
             SELECT id,id,model_id,filename,ext,CASE model_id WHEN 105 THEN 'dragon valley' ELSE 'cases' END FROM files WHERE id>=1000;
             INSERT INTO models_fts(rowid,model_id,title,path_tokens,file_tokens,tags_it_en) VALUES
                (101,101,'blue dragon 32 mm ab 007 ʬmeshcatalogboundary ab007 ʬmeshcatalogboundary 32mm','cases','z body','fantasy'),
                (102,102,'blue dragon 32mm ab008','cases','b body','fantasy'),
                (103,103,'blue dragon 75mm ab0071','cases','g body','fantasy'),
                (104,104,'kit','cases','dragon wing ʬmeshcatalogboundary cross ʬmeshcatalogboundary member','fantasy'),
                (105,105,'tower','dragon valley','a tower','fantasy'),
                (106,106,'knight','cases qz009','knight','fantasy dragon wizard'),
                (107,107,'wall','cases','wall','dragons rest'),
                (108,108,'ice wizard','cases','wizard','fantasy'),(109,109,'dwarf king','cases','dwarf','fantasy'),
                (110,110,'goblin scout','cases','goblin','fantasy'),(111,111,'ab7','cases','ab7','');
             INSERT INTO model_tags(model_id,tag_id,origin,confidence)
             SELECT m.id,t.id,'auto',0.85 FROM models m CROSS JOIN tags t
             WHERE (m.id IN (101,102,103,104,105,106,108,109,110) AND t.slug='fantasy')
                OR (m.id=107 AND t.slug IN ('dragons_rest','scenery')) OR (m.id=105 AND t.slug='scenery')
                OR (m.id=106 AND t.slug='miniature');",
        )?;
        tx.commit()?;
        Ok(())
    }).unwrap();
    (tmp, db)
}

fn ordered_ids(items: &[SearchItemDto]) -> Vec<i64> {
    items
        .iter()
        .map(|item| match item {
            SearchItemDto::Model(m) => m.id,
            SearchItemDto::File(f) => f.id,
        })
        .collect()
}

#[test]
fn conjunction_ranks_by_weakest_required_proof_before_offset() {
    let (_tmp, db) = subject_catalog();
    db.with_writer(|c| Ok(c.execute_batch(
        "UPDATE models_fts SET file_tokens=file_tokens || ' marker' WHERE rowid BETWEEN 101 AND 105;
         UPDATE files_fts SET filename=filename || ' marker' WHERE rowid IN (1011,1021,1031,1041,1051);",
    )?)).unwrap();
    for (view_mode, expected) in [
        (ViewMode::Models, [104, 102, 103, 101, 105]),
        (ViewMode::Files, [1041, 1021, 1031, 1011, 1051]),
    ] {
        let mut q = query("dragon marker");
        q.folder_id = Some(8);
        q.view_mode = view_mode;
        q.limit = 2;
        for offset in [0, 2, 4, 6] {
            q.offset = offset;
            let page = db.search_catalog(&q).unwrap();
            // Component evidence for marker ties title and component; context remains last.
            assert_eq!(
                ordered_ids(&page.items),
                expected
                    .iter()
                    .copied()
                    .skip(offset as usize)
                    .take(2)
                    .collect::<Vec<_>>()
            );
            assert_eq!((page.total_models, page.total_files), (5, 5));
        }
    }
}

#[test]
fn subjects_rank_globally_without_broad_tags_or_sibling_phrases() {
    let (_tmp, db) = subject_catalog();
    for (view, ranked) in [
        (ViewMode::Models, [102, 103, 101, 104, 105]),
        (ViewMode::Files, [1021, 1031, 1011, 1041, 1051]),
    ] {
        for text in ["drago", "draghi", "dragon", "dragons"] {
            let mut q = query(text);
            q.folder_id = Some(8);
            q.view_mode = view;
            q.limit = 2;
            for offset in [0, 2, 4, 6] {
                q.offset = offset;
                let page = db.search_catalog(&q).unwrap();
                assert_eq!(
                    (page.total_models, page.total_files),
                    (5, 5),
                    "{view:?} {text}"
                );
                assert_eq!(
                    ordered_ids(&page.items),
                    ranked
                        .iter()
                        .copied()
                        .skip(offset as usize)
                        .take(2)
                        .collect::<Vec<_>>()
                );
            }
        }
        for (text, models, files) in [
            ("wizard", &[108][..], &[1081][..]),
            ("mago", &[108], &[1081]),
            ("nano", &[109], &[1091]),
            ("dwarves", &[109], &[1091]),
            ("goblin", &[110], &[1101]),
            ("blue dragon 32mm", &[101, 102], &[1011, 1021]),
            ("bluedragon", &[101, 102, 103], &[1011, 1021, 1031]),
            ("AB007", &[101], &[1011]),
            ("AB008", &[102], &[1021]),
            ("AB0071", &[103], &[1031]),
            ("AB7", &[111], &[1111]),
            ("pupazzetti fantasy", &[106], &[1061]),
            ("scenario", &[105, 107], &[1051, 1071]),
            ("drag valley", &[105], &[1051]),
            ("dragon NOT \"wing\"* OR {title}:knight", &[], &[]),
        ] {
            let mut q = query(text);
            q.folder_id = Some(8);
            q.view_mode = view;
            assert_eq!(
                ids(&db.search_catalog(&q).unwrap()),
                if view == ViewMode::Models {
                    models
                } else {
                    files
                },
                "{view:?} {text}"
            );
        }
    }
}

#[test]
fn an_atomic_support_phrase_cannot_match_across_members() {
    let (_tmp, db) = subject_catalog();
    let mut q = query("già supportato");
    q.folder_id = Some(8);
    for (tokens, models) in [
        ("gia ʬmeshcatalogboundary supportato", 0),
        ("gia supportato", 1),
    ] {
        db.with_writer(|conn| {
            conn.execute(
                "UPDATE models_fts SET file_tokens=?1 WHERE rowid=104",
                [tokens],
            )?;
            conn.execute("UPDATE files_fts SET filename='gia' WHERE rowid=1042", [])?;
            conn.execute(
                "UPDATE files_fts SET filename='supportato' WHERE rowid=1043",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let page = db.search_catalog(&q).unwrap();
        assert_eq!((page.total_models, page.total_files), (models, 0));
    }
}

#[test]
fn each_view_orders_by_the_weakest_required_concept_not_the_best_single_hit() {
    let (_tmp, db) = subject_catalog();
    db.with_writer(|conn| {
        conn.execute_batch(
            "UPDATE models_fts SET path_tokens='cases marker' WHERE rowid=101;
            UPDATE models_fts SET title=title || ' marker' WHERE rowid IN (104,105);",
        )?;
        Ok(())
    })
    .unwrap();
    for (view, ranked) in [
        (ViewMode::Models, [104, 105, 101]),
        (ViewMode::Files, [1041, 1051, 1011]),
    ] {
        let mut q = query("drago marker");
        q.view_mode = view;
        q.limit = 1;
        for (offset, id) in ranked.into_iter().enumerate() {
            q.offset = offset as u32;
            let page = db.search_catalog(&q).unwrap();
            assert_eq!((page.total_models, page.total_files), (3, 3));
            assert_eq!(ordered_ids(&page.items), [id]);
        }
    }
}

#[test]
fn ordinary_zero_offers_but_never_loads_affinity() {
    let (_tmp, db) = subject_catalog();
    for view in [ViewMode::Models, ViewMode::Files] {
        let mut q = query("drago");
        q.view_mode = view;
        q.folder_id = Some(9);
        let page = db.search_catalog(&q).unwrap();
        assert_eq!((page.total_models, page.total_files), (0, 0));
        let wire = serde_json::to_value(page).unwrap();
        assert_eq!(wire["canRequestAffinity"], true);
        assert!(wire.get("affinity").is_none());
    }
}

#[test]
fn affinity_is_gated_per_view_and_preserves_filters_codes_and_authors() {
    let (_tmp, db) = subject_catalog();
    for (view, knight) in [(ViewMode::Models, 106), (ViewMode::Files, 1061)] {
        let mut q = query("drago QZ009");
        q.view_mode = view;
        q.folder_id = Some(9);
        let page = db.search_catalog_with_affinity(&q, false).unwrap();
        assert!(page.can_request_affinity && page.affinity.is_none());
        let page = db.search_catalog_with_affinity(&q, true).unwrap();
        assert_eq!((page.total_models, page.total_files), (0, 0));
        assert!(page.items.is_empty() && page.subfolders.is_empty());
        assert!(page.facet_counts.values().all(Vec::is_empty));
        let affinity = page.affinity.unwrap();
        assert_eq!(affinity.total, 1);
        assert_eq!(ordered_ids(&affinity.items), [knight]);
        q.offset = 96;
        let after = db
            .search_catalog_with_affinity(&q, true)
            .unwrap()
            .affinity
            .unwrap();
        assert_eq!(after.total, 1);
        assert!(after.items.is_empty());
        for text in ["drago ZZZ999999", "drago Artisan Guild"] {
            q.text = text.into();
            assert_eq!(
                db.search_catalog_with_affinity(&q, true)
                    .unwrap()
                    .affinity
                    .unwrap()
                    .total,
                0
            );
        }
        q.text = "drago".into();
        q.facets.insert("category".into(), vec!["scenery".into()]);
        assert_eq!(
            db.search_catalog_with_affinity(&q, true)
                .unwrap()
                .affinity
                .unwrap()
                .total,
            0
        );
        q.facets.clear();
        q.folder_id = Some(8);
        let closed = db.search_catalog_with_affinity(&q, true).unwrap();
        assert!(!closed.can_request_affinity && closed.affinity.is_none());
        assert!(closed.items.is_empty()); // Offset cannot reopen the gate.
    }
    let mut q = query("drago cross");
    q.folder_id = Some(8);
    q.view_mode = ViewMode::Files;
    let page = db.search_catalog_with_affinity(&q, true).unwrap();
    assert_eq!((page.total_models, page.total_files), (1, 0));
    assert!(page.can_request_affinity);
    assert_eq!(ordered_ids(&page.affinity.unwrap().items), [1042]);
    db.override_model_tag(
        104,
        "theme",
        "fantasy",
        meshcatalog_core::contracts::TagOverrideAction::Exclude,
    )
    .unwrap();
    assert_eq!(
        db.search_catalog_with_affinity(&q, true)
            .unwrap()
            .affinity
            .unwrap()
            .total,
        0
    );
    db.with_writer(|conn| {
        conn.execute(
            "UPDATE files_fts SET filename='dragon cross' WHERE rowid=1042",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let page = db.search_catalog_with_affinity(&q, true).unwrap();
    assert_eq!(ordered_ids(&page.items), [1042]);
    assert!(!page.can_request_affinity && page.affinity.is_none());
}

#[test]
fn excluded_theme_suppresses_affinity_and_synonyms_but_not_the_literal_title() {
    let (_tmp, db) = subject_catalog();
    use meshcatalog_core::contracts::TagOverrideAction;
    db.override_model_tag(106, "theme", "fantasy", TagOverrideAction::Exclude)
        .unwrap();
    for view in [ViewMode::Models, ViewMode::Files] {
        let mut q = query("drago");
        q.view_mode = view;
        q.folder_id = Some(9);
        assert_eq!(
            db.search_catalog_with_affinity(&q, true)
                .unwrap()
                .affinity
                .unwrap()
                .total,
            0
        );
        q.text = "Fantasy".into();
        assert!(db.search_catalog(&q).unwrap().items.is_empty());
    }
    db.with_writer(|conn| {
        conn.execute(
            "UPDATE models_fts SET title='fantasy knight' WHERE rowid=106",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    for view in [ViewMode::Models, ViewMode::Files] {
        let mut q = query("Fantasy");
        q.view_mode = view;
        q.folder_id = Some(9);
        let page = db.search_catalog(&q).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!((page.total_models, page.total_files), (1, 1));
        assert!(counts(&page, "theme").is_empty());
    }
}

#[test]
fn real_projections_search_confirmed_creators_full_archive_names_and_support_variants() {
    let f = Fixture::new();
    let raw = "AG_2025_03_Dwarves_King_Thror_32mm_Presupported_v2.zip";
    for (path, members) in [
        (
            format!("Resina/Artisan Guild/2025-03/{raw}"),
            &["Torso.stl"][..],
        ),
        (
            "Supports/Vessel.zip".into(),
            &["Presupported/Panel.stl", "Un-Supported/Peg.stl"],
        ),
        ("Supports/Hollow.zip".into(), &["Panel.stl"]),
        (
            "Supports/Separate.zip".into(),
            &["Già.stl", "Supportato.stl"],
        ),
    ] {
        f.file(&path, b"");
        let mut zip = ZipWriter::new(fs::File::create(f.root.join(&path)).unwrap());
        for member in members {
            zip.start_file(*member, SimpleFileOptions::default())
                .unwrap();
            zip.write_all(member.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }
    for path in [
        "Dragon’s Rest/Wall.stl",
        "One Page Rules/Guard.stl",
        "OPR_2025-03/Scout.stl",
        "UnlistedStudio/Code/OPR-12.stl",
        "UnlistedStudio/Sculpt/Obelisk.stl",
    ] {
        f.file(path, b"mesh");
    }
    f.file("Supports/P02/Hollow/Presupported/Zebra.stl", b"mesh");
    f.file("Supports/P02/Hollow/Presupported/Yeti.stl", b"mesh");
    run_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    for view in [ViewMode::Models, ViewMode::Files] {
        for (text, models, files) in [
            ("Dragon’s Rest", &["Wall.stl"][..], &["Wall.stl"][..]),
            ("Dragon's Rest", &["Wall.stl"], &["Wall.stl"]),
            (
                "One Page Rules",
                &["Guard.stl", "Scout.stl"],
                &["Guard.stl", "Scout.stl"],
            ),
            (
                "OnePageRules",
                &["Guard.stl", "Scout.stl"],
                &["Guard.stl", "Scout.stl"],
            ),
            (
                "OPR",
                &["Guard.stl", "Scout.stl"],
                &["Guard.stl", "Scout.stl"],
            ),
            ("OPR-12", &["OPR-12.stl"], &["OPR-12.stl"]),
            ("OPR_12", &["OPR-12.stl"], &["OPR-12.stl"]),
            ("OPR-2025-03 Scout", &["Scout.stl"], &["Scout.stl"]),
            (raw, &[raw], &[raw, "Torso.stl"]),
            ("Artisan Guild King Thror", &[raw], &[raw, "Torso.stl"]),
            (
                "UnlistedStudio",
                &["OPR-12.stl", "Obelisk.stl"],
                &["OPR-12.stl", "Obelisk.stl"],
            ),
            ("dragon", &[], &[]),
            ("senza supporti", &["Vessel.zip"], &["Peg.stl"]),
            ("un supported", &["Vessel.zip"], &["Peg.stl"]),
        ] {
            let mut q = query(text);
            q.view_mode = view;
            let result = f.db.search_catalog(&q).unwrap();
            let mut names: Vec<_> = result
                .items
                .iter()
                .map(|item| match item {
                    SearchItemDto::Model(m) => m.raw_name.as_str(),
                    SearchItemDto::File(f) => f.filename.as_str(),
                })
                .collect();
            names.sort_unstable();
            assert_eq!(
                names,
                if view == ViewMode::Models {
                    models
                } else {
                    files
                },
                "{view:?} {text}"
            );
        }
        let mut q = query("già supportato");
        q.view_mode = view;
        q.folder_id = Some(
            f.db.with_reader(|conn| {
                Ok(conn.query_row(
                    "SELECT id FROM folders WHERE rel_path='Supports'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap(),
        );
        let supports = f.db.search_catalog(&q).unwrap();
        assert_eq!((supports.total_models, supports.total_files), (2, 3));
        let supported = if view == ViewMode::Models { 1 } else { 2 };
        assert_eq!(
            counts(&supports, "support_state"),
            [("presupported", supported), ("mixed", 1)]
        );
        if view == ViewMode::Files {
            let filenames: Vec<_> = supports
                .items
                .iter()
                .map(|item| match item {
                    SearchItemDto::File(file) => file.filename.as_str(),
                    _ => panic!("expected a file"),
                })
                .collect();
            // Direct inherited presupported beats the explicit member path of a mixed pack.
            assert_eq!(filenames, ["Yeti.stl", "Zebra.stl", "Panel.stl"]);
        }
        q.text = "OPR".into();
        q.folder_id = None;
        q.facets
            .insert("creator".into(), vec!["onepagerules".into()]);
        let studios = f.db.search_catalog(&q).unwrap();
        assert_eq!((studios.total_models, studios.total_files), (2, 2));
        assert_eq!(counts(&studios, "creator"), [("onepagerules", 2)]);
    }
}

#[test]
fn natural_queries_use_tags_phrases_and_safe_prefixes() {
    let (_tmp, db) = catalog(false);
    for (text, expected) in [
        ("pupazzetti fantasy", &[1][..]),
        ("scenari fantascienza", &[2]),
        ("resina", &[1, 3, 5, 6]),
        ("filamento", &[2, 4]),
        ("già supportato", &[3]),
        ("GIA SUPPORTATO", &[3]),
        ("gia\u{300} supportato", &[3]),
        ("pre-supportato", &[3]),
        ("pre-sup-ported", &[3]),
        ("busti", &[3]),
        ("città medievale", &[5]),
        ("sci-fi marine", &[6]),
        ("UnknownStudio", &[1, 2, 3, 5]),
        ("\"King-Thr\"*", &[7]),
        ("città::[medievale] \"", &[5]),
        ("\"*:+", &[]),
    ] {
        let page = db.search_catalog(&query(text)).unwrap();
        assert_eq!(ids(&page), expected, "{text}");
        assert!(page.subfolders.is_empty(), "{text}");
    }
}

#[test]
fn symbol_only_text_does_not_disable_an_active_facet() {
    let (_tmp, db) = catalog(false);
    for text in ["-", "🔥", "("] {
        let mut q = query(text);
        q.folder_id = Some(2);
        let no_facets = db.search_catalog(&q).unwrap();
        assert_eq!((no_facets.total_models, no_facets.total_files), (0, 0));
        assert!(no_facets.items.is_empty() && no_facets.subfolders.is_empty());

        q.facets.insert("print_tech".into(), vec!["resin".into()]);
        for (view, expected) in [
            (ViewMode::Models, &[1, 3, 5][..]),
            (ViewMode::Files, &[11, 12, 31, 51, 52][..]),
        ] {
            q.view_mode = view;
            let filtered = db.search_catalog(&q).unwrap();
            assert_eq!(ids(&filtered), expected, "{text}");
            assert_eq!((filtered.total_models, filtered.total_files), (3, 5));
            assert!(filtered.subfolders.is_empty());
            // Counts describe the current view, including every pertinent file in File view.
            assert_eq!(
                counts(&filtered, "print_tech")[0],
                ("resin", expected.len() as i64)
            );
        }
    }
}

#[test]
fn facets_apply_or_and_and_disjunctive_counts_in_scope() {
    let (_tmp, db) = catalog(false);
    let mut q = query("");
    q.facets = [
        ("print_tech".into(), vec!["resin".into(), "unknown".into()]),
        (
            "category".into(),
            vec!["scenery".into(), "miniature".into()],
        ),
    ]
    .into();
    let root = db.search_catalog(&q).unwrap();
    assert!(root.subfolders.is_empty());
    assert_eq!(ids(&root), [1, 5, 6]);
    assert_eq!((root.total_models, root.total_files), (3, 5));
    assert_eq!(
        counts(&root, "print_tech"),
        [("resin", 3), ("fdm", 1), ("unknown", 0)]
    );
    assert_eq!(
        counts(&root, "category"),
        [("miniature", 2), ("scenery", 1), ("bust_statue", 1)]
    );
    assert_eq!(counts(&root, "theme"), [("fantasy", 1), ("scifi", 1)]);
    q.folder_id = Some(2);
    q.source_id = Some(1);
    q.source_filter = SourceFilter::Local;
    let scoped = db.search_catalog(&q).unwrap();
    assert!(scoped.subfolders.is_empty());
    assert_eq!(ids(&scoped), [1, 5]);
    assert_eq!(
        counts(&scoped, "print_tech"),
        [("resin", 2), ("fdm", 1), ("unknown", 0)]
    );
    q.text = "città".into();
    q.limit = 1;
    q.offset = 1;
    let paged = db.search_catalog(&q).unwrap();
    assert!(paged.items.is_empty());
    assert_eq!(paged.total_models, 1);
    assert_eq!(
        counts(&paged, "category"),
        [("miniature", 0), ("scenery", 1)]
    );
    q.source_filter = SourceFilter::Dropbox;
    let incompatible = db.search_catalog(&q).unwrap();
    assert_eq!(incompatible.total_models, 0);
    assert_eq!(
        counts(&incompatible, "category"),
        [("miniature", 0), ("scenery", 0)]
    );
    q.folder_id = None;
    q.source_id = Some(2);
    q.text.clear();
    q.offset = 0;
    assert_eq!(ids(&db.search_catalog(&q).unwrap()), [6]);

    let mut q = query("Elven Ranger");
    q.facets = [("theme".into(), vec!["horror".into()])].into();
    let excluded = db.search_catalog(&q).unwrap();
    assert!(excluded.items.is_empty());
    assert_eq!(counts(&excluded, "theme"), [("fantasy", 1), ("horror", 0)]);
    q.facets = [("'); --".into(), vec!["raw".into()])].into();
    let unknown = db.search_catalog(&q).unwrap();
    assert!(unknown.items.is_empty());
    assert!(unknown.facet_counts.values().all(Vec::is_empty));
}

#[test]
fn file_search_inherits_parent_context_but_never_a_sibling_filename() {
    let (_tmp, db) = catalog(false);
    let mut q = query("pupazzetti fantasy");
    q.folder_id = Some(2);
    q.facets.insert("print_tech".into(), vec!["resin".into()]);
    assert_eq!(ids(&db.search_catalog(&q).unwrap()), [1]);
    q.view_mode = ViewMode::Files;
    let inherited = db.search_catalog(&q).unwrap();
    assert_eq!(ids(&inherited), [11, 12]);
    assert_eq!(counts(&inherited, "category"), [("miniature", 2)]);
    q.text = "pupazzetti replacement".into();
    assert_eq!(ids(&db.search_catalog(&q).unwrap()), [11]);
    q.text = "sword replacement".into();
    let siblings = db.search_catalog(&q).unwrap();
    assert_eq!(siblings.total_models, 1);
    assert_eq!(siblings.total_files, 0);
    assert!(siblings.items.is_empty());
    assert!(counts(&siblings, "category").is_empty());
    q.text = "cover".into();
    assert!(db.search_catalog(&q).unwrap().items.is_empty());
    q.facets.get_mut("print_tech").unwrap().clear();
    assert_eq!(ids(&db.search_catalog(&q).unwrap()), [81]);
    q.text.clear();
    q.folder_id = Some(3);
    assert!(ids(&db.search_catalog(&q).unwrap()).contains(&81));
}

#[test]
fn file_pages_keep_totals_and_nocase_id_order_even_when_empty() {
    let (_tmp, db) = catalog(false);
    db.with_writer(|conn| {
        conn.execute(
            "UPDATE files SET filename='REPLACEMENT.stl' WHERE id=12",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let mut q = query("pupazzetti fantasy");
    q.view_mode = ViewMode::Files;
    q.folder_id = Some(2);
    q.facets.insert("print_tech".into(), vec!["resin".into()]);
    for (limit, offset, expected) in [(1, 0, &[11][..]), (1, 1, &[12]), (1, 2, &[]), (0, 0, &[])] {
        q.limit = limit;
        q.offset = offset;
        let page = db.search_catalog(&q).unwrap();
        assert_eq!((page.total_models, page.total_files), (1, 2));
        assert_eq!(ids(&page), expected);
        assert_eq!(counts(&page, "category"), [("miniature", 2)]);
    }
}

#[test]
fn accented_ties_keep_every_id_across_three_pages_with_disjunctive_facets() {
    let (_tmp, db) = catalog(false);
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "WITH RECURSIVE n(id) AS (VALUES(2000) UNION ALL SELECT id+1 FROM n WHERE id<2198)
             INSERT INTO models(id,source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,file_count,updated_at,fingerprint)
             SELECT id,CASE id WHEN 2198 THEN 2 ELSE 1 END,CASE id WHEN 2198 THEN 5 ELSE 3 END,
             'folder_pack','synthetic://city/' || id,'Città','Città',2,0,'same-fingerprint' FROM n;
             WITH parts(n) AS (VALUES(1),(2))
             INSERT INTO files(id,model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes)
             SELECT m.id*10+n,m.id,m.source_id,m.folder_id,m.canonical_uri || '/' || n,'Part.stl','Part.stl','stl','local_resident',32
             FROM models m CROSS JOIN parts WHERE m.id BETWEEN 2000 AND 2198;
             INSERT INTO models_fts(rowid,model_id,title,path_tokens) SELECT id,id,'citta','walled city' FROM models WHERE id BETWEEN 2000 AND 2198;
             INSERT INTO model_tags(model_id,tag_id,origin,confidence)
             SELECT m.id,t.id,'auto',0.85 FROM models m CROSS JOIN tags t WHERE m.id BETWEEN 2000 AND 2198 AND t.slug IN (
                'fantasy','resin',CASE m.id WHEN 2197 THEN 'miniature' ELSE 'scenery' END,
                CASE WHEN m.id=2196 THEN '75mm' WHEN m.id%2=0 THEN '28mm' ELSE '32mm' END
             );",
        )?;
        tx.commit()?;
        Ok(())
    }).unwrap();
    for view in [ViewMode::Models, ViewMode::Files] {
        let factor = if view == ViewMode::Models { 1 } else { 2 };
        let expected: Vec<_> = (2000..2196)
            .flat_map(|id| {
                if view == ViewMode::Models {
                    vec![id]
                } else {
                    vec![id * 10 + 1, id * 10 + 2]
                }
            })
            .collect();
        let mut q = query("città fantasy");
        q.view_mode = view;
        q.folder_id = Some(2);
        q.source_id = Some(1);
        q.source_filter = SourceFilter::Local;
        q.facets = [
            ("scale".into(), vec!["28mm".into(), "32mm".into()]),
            ("category".into(), vec!["scenery".into()]),
        ]
        .into();
        for text in ["città fantasy", "CITTA fantasy"] {
            q.text = text.into();
            let mut ids = Vec::new();
            for offset in (0..=((expected.len().div_ceil(96)) * 96)).step_by(96) {
                q.offset = offset as u32;
                let page = db.search_catalog(&q).unwrap();
                assert_eq!((page.total_models, page.total_files), (196, 392));
                assert_eq!(
                    counts(&page, "scale"),
                    [
                        ("28mm", 98 * factor),
                        ("32mm", 98 * factor),
                        ("75mm", factor)
                    ]
                );
                assert_eq!(
                    counts(&page, "category"),
                    [("miniature", factor), ("scenery", 196 * factor)]
                );
                assert_eq!(counts(&page, "theme"), [("fantasy", 196 * factor)]);
                assert_eq!(counts(&page, "print_tech"), [("resin", 196 * factor)]);
                assert!(page.subfolders.is_empty());
                ids.extend(ordered_ids(&page.items));
            }
            assert_eq!(ids, expected);
        }
        q.limit = 0;
        q.offset = 0;
        for text in ["", "  ", "++", "CITTÀ Fantasy"] {
            q.text = text.into();
            let page = db.search_catalog(&q).unwrap();
            assert_eq!((page.total_models, page.total_files), (196, 392));
            assert!(page.items.is_empty() && page.subfolders.is_empty());
        }
        q.source_id = Some(2);
        assert_eq!(db.search_catalog(&q).unwrap().total_models, 0);
        q.source_id = Some(1);
        q.facets.insert("category".into(), vec!["bogus".into()]);
        let rejected = db.search_catalog(&q).unwrap();
        assert_eq!((rejected.total_models, rejected.total_files), (0, 0));
        assert_eq!(
            counts(&rejected, "category"),
            [("miniature", factor), ("scenery", 196 * factor)]
        );
        q.facets.clear();
        q.text = "  ".into();
        let browse = db.search_catalog(&q).unwrap();
        assert!(!browse.subfolders.is_empty());
        q.folder_id = None;
        q.limit = 96;
        let root = db.search_catalog(&q).unwrap();
        assert!(root.items.is_empty() && root.total_models > 196 && !root.subfolders.is_empty());
    }
}

#[test]
fn concurrent_tag_changes_never_split_search_totals_page_and_facets() {
    let (_tmp, db) = subject_catalog();
    let (begin, start) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let db_ref = &db;
        scope.spawn(move || {
            start.recv().unwrap();
            for i in 0..96 {
                db_ref.with_writer(|conn| {
                    conn.execute("UPDATE model_tags SET is_excluded=?1 WHERE model_id=106 AND tag_id=(SELECT id FROM tags WHERE slug='fantasy')", [i % 2])?;
                    Ok(())
                }).unwrap();
            }
        });
        let mut q = query("fantasy");
        q.view_mode = ViewMode::Files;
        q.folder_id = Some(9);
        begin.send(()).unwrap();
        for _ in 0..96 {
            let page = db.search_catalog(&q).unwrap();
            let n = page.items.len() as i64;
            assert_eq!((page.total_models, page.total_files), (n, n));
            assert_eq!(
                counts(&page, "theme"),
                if n == 0 { vec![] } else { vec![("fantasy", n)] }
            );
        }
    });
}

#[test]
fn orphan_studio_is_text_only_never_a_facet_or_a_subject() {
    let f = Fixture::new();
    f.file("Dragon’s Rest/Wall.png", b"image");
    run_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    for text in ["Dragon’s Rest", "Dragon's Rest", "Wall"] {
        let mut q = query(text);
        q.view_mode = ViewMode::Files;
        let page = f.db.search_catalog(&q).unwrap();
        assert_eq!((page.total_models, page.total_files), (0, 1));
        let [SearchItemDto::File(file)] = page.items.as_slice() else {
            panic!("expected one file")
        };
        assert!(file.model_id.is_none());
        assert_eq!(file.filename, "Wall.png");
        assert!(counts(&page, "creator").is_empty());
        q.facets
            .insert("creator".into(), vec!["dragons_rest".into()]);
        let filtered = f.db.search_catalog(&q).unwrap();
        assert_eq!((filtered.total_models, filtered.total_files), (0, 0));
        assert_eq!(counts(&filtered, "creator"), [("dragons_rest", 0)]);
    }
    for text in [
        "dragon",
        "ʬmeshcatalogauthor",
        "ʬmeshcatalogauthordragonsrest",
    ] {
        let mut q = query(text);
        q.view_mode = ViewMode::Files;
        assert_eq!(f.db.search_catalog(&q).unwrap().total_files, 0, "{text}");
    }
}

#[test]
fn model_cards_and_details_hydrate_only_active_tags_with_evidence() {
    let (_tmp, db) = catalog(false);
    let page = db.search_catalog(&query("Elven Ranger")).unwrap();
    let SearchItemDto::Model(model) = &page.items[0] else {
        panic!("wrong view")
    };
    let detail = db.get_model_detail(model.id).unwrap();
    for tags in [&model.tags, &detail.tags] {
        assert_eq!(tags.len(), 6);
        assert!(!tags.iter().any(|t| t.slug == "horror"));
        let resin = tags.iter().find(|t| t.slug == "resin").unwrap();
        assert_eq!(resin.label_it, "Resina");
        assert_eq!(resin.label_en, "Resin");
        assert_eq!(resin.origin, TagOrigin::Auto);
        assert_eq!(resin.confidence, 0.85);
        assert_eq!(resin.motivation_it, "Rilevato dal percorso");
        let scale = tags.iter().find(|t| t.slug == "28mm").unwrap();
        assert_eq!(scale.origin, TagOrigin::UserOverride);
        assert_eq!(scale.confidence, 1.0);
        assert_eq!(scale.motivation_it, "Aggiunto manualmente dall'utente");
    }
}

#[test]
fn list_taxonomy_tags_returns_the_current_canonical_vocabulary_and_stable_ids() {
    use meshcatalog_core::contracts::FacetKey;
    let (_tmp, db) = catalog(false);
    let resin_id = db.with_writer(|conn| {
        conn.execute_batch("INSERT INTO tags(facet,slug,label_it,label_en) VALUES
            ('creator','legacy_studio','Vecchio','Legacy'),('legacy_facet','legacy','Vecchio','Legacy');
            UPDATE tags SET label_it='Old label' WHERE facet='print_tech' AND slug='resin';")?;
        Ok(conn.query_row("SELECT id FROM tags WHERE facet='print_tech' AND slug='resin'", [], |row| row.get::<_, i64>(0))?)
    }).unwrap();
    let tags = db.list_taxonomy_tags().unwrap();
    let expected: Vec<_> = meshcatalog_core::taxonomy::dictionary()
        .vocabulary()
        .map(|(facet, tag)| (facet, tag.slug.as_str()))
        .collect();
    assert_eq!(
        tags.iter()
            .map(|t| (t.facet, t.slug.as_str()))
            .collect::<Vec<_>>(),
        expected
    );
    assert_eq!(
        (tags[0].facet, tags[0].slug.as_str()),
        (FacetKey::PrintTech, "resin")
    );
    assert_eq!(tags[0].id, resin_id);
    assert_eq!(tags[0].label_it, "Resina");
    assert_eq!(tags[0].label_en, "Resin");
    let unknown = tags.iter().find(|tag| tag.slug == "unknown").unwrap();
    assert_eq!(
        (unknown.label_it.as_str(), unknown.label_en.as_str()),
        ("Sconosciuta", "Unknown")
    );
    assert!(!tags.iter().any(|tag| tag.slug.starts_with("legacy")));
}

#[test]
fn paginated_model_tags_preserve_card_and_vocabulary_order_and_match_detail() {
    let (_tmp, db) = catalog(false);
    db.with_writer(|conn| {
        conn.execute_batch(
            "INSERT INTO tags VALUES(900,'creator','retired','Vecchio','Retired');
            INSERT INTO model_tags(model_id,tag_id,origin) VALUES(1,900,'auto');
            UPDATE models SET display_title='Tie' WHERE id IN (1,2,7);",
        )?;
        Ok(())
    })
    .unwrap();
    let mut q = query("");
    q.folder_id = Some(3);
    q.limit = 2;
    q.offset = 2;
    let page = db.search_catalog(&q).unwrap();
    assert_eq!(page.total_models, 4);
    let mut models = page.items.iter().map(|item| match item {
        SearchItemDto::Model(model) => model,
        _ => panic!("expected model"),
    });
    let first = models.next().unwrap();
    let second = models.next().unwrap();
    assert_eq!((first.id, second.id), (1, 2));
    for model in [first, second] {
        let detail = db.get_model_detail(model.id).unwrap();
        assert_eq!(
            serde_json::to_value(&model.tags).unwrap(),
            serde_json::to_value(detail.tags).unwrap()
        );
    }
    assert_eq!(
        first
            .tags
            .iter()
            .map(|tag| tag.slug.as_str())
            .collect::<Vec<_>>(),
        [
            "resin",
            "miniature",
            "fantasy",
            "28mm",
            "32mm",
            "artisan_guild"
        ]
    );
}

#[test]
fn populated_10k_catalog_meets_search_and_facet_budget_in_both_views() {
    let (_tmp, db) = catalog(true);
    for (view, text, folder, filters, minimum_total) in [
        (ViewMode::Models, "pupazzetti fantasy", None, true, 2000),
        (ViewMode::Models, "scenari fantascienza", None, false, 2000),
        (ViewMode::Models, "già supportato", Some(2), false, 1000),
        (ViewMode::Models, "busti", None, false, 2000),
        (ViewMode::Models, "città medievale", None, false, 2000),
        (ViewMode::Files, "pupazzetti fantasy", None, true, 10000),
        (ViewMode::Files, "filamento", None, true, 4000),
        (ViewMode::Files, "resina", None, false, 20000),
        (ViewMode::Files, "", Some(2), true, 1000),
    ] {
        let mut q = query(text);
        q.view_mode = view;
        q.folder_id = folder;
        if filters {
            q.facets = [
                (
                    "category".into(),
                    vec!["miniature".into(), "scenery".into()],
                ),
                ("scale".into(), vec!["28mm".into(), "32mm".into()]),
            ]
            .into();
        }
        for _ in 0..3 {
            let start = Instant::now();
            let page = db.search_catalog(&q).unwrap();
            let elapsed = start.elapsed();
            eprintln!(
                "{view:?} {text:?} folder={folder:?} facets={filters}: {:.2} ms",
                elapsed.as_secs_f64() * 1000.0
            );
            let total = if view == ViewMode::Models {
                page.total_models
            } else {
                page.total_files
            };
            assert!(total >= minimum_total, "{text:?}: {total}");
            assert_eq!(page.items.len(), 96);
            assert_eq!(page.facet_counts.len(), 6);
            assert!(!counts(&page, "category").is_empty());
            assert!(
                elapsed < Duration::from_millis(100),
                "{view:?} {text:?}: {elapsed:?}"
            );
            if view == ViewMode::Models && folder.is_none() {
                assert!(page.items.iter().any(|item| matches!(item, SearchItemDto::Model(card) if card.source_kind == SourceKind::Dropbox)));
                assert!(page.items.iter().any(|item| matches!(item, SearchItemDto::Model(card) if card.source_kind == SourceKind::LocalDir)));
            }
        }
    }

    let mut scoped = query("pupazzetti fantasy");
    scoped.source_filter = SourceFilter::Dropbox;
    scoped
        .facets
        .insert("category".into(), vec!["miniature".into()]);
    scoped
        .facets
        .insert("scale".into(), vec!["28mm".into(), "32mm".into()]);
    let page = db.search_catalog(&scoped).unwrap();
    assert!(page.total_models >= 500);
    assert_eq!(page.items.len(), 96);
    assert!(page.items.iter().all(
        |item| matches!(item, SearchItemDto::Model(card) if card.source_kind == SourceKind::Dropbox)
    ));
    assert!(
        page.query_time_ms < 100.0,
        "Dropbox filtered search: {} ms",
        page.query_time_ms
    );
}
