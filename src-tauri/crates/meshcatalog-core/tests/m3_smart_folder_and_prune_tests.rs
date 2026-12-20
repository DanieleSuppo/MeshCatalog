mod common;

use common::{Events, Fixture};
use meshcatalog_core::{
    contracts::{FolderCardDto, FolderOriginKind, SearchQuery, ThumbnailOrigin},
    pipeline::{
        run_graphics_scan, run_pending_passes, run_scan_with_previews, GraphicsPasses, PauseGate,
    },
    scanner::attr_guard::{
        MockMetadataInspector, OsMetadataInspector, RawWin32AttrFlags, FILE_ATTRIBUTE_OFFLINE,
    },
    taxonomy::TAXONOMY_RULES_VERSION,
    thumbs::{initialize_cache, renderer::MockThumbnailRenderer},
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs};
use tokio_util::sync::CancellationToken;

fn cards(f: &Fixture, folder: Option<i64>) -> BTreeMap<String, FolderCardDto> {
    let query: SearchQuery = serde_json::from_value(json!({
        "text":"", "viewMode":"models", "sourceFilter":"all", "folderId":folder,
        "facets":{}, "limit":50, "offset":0
    }))
    .unwrap();
    f.db.search_catalog(&query)
        .unwrap()
        .subfolders
        .into_iter()
        .map(|card| (card.name.clone(), card))
        .collect()
}

fn folder(
    c: &Connection,
    source: i64,
    id: i64,
    parent: Option<i64>,
    path: &str,
    visible: bool,
) -> rusqlite::Result<()> {
    c.execute("INSERT INTO folders(id,source_id,parent_id,rel_path,name,is_visible) VALUES(?1,?2,?3,?4,?5,?6)",
        params![id,source,parent,path,path.rsplit('/').next(),visible])?;
    Ok(())
}

fn thumb(c: &Connection, id: i64, origin: &str, path: &str) -> rusqlite::Result<()> {
    let frames = if origin == "wgpu_render" { 4 } else { 1 };
    c.execute("INSERT INTO thumbnails(id,cache_key,rel_webp_path,origin,frame_count,width,height,created_at)
        VALUES(?1,?1,?2,?3,?4,256*?4,256,0)", params![id,path,origin,frames])?;
    Ok(())
}

struct Model<'a> {
    id: i64,
    folder: i64,
    title: &'a str,
    filename: &'a str,
    thumb: Option<i64>,
    triangles: Option<i64>,
    storage: &'a str,
}

fn model(c: &Connection, source: i64, m: Model<'_>) -> rusqlite::Result<()> {
    let path: String = c.query_row(
        "SELECT rel_path FROM folders WHERE id=?1",
        [m.folder],
        |r| r.get(0),
    )?;
    let uri = format!("fixture://{source}/{path}/{}/{}", m.title, m.filename);
    c.execute("INSERT INTO models(id,source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,hero_thumb_id,updated_at,taxonomy_version)
        VALUES(?1,?2,?3,'single_file',?4,?5,?5,?6,0,?7)",params![m.id,source,m.folder,uri,m.title,m.thumb,TAXONOMY_RULES_VERSION])?;
    c.execute("INSERT INTO files(id,model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id,triangle_count,bbox_x_mm,bbox_y_mm,bbox_z_mm)
        VALUES(?1,?1,?2,?3,?4,?5,?5,'stl',?6,0,?7,?8,1,1,1)",params![m.id,source,m.folder,uri,m.filename,m.storage,m.thumb,m.triangles])?;
    Ok(())
}

fn refresh(f: &Fixture) {
    // Trigger the normal preview refresh without making the synthetic candidates pending.
    let name = "refresh-probe.png";
    let probe = f.root.join(name);
    image::RgbImage::new(96, 96).save(&probe).unwrap();
    let length = fs::metadata(&probe).unwrap().len() as i64;
    f.db.with_writer(|c| {
        c.execute("UPDATE files SET preview_state='not_applicable',geometry_state='not_applicable'", [])?;
        c.execute("INSERT INTO files(source_id,uri,rel_path,filename,ext,storage_state,size_bytes,preview_state,geometry_state)
            SELECT id,root_uri || '/' || ?2,?2,?2,'png','local_resident',?3,'pending','not_applicable' FROM sources WHERE id=?1", params![f.source, name, length])?;
        Ok(())
    }).unwrap();
    let mut events = Events::default();
    run_pending_passes(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut events,
        GraphicsPasses {
            cache: &initialize_cache(&f.root.with_file_name("refresh-cache")).unwrap(),
            renderer: &MockThumbnailRenderer,
            gate: &PauseGate::default(),
        },
    )
    .unwrap();
    assert!(events.errors.is_empty(), "{:?}", events.errors);
    f.db.with_writer(|c| {
        c.execute(
            "DELETE FROM files WHERE source_id=?1 AND filename=?2",
            params![f.source, name],
        )?;
        Ok(())
    })
    .unwrap();
}

fn summary(f: &Fixture, folder: i64) -> Value {
    f.db.with_reader(|c| {
        let s: String = c.query_row(
            "SELECT summary_json FROM folders WHERE id=?1",
            [folder],
            |r| r.get(0),
        )?;
        Ok(serde_json::from_str(&s).unwrap())
    })
    .unwrap()
}

#[test]
fn folder_hero_uses_representative_names_across_origins_and_adapts_as_candidates_disappear() {
    let f = Fixture::new();
    f.db.with_writer(|c| {
        folder(c, f.source, 1, None, "Priority", true)?;
        for (id, origin, title, filename, triangles) in [
            (1, "wgpu_render", "A micro", "bit.stl", Some(1999)),
            (2, "wgpu_render", "B rich", "body.stl", Some(2000)),
            (3, "lys_preview", "C Lychee", "Lychee.lys", None),
            (4, "3mf_plate", "D Plate", "Plate Complete.3mf", None),
            (
                5,
                "creator_image",
                "E creator",
                "Creator Complete.png",
                None,
            ),
            (6, "creator_image", "A ignored", "studio-BANNER.png", None),
            (7, "creator_image", "F creator", "Creator render.png", None),
        ] {
            thumb(c, id, origin, "unused")?;
            model(
                c,
                f.source,
                Model {
                    id,
                    folder: 1,
                    title,
                    filename,
                    thumb: Some(id),
                    triangles,
                    storage: "local_resident",
                },
            )?;
        }
        Ok(())
    })
    .unwrap();
    for (hero, mosaic) in [
        (Some(4), vec![5, 3, 7]),
        (Some(5), vec![3, 7, 1]),
        (Some(3), vec![7, 1, 2]),
        (Some(7), vec![1, 2]),
        (Some(1), vec![2]),
        (Some(2), vec![]),
        (None, vec![]),
    ] {
        refresh(&f);
        let card = &cards(&f, None)["Priority"];
        assert_eq!(card.hero_thumbnail.as_ref().map(|t| t.id), hero);
        assert_eq!(
            card.mosaic_thumbnails
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            mosaic
        );
        assert_eq!(card.scrub_items.first().map(|s| s.thumbnail.id), hero);
        assert!(card.scrub_items.iter().all(|s| s.model_id != 6));
        if let Some(hero) = hero {
            let t = card.hero_thumbnail.as_ref().unwrap();
            if hero <= 2 {
                assert_eq!(
                    (t.origin, t.frame_count, t.width),
                    (ThumbnailOrigin::WgpuRender, 4, 1024)
                );
            }
            f.db.with_writer(|c| {
                c.execute("DELETE FROM models WHERE id=?1", [hero])?;
                Ok(())
            })
            .unwrap();
        }
    }
}

#[test]
fn canonical_folder_ties_ignore_model_and_thumbnail_id_order() {
    for swapped in [false, true] {
        let f = Fixture::new();
        let (alpha, zeta) = if swapped { (20, 10) } else { (10, 20) };
        f.db.with_writer(|c| {
            folder(c, f.source, 1, None, "Shelf", true)?;
            let mut candidates = [(zeta, "Zeta"), (alpha, "Alpha")];
            candidates.sort_unstable_by_key(|(id, _)| *id);
            for (id, title) in candidates {
                thumb(c, id, "wgpu_render", title)?;
            }
            for (id, title) in [(zeta, "Zeta"), (alpha, "Alpha")] {
                model(
                    c,
                    f.source,
                    Model {
                        id,
                        folder: 1,
                        title,
                        filename: "Complete.stl",
                        thumb: Some(id),
                        triangles: Some(1),
                        storage: "local_resident",
                    },
                )?;
            }
            Ok(())
        })
        .unwrap();
        refresh(&f);
        let card = &cards(&f, None)["Shelf"];
        assert_eq!(card.hero_thumbnail.as_ref().map(|t| t.id), Some(alpha));
        assert_eq!(
            card.scrub_items
                .iter()
                .map(|s| s.display_title.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Zeta"]
        );
    }
}

#[test]
fn orphan_guide_and_bad_asset_do_not_block_child_hero() {
    let f = Fixture::new();
    f.db.with_writer(|c| {
        folder(c,f.source,1,None,"Knight",true)?;
        folder(c,f.source,2,Some(1),"Knight/Child",true)?;
        for (id, name) in [(31,"Knight Guide.png"),(32,"Knight Complete.png")] {
            thumb(c,id,"creator_image",name)?;
            c.execute("INSERT INTO files(id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id)
              VALUES(?1,?2,1,'fixture:///' || ?1,?3,?3,'png','local_resident',1,?1)",params![id,f.source,name])?;
        }
        c.execute("INSERT INTO thumbnail_analysis VALUES(32,1,'invalid',NULL,NULL)",[])?;
        thumb(c,33,"wgpu_render","child")?;
        model(c,f.source,Model{id:33,folder:2,title:"Knight",filename:"Knight Whole.stl",thumb:Some(33),triangles:Some(1),storage:"local_resident"})?;
        Ok(())
    }).unwrap();
    refresh(&f);
    let card = &cards(&f, None)["Knight"];
    assert_eq!(card.hero_thumbnail.as_ref().map(|t| t.id), Some(33));
    assert_eq!(card.scrub_items.len(), 1);
    assert!(card.mosaic_thumbnails.is_empty());
}

#[test]
fn orphan_release_poster_competes_by_rank_without_entering_model_scrub() {
    let f = Fixture::new();
    f.db.with_writer(|c| {
        for (id, parent, path) in [(1, None, "Release"), (2, Some(1), "Release/Alpha"),
            (3, Some(1), "Release/Zeta"), (4, Some(3), "Release/Zeta/Deep")] {
            folder(c, f.source, id, parent, path, true)?;
        }
        for (id, folder, title, preview) in [(11,2,"Zulu",11), (12,4,"alpha",12),
            (13,4,"Alpha",13), (14,2,"Omega",14), (15,2,"Repeat",14)] {
            thumb(c, id, "wgpu_render", "render")?;
            model(c, f.source, Model {id,folder,title,filename:"body.stl",thumb:Some(preview),
                triangles:Some(4_000),storage:"local_resident"})?;
        }
        for (id, folder, name) in [(90, 1, "Full_Release.jpg"), (91, 4, "Full_Release.jpg")] {
            thumb(c, id, "creator_image", name)?;
            c.execute("INSERT INTO files(id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id)
                VALUES(?1,?2,?3,'fixture://poster/' || ?1,?4,?4,'jpg','local_resident',1,?1)", params![id,f.source,folder,name])?;
        }
        Ok(())
    }).unwrap();
    for (hero, mosaic) in [
        (90, vec![14, 13, 12]),
        (91, vec![14, 13, 12]),
        (14, vec![13, 12, 11]),
    ] {
        refresh(&f);
        let card = &cards(&f, None)["Release"];
        assert_eq!(card.hero_thumbnail.as_ref().unwrap().id, hero);
        assert_eq!(
            card.mosaic_thumbnails
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            mosaic
        );
        assert_eq!(
            card.scrub_items
                .iter()
                .map(|s| s.model_id)
                .collect::<Vec<_>>(),
            [14, 13, 15, 12, 11]
        );
        if hero >= 90 {
            f.db.with_writer(|c| {
                c.execute("DELETE FROM files WHERE id=?1", [hero])?;
                Ok(())
            })
            .unwrap();
        }
    }
}

#[test]
fn recursive_sampling_round_robins_visible_children_and_aggregates_badges() {
    let f = Fixture::new();
    f.db.with_writer(|c| {
        for (id, parent, path, visible) in [
            (1, None, "Parent", true),
            (2, Some(1), "Parent/zeta", true),
            (3, Some(1), "Parent/Alpha", true),
            (4, Some(3), "Parent/Alpha/deep", true),
            (5, Some(1), "Parent/Hidden", false),
            (6, None, "Remote", true),
            (7, None, "Placeholder", true),
            (8, None, "Local", true),
        ] {
            folder(c, f.source, id, parent, path, visible)?;
        }
        for id in 1..=20 {
            thumb(c, id, "3mf_plate", "unused")?;
        }
        for (id, folder, storage) in [
            (1, 1, "local_resident"),
            (2, 1, "local_resident"),
            (3, 5, "local_resident"),
            (4, 2, "local_resident"),
            (5, 4, "dropbox_remote"),
            (6, 2, "local_resident"),
            (7, 4, "local_resident"),
            (21, 6, "dropbox_remote"),
            (22, 7, "cloud_placeholder"),
            (23, 8, "local_resident"),
        ] {
            model(
                c,
                f.source,
                Model {
                    id,
                    folder,
                    title: &format!("Title {id:02}"),
                    filename: "model.stl",
                    thumb: (id < 21).then_some(if id == 2 { 1 } else { id }),
                    triangles: None,
                    storage,
                },
            )?;
        }
        for id in 8..=20 {
            model(
                c,
                f.source,
                Model {
                    id,
                    folder: if id % 2 == 0 { 2 } else { 4 },
                    title: &format!("Title {id:02}"),
                    filename: "model.stl",
                    thumb: Some(id),
                    triangles: None,
                    storage: "local_resident",
                },
            )?;
        }
        c.execute_batch(
            "INSERT INTO model_tags(model_id,tag_id,origin,is_excluded)
          SELECT 5,id,'auto',0 FROM tags WHERE facet='print_tech' AND slug='resin';
          INSERT INTO model_tags(model_id,tag_id,origin,is_excluded)
          SELECT 7,id,'user_override',0 FROM tags WHERE facet='print_tech' AND slug='fdm';
          INSERT INTO model_tags(model_id,tag_id,origin,is_excluded)
          SELECT 6,id,'user_override',1 FROM tags WHERE facet='print_tech' AND slug='resin';",
        )?;
        Ok(())
    })
    .unwrap();
    refresh(&f);
    let root = cards(&f, None);
    let p = &root["Parent"];
    assert_eq!(p.origin_kind, FolderOriginKind::Mixed);
    assert_eq!((p.resin_model_count, p.fdm_model_count), (1, 1));
    assert_eq!(
        (
            p.recursive_file_count,
            p.recursive_model_count,
            p.nested_folder_count
        ),
        (20, 20, 3)
    );
    let s = summary(&f, 1);
    for (key, n) in [
        ("cloud", 1),
        ("local", 19),
        ("stl", 20),
        ("resin", 1),
        ("fdm", 1),
    ] {
        assert_eq!(s[key], n);
    }
    assert_eq!(p.hero_thumbnail.as_ref().unwrap().id, 1);
    assert_eq!(
        p.mosaic_thumbnails.iter().map(|t| t.id).collect::<Vec<_>>(),
        [5, 4, 7]
    );
    assert_eq!(
        p.scrub_items.iter().map(|s| s.model_id).collect::<Vec<_>>(),
        [1, 2, 5, 4, 7, 6, 9, 8, 11, 10, 13, 12]
    );
    assert_eq!(p.scrub_items[2].display_title, "Title 05");
    let child = cards(&f, Some(1));
    assert_eq!(child["Alpha"].hero_thumbnail.as_ref().unwrap().id, 5);
    assert!(!child.contains_key("Hidden"));
    for (name, kind, cloud, local, placeholder) in [
        ("Remote", FolderOriginKind::Cloud, 1, 0, false),
        ("Placeholder", FolderOriginKind::Cloud, 1, 0, true),
        ("Local", FolderOriginKind::Local, 0, 1, false),
    ] {
        let card = &root[name];
        assert_eq!(card.origin_kind, kind);
        assert_eq!(card.has_cloud_placeholder, placeholder);
        assert!(
            card.hero_thumbnail.is_none()
                && card.mosaic_thumbnails.is_empty()
                && card.scrub_items.is_empty()
        );
        let s = summary(&f, card.id);
        assert_eq!(
            (s["cloud"].as_i64(), s["local"].as_i64()),
            (Some(cloud), Some(local))
        );
    }
    refresh(&f);
    assert_eq!(
        serde_json::to_value(root).unwrap(),
        serde_json::to_value(cards(&f, None)).unwrap()
    );
    f.db.with_writer(|c| {
        thumb(c,24,"creator_image","unused")?;
        c.execute_batch("UPDATE models SET hero_thumb_id=NULL WHERE id IN (1,2);
            UPDATE models SET hero_thumb_id=24 WHERE id=4;
            UPDATE files SET thumb_id=24,filename='zeta Complete.stl' WHERE id=4;
            INSERT INTO files(model_id,source_id,folder_id,parent_archive_id,uri,rel_path,filename,ext,storage_state,size_bytes)
            SELECT model_id,source_id,folder_id,id,uri||'/member','entry.stl','entry.stl','stl','zip_entry',0
            FROM files WHERE id IN (21,23);")?;
        Ok(())
    }).unwrap();
    refresh(&f);
    let root = cards(&f, None);
    let parent = &root["Parent"];
    assert_eq!(parent.hero_thumbnail.as_ref().unwrap().id, 24);
    assert_eq!(
        parent
            .scrub_items
            .iter()
            .take(4)
            .map(|s| s.model_id)
            .collect::<Vec<_>>(),
        [4, 5, 7, 6]
    );
    assert_eq!(summary(&f, 6)["cloud"], 2);
    assert_eq!(summary(&f, 6)["local"], 0);
    assert_eq!(summary(&f, 8)["local"], 2);
    assert_eq!(summary(&f, 8)["cloud"], 0);
    f.db.with_writer(|c| {
        c.execute(
            "UPDATE folders SET recursive_file_count=99 WHERE name='Remote'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        cards(&f, None)["Remote"].origin_kind,
        FolderOriginKind::Cloud
    );
}

#[test]
fn folder_hydration_handles_more_ids_than_sqlite_bind_slots_and_caps_stored_refs() {
    let f = Fixture::new();
    f.db.with_writer(|c| {
        c.execute_batch("WITH RECURSIVE seq(id) AS (VALUES(1) UNION ALL SELECT id+1 FROM seq WHERE id<33600)
            INSERT INTO thumbnails(id,cache_key,rel_webp_path,origin,frame_count,width,height,created_at)
            SELECT id,id,'unused','creator_image',1,256,256,0 FROM seq;")?;
        c.execute("WITH RECURSIVE seq(id) AS (VALUES(1) UNION ALL SELECT id+1 FROM seq WHERE id<2800),
            offsets(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM offsets WHERE n<13)
            INSERT INTO folders(id,source_id,rel_path,name,hero_thumb_id,preview_json,scrub_json)
            SELECT id,?1,'folder-'||id,'folder-'||id,id*12-11,
                json_array(id*12-11,id*12-10,id*12-10,id*12-9,id*12-8,id*12-7),
                (SELECT json_group_array(json_object('modelId',n,'displayTitle','Title '||n,
                    'thumbId', CASE WHEN n<=12 THEN (id-1)*12+n ELSE 1 END)) FROM offsets)
            FROM seq", [f.source])?;
        c.execute("UPDATE folders SET hero_thumb_id=999999,preview_json='[999999,2]' WHERE id=1", [])?;
        Ok(())
    }).unwrap();
    let result = cards(&f, None);
    assert_eq!(result.len(), 2800);
    assert!(result["folder-1"].hero_thumbnail.is_none());
    assert_eq!(
        result["folder-1"]
            .mosaic_thumbnails
            .iter()
            .map(|t| t.id)
            .collect::<Vec<_>>(),
        [2]
    );
    for id in [2, 1400, 2800] {
        let card = &result[&format!("folder-{id}")];
        let base = (id - 1) * 12;
        assert_eq!(card.hero_thumbnail.as_ref().unwrap().id, base + 1);
        assert_eq!(
            card.mosaic_thumbnails
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            [base + 2, base + 3, base + 4]
        );
        assert_eq!(
            card.scrub_items
                .iter()
                .map(|s| s.thumbnail.id)
                .collect::<Vec<_>>(),
            (base + 1..=base + 12).collect::<Vec<_>>()
        );
        assert_eq!(card.origin_kind, FolderOriginKind::Local);
    }
}

#[test]
fn using_previews_and_geometry_updates_subfolders_without_opening_placeholders() {
    use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};
    let f = Fixture::new();
    let cache = initialize_cache(&f.root.with_file_name("app")).unwrap();
    let mut image = Vec::new();
    PngEncoder::new(&mut image)
        .write_image(&vec![128; 64 * 64 * 4], 64, 64, ExtendedColorType::Rgba8)
        .unwrap();
    f.file("Art/Dragon/Dragon.stl", b"mesh");
    f.file("Art/Dragon/Dragon.png", &image);
    f.file("Pictures/cover.png", &image);
    f.file(
        "Geometry/usable.obj",
        b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
    );
    let offline = f.root.join("Cloud/never.obj");
    f.file("Cloud/never.obj", b"not an OBJ");
    let inspector = MockMetadataInspector::new([(
        offline,
        RawWin32AttrFlags {
            file_attributes: FILE_ATTRIBUTE_OFFLINE,
            is_symlink: false,
            reparse_tag: None,
        },
    )]);
    let token = CancellationToken::new();
    run_scan_with_previews(
        &f.db,
        f.source,
        &cache,
        &inspector,
        &token,
        &mut Events::default(),
    )
    .unwrap();
    let root_id = cards(&f, None)["Test library"].id;
    let root = cards(&f, Some(root_id));
    for name in ["Art", "Pictures"] {
        assert_eq!(
            root[name].hero_thumbnail.as_ref().unwrap().origin,
            ThumbnailOrigin::CreatorImage
        );
    }
    assert!(root["Pictures"].scrub_items.is_empty());
    assert_eq!(root["Cloud"].origin_kind, FolderOriginKind::Cloud);
    assert!(root["Cloud"].scrub_items.is_empty());
    run_graphics_scan(
        &f.db,
        f.source,
        &inspector,
        &token,
        &mut Events::default(),
        GraphicsPasses {
            cache: &cache,
            renderer: &MockThumbnailRenderer,
            gate: &PauseGate::default(),
        },
    )
    .unwrap();
    fs::remove_dir_all(&f.root).unwrap();
    let root = cards(&f, Some(root_id));
    let geometry = root["Geometry"].hero_thumbnail.as_ref().unwrap();
    assert_eq!(
        (geometry.origin, geometry.frame_count),
        (ThumbnailOrigin::WgpuRender, 4)
    );
    assert_eq!(root["Cloud"].origin_kind, FolderOriginKind::Cloud);
    f.db.with_reader(|c| {
        let row: (String,Option<String>,Option<i64>) = c.query_row("SELECT storage_state,content_hash,triangle_count FROM files WHERE filename='never.obj'", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        assert_eq!(row,("cloud_placeholder".to_owned(),None,None));
        Ok(())
    }).unwrap();
}

#[test]
fn post_scan_prune_keeps_every_reference_and_removes_only_orphans() {
    let f = Fixture::new();
    let cache = initialize_cache(&f.root.with_file_name("app")).unwrap();
    let paths = (1..=6)
        .map(|id: u8| {
            let hash = blake3::hash(&[id]).to_hex();
            let path = format!("{}/{}.webp", &hash[..2], hash);
            let file = cache.join(&path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, [id]).unwrap();
            path
        })
        .collect::<Vec<_>>();
    f.db.with_writer(|c| {
        c.execute("INSERT INTO sources(id,kind,name,root_uri,created_at) VALUES(99,'dropbox','Keep','fixture://prune',0)",[])?;
        for (idx,path) in paths.iter().enumerate() { thumb(c,idx as i64+1,"creator_image",path)?; }
        thumb(c,7,"creator_image",&paths[4])?;
        folder(c,99,1,None,"Keep",true)?;
        model(c,99,Model{id:1,folder:1,title:"Kept",filename:"kept.stl",thumb:Some(1),triangles:None,storage:"dropbox_remote"})?;
        c.execute("UPDATE models SET hero_thumb_id=2 WHERE id=1",[])?;
        c.execute("UPDATE folders SET hero_thumb_id=3,preview_json='[4]',scrub_json='[{\"modelId\":1,\"displayTitle\":\"Kept\",\"thumbId\":5}]' WHERE id=1",[])?;
        Ok(())
    }).unwrap();
    run_scan_with_previews(
        &f.db,
        f.source,
        &cache,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut Events::default(),
    )
    .unwrap();
    f.db.with_reader(|c| {
        assert_eq!(
            c.query_row(
                "SELECT group_concat(id) FROM (SELECT id FROM thumbnails ORDER BY id)",
                [],
                |r| r.get::<_, String>(0)
            )?,
            "1,2,3,4,5"
        );
        Ok(())
    })
    .unwrap();
    for (i, path) in paths.iter().enumerate() {
        assert_eq!(cache.join(path).exists(), i < 5);
    }
}
