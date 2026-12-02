use std::{collections::BTreeMap, io::Cursor};

use quick_xml::{
    events::{BytesStart, Event},
    Reader,
};
use tokio_util::sync::CancellationToken;
use zip::ZipArchive;

use super::{
    multiply, transform, Matrix, MeshBuilder, MeshError, MeshResult, NormalizedMesh, Vertex,
    IDENTITY,
};
use crate::{
    archive::remote_zip::{RemoteZip, RemoteZipError},
    db::assets::read_bounded,
    error::IpcError,
};

pub(super) const ROOT: &str = "3D/3dmodel.model";
const MAX_XML_BYTES: u64 = 524_288_000;

#[derive(Default)]
struct Object {
    vertices: Vec<Vertex>,
    triangles: Vec<[usize; 3]>,
    components: Vec<Instance>,
}
struct Instance {
    id: u32,
    part: Option<String>,
    matrix: Matrix,
}
struct Part {
    scale: f32,
    objects: BTreeMap<u32, Object>,
    build: Vec<Instance>,
}

pub(super) fn parse(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| MeshError::Corrupt)?;
    if zip.index_for_name(ROOT).is_none() {
        // A named model part (even with unexpected casing) is not a sliced-only job.
        if zip.file_names().any(|name| name.eq_ignore_ascii_case(ROOT)) {
            return Err(MeshError::Corrupt);
        }
        for index in 0..zip.len() {
            let Some(name) = zip.name_for_index(index) else {
                return Err(MeshError::Corrupt);
            };
            if name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("gcode"))
            {
                let entry = zip.by_index_raw(index).map_err(|_| MeshError::Corrupt)?;
                if entry.is_file() && entry.enclosed_name().is_some() {
                    return Err(MeshError::Unsupported);
                }
            }
        }
        return Err(MeshError::Corrupt);
    }
    let paths = zip
        .file_names()
        .filter(|name| model_path(name))
        .map(str::to_owned)
        .collect();
    parse_parts(paths, mesh, |path, remaining| {
        let entry = zip.by_name(path).map_err(|_| MeshError::Corrupt)?;
        if !entry.is_file() || entry.enclosed_name().is_none() {
            return Err(MeshError::Corrupt);
        }
        let size = entry.size();
        read_bounded(entry, size, remaining).map_err(|_| MeshError::Corrupt)
    })
}

#[derive(thiserror::Error, Debug)]
pub(crate) enum RemoteMeshError {
    #[error(transparent)]
    Archive(RemoteZipError),
    #[error(transparent)]
    Ipc(#[from] IpcError),
    #[error(transparent)]
    Mesh(#[from] MeshError),
}

impl From<RemoteZipError> for RemoteMeshError {
    fn from(error: RemoteZipError) -> Self {
        match error {
            RemoteZipError::Asset(error) => Self::Ipc(error),
            other => Self::Archive(other),
        }
    }
}

pub(crate) fn parse_remote_three_mf(
    zip: &mut RemoteZip<'_>,
    limit: u64,
    cancel: &CancellationToken,
) -> Result<NormalizedMesh, RemoteMeshError> {
    let entries = zip.inspect()?;
    let mut parts = BTreeMap::new();
    for entry in &entries {
        if model_path(&entry.path) && parts.insert(entry.path.clone(), entry).is_some() {
            return Err(MeshError::Corrupt.into());
        }
    }
    if !parts.contains_key(ROOT) {
        let sliced = !entries
            .iter()
            .any(|entry| entry.path.eq_ignore_ascii_case(ROOT))
            && entries.iter().any(|entry| {
                entry
                    .path
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("gcode"))
            });
        return Err(if sliced {
            MeshError::Unsupported
        } else {
            MeshError::Corrupt
        }
        .into());
    }
    let mut mesh = MeshBuilder {
        positions: Vec::new(),
        normals: Vec::new(),
        limit,
    };
    parse_parts(
        parts.keys().cloned().collect(),
        &mut mesh,
        |path, remaining| {
            if cancel.is_cancelled() {
                return Err(IpcError::InternalError.into());
            }
            zip.extract(parts[path], remaining)
                .map_err(RemoteMeshError::from)
        },
    )?;
    Ok(mesh.finish()?)
}

fn model_path(name: &str) -> bool {
    name == ROOT || (name.starts_with("3D/Objects/") && name.ends_with(".model"))
}

pub(super) fn parse_parts<E: From<MeshError>>(
    mut paths: Vec<String>,
    mesh: &mut MeshBuilder,
    mut read: impl FnMut(&str, u64) -> Result<Vec<u8>, E>,
) -> Result<(), E> {
    paths.sort_unstable();
    if paths.len() > 1024 {
        return Err(MeshError::Corrupt.into());
    }
    let mut parts = BTreeMap::new();
    let mut remaining = MAX_XML_BYTES;
    let mut triangles = 0;
    for path in paths {
        let data = read(&path, remaining)?;
        remaining = remaining
            .checked_sub(data.len() as u64)
            .ok_or(MeshError::Corrupt)?;
        parts.insert(path, parse_part(&data, &mut triangles, mesh.limit)?);
    }
    let root = parts.get(ROOT).ok_or(MeshError::Corrupt)?;
    let mut traversal = Traversal {
        parts: &parts,
        stack: Vec::new(),
        remaining: 2_000_000,
        mesh,
    };
    for item in &root.build {
        traversal.append(ROOT, item, IDENTITY)?;
    }
    Ok(())
}

struct Traversal<'a> {
    parts: &'a BTreeMap<String, Part>,
    stack: Vec<(&'a str, u32)>,
    remaining: usize,
    mesh: &'a mut MeshBuilder,
}
impl<'a> Traversal<'a> {
    fn append(
        &mut self,
        current: &'a str,
        instance: &'a Instance,
        parent: Matrix,
    ) -> MeshResult<()> {
        let path = instance.part.as_deref().unwrap_or(current);
        if self.stack.len() >= 64
            || self.stack.contains(&(path, instance.id))
            || self.remaining == 0
        {
            return Err(MeshError::Corrupt);
        }
        self.remaining -= 1;
        let part = self.parts.get(path).ok_or(MeshError::Corrupt)?;
        let unit = self.parts.get(current).ok_or(MeshError::Corrupt)?.scale;
        let object = part.objects.get(&instance.id).ok_or(MeshError::Corrupt)?;
        let mut local = instance.matrix;
        for coord in &mut local[3][..3] {
            *coord *= unit;
        }
        let matrix = multiply(parent, local);
        self.mesh.budget(object.triangles.len() as u64)?;
        for indices in &object.triangles {
            let mut face = [[0.0; 3]; 3];
            for (&i, vertex) in indices.iter().zip(&mut face) {
                let point = object.vertices.get(i).ok_or(MeshError::Corrupt)?;
                *vertex = transform(matrix, point.map(|n| n * part.scale));
            }
            self.mesh.push(face)?;
        }
        self.stack.push((path, instance.id));
        for child in &object.components {
            self.append(path, child, matrix)?;
        }
        self.stack.pop();
        Ok(())
    }
}

fn parse_part(bytes: &[u8], triangles: &mut u64, triangle_limit: u64) -> MeshResult<Part> {
    let mut reader = Reader::from_reader(bytes);
    let mut part = Part {
        scale: 1.0,
        objects: BTreeMap::new(),
        build: Vec::new(),
    };
    let mut current = None::<u32>;
    let mut in_build = false;
    let mut saw_model = false;
    loop {
        let event = reader.read_event().map_err(|_| MeshError::Corrupt)?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(element) | Event::Empty(element) => {
                match element.local_name().as_ref().as_bytes() {
                    b"model" => {
                        if saw_model {
                            return Err(MeshError::Corrupt);
                        }
                        saw_model = true;
                        part.scale = match attribute(&element, b"unit")?
                            .as_deref()
                            .unwrap_or("millimeter")
                        {
                            "millimeter" => 1.0,
                            "centimeter" => 10.0,
                            "meter" => 1000.0,
                            "inch" => 25.4,
                            "foot" => 304.8,
                            "micron" => 0.001,
                            _ => return Err(MeshError::Corrupt),
                        };
                    }
                    b"object" if !empty => {
                        let id = number(&element, b"id")?;
                        if current.replace(id).is_some()
                            || part.objects.insert(id, Object::default()).is_some()
                        {
                            return Err(MeshError::Corrupt);
                        }
                    }
                    b"vertex" => {
                        let v = [
                            number(&element, b"x")?,
                            number(&element, b"y")?,
                            number(&element, b"z")?,
                        ];
                        let obj = part
                            .objects
                            .get_mut(&current.ok_or(MeshError::Corrupt)?)
                            .ok_or(MeshError::Corrupt)?;
                        obj.vertices
                            .try_reserve(1)
                            .map_err(|_| MeshError::Corrupt)?;
                        obj.vertices.push(v);
                    }
                    b"triangle" => {
                        *triangles += 1;
                        if *triangles > triangle_limit {
                            return Err(MeshError::TriangleLimit(*triangles));
                        }
                        let indices = [
                            number(&element, b"v1")?,
                            number(&element, b"v2")?,
                            number(&element, b"v3")?,
                        ];
                        let obj = part
                            .objects
                            .get_mut(&current.ok_or(MeshError::Corrupt)?)
                            .ok_or(MeshError::Corrupt)?;
                        obj.triangles
                            .try_reserve(1)
                            .map_err(|_| MeshError::Corrupt)?;
                        obj.triangles.push(indices);
                    }
                    b"component" => {
                        let obj = part
                            .objects
                            .get_mut(&current.ok_or(MeshError::Corrupt)?)
                            .ok_or(MeshError::Corrupt)?;
                        obj.components.push(instance(&element)?);
                    }
                    b"build" if !empty => in_build = true,
                    b"item" if in_build => part.build.push(instance(&element)?),
                    _ => {}
                }
            }
            Event::End(element) => match element.local_name().as_ref().as_bytes() {
                b"object" => current = None,
                b"build" => in_build = false,
                _ => {}
            },
            Event::DocType(_) => return Err(MeshError::Corrupt),
            Event::Eof => break,
            _ => {}
        }
    }
    if !saw_model || current.is_some() || in_build {
        return Err(MeshError::Corrupt);
    }
    Ok(part)
}

fn attribute(element: &BytesStart<'_>, name: &[u8]) -> MeshResult<Option<String>> {
    for attr in element.attributes() {
        let attr = attr.map_err(|_| MeshError::Corrupt)?;
        if attr.key.local_name().as_ref().as_bytes() == name {
            return attr
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map(|v| Some(v.into_owned()))
                .map_err(|_| MeshError::Corrupt);
        }
    }
    Ok(None)
}

fn number<T: std::str::FromStr>(element: &BytesStart<'_>, name: &[u8]) -> MeshResult<T> {
    attribute(element, name)?
        .ok_or(MeshError::Corrupt)?
        .parse()
        .map_err(|_| MeshError::Corrupt)
}

fn instance(element: &BytesStart<'_>) -> MeshResult<Instance> {
    let mut matrix = IDENTITY;
    if let Some(value) = attribute(element, b"transform")? {
        let mut words = value.split_ascii_whitespace();
        for column in &mut matrix {
            for coord in &mut column[..3] {
                *coord = words
                    .next()
                    .ok_or(MeshError::Corrupt)?
                    .parse::<f32>()
                    .map_err(|_| MeshError::Corrupt)?;
                if !coord.is_finite() {
                    return Err(MeshError::Corrupt);
                }
            }
        }
        if words.next().is_some() {
            return Err(MeshError::Corrupt);
        }
    }
    let part = attribute(element, b"path")?.map(|path| path.trim_start_matches('/').to_owned());
    if part.as_ref().is_some_and(|part| {
        !part.starts_with("3D/Objects/") || part.split('/').any(|s| matches!(s, "" | "." | ".."))
    }) {
        return Err(MeshError::Corrupt);
    }
    Ok(Instance {
        id: number(element, b"objectid")?,
        part,
        matrix,
    })
}
