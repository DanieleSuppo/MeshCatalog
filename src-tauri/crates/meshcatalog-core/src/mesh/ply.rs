use super::{MeshBuilder, MeshError, MeshResult, Vertex};

#[derive(Clone, Copy)]
enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Scalar {
    fn parse(word: &str) -> MeshResult<Self> {
        Ok(match word {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            _ => return Err(MeshError::Corrupt),
        })
    }
}

struct Element<'a> {
    name: &'a str,
    count: usize,
    props: Vec<(&'a str, Property)>,
}

enum Property {
    Scalar(Scalar),
    List(Scalar, Scalar),
}

enum Data<'a> {
    Text(std::str::SplitAsciiWhitespace<'a>),
    Binary(&'a [u8], bool),
}

impl Data<'_> {
    fn number(&mut self, kind: Scalar) -> MeshResult<f64> {
        let value = match self {
            Self::Text(text) => text
                .next()
                .ok_or(MeshError::Corrupt)?
                .parse::<f64>()
                .map_err(|_| MeshError::Corrupt)?,
            Self::Binary(bytes, le) => {
                macro_rules! read {
                    ($ty:ty) => {{
                        let (data, rest) = bytes
                            .split_at_checked(std::mem::size_of::<$ty>())
                            .ok_or(MeshError::Corrupt)?;
                        *bytes = rest;
                        let raw = data.try_into().unwrap();
                        if *le {
                            <$ty>::from_le_bytes(raw) as f64
                        } else {
                            <$ty>::from_be_bytes(raw) as f64
                        }
                    }};
                }
                match kind {
                    Scalar::I8 => read!(i8),
                    Scalar::U8 => read!(u8),
                    Scalar::I16 => read!(i16),
                    Scalar::U16 => read!(u16),
                    Scalar::I32 => read!(i32),
                    Scalar::U32 => read!(u32),
                    Scalar::F32 => read!(f32),
                    Scalar::F64 => read!(f64),
                }
            }
        };
        if value.is_finite() {
            Ok(value)
        } else {
            Err(MeshError::Corrupt)
        }
    }
    fn count(&mut self, kind: Scalar) -> MeshResult<usize> {
        let n = self.number(kind)?;
        if (0.0..=f64::from(u32::MAX)).contains(&n) && n.fract() == 0.0 {
            Ok(n as usize)
        } else {
            Err(MeshError::Corrupt)
        }
    }
}

pub(super) fn parse(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    let header_limit = bytes.len().min(65_536);
    let mut offset = 0;
    let mut lines = bytes[..header_limit].split_inclusive(|&byte| byte == b'\n');
    let mut next_line = || -> MeshResult<&str> {
        let line = lines.next().ok_or(MeshError::Corrupt)?;
        offset += line.len();
        std::str::from_utf8(line)
            .map(str::trim_end)
            .map_err(|_| MeshError::Corrupt)
    };
    if next_line()? != "ply" {
        return Err(MeshError::Corrupt);
    }
    let le = match next_line()? {
        "format ascii 1.0" => None,
        "format binary_little_endian 1.0" => Some(true),
        "format binary_big_endian 1.0" => Some(false),
        _ => return Err(MeshError::Corrupt),
    };
    let mut elements: Vec<Element<'_>> = Vec::new();
    loop {
        let line = next_line()?;
        let mut parts = line.split_ascii_whitespace();
        match parts.next() {
            Some("end_header") => break,
            Some("comment" | "obj_info") => {}
            Some("element") => {
                let name = parts.next().ok_or(MeshError::Corrupt)?;
                let count = parts
                    .next()
                    .ok_or(MeshError::Corrupt)?
                    .parse::<usize>()
                    .map_err(|_| MeshError::Corrupt)?;
                if count > bytes.len()
                    || (mesh.cancel.is_none() && count > 20_000_000)
                    || (name == "vertex" && count > u32::MAX as usize)
                    || elements.iter().any(|el| el.name == name)
                {
                    return Err(MeshError::Corrupt);
                }
                if name == "face" {
                    mesh.budget(count as u64)?;
                }
                elements.try_reserve(1).map_err(|_| MeshError::TooLarge)?;
                elements.push(Element {
                    name,
                    count,
                    props: Vec::new(),
                });
            }
            Some("property") => {
                let first = parts.next().ok_or(MeshError::Corrupt)?;
                let property = if first == "list" {
                    Property::List(
                        Scalar::parse(parts.next().ok_or(MeshError::Corrupt)?)?,
                        Scalar::parse(parts.next().ok_or(MeshError::Corrupt)?)?,
                    )
                } else {
                    Property::Scalar(Scalar::parse(first)?)
                };
                let name = parts.next().ok_or(MeshError::Corrupt)?;
                let props = &mut elements.last_mut().ok_or(MeshError::Corrupt)?.props;
                props.try_reserve(1).map_err(|_| MeshError::TooLarge)?;
                props.push((name, property));
            }
            _ => return Err(MeshError::Corrupt),
        }
    }
    let body = &bytes[offset..];
    let mut data = match le {
        Some(le) => Data::Binary(body, le),
        None => Data::Text(
            std::str::from_utf8(body)
                .map_err(|_| MeshError::Corrupt)?
                .split_ascii_whitespace(),
        ),
    };
    let mut points: Vec<Vertex> = Vec::new();
    for element in elements {
        if element.props.is_empty() && element.count > 0 {
            return Err(MeshError::Corrupt);
        }
        for record in 0..element.count {
            if record & 0xFFFF == 0 {
                super::check_cancel(mesh.cancel.as_ref())?;
            }
            let mut point = [None; 3];
            for &(name, ref prop) in &element.props {
                match *prop {
                    Property::Scalar(kind) => {
                        let value = data.number(kind)? as f32;
                        if element.name == "vertex" {
                            match name {
                                "x" => point[0] = Some(value),
                                "y" => point[1] = Some(value),
                                "z" => point[2] = Some(value),
                                _ => {}
                            }
                        }
                    }
                    Property::List(count_type, kind) => {
                        let count = data.count(count_type)?;
                        if count > body.len() {
                            return Err(MeshError::Corrupt);
                        }
                        if element.name == "face"
                            && matches!(name, "vertex_index" | "vertex_indices")
                        {
                            if count < 3 {
                                return Err(MeshError::Corrupt);
                            }
                            mesh.budget((count - 2) as u64)?;
                            let mut point_at = || {
                                points
                                    .get(data.count(kind)?)
                                    .copied()
                                    .ok_or(MeshError::Corrupt)
                            };
                            let first = point_at()?;
                            let mut last = point_at()?;
                            for _ in 2..count {
                                let next = point_at()?;
                                mesh.push([first, last, next])?;
                                last = next;
                            }
                        } else {
                            for index in 0..count {
                                if index & 0xFFFF == 0 {
                                    super::check_cancel(mesh.cancel.as_ref())?;
                                }
                                data.number(kind)?;
                            }
                        }
                    }
                }
            }
            if element.name == "vertex" {
                points.try_reserve(1).map_err(|_| MeshError::Corrupt)?;
                points.push([
                    point[0].ok_or(MeshError::Corrupt)?,
                    point[1].ok_or(MeshError::Corrupt)?,
                    point[2].ok_or(MeshError::Corrupt)?,
                ]);
            }
        }
    }
    Ok(())
}
