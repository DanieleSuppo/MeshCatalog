mod common;

use common::{Events, Fixture};
use meshcatalog_core::{
    contracts::{
        IndexerBatchUpdatedEvent, IndexerErrorEvent, IndexerProgressEvent, SearchQuery,
        SourceFilter, ViewMode,
    },
    db::Database,
    pipeline::{run_pass1, run_scan, PipelineSink},
    scanner::attr_guard::OsMetadataInspector,
};
use tokio_util::sync::CancellationToken;

#[test]
fn root_keeps_technical_children_even_with_loose_files() {
    let f = Fixture::new();
    f.file("STL/root.stl", b"a");
    for path in ["README.md", "loose.stl"] {
        f.file(path, b"b");
        run_scan(
            &f.db,
            f.source,
            &OsMetadataInspector,
            &CancellationToken::new(),
            &mut Events::default(),
        )
        .unwrap();
        let tree = f.db.get_folder_tree(SourceFilter::All).unwrap();
        assert_eq!(tree[0].children[0].rel_path, "STL", "with {path}");
        f.db.with_reader(|db| {
            let title: String = db.query_row("SELECT display_title FROM models m JOIN folders f ON f.id=m.folder_id WHERE f.rel_path='STL'", [], |r| r.get(0))?;
            assert_eq!(title, "root");
            Ok(())
        }).unwrap();
    }
}

#[test]
fn only_a_leaf_with_an_indirect_single_member_takes_the_folder_name() {
    let f = Fixture::new();
    for path in [
        "Boss_Krull/STL/body.stl",
        "Direct/body.stl",
        "Mixed/STL/body.stl",
        "Mixed/Other/part.stl",
        "Zipped/STL/body.stl",
        "Zipped/bonus.zip",
    ] {
        f.file(path, b"x");
    }
    run_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    let tree = f.db.get_folder_tree(SourceFilter::All).unwrap();
    assert_eq!(
        tree[0]
            .children
            .iter()
            .map(|f| f.rel_path.as_str())
            .collect::<Vec<_>>(),
        ["Direct", "Mixed", "Zipped"]
    );
    f.db.with_reader(|db| {
        let mut stmt = db.prepare("SELECT m.display_title,m.container_kind,f.rel_path FROM models m JOIN folders f ON f.id=m.folder_id ORDER BY 1,3")?;
        let models = stmt.query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))?.collect::<Result<Vec<_>,_>>()?;
        assert_eq!(models, [("Boss Krull", "folder_pack", ""), ("body", "single_file", "Direct"), ("body", "single_file", "Mixed"), ("body", "single_file", "Zipped"), ("bonus", "zip_archive", "Zipped"), ("part", "single_file", "Mixed/Other")].map(|(title,kind,folder)|(title.to_owned(),kind.to_owned(),folder.to_owned())));
        Ok(())
    }).unwrap();
}

#[test]
fn loose_members_in_root_and_categories_never_share_a_pack() {
    let f = Fixture::new();
    for path in [
        "a.3mf",
        "b.3mf",
        "02 - Resina/frontline+team.3mf",
        "02 - Resina/US+army+in+Middle+EAST+2.3mf",
        "02 - Resina/viet+nam+era+soldier.3mf",
        "02 - Resina/photo.jpg",
        "02 - Resina/Fantasy/dragon.stl",
        "Mixed/Other/one.stl",
        "Mixed/Supported/part.stl",
        "Mixed/Unsupported/part.stl",
        "Mixed/Images/cover.png",
    ] {
        f.file(path, path.as_bytes());
    }
    for i in 0..5 {
        f.file(&format!("02 - Resina/{i}.zip"), b"zip");
    }
    run_pass1(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    f.db.with_reader(|db| {
        let count = |sql| db.query_row(sql, [], |row| row.get::<_, i64>(0));
        assert_eq!(count("SELECT count(*) FROM models WHERE container_kind='folder_pack'")?, 0);
        assert_eq!(count("SELECT count(*) FROM models m JOIN folders d ON d.id=m.folder_id WHERE d.rel_path='' AND container_kind='single_file' AND m.file_count=1")?, 2);
        assert_eq!(count("SELECT count(*) FROM models m JOIN folders d ON d.id=m.folder_id WHERE d.rel_path='02 - Resina' AND container_kind='zip_archive'")?, 5);
        assert_eq!(count("SELECT count(*) FROM models m JOIN folders d ON d.id=m.folder_id WHERE d.rel_path='02 - Resina' AND container_kind='single_file' AND m.file_count=1")?, 3);
        assert_eq!(count("SELECT count(*) FROM files WHERE filename='photo.jpg' AND model_id IS NULL")?, 1);
        assert_eq!(count("SELECT count(*) FROM files f JOIN folders d ON d.id=f.folder_id WHERE d.rel_path='Mixed' AND f.model_id IS NULL AND f.rel_path='Images/cover.png'")?, 1);
        assert_eq!(count("SELECT count(DISTINCT f.rel_path) FROM files f JOIN folders d ON d.id=f.folder_id WHERE d.rel_path='Mixed' AND f.rel_path IN ('Supported/part.stl','Unsupported/part.stl')")?, 2);
        Ok(())
    }).unwrap();
}

#[test]
fn completed_pass1_drops_empty_provisional_models() {
    let f = Fixture::new();
    f.file("Boss_Krull/STL/body.stl", b"mesh");
    run_pass1(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    assert_eq!(f.db.list_sources().unwrap()[0].model_count, 1);
}

#[test]
fn mid_inventory_batches_keep_technical_files_searchable_without_provisional_folders() {
    struct Observe<'a> {
        db: &'a Database,
        batches: usize,
        first_scan: bool,
    }
    impl PipelineSink for Observe<'_> {
        fn progress(&mut self, _: IndexerProgressEvent) {}
        fn error(&mut self, e: IndexerErrorEvent) {
            panic!("{}", e.message);
        }
        fn batch_updated(&mut self, _: IndexerBatchUpdatedEvent) {
            self.batches += 1;
            let query = |text: &str, folder_id| SearchQuery {
                text: text.into(),
                view_mode: ViewMode::Files,
                source_filter: SourceFilter::All,
                source_id: None,
                folder_id,
                facets: Default::default(),
                limit: 10,
                offset: 0,
            };
            let tree = self.db.get_folder_tree(SourceFilter::All).unwrap();
            fn contains(nodes: &[meshcatalog_core::contracts::FolderTreeNode], path: &str) -> bool {
                nodes
                    .iter()
                    .any(|f| f.rel_path == path || contains(&f.children, path))
            }
            assert!(!contains(&tree, "Pack/STL"));
            if let Some(pack) = tree[0].children.iter().find(|dir| dir.rel_path == "Pack") {
                let browse = self.db.search_catalog(&query("", Some(pack.id))).unwrap();
                assert!(browse.subfolders.iter().all(|dir| dir.name != "STL"));
            }
            let page = self
                .db
                .search_catalog(&query("Mesh", Some(tree[0].id)))
                .unwrap();
            assert!(page.total_files > 0);
            if self.first_scan && self.batches == 1 {
                assert!(page.total_files < 510);
            }
            assert!(page.items.iter().all(|item| matches!(item,
                meshcatalog_core::contracts::SearchItemDto::File(file)
                    if file.rel_path.starts_with("Pack/STL/Mesh"))));
            if self
                .db
                .search_catalog(&query("zip", None))
                .unwrap()
                .total_files
                > 0
            {
                assert!(contains(&tree, "Misc/Images"));
            }
        }
    }
    let f = Fixture::new();
    for i in 0..510 {
        f.file(&format!("Pack/STL/Mesh{i}.stl"), b"a");
    }
    // A valid, empty ZIP makes Images non-absorbable without a metadata error.
    f.file(
        "Misc/Images/separate.zip",
        b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
    );
    f.file("Lonely/Images/cover.png", b"image without a model");
    for first_scan in [true, false] {
        let mut sink = Observe {
            db: &f.db,
            batches: 0,
            first_scan,
        };
        run_scan(
            &f.db,
            f.source,
            &OsMetadataInspector,
            &CancellationToken::new(),
            &mut sink,
        )
        .unwrap();
        assert!(sink.batches > 2);
        let tree = f.db.get_folder_tree(SourceFilter::All).unwrap();
        let lonely = tree[0]
            .children
            .iter()
            .find(|folder| folder.rel_path == "Lonely")
            .unwrap();
        assert_eq!(lonely.children[0].rel_path, "Lonely/Images");
    }
}

#[test]
fn title_cleanup_removes_decimal_scales_and_ratios_without_changing_hyphenated_names() {
    let f = Fixture::new();
    f.file(
        "2024_07_[Creator]_King-Thror_10.5mm_1_10_pre-supported_v3.STL",
        b"fixture",
    );
    run_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    f.db.with_reader(|db| {
        let title: String = db.query_row("SELECT display_title FROM models", [], |r| r.get(0))?;
        assert_eq!(title, "King-Thror");
        Ok(())
    })
    .unwrap();
}

#[test]
fn grouped_packs_fold_only_terminal_technical_folders_and_keep_context() {
    let f = Fixture::new();
    for dir in [
        "STL",
        "stls",
        "Presupported",
        "pre-supported",
        "supported",
        "unsupported",
        "images",
        "renders",
        "render",
        "lychee",
        "files",
        "32mm",
        "75mm",
        "10,5 mm",
        "1_10",
        "1-12",
    ] {
        f.file(
            &format!("2025_03_[Creator]_Dragon.Pack_v2/{dir}/body.stl"),
            b"a",
        );
    }
    for path in [
        "STL/root.stl",
        "Mixed/part.stl",
        "Mixed/photo.jpg",
        "Mixed/Images/inside.zip",
        "Mixed/Files/Sub/other.obj",
        "Mixed/Else/solo.3mf",
        "Pictures/cover.webp",
        "[Creator]_32mm_v2.stl/part.stl",
        "[Creator]_32mm_v2.stl/photo.png",
        "__MACOSX/no.stl",
        "._ignore.stl",
    ] {
        f.file(path, b"x");
    }
    for _ in 0..2 {
        run_scan(
            &f.db,
            f.source,
            &OsMetadataInspector,
            &CancellationToken::new(),
            &mut Events::default(),
        )
        .unwrap();
        f.db.with_reader(|db| {
            let mut stmt = db.prepare("SELECT raw_name, display_title, container_kind, rel_path, m.file_count FROM models m JOIN folders f ON m.folder_id=f.id ORDER BY raw_name")?;
            let actual = stmt.query_map([], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,String>(3)?, r.get::<_,i64>(4)?)))?.collect::<Result<Vec<_>, _>>()?;
            let expected = [
                ("2025_03_[Creator]_Dragon.Pack_v2", "Dragon Pack", "folder_pack", "", 16),
                ("[Creator]_32mm_v2.stl", "[Creator]_32mm_v2.stl", "folder_pack", "", 2),
                ("inside.zip", "inside", "zip_archive", "Mixed/Images", 1),
                ("other.obj", "other", "single_file", "Mixed/Files/Sub", 1),
                ("part.stl", "part", "single_file", "Mixed", 1),
                ("root.stl", "root", "single_file", "STL", 1),
                ("solo.3mf", "solo", "single_file", "Mixed/Else", 1),
            ].map(|(a,b,c,d,e)| (a.to_string(), b.to_string(), c.to_string(), d.to_string(), e));
            assert_eq!(actual, expected);
            let counts = db.query_row("SELECT recursive_model_count, recursive_file_count, nested_folder_count, json_array_length(sample_titles_json), json_extract(summary_json,'$.cloud') FROM folders WHERE parent_id IS NULL", [], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?,r.get::<_,i64>(4)?)))?;
            assert_eq!(counts, (7, 25, 7, 4, 0));
            assert_eq!(db.query_row("SELECT count(*) FROM files JOIN folders ON files.folder_id=folders.id WHERE files.model_id IS NULL AND files.filename='photo.jpg' AND folders.rel_path='Mixed'", [], |r| r.get::<_, i64>(0))?, 1);
            assert_eq!(db.query_row("SELECT count(*) FROM files JOIN folders ON files.folder_id=folders.id WHERE files.model_id IS NULL AND files.filename='cover.webp' AND folders.rel_path='Pictures'", [], |r| r.get::<_, i64>(0))?, 1);
            Ok(())
        }).unwrap();
    }
}

#[test]
fn multilevel_technical_and_pose_subtrees_absorb_with_contextual_titles_and_deduped_samples() {
    let f = Fixture::new();
    // 1. Synthetic Amber Figures structure: 1 cover + Supported/{A,B,C} (12 files) + Unsupported/{A,B,C} (6 files) = 19 files
    f.file(
        "Sample Library - 200001/Amber Figures/Amber_Figures.jpg",
        b"cover",
    );
    for pose in ["A", "B", "C"] {
        f.file(
            &format!("Sample Library - 200001/Amber Figures/Supported/{pose}/figure_{pose}.lys"),
            b"lys",
        );
        f.file(
            &format!("Sample Library - 200001/Amber Figures/Supported/{pose}/figure_{pose}.stl"),
            b"stl",
        );
        f.file(
            &format!("Sample Library - 200001/Amber Figures/Supported/{pose}/extra1_{pose}.stl"),
            b"stl",
        );
        f.file(
            &format!("Sample Library - 200001/Amber Figures/Supported/{pose}/extra2_{pose}.stl"),
            b"stl",
        );
        f.file(
            &format!("Sample Library - 200001/Amber Figures/Unsupported/{pose}/figure_{pose}.stl"),
            b"stl",
        );
        f.file(
            &format!("Sample Library - 200001/Amber Figures/Unsupported/{pose}/base_{pose}.stl"),
            b"stl",
        );
    }
    for creature in [
        "Blue Figures",
        "Copper Figures",
        "Green Figures",
        "White Figures",
    ] {
        f.file(
            &format!("Sample Library - 200001/{creature}/body.stl"),
            b"b",
        );
        f.file(
            &format!("Sample Library - 200001/{creature}/base.stl"),
            b"b",
        );
    }
    // 2. Modular Workshop modular structure with repeated subfolder/model names across mechs
    for mech in ["Mech_1", "Mech_2"] {
        for part in ["Cannons", "Heads"] {
            f.file(&format!("Modular Workshop/{mech}/{part}/a.stl"), b"a");
            f.file(&format!("Modular Workshop/{mech}/{part}/b.stl"), b"b");
        }
    }
    // 3. Unabsorbed bare pose folders Squad/{A, B} with no cover image in Squad and no technical children under A/B
    for pose in ["A", "B"] {
        f.file(&format!("Squad/{pose}/body.stl"), b"a");
        f.file(&format!("Squad/{pose}/base.stl"), b"b");
    }

    run_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();

    // Amber Figures absorbed into 1 folder_pack directly inside Sample Library - 200001, 0 subfolders visible
    let tree = f.db.get_folder_tree(SourceFilter::All).unwrap();
    let dc = tree[0]
        .children
        .iter()
        .find(|n| n.name == "Sample Library - 200001")
        .unwrap();
    assert!(
        dc.children.is_empty(),
        "Amber Figures/Supported/Unsupported/A..C must all fold cleanly"
    );

    f.db.with_reader(|db| {
        let (kind, count, folder_rel): (String, i64, String) = db.query_row(
            "SELECT m.container_kind, m.file_count, f.rel_path FROM models m JOIN folders f ON f.id=m.folder_id WHERE m.display_title='Amber Figures'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!((kind.as_str(), count, folder_rel.as_str()), ("folder_pack", 19, "Sample Library - 200001"));

        // Orphan images inside Amber Figures should be 0 (cover attached to the pack)
        let orphan_imgs: i64 = db.query_row(
            "SELECT count(*) FROM files WHERE filename='Amber_Figures.jpg' AND model_id IS NULL",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(orphan_imgs, 0);

        // Contextual titles for Squad/{A, B}
        let mut squad_titles: Vec<String> = db
            .prepare("SELECT display_title FROM models WHERE raw_name IN ('A','B') ORDER BY display_title")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        squad_titles.sort();
        assert_eq!(squad_titles, ["Squad - A", "Squad - B"]);

        // Folder card sample titles check
        let dc_samples: String = db.query_row(
            "SELECT sample_titles_json FROM folders WHERE rel_path='Sample Library - 200001'",
            [],
            |r| r.get(0),
        )?;
        let dc_samples: Vec<String> = serde_json::from_str(&dc_samples).unwrap();
        assert_eq!(dc_samples, ["Amber Figures", "Blue Figures", "Copper Figures", "Green Figures"]);

        let workshop_samples: String = db.query_row(
            "SELECT sample_titles_json FROM folders WHERE rel_path='Modular Workshop'",
            [],
            |r| r.get(0),
        )?;
        let workshop_samples: Vec<String> = serde_json::from_str(&workshop_samples).unwrap();
        assert_eq!(workshop_samples, ["Cannons", "Heads"]);
        Ok(())
    })
    .unwrap();
}
