use std::io::{Cursor, Write};

use meshcatalog_core::mesh::{parse_mesh, MeshError};
use zip::{write::SimpleFileOptions, ZipWriter};

const ASCII_STL: &[u8] = b"solid mesh\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 2 0 0\nvertex 0 4 0\nendloop\nendfacet\nendsolid mesh\n";
const OBJ: &[u8] = b"v 0 0 0\nv 2 0 0\nv 2 4 0\nv 0 4 0\nf -4 -3 -2 -1\n";
const PLY_BODY: &str = "element vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n";

#[test]
fn stl_binary_and_ascii_are_normalized_and_budgeted_before_allocation() {
    let mut binary = vec![0; 84];
    binary[80] = 1;
    for coord in [0.0_f32, 0., 1., 0., 0., 0., 2., 0., 0., 0., 4., 0.] {
        binary.extend(coord.to_le_bytes());
    }
    binary.extend([0, 0]);
    for payload in [ASCII_STL, &binary] {
        let mesh = parse_mesh("stl", payload, 10).unwrap();
        assert_eq!(mesh.triangle_count(), 1);
        assert_eq!(mesh.bbox_mm(), [2.0, 4.0, 0.0]);
        assert_eq!(mesh.positions()[0], [-1.0, -2.0, 0.0]);
        assert_eq!(mesh.normals()[0], [0.0, 0.0, 1.0]);
        let bytes = mesh.msh1_bytes().unwrap();
        assert_eq!(&bytes[..12], b"MSH1\x01\0\0\0\x01\0\0\0");
        assert_eq!(bytes.len(), 28 + 3 * 24);
        assert!(matches!(
            parse_mesh("stl", payload, 0),
            Err(MeshError::TriangleLimit(_))
        ));
    }
    binary[..6].copy_from_slice(b"solid ");
    binary[80] = 3;
    let valid = binary[84..].to_vec();
    binary.extend_from_slice(&valid);
    binary.extend_from_slice(&valid);
    binary.extend_from_slice(&[0; 64]);
    binary[146..150].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(parse_mesh("stl", &binary, 3).unwrap().triangle_count(), 2);
    assert!(matches!(
        parse_mesh("stl", &binary, 2),
        Err(MeshError::TriangleLimit(3))
    ));
    binary[84..134].fill(0);
    binary[196..200].copy_from_slice(&f32::INFINITY.to_le_bytes());
    assert!(matches!(
        parse_mesh("stl", &binary, 3),
        Err(MeshError::Corrupt)
    ));
    let ascii = "SOLID test\nFacet\t NORMAL 0 0 1\nOuter  LOOP\nVertex 0 0 0\nVERTEX 1 0 0\nvertex 0 1 0\nENDLOOP\nEndFacet\nENDSOLID\n# footer";
    assert_eq!(
        parse_mesh("stl", ascii.as_bytes(), 1)
            .unwrap()
            .triangle_count(),
        1
    );
    binary[80] = 255;
    assert!(parse_mesh("stl", &binary, 10).is_err());
    assert!(parse_mesh("stl", b"solid empty\nendsolid empty", 10).is_err());
}

#[test]
fn obj_ngons_and_ply_ascii_little_and_big_endian_have_exact_metrics() {
    let mesh = parse_mesh("obj", OBJ, 10).unwrap();
    assert_eq!(mesh.triangle_count(), 2);
    assert_eq!(mesh.bbox_mm(), [2., 4., 0.]);
    assert!(matches!(
        parse_mesh("obj", OBJ, 1),
        Err(MeshError::TriangleLimit(2))
    ));
    let ascii =
        format!("ply\nformat ascii 1.0\n{PLY_BODY}0 0 0\n2 0 0\n0 4 0\n3 0 1 2\n").into_bytes();
    let binary = |le| {
        let format = if le {
            "binary_little_endian"
        } else {
            "binary_big_endian"
        };
        let mut bytes = format!("ply\nformat {format} 1.0\n{PLY_BODY}").into_bytes();
        for v in [0.0_f32, 0., 0., 2., 0., 0., 0., 4., 0.] {
            bytes.extend(if le { v.to_le_bytes() } else { v.to_be_bytes() });
        }
        bytes.push(3);
        for i in [0_i32, 1, 2] {
            bytes.extend(if le { i.to_le_bytes() } else { i.to_be_bytes() });
        }
        bytes
    };
    for bytes in [ascii, binary(true), binary(false)] {
        let mesh = parse_mesh("ply", &bytes, 10).unwrap();
        assert_eq!(mesh.triangle_count(), 1);
        assert_eq!(mesh.bbox_mm(), [2., 4., 0.]);
    }
    let invalid = format!("ply\nformat ascii 1.0\n{PLY_BODY}0 0 0\n0 0 0\n0 0 0\n3 0 1 2\n");
    assert!(parse_mesh("ply", invalid.as_bytes(), 10).is_err());
}

fn glb_fixture() -> Vec<u8> {
    let mut json = br#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"scale":[2,1,1],"children":[1]},{"mesh":0,"translation":[1,3,0]}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"buffers":[{"byteLength":36}],"bufferViews":[{"buffer":0,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}]}"#.to_vec();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut glb = b"glTF".to_vec();
    glb.extend(2_u32.to_le_bytes());
    glb.extend(((12 + 8 + json.len() + 8 + 36) as u32).to_le_bytes());
    glb.extend((json.len() as u32).to_le_bytes());
    glb.extend(b"JSON");
    glb.extend(json);
    glb.extend(36_u32.to_le_bytes());
    glb.extend(b"BIN\0");
    for v in [0.0_f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
        glb.extend(v.to_le_bytes());
    }
    glb
}

#[test]
fn glb_nodes_apply_parent_transforms_and_scale_meters_to_mm() {
    let mesh = parse_mesh("glb", &glb_fixture(), 10).unwrap();
    assert_eq!(mesh.bbox_mm(), [2000., 1000., 0.]);
    assert_eq!(mesh.positions()[0], [-1000., -500., 0.]);
}

#[test]
fn glb_rejects_an_empty_position_accessor_without_panicking() {
    let mut bytes = glb_fixture();
    let field = bytes
        .windows(b"\"count\":3".len())
        .position(|part| part == b"\"count\":3")
        .unwrap();
    bytes[field + b"\"count\":".len()] = b'0';
    assert!(matches!(
        parse_mesh("glb", &bytes, 10),
        Err(MeshError::Corrupt)
    ));
}

fn three_mf_fixture() -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let main = br#"<model unit="centimeter" xmlns:p="urn:model"><resources><object id="1"><components><component objectid="8" p:path="/3D/Objects/part.model" transform="2 0 0 0 1 0 0 0 1 1 0 0"/></components></object></resources><build><item objectid="1" transform="1 0 0 0 3 0 0 0 1 0 5 0"/></build></model>"#;
    let part = br#"<model unit="centimeter"><resources><object id="8"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources></model>"#;
    zip.start_file("3D/3dmodel.model", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(main).unwrap();
    zip.start_file("3D/Objects/part.model", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(part).unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn three_mf_reads_cross_part_components_and_applies_build_transforms() {
    let mesh = parse_mesh("3mf", &three_mf_fixture(), 10).unwrap();
    assert_eq!(mesh.triangle_count(), 1);
    assert_eq!(mesh.bbox_mm(), [20., 30., 0.]);
    assert_eq!(mesh.positions()[0], [-10., -15., 0.]);
}

#[test]
fn three_mf_ignores_parts_outside_the_build() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("3D/3dmodel.model", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"<model/>").unwrap();
    for part in ["a", "b"] {
        zip.start_file(
            format!("3D/Objects/{part}.model"),
            SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(
            br#"<model><resources><object id="1"><mesh><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources></model>"#,
        )
        .unwrap();
    }
    let archive = zip.finish().unwrap().into_inner();
    assert!(matches!(
        parse_mesh("3mf", &archive, 1),
        Err(MeshError::Unsupported)
    ));
}

#[test]
fn heterogeneous_resident_corpus_gets_thumbnails_and_whole_mesh_wins_pack_hero() {
    use meshcatalog_core::{
        mesh::NormalizedMesh,
        pipeline::{run_graphics_scan, GraphicsPasses, PauseGate},
        scanner::attr_guard::OsMetadataInspector,
        thumbs::{
            initialize_cache,
            renderer::{MeshThumbnailRenderer, MockThumbnailRenderer, RenderError, ThumbnailAxes},
        },
    };
    use std::sync::Mutex;
    use tokio_util::sync::CancellationToken;
    #[derive(Default)]
    struct AxesRecorder(Mutex<Vec<ThumbnailAxes>>);
    impl MeshThumbnailRenderer for AxesRecorder {
        fn render_four_angles(&self, mesh: &NormalizedMesh) -> Result<Vec<u8>, RenderError> {
            MockThumbnailRenderer.render_four_angles(mesh)
        }

        fn render_four_angles_with_axes(
            &self,
            mesh: &NormalizedMesh,
            axes: ThumbnailAxes,
        ) -> Result<Vec<u8>, RenderError> {
            self.0.lock().unwrap().push(axes);
            self.render_four_angles(mesh)
        }
    }
    let renderer = AxesRecorder::default();
    let f = common::Fixture::new();
    let cache = initialize_cache(&f.root.with_file_name("app")).unwrap();
    let ply = format!("ply\nformat ascii 1.0\n{PLY_BODY}0 0 0\n2 0 0\n0 4 0\n3 0 1 2\n");
    for (name, bytes) in [
        ("stl/model.stl", ASCII_STL),
        ("obj/model.obj", OBJ),
        ("ply/model.ply", ply.as_bytes()),
        ("glb/model.glb", &glb_fixture()),
        ("3mf/model.3mf", &three_mf_fixture()),
    ] {
        f.file(name, bytes);
    }
    let rich = ["v 0 0 0\nv 1 0 0\nv 0 1 0\n", &"f 1 2 3\n".repeat(2_000)].concat();
    f.file("pack/Complete.obj", rich.as_bytes());
    f.file(
        "pack/Body.obj",
        b"v 0 0 0\nv 10000 0 0\nv 0 10000 0\nf 1 2 3\n",
    );
    run_graphics_scan(
        &f.db,
        f.source,
        &OsMetadataInspector,
        &CancellationToken::new(),
        &mut common::Events::default(),
        GraphicsPasses {
            cache: &cache,
            renderer: &renderer,
            gate: &PauseGate::default(),
        },
    )
    .unwrap();
    let orientations = renderer.0.into_inner().unwrap();
    assert_eq!(orientations.len(), 7);
    assert_eq!(
        orientations
            .iter()
            .filter(|&&axes| axes == ThumbnailAxes::ZUp)
            .count(),
        3
    );
    f.db.with_reader(|db| {
        let (covered,total): (i64,i64) = db.query_row("SELECT count(thumb_id), count(*) FROM files", [], |r| Ok((r.get(0)?,r.get(1)?)))?;
        assert_eq!(total, 7);
        assert!(covered * 100 >= total * 95);
        let hero: String = db.query_row("SELECT f.filename FROM files f JOIN models m ON m.hero_thumb_id=f.thumb_id AND m.id=f.model_id WHERE f.filename IN ('Complete.obj','Body.obj')", [], |r| r.get(0))?;
        assert_eq!(hero, "Complete.obj");
        Ok(())
    }).unwrap();
}

#[test]
fn representative_cover_uses_context_not_origin_or_size() {
    use meshcatalog_core::{
        pipeline::{run_pending_passes, GraphicsPasses, PauseGate},
        scanner::attr_guard::OsMetadataInspector,
        thumbs::{initialize_cache, renderer::MockThumbnailRenderer},
    };
    use rusqlite::params;
    use tokio_util::sync::CancellationToken;
    type Candidate = (&'static str, &'static str, i64, i64);
    let cases: [(&str, &[Candidate], Option<&str>); 12] = [
        (
            "BlueDragon",
            &[
                ("BlueDragon Complete.stl", "wgpu_render", 62_600_000, 1000),
                ("BlueDragon Base.stl", "wgpu_render", 82_700_000, 5000),
            ],
            Some("BlueDragon Complete.stl"),
        ),
        (
            "Diplodocus",
            &[
                ("Diplodocus Whole.stl", "wgpu_render", 15_000_000, 1000),
                ("Diplodocus Body.stl", "wgpu_render", 20_000_000, 6000),
            ],
            Some("Diplodocus Whole.stl"),
        ),
        (
            "Basette",
            &[
                ("round_base.stl", "wgpu_render", 1, 1000),
                ("kit_screw.stl", "wgpu_render", 2, 6000),
            ],
            Some("round_base.stl"),
        ),
        (
            "Kit",
            &[
                ("Kit Assembled.jpg", "creator_image", 1, 0),
                ("screw.stl", "wgpu_render", 2, 6000),
            ],
            Some("Kit Assembled.jpg"),
        ),
        (
            "Knight",
            &[
                ("Knight Complete.stl", "wgpu_render", 1, 1000),
                ("Knight PFV supports.png", "creator_image", 2, 0),
            ],
            Some("Knight Complete.stl"),
        ),
        (
            "Dragon Set",
            &[
                ("Dragon Set comparison.png", "creator_image", 1, 0),
                ("Dragon Part 1.stl", "wgpu_render", 2, 6000),
            ],
            Some("Dragon Set comparison.png"),
        ),
        (
            "Knight",
            &[
                ("Knight Whole.3mf", "3mf_plate", 1, 0),
                ("Other Piece.jpg", "creator_image", 2, 0),
            ],
            Some("Knight Whole.3mf"),
        ),
        (
            "Knight",
            &[
                ("Knight Whole clean.stl", "wgpu_render", 10_000_000, 1000),
                (
                    "Knight Whole supported.stl",
                    "wgpu_render",
                    20_000_000,
                    6000,
                ),
            ],
            Some("Knight Whole clean.stl"),
        ),
        (
            "Knight",
            &[
                ("Knight Assembled.stl", "wgpu_render", 1, 1000),
                ("Knight Whole Body.stl", "wgpu_render", 2, 6000),
            ],
            Some("Knight Assembled.stl"),
        ),
        (
            "Knight",
            &[
                ("Knight A.stl", "wgpu_render", 1, 1000),
                ("Knight B.stl", "wgpu_render", 1, 1000),
            ],
            Some("Knight A.stl"),
        ),
        (
            "Knight",
            &[
                ("Knight Whole.stl", "wgpu_render", 104_857_601, 1000),
                ("Knight Guide.png", "creator_image", 1, 0),
            ],
            Some("Knight Whole.stl"),
        ),
        (
            "Knight",
            &[("Knight Guide.png", "creator_image", 1, 0)],
            None,
        ),
    ];
    for reversed in [false, true] {
        let f = common::Fixture::new();
        f.db.with_writer(|c| {
            for (index, (title, candidates, _)) in cases.iter().enumerate() {
                let m = index as i64 + 1;
                let pack = format!("fixture://{m}");
                c.execute("INSERT INTO models(id,source_id,container_kind,canonical_uri,display_title,raw_name,updated_at) VALUES(?1,?2,?3,?4,?5,?5,0)", params![m,f.source,if index % 2 == 0 {"folder_pack"} else {"zip_archive"},pack,title])?;
                c.execute("INSERT INTO files(model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,preview_state,geometry_state) VALUES(?1,?2,?3,'probe.stl','probe.stl','stl','local_resident',1,'pending','not_applicable')", params![m,f.source,format!("{pack}/probe.stl")])?;
                let mut ordered = candidates.to_vec();
                if reversed { ordered.reverse(); }
                for (i,(name,origin,size,triangles)) in ordered.into_iter().enumerate() {
                    let t = m*10+i as i64;
                    let frames = if origin == "wgpu_render" {4} else {1};
                    c.execute("INSERT INTO thumbnails VALUES(?1,?2,?2,?3,?4,?4*256,256,0)",params![t, format!("cache:{m}:{name}"),origin,frames])?;
                    c.execute("INSERT INTO files(model_id,source_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id,triangle_count,bbox_x_mm,bbox_y_mm,bbox_z_mm,preview_state,geometry_state) VALUES(?1,?2,?3,?4,?4,?5,'local_resident',?6,?7,?8,1,1,1,'extracted','done')",params![m,f.source,format!("{pack}/{name}"),name,name.rsplit('.').next(),size,t,triangles])?;
                }
            }
            Ok(())
        }).unwrap();
        run_pending_passes(
            &f.db,
            f.source,
            &OsMetadataInspector,
            &CancellationToken::new(),
            &mut common::Events::default(),
            GraphicsPasses {
                cache: &initialize_cache(&f.root.with_file_name("cache")).unwrap(),
                renderer: &MockThumbnailRenderer,
                gate: &PauseGate::default(),
            },
        )
        .unwrap();
        for (index, (_, candidates, expected)) in cases.iter().enumerate() {
            let detail = f.db.get_model_detail(index as i64 + 1).unwrap();
            assert!(candidates
                .iter()
                .all(|(name, _, _, _)| detail.files.iter().any(|f| f.filename == *name)));
            let actual = detail.hero_thumbnail.and_then(|hero| {
                detail
                    .files
                    .iter()
                    .find(|f| f.thumbnail.as_ref().is_some_and(|t| t.id == hero.id))
            });
            assert_eq!(
                actual.map(|f| f.filename.as_str()),
                *expected,
                "archetipo {}",
                index + 1
            );
        }
    }
}

mod common;
