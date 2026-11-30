use super::{MeshBuilder, MeshError, MeshResult};

pub(super) fn parse(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    if let Some(count) = bytes.get(80..84) {
        let count = u32::from_le_bytes(count.try_into().unwrap()) as u64;
        if 84 + count * 50 == bytes.len() as u64 {
            mesh.budget(count)?;
            for facet in bytes[84..].as_chunks::<50>().0 {
                mesh.push(std::array::from_fn(|v| {
                    std::array::from_fn(|coord| {
                        let offset = 12 + v * 12 + coord * 4;
                        f32::from_le_bytes(facet[offset..offset + 4].try_into().unwrap())
                    })
                }))?;
            }
            return Ok(());
        }
    }
    let text = std::str::from_utf8(bytes).map_err(|_| MeshError::Corrupt)?;
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    if !lines
        .next()
        .is_some_and(|line| line.split_whitespace().next() == Some("solid"))
    {
        return Err(MeshError::Corrupt);
    }
    loop {
        let line = lines.next().ok_or(MeshError::Corrupt)?;
        if line.split_whitespace().next() == Some("endsolid") {
            return Ok(());
        }
        if !line.starts_with("facet normal ") || lines.next() != Some("outer loop") {
            return Err(MeshError::Corrupt);
        }
        let mut triangle = [[0.0; 3]; 3];
        for vertex in &mut triangle {
            let mut words = lines.next().ok_or(MeshError::Corrupt)?.split_whitespace();
            if words.next() != Some("vertex") {
                return Err(MeshError::Corrupt);
            }
            for coord in vertex {
                *coord = words
                    .next()
                    .ok_or(MeshError::Corrupt)?
                    .parse()
                    .map_err(|_| MeshError::Corrupt)?;
            }
            if words.next().is_some() {
                return Err(MeshError::Corrupt);
            }
        }
        if lines.next() != Some("endloop") || lines.next() != Some("endfacet") {
            return Err(MeshError::Corrupt);
        }
        mesh.push(triangle)?;
    }
}
