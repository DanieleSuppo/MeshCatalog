mod common;

use common::{Events, Fixture};
use meshcatalog_core::{
    contracts::{IndexerBatchUpdatedEvent, IndexerErrorEvent, IndexerProgressEvent},
    pipeline::{
        run_pass1, run_pending_taxonomy, run_scan, run_scan_with_previews, PauseGate, PipelineSink,
    },
    scanner::attr_guard::{MockMetadataInspector, OsMetadataInspector, RawWin32AttrFlags},
    taxonomy::{classify_model, ClassificationInput, TaxonomyFile, TAXONOMY_RULES_VERSION},
};
use std::{collections::BTreeSet, fs, io::Write};
use tokio_util::sync::CancellationToken;
use zip::{write::SimpleFileOptions, ZipWriter};

type Tag = (String, String);

fn archive(f: &Fixture, path: &str, members: &[&str]) {
    f.file(path, b"");
    let mut zip = ZipWriter::new(fs::File::create(f.root.join(path)).unwrap());
    for &member in members {
        zip.start_file(member, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(member.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

fn scan(f: &Fixture) {
    run_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
}

fn tags(f: &Fixture, raw: &str) -> BTreeSet<Tag> {
    f.db.with_reader(|conn| {
        let mut stmt = conn.prepare(
            "SELECT t.facet,t.slug,mt.confidence,mt.evidence_json FROM model_tags mt
            JOIN models m ON m.id=mt.model_id JOIN tags t ON t.id=mt.tag_id
            WHERE m.raw_name=?1 AND mt.origin='auto' AND mt.is_excluded=0",
        )?;
        let mut rows = stmt.query([raw])?;
        let mut found = BTreeSet::new();
        while let Some(row) = rows.next()? {
            let confidence: f64 = row.get(2)?;
            assert!((0.55..=1.0).contains(&confidence), "{raw}: {confidence}");
            let evidence: serde_json::Value =
                serde_json::from_str(&row.get::<_, String>(3)?).unwrap();
            assert_eq!(evidence["version"], TAXONOMY_RULES_VERSION);
            assert!([
                "path",
                "file_structure",
                "creator_prior",
                "title",
                "mixed_rule",
                "fallback"
            ]
            .contains(&evidence["source"].as_str().unwrap()));
            assert!(!evidence["token"].as_str().unwrap().is_empty());
            assert!(evidence["weight"].as_f64().unwrap() > 0.0);
            assert!(
                evidence["motivationIt"]
                    .as_str()
                    .unwrap()
                    .split_whitespace()
                    .count()
                    > 2
            );
            found.insert((row.get(0)?, row.get(1)?));
        }
        Ok(found)
    })
    .unwrap()
}

fn expected(values: &[(&str, &str)]) -> BTreeSet<Tag> {
    values
        .iter()
        .map(|&(facet, slug)| (facet.into(), slug.into()))
        .collect()
}

fn title(f: &Fixture, raw: &str) -> String {
    f.db.with_reader(|c| {
        Ok(c.query_row(
            "SELECT display_title FROM models WHERE raw_name=?1",
            [raw],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[test]
fn pure_classifier_is_order_independent_and_ignores_placeholder_members() {
    let mut files = [
        TaxonomyFile {
            rel_path: "a/model.3mf".into(),
            filename: "model.3mf".into(),
            ext: "3mf".into(),
            has_plate: true,
        },
        TaxonomyFile {
            rel_path: "b/Metadata/plate_1.png".into(),
            filename: "plate_1.png".into(),
            ext: "png".into(),
            has_plate: false,
        },
    ];
    let classify = |files: &[TaxonomyFile], cloud_placeholder| {
        classify_model(&ClassificationInput {
            raw_name: "Parcel-rev1.zip",
            folder_path: "Mars",
            source_name: "Library",
            primary_ext: "zip",
            folder_pack: false,
            cloud_placeholder,
            files,
        })
    };
    let resident = classify(&files, false);
    assert_eq!(resident.display_title, "Parcel");
    assert_eq!(resident.tags[0].slug, "fdm");
    files.reverse();
    assert_eq!(classify(&files, false), resident);
    let placeholder = classify(&files, true);
    assert_eq!(placeholder.tags.len(), 1);
    assert_eq!(placeholder.tags[0].slug, "unknown");
    assert_eq!(placeholder.tags[0].confidence, 0.55);
}

#[test]
fn pass_two_classifies_all_six_facets_and_indexes_bilingual_evidence() {
    let f = Fixture::new();
    let raw = "AG_2025_03_Dwarves_King_Thror_32mm_Presupported_v2.zip";
    archive(
        &f,
        &format!("Resina/Artisan_Guild/2025-03/{raw}"),
        &["Torso.stl"],
    );
    f.file("Resina/FDM_Terrain/Bunker_Wall.stl", b"wall");
    scan(&f);
    assert_eq!(title(&f, raw), "King Thror (Dwarves)");
    assert_eq!(
        tags(&f, raw),
        expected(&[
            ("print_tech", "resin"),
            ("creator", "artisan_guild"),
            ("category", "miniature"),
            ("theme", "fantasy"),
            ("scale", "32mm"),
            ("support_state", "presupported")
        ])
    );
    assert_eq!(
        tags(&f, "Bunker_Wall.stl"),
        expected(&[("print_tech", "fdm"), ("category", "scenery")])
    );
    f.db.with_reader(|c| {
        for (query, count) in [
            (r#"title:"King Thror" AND title:Dwarves AND file_tokens:torso AND file_tokens:stl"#, 1),
            ("title:AG", 0),
            ("title:2025", 0),
            ("path_tokens:2025", 1),
            (r#"tags_it_en:miniatura AND tags_it_en:miniature AND tags_it_en:figurine AND tags_it_en:pupazzetti AND tags_it_en:"gia supportato""#, 1),
            ("tags_it_en:dragon OR tags_it_en:goblin OR tags_it_en:wizard", 0),
        ] {
            assert_eq!(model_document_hits(c, raw, query)?, count, "{query}");
        }
        Ok(())
    }).unwrap();
}

fn model_document_hits(c: &rusqlite::Connection, raw: &str, query: &str) -> rusqlite::Result<i64> {
    c.query_row("SELECT count(*) FROM models_fts i JOIN models m ON m.id=i.rowid WHERE m.raw_name=?1 AND models_fts MATCH ?2", [raw, query], |r| r.get(0))
}

#[test]
fn projected_search_terms_distinguish_subject_studio_and_member_boundaries() {
    let f = Fixture::new();
    let studio = "Dragon’s Rest";
    let raw = "Dragon’s Rest_Bluedragon32mm_AB007.zip";
    archive(
        &f,
        &format!("Resina/{studio}/Dragon Valley/{raw}"),
        &["Dragon's Rest/FDMShield.stl", "Dragon's Rest/Sword.stl"],
    );
    archive(
        &f,
        "Resina/Dragon's Rest/Citta\u{300}/Wall/32mm/Hollow/Wall.zip",
        &["Dragon’s Rest/Wall.stl"],
    );
    f.file("Dragon’s Rest/Wall.png", b"standalone image");
    f.file("OPR-12.stl", b"code");
    f.file("Xbluedragon.stl", b"unknown compound");
    scan(&f);
    assert_eq!(title(&f, raw), "Dragon’s Rest Bluedragon32mm AB007");
    assert!(tags(&f, "Wall.zip").contains(&("creator".into(), "dragons_rest".into())));
    assert!(!tags(&f, "Wall.zip")
        .iter()
        .any(|(facet, slug)| facet == "support_state" || slug == "creature_vehicle"));
    f.db.with_reader(|c| {
        for (query, count) in [
            (r#"title:"blue dragon" AND title:bluedragon AND title:32mm AND title:AB007"#, 1),
            ("title:rest OR file_tokens:dragon OR file_tokens:rest OR title:valley", 0),
            ("path_tokens:valley AND file_tokens:fdm AND file_tokens:shield", 1),
            (r#"file_tokens:"stl sword""#, 0),
        ] {
            assert_eq!(model_document_hits(c, raw, query)?, count, "{query}");
        }
        assert_eq!(model_document_hits(c, "OPR-12.stl", r#"title:"opr 12""#)?, 1);
        assert_eq!(model_document_hits(c, "Xbluedragon.stl", "title:dragon")?, 0);
        assert_eq!(model_document_hits(c, "Wall.zip", "title:wall AND path_tokens:citta AND path_tokens:32mm AND path_tokens:hollow")?, 1);
        assert_eq!(model_document_hits(c, "Wall.zip", "title:dragon OR file_tokens:dragon OR path_tokens:dragon")?, 0);
        assert_eq!(c.query_row("SELECT count(*) FROM files_fts WHERE files_fts MATCH 'filename:wall AND ext:png AND rel_path:ʬmeshcatalogauthordragonsrest NOT rel_path:dragon' AND model_id IS NULL", [], |r| r.get::<_, i64>(0))?, 1);
        assert_eq!(c.query_row("SELECT count(*) FROM files_fts WHERE files_fts MATCH 'rel_path:ʬmeshcatalogauthordragonsrest' AND model_id IS NOT NULL", [], |r| r.get::<_, i64>(0))?, 0);
        assert_eq!(c.query_row("SELECT count(*) FROM files_fts i JOIN files f ON f.id=i.rowid WHERE f.search_version=4 AND i.file_id=f.id AND i.model_id IS f.model_id", [], |r| r.get::<_, i64>(0))?, 8);
        Ok(())
    }).unwrap();
}

#[test]
fn path_roles_explain_creator_and_do_not_promote_subjects_from_collection_or_parts() {
    let f = Fixture::new();
    let wall = "Wall.zip";
    archive(
        &f,
        "Resina/Dragon’s Rest/Città/Wall/32mm/Hollow/Wall.zip",
        &["Dragon's Rest/Wall.stl"],
    );
    archive(
        &f,
        "Dragon Valley/Parcel.zip",
        &["DragonWing.stl", "Peg.stl"],
    );
    archive(&f, "Q12/Resina/FDM_Terrain/Structure.zip", &["Panel.stl"]);
    archive(&f, "UnlistedStudio/Hollow.zip", &["Hollow/Panel.stl"]);
    archive(
        &f,
        "Hollow1/Container.zip",
        &["Hollow/Presupported/Panel.stl"],
    );
    archive(
        &f,
        "Hollow2/Vessel.zip",
        &["Presupported/Panel.stl", "Unsupported/Peg.stl"],
    );
    archive(&f, "Pack.zip", &["Dragon's Rest/Wall.stl"]);
    f.file("One Page Rules/Guard.stl", b"mesh");
    f.file("OPR_2025-03/Scout.stl", b"mesh");
    f.file("UnlistedStudio/OPR-12.stl", b"mesh");
    scan(&f);
    assert_eq!(
        tags(&f, wall),
        expected(&[
            ("print_tech", "resin"),
            ("creator", "dragons_rest"),
            ("category", "scenery"),
            ("scale", "32mm")
        ])
    );
    assert_eq!(
        tags(&f, "Parcel.zip"),
        expected(&[("print_tech", "unknown")])
    );
    assert!(tags(&f, "Structure.zip").contains(&("print_tech".into(), "fdm".into())));
    assert_eq!(
        tags(&f, "Hollow.zip"),
        expected(&[("print_tech", "unknown")])
    );
    assert_eq!(
        tags(&f, "OPR-12.stl"),
        expected(&[("print_tech", "unknown")])
    );
    for (name, facet, slug) in [
        ("Guard.stl", "creator", "onepagerules"),
        ("Scout.stl", "creator", "onepagerules"),
        ("Pack.zip", "creator", "dragons_rest"),
        ("Container.zip", "support_state", "presupported"),
        ("Vessel.zip", "support_state", "mixed"),
    ] {
        assert!(
            tags(&f, name).contains(&(facet.into(), slug.into())),
            "{name}"
        );
    }
    let wall_id =
        f.db.with_reader(|conn| {
            Ok(
                conn.query_row("SELECT id FROM models WHERE raw_name=?1", [wall], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    let detail = f.db.get_model_detail(wall_id).unwrap();
    let creator = detail
        .tags
        .iter()
        .find(|t| t.slug == "dragons_rest")
        .unwrap();
    assert!(creator.motivation_it.contains("autore"));
    assert!(creator.motivation_it.contains("Dragon’s Rest"));
    assert!(!creator.motivation_it.contains("Wall"));
    assert!(creator
        .motivation_it
        .contains(&format!("v{TAXONOMY_RULES_VERSION}")));
}

#[test]
fn member_support_state_overrides_opposite_archive_context() {
    let f = Fixture::new();
    archive(&f, "Presupported/Vessel.zip", &["Unsupported/part.stl"]);
    archive(&f, "Unsupported/Ship.zip", &["Presupported/part.stl"]);
    scan(&f);
    for (name, expected) in [("Vessel.zip", "unsupported"), ("Ship.zip", "presupported")] {
        let states: Vec<_> = tags(&f, name)
            .into_iter()
            .filter_map(|(facet, slug)| (facet == "support_state").then_some(slug))
            .collect();
        assert_eq!(states, [expected], "{name}");
    }
}

#[test]
fn structure_distinguishes_categories_support_variants_and_slicer_projects() {
    let f = Fixture::new();
    type ArchiveCase<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, &'a str)]);
    let cases: &[ArchiveCase<'_>] = &[
        (
            "a.zip",
            &["presupported/torso.lys", "unsupported/head.stl", "base.stl"],
            &[
                ("print_tech", "resin"),
                ("category", "miniature"),
                ("support_state", "mixed"),
                ("support_state", "slicer_project"),
            ],
        ),
        (
            "b.zip",
            &["variants/pre-supported/figure.lyt"],
            &[
                ("print_tech", "resin"),
                ("support_state", "slicer_project"),
                ("support_state", "presupported"),
            ],
        ),
        (
            "c.zip",
            &[
                "project.3mf",
                "Metadata/plate_1.png",
                "part/wall.stl",
                "part/floor.stl",
            ],
            &[("print_tech", "fdm"), ("category", "scenery")],
        ),
        (
            "d.zip",
            &["project.gcode", "part/bracket.stl", "part/holder.stl"],
            &[
                ("print_tech", "fdm"),
                ("category", "functional"),
                ("support_state", "slicer_project"),
            ],
        ),
        (
            "e.zip",
            &["part/Bust.stl", "part/Plinth.stl"],
            &[("print_tech", "unknown"), ("category", "bust_statue")],
        ),
        (
            "f.zip",
            &["part/Basetta.stl", "part/bitz.stl"],
            &[("print_tech", "unknown"), ("category", "base_bit")],
        ),
        (
            "g.zip",
            &["part/Tank.stl", "part/Tank_v2.stl"],
            &[("print_tech", "unknown"), ("category", "creature_vehicle")],
        ),
        (
            "h.zip",
            &["un-supported/part.stl"],
            &[("print_tech", "unknown"), ("support_state", "unsupported")],
        ),
        (
            "i.zip",
            &["Fantasy/Hero_28mm.stl", "Horror/Warrior_75mm.stl"],
            &[
                ("print_tech", "unknown"),
                ("category", "miniature"),
                ("theme", "fantasy"),
                ("theme", "horror"),
                ("scale", "28mm"),
                ("scale", "75mm"),
            ],
        ),
    ];
    for &(name, members, _) in cases {
        archive(&f, name, members);
    }
    scan(&f);
    for &(name, _, want) in cases {
        assert_eq!(tags(&f, name), expected(want), "{name}");
    }
}

#[test]
fn fallback_titles_and_weak_signals_preserve_the_raw_name_without_inventing_a_creator() {
    let f = Fixture::new();
    for path in [
        "UnlistedStudio/Apex/presupported_v2_32mm.stl",
        "UnlistedStudio/Mars/model.stl",
        "UnlistedStudio/Nova/OPR_Nov24_Vol.12_Elf_Royal_Guard_rev1.stl",
        "UnlistedStudio/Orbit/LS_2024-11_Orc_Moon_Knight.stl",
    ] {
        f.file(path, b"model");
    }
    scan(&f);
    assert_eq!(
        title(&f, "presupported_v2_32mm.stl"),
        "presupported v2 32mm"
    );
    assert_eq!(
        title(&f, "OPR_Nov24_Vol.12_Elf_Royal_Guard_rev1.stl"),
        "Royal Guard (Elf)"
    );
    assert_eq!(
        title(&f, "LS_2024-11_Orc_Moon_Knight.stl"),
        "Moon Knight (Orc)"
    );
    assert_eq!(
        tags(&f, "model.stl"),
        expected(&[("print_tech", "unknown")])
    );
    f.db.with_reader(|c| {
        assert_eq!(c.query_row("SELECT count(*) FROM models_fts WHERE models_fts MATCH 'path_tokens:UnlistedStudio'", [], |r| r.get::<_, i64>(0))?, 4);
        assert_eq!(c.query_row("SELECT confidence FROM model_tags mt JOIN tags t ON t.id=mt.tag_id WHERE t.slug='unknown' AND mt.model_id=(SELECT id FROM models WHERE raw_name='model.stl')", [], |r| r.get::<_, f64>(0))?, 0.55);
        Ok(())
    }).unwrap();
}

#[test]
fn ambiguous_creator_prefixes_require_release_brackets_or_matching_ancestry() {
    let f = Fixture::new();
    let cases = [
        ("Parts/Loot_Chest.stl", "Loot Chest", None),
        ("Parts/Loot Crate.stl", "Loot Crate", None),
        ("Parts/ag-holder.stl", "ag-holder", None),
        ("Parts/ls-bracket.stl", "ls-bracket", None),
        ("Parts/avg-mount.stl", "avg-mount", None),
        ("Parts/AG-12_Droid.stl", "AG-12 Droid", None),
        ("Parts/LS_Adapter.stl", "LS Adapter", None),
        ("Parts/OPR_Adapter.stl", "OPR Adapter", None),
        (
            "OnePageRules/Series/OPR_Sentinel.stl",
            "Sentinel",
            Some("onepagerules"),
        ),
        (
            "Artisan Guild/Series/ag_Sentinel.stl",
            "Sentinel",
            Some("artisan_guild"),
        ),
        (
            "Artisan Guild/LS_Crate.stl",
            "LS Crate",
            Some("artisan_guild"),
        ),
        (
            "Parts/[LS]_Moon_Rider.stl",
            "Moon Rider",
            Some("loot_studios"),
        ),
        (
            "Parts/StationForge_Probe.stl",
            "Probe",
            Some("stationforge"),
        ),
        (
            "Parts/AG_2025_03_Dwarves_King_Thror.stl",
            "King Thror (Dwarves)",
            Some("artisan_guild"),
        ),
    ];
    for (i, (path, _, _)) in cases.iter().enumerate() {
        let (parent, raw) = path.rsplit_once('/').unwrap();
        f.file(&format!("{parent}/Batch {i}/{raw}"), path.as_bytes());
    }
    scan(&f);
    for (path, display, creator) in cases {
        let (_, raw) = path.rsplit_once('/').unwrap();
        assert_eq!(title(&f, raw), display, "{path}");
        let tags = tags(&f, raw);
        assert_eq!(
            tags.iter()
                .find(|(facet, _)| facet == "creator")
                .map(|(_, slug)| slug.as_str()),
            creator,
            "{path}"
        );
        if creator.is_none() {
            assert!(
                tags.contains(&("print_tech".into(), "unknown".into())),
                "{path}: {tags:?}"
            );
            assert!(
                !tags.iter().any(|(facet, _)| facet == "theme"),
                "{path}: {tags:?}"
            );
        }
    }
}

#[test]
fn backfill_corrects_v2_opr_title_and_creator_priors() {
    let f = Fixture::new();
    f.file("Parts/OPR_Adapter.stl", b"mesh");
    scan(&f);
    f.db.with_writer(|c| {
        c.execute_batch(
            "UPDATE models SET taxonomy_version=2, display_title='Adapter';
            INSERT OR REPLACE INTO model_tags(model_id,tag_id,origin,confidence)
            SELECT m.id,t.id,'auto',0.6 FROM models m CROSS JOIN tags t
            WHERE t.slug IN ('onepagerules','resin','fantasy');",
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        run_pending_taxonomy(
            &f.db,
            f.source,
            &CancellationToken::new(),
            &PauseGate::default(),
            &mut Events::default()
        )
        .unwrap(),
        1
    );
    assert_eq!(title(&f, "OPR_Adapter.stl"), "OPR Adapter");
    assert_eq!(
        tags(&f, "OPR_Adapter.stl"),
        expected(&[("print_tech", "unknown")])
    );
}

#[test]
fn placeholder_archive_is_classified_without_opening_it_or_using_its_entries() {
    let f = Fixture::new();
    let raw = "AG_2025_03_Dwarves_King_Thror_32mm_Presupported_v2.zip";
    let path = format!("Resina/{raw}");
    archive(&f, &path, &["FDM/hardware.gcode", "FDM/bracket.stl"]);
    scan(&f);
    assert!(tags(&f, raw).contains(&("print_tech".into(), "fdm".into())));
    let inspector = MockMetadataInspector::new([(
        f.root.join(&path),
        RawWin32AttrFlags {
            file_attributes: 0x1000,
            reparse_tag: None,
            is_symlink: false,
        },
    )]);
    let mut events = Events::default();
    run_scan(
        &f.db,
        f.source,
        &inspector,
        &CancellationToken::new(),
        &mut events,
    )
    .unwrap();
    assert!(events.errors.is_empty());
    assert_eq!(
        tags(&f, raw),
        expected(&[
            ("print_tech", "resin"),
            ("creator", "artisan_guild"),
            ("category", "miniature"),
            ("theme", "fantasy"),
            ("scale", "32mm"),
            ("support_state", "presupported")
        ])
    );
    f.db.with_reader(|c| {
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE storage_state='cloud_placeholder' AND content_hash IS NULL", [], |r| r.get::<_, i64>(0))?, 1);
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE parent_archive_id IS NOT NULL", [], |r| r.get::<_, i64>(0))?, 0);
        Ok(())
    }).unwrap();
}

#[test]
fn validation_corpus_meets_sc_001_on_technology_category_and_theme() {
    let f = Fixture::new();
    let corpus: &[(&str, &[&str], [&str; 3])] = &[
        (
            "Artisan_Guild/Elven_Ranger_32mm.zip",
            &["Torso.stl", "cape.stl"],
            ["resin", "miniature", "fantasy"],
        ),
        (
            "Archvillain_Games/The_Ferryman.zip",
            &["presupported/figure.lys", "pedestal.stl"],
            ["resin", "bust_statue", "horror"],
        ),
        (
            "StationForge/Orbital_Yard.zip",
            &["Mech.stl", "project.lyt"],
            ["resin", "creature_vehicle", "scifi"],
        ),
        (
            "Resina/Grimdark/Ash_Company.zip",
            &["Squad.stl", "Torso.stl"],
            ["resin", "miniature", "grimdark"],
        ),
        (
            "FDm/Cyberpunk/Skyline.zip",
            &["Roof.stl", "Wall.stl"],
            ["fdm", "scenery", "cyberpunk_modern"],
        ),
        (
            "MakerWorld/Medieval_Stone_Bridge.zip",
            &["plate.gcode", "tiles.stl"],
            ["fdm", "scenery", "historical"],
        ),
        (
            "Workshop/Hardware_Drawer.zip",
            &["Gridfinity_Tray.stl", "Gridfinity_Insert.gcode"],
            ["fdm", "functional", "everyday_tech"],
        ),
        (
            "Loot_Studios/Zombie_Graveyard.zip",
            &["ruin.stl", "fence.stl"],
            ["resin", "scenery", "horror"],
        ),
        (
            "Resin/Manga/Sailor_Chibi.zip",
            &["plinth.stl", "bust.stl"],
            ["resin", "bust_statue", "anime_pop"],
        ),
        (
            "Resina/Fantasy/Tournament_Bases.zip",
            &["basetta.stl", "topper.stl"],
            ["resin", "base_bit", "fantasy"],
        ),
        (
            "OnePageRules/Sci-Fi/Corsairs.zip",
            &["vehicle.stl", "ship.stl"],
            ["resin", "creature_vehicle", "scifi"],
        ),
        (
            "Resin/Historical/Roman_Legion.zip",
            &["squad.stl", "shield.stl"],
            ["resin", "miniature", "historical"],
        ),
    ];
    for &(path, members, _) in corpus {
        archive(&f, path, members);
    }
    scan(&f);
    let mut correct = 0;
    for &(path, _, want) in corpus {
        let got = tags(&f, path.rsplit('/').next().unwrap());
        let facets = ["print_tech", "category", "theme"];
        let got: BTreeSet<_> = got
            .into_iter()
            .filter(|(facet, _)| facets.contains(&facet.as_str()))
            .collect();
        let want = expected(&facets.into_iter().zip(want).collect::<Vec<_>>());
        if got == want {
            correct += 1;
        } else {
            eprintln!("{path}: expected {want:?}; got {got:?}");
        }
    }
    eprintln!(
        "SC-001: {correct}/{} models correct for all three facets",
        corpus.len()
    );
    assert!(correct * 100 >= 90 * corpus.len());
}

#[test]
fn pass_one_leaves_models_pending_and_pass_two_sets_the_current_version() {
    let f = Fixture::new();
    f.file("FDM/Bracket.gcode", b"data");
    run_pass1(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    let version = || {
        f.db.with_reader(|c| {
            Ok(c.query_row("SELECT taxonomy_version FROM models", [], |r| {
                r.get::<_, i64>(0)
            })?)
        })
        .unwrap()
    };
    assert_eq!(version(), 0);
    scan(&f);
    assert_eq!(version(), TAXONOMY_RULES_VERSION);
}

#[test]
fn inventory_invalidates_model_on_metadata_change_even_when_documents_are_equal() {
    let f = Fixture::new();
    let path = "Shield.stl";
    f.file(path, b"small");
    scan(&f);
    let snapshot = || {
        f.db.with_reader(|c| {
            Ok(c.query_row(
                "SELECT m.taxonomy_version,f.search_version,i.title,i.file_tokens FROM models m
            JOIN files f ON f.model_id=m.id JOIN models_fts i ON i.rowid=m.id",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )?)
        })
        .unwrap()
    };
    let (version, file_version, title, tokens) = snapshot();
    assert_eq!(
        (version, file_version),
        (TAXONOMY_RULES_VERSION, TAXONOMY_RULES_VERSION)
    );
    fs::write(f.root.join(path), b"new metadata and content").unwrap();
    run_pass1(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    assert_eq!(snapshot(), (0, file_version, title, tokens));
}

#[test]
fn standalone_three_mf_is_reclassified_when_extraction_adds_or_loses_plate_metadata() {
    let f = Fixture::new();
    let cache = meshcatalog_core::thumbs::initialize_cache(&f.root.with_file_name("app")).unwrap();
    let path = "Project.3mf";
    let mut png = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut png),
        &[255, 0, 0],
        1,
        1,
        image::ExtendedColorType::Rgb8,
    )
    .unwrap();
    let mut zip = ZipWriter::new(fs::File::create(f.root.join(path)).unwrap());
    zip.start_file("Metadata/plate_1.png", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&png).unwrap();
    zip.finish().unwrap();
    let scan = || {
        run_scan_with_previews(
            &f.db,
            f.source,
            &cache,
            &OsMetadataInspector,
            &CancellationToken::new(),
            &mut Events::default(),
        )
        .unwrap()
    };
    scan();
    assert_eq!(tags(&f, path), expected(&[("print_tech", "fdm")]));
    archive(&f, path, &["README.txt"]);
    scan();
    assert_eq!(tags(&f, path), expected(&[("print_tech", "unknown")]));
}

#[test]
fn zip_member_replacement_and_move_change_tags_without_losing_model_identity() {
    let f = Fixture::new();
    let path = "Resina/Parcel.zip";
    archive(&f, path, &["figure/head.stl"]);
    scan(&f);
    assert_eq!(
        tags(&f, "Parcel.zip"),
        expected(&[("print_tech", "resin"), ("category", "miniature")])
    );
    archive(&f, path, &["structure/stone_wall.stl"]);
    scan(&f);
    assert_eq!(
        tags(&f, "Parcel.zip"),
        expected(&[("print_tech", "resin"), ("category", "scenery")])
    );
    let model_id = || {
        f.db.with_reader(|c| {
            Ok(c.query_row(
                "SELECT id FROM models WHERE raw_name='Parcel.zip'",
                [],
                |r| r.get::<_, i64>(0),
            )?)
        })
        .unwrap()
    };
    let original = model_id();
    f.db.with_reader(|c| {
        assert_eq!(model_document_hits(c, "Parcel.zip", "file_tokens:head")?, 0);
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM files_fts WHERE files_fts MATCH 'filename:head'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        Ok(())
    })
    .unwrap();
    fs::create_dir(f.root.join("FDM")).unwrap();
    fs::rename(f.root.join(path), f.root.join("FDM/Parcel.zip")).unwrap();
    scan(&f);
    assert_eq!(model_id(), original);
    assert_eq!(
        tags(&f, "Parcel.zip"),
        expected(&[("print_tech", "fdm"), ("category", "scenery")])
    );
    f.db.with_reader(|c| {
        let (model, version, path): (i64, i64, String) = c.query_row(
            "SELECT i.model_id,f.search_version,i.rel_path FROM files f JOIN files_fts i ON i.rowid=f.id
             WHERE f.parent_archive_id IS NOT NULL AND i.file_id=f.id", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        assert_eq!((model, version), (original, TAXONOMY_RULES_VERSION));
        let tokens: Vec<_> = path.split_whitespace().collect();
        for token in ["fdm", "parcel", "structure"] {
            assert_eq!(tokens.iter().filter(|&&t| t == token).count(), 1, "{path}");
        }
        assert!(!tokens.contains(&"resina") && !tokens.contains(&"stone"));
        Ok(())
    }).unwrap();
}

#[test]
fn a_database_error_rolls_back_tags_titles_and_fts_for_the_whole_batch() {
    let f = Fixture::new();
    f.file("a.zip", b"");
    f.file("b.zip", b"");
    run_pass1(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    f.db.with_writer(|c| {
        c.execute_batch(
            "UPDATE models SET display_title='original'; UPDATE models_fts SET title='indexed';
            CREATE TEMP TRIGGER fail_second BEFORE INSERT ON model_tags
            WHEN NEW.model_id=(SELECT id FROM models WHERE raw_name='b.zip')
            BEGIN SELECT RAISE(ABORT,'test rollback'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    assert!(run_pending_taxonomy(
        &f.db,
        f.source,
        &CancellationToken::new(),
        &PauseGate::default(),
        &mut Events::default()
    )
    .is_err());
    f.db.with_reader(|c| {
        for (sql, want) in [
            ("SELECT count(*) FROM model_tags", 0),
            (
                "SELECT count(*) FROM models WHERE taxonomy_version=0 AND display_title='original'",
                2,
            ),
            (
                "SELECT count(*) FROM models_fts WHERE title='indexed' AND tags_it_en IS NULL",
                2,
            ),
        ] {
            assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, want, "{sql}");
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn sqlite_backfill_batches_offline_models_preserves_overrides_and_resumes_after_cancel() {
    struct CancelAfterBatch<'a> {
        cancel: &'a CancellationToken,
        batch: Option<IndexerBatchUpdatedEvent>,
    }
    impl PipelineSink for CancelAfterBatch<'_> {
        fn progress(&mut self, _: IndexerProgressEvent) {}
        fn error(&mut self, event: IndexerErrorEvent) {
            panic!("{event:?}");
        }
        fn batch_updated(&mut self, event: IndexerBatchUpdatedEvent) {
            assert!(self.batch.replace(event).is_none());
            self.cancel.cancel();
        }
    }

    let f = Fixture::new();
    f.file(
        "Resina/Artisan Guild/AG_Dwarves_King_Thror_32mm.stl",
        b"mesh",
    );
    scan(&f);
    fs::remove_dir_all(&f.root).unwrap();
    let (id, fingerprint) = f.db.with_writer(|c| {
        let identity: (i64, String) = c.query_row("SELECT id,fingerprint FROM models", [], |r| Ok((r.get(0)?,r.get(1)?)))?;
        c.execute_batch("UPDATE models SET taxonomy_version=0,display_title='Titolo M2';
            UPDATE files SET geometry_state='not_applicable',preview_state='not_applicable';
            UPDATE model_tags SET origin='user_override',confidence=1.0,evidence_json='kept addition' WHERE tag_id=(SELECT id FROM tags WHERE slug='32mm');
            UPDATE model_tags SET is_excluded=1,evidence_json='kept exclusion' WHERE tag_id=(SELECT id FROM tags WHERE slug='fantasy');
            INSERT INTO model_tags(model_id,tag_id,origin,confidence) SELECT m.id,t.id,'auto',0.6 FROM models m CROSS JOIN tags t WHERE t.slug='anime_pop';
            WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<251)
            INSERT INTO models(source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,primary_ext,has_cloud_placeholder,taxonomy_version,updated_at)
                SELECT m.source_id,m.folder_id,'zip_archive',s.root_uri || '/legacy' || n.i || '.zip','legacy','legacy' || n.i || '.zip','zip',1,
                    CASE WHEN n.i=251 THEN 99 ELSE 0 END,0 FROM n CROSS JOIN models m JOIN sources s ON s.id=m.source_id LIMIT 251;")?;
        Ok(identity)
    }).unwrap();
    assert!(f.db.sources_with_pending_graphics().unwrap().is_empty());
    let cancel = CancellationToken::new();
    let mut sink = CancelAfterBatch {
        cancel: &cancel,
        batch: None,
    };
    assert_eq!(
        run_pending_taxonomy(&f.db, f.source, &cancel, &PauseGate::default(), &mut sink).unwrap(),
        250
    );
    let batch = sink.batch.unwrap();
    assert_eq!(batch.updated_model_ids.len(), 250);
    assert!(!batch.updated_folder_ids.is_empty());
    assert_eq!(
        run_pending_taxonomy(
            &f.db,
            f.source,
            &CancellationToken::new(),
            &PauseGate::default(),
            &mut Events::default()
        )
        .unwrap(),
        1
    );
    assert_eq!(
        run_pending_taxonomy(
            &f.db,
            f.source,
            &CancellationToken::new(),
            &PauseGate::default(),
            &mut Events::default()
        )
        .unwrap(),
        0
    );
    assert_eq!(
        title(&f, "AG_Dwarves_King_Thror_32mm.stl"),
        "King Thror (Dwarves)"
    );
    f.db.with_reader(|c| {
        assert_eq!(c.query_row("SELECT fingerprint FROM models WHERE id=?1", [id], |r| r.get::<_, String>(0))?, fingerprint);
        assert_eq!(c.query_row("SELECT count(*) FROM files WHERE model_id=?1", [id], |r| r.get::<_, i64>(0))?, 1);
        assert_eq!(c.query_row("SELECT count(*) FROM models WHERE taxonomy_version=99 AND display_title='legacy'", [], |r| r.get::<_, i64>(0))?, 1);
        assert_eq!(c.query_row("SELECT count(*) FROM model_tags WHERE model_id=?1 AND ((origin='user_override' AND confidence=1.0 AND evidence_json='kept addition') OR (is_excluded=1 AND evidence_json='kept exclusion'))", [id], |r| r.get::<_, i64>(0))?, 2);
        let indexed: String = c.query_row("SELECT tags_it_en FROM models_fts WHERE rowid=?1", [id], |r| r.get(0))?;
        assert!(indexed.contains("32mm"));
        assert!(!indexed.contains("Fantasy") && !indexed.contains("anime_pop"));
        Ok(())
    }).unwrap();
}
