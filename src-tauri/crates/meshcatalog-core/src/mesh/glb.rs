use gltf::{buffer::Source, mesh::Mode};

use super::{multiply, transform, Matrix, MeshBuilder, MeshError, MeshResult, IDENTITY};

pub(super) fn parse(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    let glb = gltf::Gltf::from_slice(bytes).map_err(|_| MeshError::Corrupt)?;
    let binary = glb.blob.as_deref().ok_or(MeshError::Corrupt)?;
    let scene = glb
        .default_scene()
        .or_else(|| glb.scenes().next())
        .ok_or(MeshError::Corrupt)?;
    for node in scene.nodes() {
        append(node, binary, IDENTITY, 0, mesh)?;
    }
    Ok(())
}

fn append(
    node: gltf::Node<'_>,
    bytes: &[u8],
    parent: Matrix,
    depth: usize,
    mesh: &mut MeshBuilder,
) -> MeshResult<()> {
    if depth >= 64 {
        return Err(MeshError::Corrupt);
    }
    let matrix = multiply(parent, node.transform().matrix());
    if let Some(model) = node.mesh() {
        for piece in model.primitives() {
            let mode = piece.mode();
            if !matches!(
                mode,
                Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan
            ) {
                continue;
            }
            let reader = piece.reader(|buffer| {
                if matches!(buffer.source(), Source::Bin) {
                    Some(bytes)
                } else {
                    None
                }
            });
            let positions = reader.read_positions().ok_or(MeshError::Corrupt)?;
            let length = positions.len();
            let indices = reader
                .read_indices()
                .map(gltf::mesh::util::ReadIndices::into_u32);
            if piece.indices().is_some() && indices.is_none() {
                return Err(MeshError::Corrupt);
            }
            let n = indices.as_ref().map_or(length, ExactSizeIterator::len);
            let count = match mode {
                Mode::Triangles if n % 3 == 0 => n / 3,
                Mode::TriangleStrip | Mode::TriangleFan if n >= 3 => n - 2,
                _ => return Err(MeshError::Corrupt),
            };
            mesh.budget(count as u64)?;
            if length > 20_000_000 {
                return Err(MeshError::Corrupt);
            }
            let positions: Vec<_> = positions.collect();
            let index_at = |index| -> MeshResult<_> {
                let point = *positions.get(index).ok_or(MeshError::Corrupt)?;
                Ok(transform(matrix, point).map(|coord| coord * 1000.0))
            };
            let mut cursor = 0;
            let mut indices = indices;
            let mut vertex = || {
                let index = if let Some(indices) = indices.as_mut() {
                    indices.next().ok_or(MeshError::Corrupt)? as usize
                } else {
                    let index = cursor;
                    cursor += 1;
                    index
                };
                index_at(index)
            };
            match mode {
                Mode::Triangles => {
                    for _ in 0..count {
                        mesh.push([vertex()?, vertex()?, vertex()?])?;
                    }
                }
                Mode::TriangleStrip | Mode::TriangleFan => {
                    let mut first = vertex()?;
                    let mut prev = vertex()?;
                    for i in 0..count {
                        let next = vertex()?;
                        mesh.push(if mode == Mode::TriangleStrip && i % 2 == 1 {
                            [prev, first, next]
                        } else {
                            [first, prev, next]
                        })?;
                        if mode == Mode::TriangleStrip {
                            first = prev;
                        }
                        prev = next;
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    for child in node.children() {
        append(child, bytes, matrix, depth + 1, mesh)?;
    }
    Ok(())
}
