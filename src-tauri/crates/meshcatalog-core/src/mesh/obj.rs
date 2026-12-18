use std::io::Cursor;

use super::{check_cancel, MeshBuilder, MeshError, MeshResult, Vertex};

pub(super) fn parse(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    if mesh.cancel.is_some() {
        return parse_viewer(bytes, mesh);
    }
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

// The automatic importer is bounded by Pass 3's input limit. Explicit opens
// need fallible growth and cannot afford to retain a second mesh of face indices.
fn parse_viewer(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    let text = std::str::from_utf8(bytes).map_err(|_| MeshError::Corrupt)?;
    let mut points = Vec::<Vertex>::new();
    let mut totals = [0usize; 3];
    let mut triangles = 0u64;
    for (i, line) in text.lines().enumerate() {
        if i & 0xFFFF == 0 {
            check_cancel(mesh.cancel.as_ref())?;
        }
        let mut fields = fields(line);
        match fields.next() {
            Some("v") => {
                let mut point = [
                    float(fields.next())?,
                    float(fields.next())?,
                    float(fields.next())?,
                ];
                if let Some(extra) = fields.next() {
                    match (fields.next(), fields.next()) {
                        (None, None) => {
                            let weight = float(Some(extra))?;
                            if weight == 0.0 {
                                return Err(MeshError::Corrupt);
                            }
                            point = point.map(|n| n / weight);
                        }
                        (Some(_), Some(_)) if fields.next().is_none() => {} // Optional RGB.
                        _ => return Err(MeshError::Corrupt),
                    }
                }
                if points.len() == u32::MAX as usize {
                    return Err(MeshError::TooLarge);
                }
                points.try_reserve(1).map_err(|_| MeshError::TooLarge)?;
                points.push(point);
                totals[0] += 1;
            }
            Some(kind @ ("vt" | "vn")) => {
                let k = if kind == "vt" { 1 } else { 2 };
                for _ in 0..=k {
                    float(fields.next())?;
                }
                totals[k] += 1;
            }
            Some("f") => {
                for (n, _) in fields.enumerate() {
                    if n & 0xFFFF == 0 {
                        check_cancel(mesh.cancel.as_ref())?;
                    }
                    if n >= 2 {
                        triangles = triangles.checked_add(1).ok_or(MeshError::TooLarge)?;
                    }
                }
                mesh.budget(triangles)?;
            }
            _ => {}
        }
    }
    mesh.hint_total_triangles(triangles);
    let mut seen = [0usize; 3];
    for (i, line) in text.lines().enumerate() {
        if i & 0xFFFF == 0 {
            check_cancel(mesh.cancel.as_ref())?;
        }
        let mut fields = fields(line);
        match fields.next() {
            Some("v") => seen[0] += 1,
            Some("vt") => seen[1] += 1,
            Some("vn") => seen[2] += 1,
            Some("f") => {
                let mut vertex = |field: &str| -> MeshResult<Vertex> {
                    let mut indices = field.split('/');
                    let position = resolve_index(
                        indices.next().ok_or(MeshError::Corrupt)?,
                        seen[0],
                        totals[0],
                    )?;
                    for k in 1..=2 {
                        if let Some(index) = indices.next().filter(|value| !value.is_empty()) {
                            resolve_index(index, seen[k], totals[k])?;
                        }
                    }
                    if indices.next().is_some() {
                        return Err(MeshError::Corrupt);
                    }
                    Ok(points[position])
                };
                let Some(first) = fields.next().map(&mut vertex).transpose()? else {
                    continue;
                };
                let Some(mut last) = fields.next().map(&mut vertex).transpose()? else {
                    continue;
                };
                for field in fields {
                    let point = vertex(field)?;
                    mesh.push([first, last, point])?;
                    last = point;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn fields(line: &str) -> std::str::SplitWhitespace<'_> {
    line.split('#')
        .next()
        .unwrap_or_default()
        .split_whitespace()
}

fn float(value: Option<&str>) -> MeshResult<f32> {
    value
        .ok_or(MeshError::Corrupt)?
        .parse()
        .map_err(|_| MeshError::Corrupt)
}

fn resolve_index(index: &str, seen: usize, total: usize) -> MeshResult<usize> {
    let index = index.parse::<isize>().map_err(|_| MeshError::Corrupt)?;
    let index = if index < 0 {
        seen.checked_add_signed(index)
    } else {
        (index as usize).checked_sub(1)
    };
    index.filter(|&i| i < total).ok_or(MeshError::Corrupt)
}
