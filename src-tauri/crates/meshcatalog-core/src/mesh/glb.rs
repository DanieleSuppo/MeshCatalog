use gltf::{
    accessor::{DataType, Dimensions},
    buffer::{Source, View},
    mesh::{Mode, Semantic},
};

use super::{
    check_cancel, multiply, transform, Matrix, MeshBuilder, MeshError, MeshResult, IDENTITY,
};

pub(super) fn parse(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    let declared = bytes
        .get(8..12)
        .and_then(|length| length.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or(MeshError::Corrupt)?;
    if declared < 12 || declared as usize != bytes.len() {
        return Err(MeshError::Corrupt);
    }
    let glb = gltf::binary::Glb::from_slice(bytes).map_err(|_| MeshError::Corrupt)?;
    let binary = glb.bin.as_deref().ok_or(MeshError::Corrupt)?;
    let json = gltf::json::deserialize::from_slice(&glb.json).map_err(|_| MeshError::Corrupt)?;
    let doc = gltf::Document::from_json(json).map_err(|_| MeshError::Corrupt)?;
    let scene = doc
        .default_scene()
        .or_else(|| doc.scenes().next())
        .ok_or(MeshError::Corrupt)?;
    for node in scene.nodes() {
        append(node, binary, IDENTITY, 0, mesh)?;
    }
    Ok(())
}

// gltf's iterators assume valid strides, nonzero counts, and non-overflowing ranges.
fn check_accessor(accessor: &gltf::Accessor<'_>, bin_len: usize) -> MeshResult<()> {
    let count = accessor.count();
    if !(1..=u32::MAX as usize).contains(&count) {
        return Err(MeshError::Corrupt);
    }
    let size = accessor.size();
    if let Some(view) = accessor.view() {
        check_view(view, accessor.offset(), count, size, bin_len)?;
    }
    if let Some(sparse) = accessor.sparse() {
        if sparse.count() > count {
            return Err(MeshError::Corrupt);
        }
        let indices = sparse.indices();
        let values = sparse.values();
        check_view(
            indices.view(),
            indices.offset(),
            sparse.count(),
            indices.index_type().size(),
            bin_len,
        )?;
        check_view(
            values.view(),
            values.offset(),
            sparse.count(),
            size,
            bin_len,
        )?;
    }
    Ok(())
}

fn check_view(
    view: View<'_>,
    offset: usize,
    count: usize,
    size: usize,
    bin_len: usize,
) -> MeshResult<()> {
    let stride = view.stride().unwrap_or(size);
    let end = count
        .checked_sub(1)
        .and_then(|n| n.checked_mul(stride))
        .and_then(|n| offset.checked_add(n)?.checked_add(size));
    if stride < size
        || end.is_none_or(|n| n > view.length())
        || !matches!(view.buffer().source(), Source::Bin)
        || view
            .offset()
            .checked_add(view.length())
            .is_none_or(|n| n > bin_len)
    {
        return Err(MeshError::Corrupt);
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
    check_cancel(mesh.cancel.as_ref())?;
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
            let position_accessor = piece.get(&Semantic::Positions).ok_or(MeshError::Corrupt)?;
            if position_accessor.data_type() != DataType::F32
                || position_accessor.dimensions() != Dimensions::Vec3
            {
                return Err(MeshError::Corrupt);
            }
            check_accessor(&position_accessor, bytes.len())?;
            if let Some(indices) = piece.indices() {
                if indices.dimensions() != Dimensions::Scalar
                    || !matches!(
                        indices.data_type(),
                        DataType::U8 | DataType::U16 | DataType::U32
                    )
                {
                    return Err(MeshError::Corrupt);
                }
                check_accessor(&indices, bytes.len())?;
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
            let mut points = Vec::new();
            // Non-indexed primitives can read positions directly, without copying the buffer.
            let mut sequential = positions;
            if indices.is_some() {
                for (i, point) in sequential.by_ref().enumerate() {
                    if i & 0xFFFF == 0 {
                        check_cancel(mesh.cancel.as_ref())?;
                    }
                    points.try_reserve(1).map_err(|_| MeshError::TooLarge)?;
                    points.push(point);
                }
            }
            let mut indices = indices;
            let mut vertex = || {
                let point = match indices.as_mut() {
                    Some(indices) => points
                        .get(indices.next().ok_or(MeshError::Corrupt)? as usize)
                        .copied(),
                    None => sequential.next(),
                }
                .ok_or(MeshError::Corrupt)?;
                Ok(transform(matrix, point).map(|coord| coord * 1000.0))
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
