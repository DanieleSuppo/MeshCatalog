use super::{MeshBuilder, MeshError, MeshResult};

pub(super) fn parse(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    if let Some(raw) = bytes.get(80..84) {
        let count = u64::from(u32::from_le_bytes(raw.try_into().unwrap()));
        let end = 84 + count * 50;
        // A binary header may start with "solid". At the 2 GiB input cap a
        // fitting count always contains a control byte invalid in ASCII STL.
        let textual = raw
            .iter()
            .all(|b| b.is_ascii_graphic() || b.is_ascii_whitespace());
        if !textual && count > 0 && end <= bytes.len() as u64 {
            mesh.budget(count)?;
            mesh.hint_total_triangles(count);
            for facet in bytes[84..end as usize].as_chunks::<50>().0 {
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
    parse_ascii(bytes, mesh)
}

fn parse_ascii(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    let text = std::str::from_utf8(bytes).map_err(|_| MeshError::Corrupt)?;
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let mut next = || {
        lines
            .next()
            .ok_or(MeshError::Corrupt)
            .map(str::split_ascii_whitespace)
    };
    let keyword =
        |word: Option<&str>, expected: &str| word.is_some_and(|s| s.eq_ignore_ascii_case(expected));
    if !keyword(next()?.next(), "solid") {
        return Err(MeshError::Corrupt);
    }
    loop {
        let mut facet = next()?;
        let first = facet.next();
        if keyword(first, "endsolid") {
            return Ok(());
        }
        let mut outer = next()?;
        if !keyword(first, "facet")
            || !keyword(facet.next(), "normal")
            || !keyword(outer.next(), "outer")
            || !keyword(outer.next(), "loop")
            || outer.next().is_some()
        {
            return Err(MeshError::Corrupt);
        }
        let mut triangle = [[0.0; 3]; 3];
        for vertex in &mut triangle {
            let mut words = next()?;
            if !keyword(words.next(), "vertex") {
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
        for end in ["endloop", "endfacet"] {
            let mut line = next()?;
            if !keyword(line.next(), end) || line.next().is_some() {
                return Err(MeshError::Corrupt);
            }
        }
        mesh.push(triangle)?;
    }
}
