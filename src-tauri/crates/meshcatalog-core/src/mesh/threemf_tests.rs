use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;
use crate::{db::assets::remote_zip_error, dropbox::RemoteRangeReader, mesh::parse_mesh};

const GEOMETRY: &str = r#"<resources><object id=" 1 "><mesh><vertices><vertex x=" 0 " y="0" z="0"/><vertex x="2" y="0" z="0"/><vertex x="0" y="3" z="0"/></vertices><triangles><triangle v1=" 0 " v2="1" v3="2"/></triangles></mesh></object></resources>"#;
const JOB: &str = r#"<build><item objectid=" 1 "/></build></model>"#;

fn archive(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for &(path, xml) in entries {
        zip.start_file(
            path,
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

struct Ranges(Vec<u8>);
impl RemoteRangeReader for Ranges {
    fn content_len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_range(&self, start: u64, end: u64) -> Result<Vec<u8>, IpcError> {
        assert!(end - start < 16 * 1024 * 1024);
        Ok(self.0[start as usize..=end as usize].to_vec())
    }
}

fn remote(bytes: Vec<u8>) -> Result<NormalizedMesh, RemoteMeshError> {
    parse_remote_three_mf(
        &mut RemoteZip::for_viewer(&Ranges(bytes), u64::MAX),
        1,
        &CancellationToken::new(),
    )
}

#[test]
fn unwelded_vertices_keep_the_automatic_budget_but_drop_the_old_viewer_cap() {
    let mut mesh = MeshBuilder::for_viewer(false);
    let budget = GeometryBudget::new(mesh.limit);
    assert_eq!(budget.vertices, u64::from(u32::MAX));
    assert!(budget.triangle_limit > 25_000_000);
    let automatic = GeometryBudget::new(super::super::AUTOMATIC_TRIANGLE_LIMIT);
    assert_eq!(automatic.vertices, 9_000_000);
    assert_eq!(automatic.triangle_limit, 3_000_000);
    mesh.budget(15_000_001).unwrap();
    assert!(matches!(
        mesh.finish(),
        Err(MeshError::TriangleLimit(15_000_001))
    ));
}

#[test]
fn makerworld_loads_only_reachable_models_and_validates_every_relationship() {
    let rels = r#"<Relationships><Relationship Type="urn:x/3dmodel" Target="/3D/Objects/unused.model"/><Relationship Type="urn:x/3dmodel" Target="/3D/3dmodel.model" TargetMode="internal"/></Relationships>"#;
    let main = format!(
        r#"<model xmlns="http://schemas.microsoft.com/3dmanufacturing/2013/01"><metadata><![CDATA[{}]]></metadata><resources><object id="1"><components><component objectid="1" p:path="/3D/Objects/body.model"/></components></object><object id="2"><components><component objectid="2" path="/3D/Objects/unused.model"/></components></object></resources>{JOB}"#,
        "x".repeat(1_100_000)
    );
    let child = format!(
        r#"<model xmlns="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel" unit="Centimeter">{GEOMETRY}</model>"#
    );
    let package = |rels: &str| {
        archive(&[
            (RELS, rels),
            (ROOT, &main),
            ("3D/Objects/body.model", &child),
            ("3D/Objects/unused.model", "broken"),
        ])
    };
    let bytes = package(rels);
    assert_eq!(
        parse_mesh("3mf", &bytes, 1).unwrap().bbox_mm(),
        [20., 30., 0.]
    );
    assert_eq!(remote(bytes).unwrap().bbox_mm(), [20., 30., 0.]);
    for target in ["../bad.model", "https://example.com/file.model"] {
        let bad = rels.replace(
            "</Relationships>",
            &format!(r#"<Relationship Type="urn:x/3dmodel" Target="{target}"/></Relationships>"#),
        );
        assert!(remote(package(&bad)).is_err());
    }
}

#[test]
fn aligned_deflate_with_a_data_descriptor_checks_the_trailing_crc() {
    use flate2::{write::DeflateEncoder, Compression};
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(b"image").unwrap();
    let payload = encoder.finish().unwrap();
    for padding in [0, 8] {
        let mut payload = payload.clone();
        payload.resize(payload.len() + padding, 0);
        let size = payload.len() as u64;
        for signed in [false, true] {
            let mut bytes = vec![0; 30];
            bytes[..4].copy_from_slice(b"PK\x03\x04");
            bytes[6] = 8;
            bytes[8] = 8;
            bytes.extend(&payload);
            if signed {
                bytes.extend(b"PK\x07\x08");
            }
            let crc = bytes.len();
            bytes.extend(crc32fast::hash(b"image").to_le_bytes());
            bytes.extend((size as u32).to_le_bytes());
            bytes.extend(5u32.to_le_bytes());
            let extract =
                |bytes| RemoteZip::for_indexing(&Ranges(bytes)).extract_at(0, size, 8, 5, None);
            assert_eq!(extract(bytes.clone()).unwrap(), b"image");
            bytes[crc] ^= 1;
            assert!(extract(bytes).is_err());
        }
    }
}

#[test]
fn viewer_rejects_deflate_missing_its_final_block_even_if_size_and_crc_match() {
    // A non-final stored DEFLATE block with a complete payload and no following block.
    let payload = b"\x00\x05\x00\xfa\xffimage";
    let mut bytes = vec![0; 30];
    bytes[..4].copy_from_slice(b"PK\x03\x04");
    bytes[8] = 8;
    bytes[14..18].copy_from_slice(&crc32fast::hash(b"image").to_le_bytes());
    bytes[18..22].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    bytes[22..26].copy_from_slice(&5_u32.to_le_bytes());
    bytes.extend(payload);
    let ranges = Ranges(bytes);
    let mut zip = RemoteZip::for_viewer(&ranges, u64::MAX);
    assert!(matches!(
        zip.extract_viewer_at(0, payload.len() as u64, 8, 5, &CancellationToken::new()),
        Err(RemoteZipError::Asset(IpcError::CorruptMeshOrAsset))
    ));
}

#[test]
fn eocd_search_ignores_an_empty_signature_inside_the_comment() {
    let mut bytes = archive(&[(ROOT, &format!("<model>{GEOMETRY}{JOB}"))]);
    let comment = bytes.len() - 2;
    bytes[comment..].copy_from_slice(&22u16.to_le_bytes());
    bytes.extend(b"PK\x05\x06");
    bytes.extend([0; 18]);
    assert_eq!(remote(bytes).unwrap().triangle_count(), 1);
}

#[test]
fn opc_zip64_accepts_fixed_fields_and_deflate_alignment_but_checks_disk_and_crc() {
    let name = "/Auxiliaries/.thumbnails/thumbnail_3mf.png";
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
    writer.write_all(b"image").unwrap();
    let mut bytes = writer.finish().unwrap().into_inner();
    let mut end = bytes.split_off(bytes.len() - 22);
    let mut cd = bytes.split_off(u32::from_le_bytes(end[16..20].try_into().unwrap()) as usize);
    bytes.extend([0; 8]);
    let compressed = u32::from_le_bytes(cd[20..24].try_into().unwrap()) + 8;
    bytes[18..22].copy_from_slice(&compressed.to_le_bytes());
    cd[20..24].copy_from_slice(&compressed.to_le_bytes());
    cd[42..46].fill(0xff);
    end[4..20].fill(0xff);
    for len in [8u8, 12, 24, 28] {
        let mut data = bytes.clone();
        let directory = data.len() as u64;
        let mut header = cd.clone();
        // A fixed tuple can also be present without any 32-bit sentinel.
        if len == 24 {
            header[42..46].copy_from_slice(&1u32.to_le_bytes());
        }
        header[30] = len + 4;
        if len % 8 == 4 {
            header[34..36].fill(0xff);
        }
        data.extend(header);
        data.extend([1, 0, len, 0]);
        if len >= 24 {
            data.extend(5u64.to_le_bytes());
            data.extend(u64::from(compressed).to_le_bytes());
        }
        data.extend(0u64.to_le_bytes());
        if len % 8 == 4 {
            data.extend([0; 4]);
        }
        let record = data.len() as u64;
        data.extend(b"PK\x06\x06");
        data.extend(44u64.to_le_bytes());
        data.extend([45, 0, 45, 0]);
        for n in [0, 1, 1, record - directory, directory] {
            data.extend(n.to_le_bytes());
        }
        data.extend(b"PK\x06\x07");
        data.extend([0; 4]);
        data.extend(record.to_le_bytes());
        data.extend([0; 4]);
        data.extend(&end);
        data.extend([0; 5]);
        let mut reader = Ranges(data);
        let mut zip = RemoteZip::for_indexing(&reader);
        let entry = zip.inspect().unwrap().remove(0);
        assert_eq!(entry.path, &name[1..]);
        assert_eq!(zip.extract(&entry, 5).unwrap(), b"image");
        zip.stream_entry::<_, RemoteZipError>(&entry, 5, |input| {
            let mut out = Vec::new();
            input.read_to_end(&mut out).unwrap();
            assert_eq!(out, b"image");
            Ok(())
        })
        .unwrap();
        reader.0[directory as usize + 16] ^= 1;
        let mut zip = RemoteZip::for_indexing(&reader);
        let bad = zip.inspect().unwrap().remove(0);
        assert!(zip.extract(&bad, 5).is_err());
        if len % 8 == 4 {
            reader.0[record as usize - 4] = 1;
            assert!(RemoteZip::for_indexing(&reader).inspect().is_err());
        }
    }
}

#[test]
fn opc_relationship_selects_custom_model_and_case_insensitive_cross_part_paths() {
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel" Target="/PACK/Main.MODEL"/></Relationships>"#;
    let main = r#"<model xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06"><resources><object id="99"/><object id="2"><components><component objectid="1" p:path="/Shapes/Piece.Model"/></components></object></resources><build><item objectid="2" path="/Pack/Main.model"/></build></model>"#;
    let child = format!("<model>{GEOMETRY}</model>");
    let bytes = archive(&[
        ("_rels/.rels", rels),
        (ROOT, "<model/>"),
        ("pack/main.model", main),
        ("shapes/piece.model", &child),
    ]);
    assert_eq!(
        parse_mesh("3mf", &bytes, 1).unwrap().bbox_mm(),
        [2., 3., 0.]
    );
    assert_eq!(remote(bytes).unwrap().bbox_mm(), [2., 3., 0.]);
}

#[test]
fn model_fallback_ignores_metadata_and_foreign_geometry() {
    let xml = format!(
        r#"<model xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:x="urn:custom"><metadata><build><item objectid="900"/></build></metadata><x:resources><object id="2"/></x:resources><resources><x:object/><object id="3"/></resources>{GEOMETRY}{JOB}"#
    );
    for paths in [
        vec![
            ("3d/3DMODEL.MODEL", xml.as_str()),
            ("extra.model", "<model/>"),
        ],
        vec![("custom.model", xml.as_str())],
    ] {
        let bytes = archive(&paths);
        assert_eq!(parse_mesh("3mf", &bytes, 1).unwrap().triangle_count(), 1);
        assert_eq!(remote(bytes).unwrap().triangle_count(), 1);
    }
}

#[test]
fn well_formed_model_without_triangles_is_unsupported() {
    let bytes = archive(&[(
        ROOT,
        r#"<model><resources><object id="1"/></resources><build><item objectid="1"/></build></model>"#,
    )]);
    assert!(matches!(
        parse_mesh("3mf", &bytes, 1),
        Err(MeshError::Unsupported)
    ));
    assert!(matches!(
        remote(bytes),
        Err(RemoteMeshError::Mesh(MeshError::Unsupported))
    ));
}

#[test]
fn unsafe_part_reference_fails_closed() {
    for path in [
        "/../other.model",
        "a//b.model",
        "//other.model",
        "a\\b.model",
        "a/%2e%2E/b.model",
        "a:b.model",
    ] {
        let xml = format!(
            r#"<model>{GEOMETRY}<build><item objectid="1" path="{path}"/></build></model>"#
        );
        assert!(
            matches!(
                parse_mesh("3mf", &archive(&[(ROOT, &xml)]), 1),
                Err(MeshError::Corrupt)
            ),
            "{path}"
        );
    }
}

#[test]
fn external_or_traversing_opc_roots_cannot_fall_back_to_the_default_model() {
    let model = format!("<model>{GEOMETRY}{JOB}");
    for (target, mode) in [
        ("https://example.test/a.model", "External"),
        ("/../a.model", "Internal"),
    ] {
        let rels = format!(
            r#"<Relationships><Relationship Type="urn:example/3dmodel" Target="{target}" TargetMode="{mode}"/></Relationships>"#
        );
        let bytes = archive(&[(ROOT, &model), ("_rels/.rels", &rels)]);
        assert!(matches!(
            parse_mesh("3mf", &bytes, 1),
            Err(MeshError::Corrupt)
        ));
        assert!(matches!(
            remote(bytes),
            Err(RemoteMeshError::Mesh(MeshError::Corrupt))
        ));
    }
}

#[test]
fn malformed_xml_and_doctype_are_rejected_after_the_mesh() {
    for suffix in ["<bad>", "<!DOCTYPE ignored>", "<model/>"] {
        let model = format!("<model>{GEOMETRY}{JOB}{suffix}");
        let bytes = archive(&[(ROOT, &model)]);
        assert!(matches!(
            parse_mesh("3mf", &bytes, 1),
            Err(MeshError::Corrupt)
        ));
        assert!(matches!(
            remote(bytes),
            Err(RemoteMeshError::Mesh(MeshError::Corrupt))
        ));
    }
}

#[test]
fn remote_zip_member_errors_distinguish_unsupported_compression_and_size() {
    let mut bytes = archive(&[(ROOT, "<model/>")]);
    let directory = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    let ranges = Ranges(bytes.clone());
    let mut zip = RemoteZip::for_viewer(&ranges, u64::MAX);
    let entries = zip.inspect().unwrap();
    assert!(matches!(
        remote_zip_error(zip.extract(&entries[0], 1).unwrap_err()),
        IpcError::MeshTooLargeBlocked
    ));
    bytes[8..10].copy_from_slice(&222_u16.to_le_bytes());
    bytes[directory + 10..directory + 12].copy_from_slice(&222_u16.to_le_bytes());
    assert!(matches!(
        parse_mesh("3mf", &bytes, 1),
        Err(MeshError::Unsupported)
    ));
    assert!(matches!(
        remote(bytes.clone()),
        Err(RemoteMeshError::Archive(
            RemoteZipError::UnsupportedCompression
        ))
    ));
    let ranges = Ranges(bytes);
    let mut zip = RemoteZip::for_viewer(&ranges, u64::MAX);
    let entries = zip.inspect().unwrap();
    assert!(matches!(
        remote_zip_error(zip.extract(&entries[0], 100).unwrap_err()),
        IpcError::UnsupportedViewerFormat
    ));
}

#[test]
fn viewer_combines_local_header_and_payload_in_bounded_range_windows() {
    struct Logged {
        bytes: Ranges,
        calls: std::sync::Mutex<Vec<(u64, u64)>>,
    }
    impl RemoteRangeReader for Logged {
        fn content_len(&self) -> u64 {
            self.bytes.content_len()
        }
        fn read_range(&self, start: u64, end: u64) -> Result<Vec<u8>, IpcError> {
            self.calls.lock().unwrap().push((start, end));
            self.bytes.read_range(start, end)
        }
    }
    const WINDOW: u64 = 16 * 1024 * 1024;
    let xml = format!(
        "<model><metadata>{}</metadata>{GEOMETRY}{JOB}",
        "x".repeat(WINDOW as usize + 1024 * 1024)
    );
    let reader = Logged {
        bytes: Ranges(archive(&[(ROOT, &xml)])),
        calls: Default::default(),
    };
    let mut zip = RemoteZip::for_viewer(&reader, reader.content_len());
    parse_remote_three_mf(&mut zip, 1, &CancellationToken::new()).unwrap();
    let calls = reader.calls.lock().unwrap();
    assert_eq!(calls.len(), 3, "tail and two payload windows: {calls:?}");
    assert_eq!(calls[1], (0, WINDOW - 1));
    assert_eq!(calls[2], (WINDOW, calls[0].0 - 1));
}

#[test]
fn deflate_streams_over_600_mib_of_xml_locally_and_with_small_range_windows() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        ROOT,
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(1)),
    )
    .unwrap();
    zip.write_all(b"<model><metadata name='padding'>").unwrap();
    let block = [b'x'; 1024 * 1024];
    for _ in 0..601 {
        zip.write_all(&block).unwrap();
    }
    write!(zip, "</metadata>{GEOMETRY}{JOB}").unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    assert_eq!(remote(bytes.clone()).unwrap().bbox_mm(), [2., 3., 0.]);
    assert_eq!(
        parse_mesh("3mf", &bytes, 1).unwrap().bbox_mm(),
        [2., 3., 0.]
    );
}

#[test]
fn xml_ceiling_rejects_an_oversized_zip64_member_before_inflation() {
    let mut bytes = archive(&[(ROOT, "<model/>")]);
    let directory = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    let extra_len = directory + 30;
    assert_eq!(&bytes[extra_len..extra_len + 2], &[0, 0]);
    bytes[extra_len..extra_len + 2].copy_from_slice(&12_u16.to_le_bytes());
    bytes[directory + 24..directory + 28].copy_from_slice(&u32::MAX.to_le_bytes());
    let end = bytes.len() - 22;
    let cd_size = (end - directory + 12) as u32;
    bytes[end + 12..end + 16].copy_from_slice(&cd_size.to_le_bytes());
    bytes.splice(
        end..end,
        [1, 0, 8, 0]
            .into_iter()
            .chain((16_u64 * 1024 * 1024 * 1024 + 1).to_le_bytes()),
    );
    assert!(matches!(
        parse_mesh("3mf", &bytes, 1),
        Err(MeshError::TooLarge)
    ));
    assert!(matches!(
        remote(bytes),
        Err(RemoteMeshError::Archive(RemoteZipError::EntryTooLarge))
    ));
}

#[test]
fn stored_xml_requires_matching_crc_and_declared_length() {
    let bytes = archive(&[(ROOT, &format!("<model>{GEOMETRY}{JOB}"))]);
    let directory = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    for offset in [16, 24] {
        let mut bad = bytes.clone();
        bad[directory + offset] ^= 1;
        assert!(matches!(
            parse_mesh("3mf", &bad, 1),
            Err(MeshError::Corrupt)
        ));
        assert!(matches!(
            remote(bad),
            Err(RemoteMeshError::Mesh(MeshError::Corrupt)
                | RemoteMeshError::Ipc(IpcError::CorruptMeshOrAsset))
        ));
    }
}
