use std::io::Cursor;

use super::{MeshBuilder, MeshError, MeshResult};

pub(super) fn parse(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    // Bound faces before tobj allocates its triangulated index buffer.
    let text = std::str::from_utf8(bytes).map_err(|_| MeshError::Corrupt)?;
    let mut triangles = 0_u64;
    for line in text.lines() {
        let mut words = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace();
        if words.next() == Some("f") {
            triangles += words.count().saturating_sub(2) as u64;
            mesh.budget(triangles)?;
        }
    }
    let options = tobj::LoadOptions {
        triangulate: true,
        ignore_points: true,
        ignore_lines: true,
        ..Default::default()
    };
    let (objects, _) =
        tobj::load_obj_buf(
            &mut Cursor::new(bytes),
            &options,
            |_| Ok(Default::default()),
        )
        .map_err(|_| MeshError::Corrupt)?;
    for object in objects {
        let data = object.mesh;
        for indices in data.indices.as_chunks::<3>().0 {
            let mut vertices = [[0.0; 3]; 3];
            for (index, vertex) in indices.iter().zip(&mut vertices) {
                let offset = *index as usize * 3;
                vertex.copy_from_slice(
                    data.positions
                        .get(offset..offset + 3)
                        .ok_or(MeshError::Corrupt)?,
                );
            }
            mesh.push(vertices)?;
        }
    }
    Ok(())
}
