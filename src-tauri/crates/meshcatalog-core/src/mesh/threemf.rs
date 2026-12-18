use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashMap},
    io::{self, BufRead, BufReader, Cursor, Read},
};

use quick_xml::{
    events::{BytesStart, Event},
    name::{NamespaceResolver, ResolveResult},
    Reader,
};
use tokio_util::sync::CancellationToken;
use zip::{CompressionMethod, ZipArchive};

use super::{
    check_cancel, msh1_layout, multiply, transform, Matrix, MeshBuilder, MeshError, MeshResult,
    NormalizedMesh, Vertex, IDENTITY,
};
use crate::{
    archive::remote_zip::{CheckedEntry, RemoteZip, RemoteZipError},
    error::IpcError,
    thumbs::extractors::preview_rank,
};

#[cfg(test)]
#[path = "threemf_tests.rs"]
mod tests;

const ROOT: &str = "3D/3dmodel.model";
const RELS: &str = "_rels/.rels";
const CORE: &[u8] = b"http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
const PRODUCTION: &[u8] = b"http://schemas.microsoft.com/3dmanufacturing/production/2015/06";
const RELATIONSHIPS: &[u8] = b"http://schemas.openxmlformats.org/package/2006/relationships";
const MAX_XML_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_XML_TOKEN: usize = 32 * 1024 * 1024;
const MAX_XML_DEPTH: usize = 128;
const MAX_INSTANCES: u64 = 2_000_000;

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
    objects: HashMap<u32, Object>,
    build: Vec<Instance>,
}

pub(super) fn parse(bytes: &[u8], mesh: &mut MeshBuilder) -> MeshResult<()> {
    let cancel = mesh.cancel.clone();
    check_cancel(cancel.as_ref())?;
    let zip = ZipArchive::new(Cursor::new(bytes));
    check_cancel(cancel.as_ref())?;
    let mut zip = zip.map_err(|_| MeshError::Corrupt)?;
    let mut catalog = Package::default();
    for index in 0..zip.len() {
        check_cancel(cancel.as_ref())?;
        if !zip
            .name_for_index(index)
            .transpose()
            .map_err(|_| MeshError::Corrupt)?
            .is_some_and(|name| is_package_entry(&name))
        {
            continue;
        }
        let entry = zip.by_index_raw(index).map_err(|_| MeshError::Corrupt)?;
        if entry.is_file() {
            // OPC part names may be rooted. Package::add validates every segment;
            // names are only lookup keys and are never extracted to disk.
            let name = entry.name().map_err(|_| MeshError::Corrupt)?;
            catalog.add(name.trim_start_matches('/'), index)?;
        }
    }
    check_cancel(cancel.as_ref())?;
    parse_package(
        catalog,
        mesh,
        cancel.as_ref(),
        |&index, remaining, parse| {
            let raw = zip.by_index_raw(index).map_err(|_| MeshError::Corrupt)?;
            if raw.encrypted() {
                return Err(MeshError::Corrupt);
            }
            if !matches!(
                raw.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            ) {
                return Err(MeshError::Unsupported);
            }
            let (size, crc) = (raw.size(), raw.crc32());
            if size > remaining {
                return Err(MeshError::TooLarge);
            }
            drop(raw);
            let mut entry =
                CheckedEntry::new(zip.by_index(index).map_err(|_| MeshError::Corrupt)?, size);
            parse(&mut entry)?;
            if !entry.matches(crc) {
                return Err(MeshError::Corrupt);
            }
            Ok(size)
        },
    )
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
    parse_remote_three_mf_with_builder(zip, MeshBuilder::new(limit), cancel)
}

pub(super) fn parse_remote_three_mf_with_builder(
    zip: &mut RemoteZip<'_>,
    mut mesh: MeshBuilder,
    cancel: &CancellationToken,
) -> Result<NormalizedMesh, RemoteMeshError> {
    let viewer_cancel = mesh.cancel.as_ref().map(|_| cancel);
    let entries = zip.inspect_with_cancel(viewer_cancel)?;
    let mut catalog = Package::default();
    for entry in &entries {
        check_cancel(viewer_cancel)?;
        if !entry.has_backslash && is_package_entry(&entry.path) {
            catalog.add(&entry.path, entry)?;
        }
    }
    parse_package(
        catalog,
        &mut mesh,
        Some(cancel),
        |entry, remaining, parse| -> Result<u64, RemoteMeshError> {
            if cancel.is_cancelled() {
                return Err(IpcError::InternalError.into());
            }
            let result = zip.stream_entry(entry, remaining, |reader| {
                parse(reader).map_err(RemoteMeshError::from)
            });
            if cancel.is_cancelled() {
                return Err(IpcError::InternalError.into());
            }
            result?;
            Ok(entry.size)
        },
    )?;
    Ok(mesh.finish()?)
}

fn extension(path: &str, ext: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case(ext))
}

fn is_package_entry(name: &str) -> bool {
    extension(name, "model")
        || extension(name, "gcode")
        || preview_rank(name).is_some()
        || name.trim_start_matches('/').eq_ignore_ascii_case(RELS)
}

fn normalize_path(path: &str) -> MeshResult<String> {
    let mut normalized = String::new();
    normalized
        .try_reserve_exact(path.len())
        .map_err(|_| MeshError::TooLarge)?;
    for segment in path.split('/') {
        let mut bytes = segment.bytes();
        let mut decoded = Vec::new();
        decoded
            .try_reserve_exact(segment.len())
            .map_err(|_| MeshError::TooLarge)?;
        while let Some(byte) = bytes.next() {
            let byte = if byte == b'%' {
                let mut digit = || {
                    bytes
                        .next()
                        .and_then(|b| (b as char).to_digit(16))
                        .ok_or(MeshError::Corrupt)
                };
                (digit()? * 16 + digit()?) as u8
            } else {
                byte
            };
            decoded.push(byte);
        }
        let segment = std::str::from_utf8(&decoded).map_err(|_| MeshError::Corrupt)?;
        if matches!(segment, "" | "." | "..")
            || segment.contains(['/', '\\', ':', '#', '?'])
            || segment.chars().any(char::is_control)
        {
            return Err(MeshError::Corrupt);
        }
        if !normalized.is_empty() {
            normalized.push('/');
        }
        normalized.push_str(segment);
    }
    normalized.make_ascii_lowercase();
    Ok(normalized)
}

fn part_reference(path: &str) -> MeshResult<String> {
    let path = normalize_path(path.strip_prefix('/').unwrap_or(path))?;
    if !extension(&path, "model") {
        return Err(MeshError::Corrupt);
    }
    Ok(path)
}

struct Package<T> {
    models: BTreeMap<String, (T, OnceCell<Part>)>,
    rels: Option<T>,
    sliced: bool,
}

impl<T> Default for Package<T> {
    fn default() -> Self {
        Self {
            models: BTreeMap::new(),
            rels: None,
            sliced: false,
        }
    }
}

impl<T> Package<T> {
    fn add(&mut self, name: &str, entry: T) -> MeshResult<()> {
        let Ok(path) = normalize_path(name) else {
            return Ok(()); // Never resolve an unsafe archive member.
        };
        if extension(&path, "model") {
            if self.models.len() == 1024
                || self.models.insert(path, (entry, OnceCell::new())).is_some()
            {
                return Err(MeshError::Corrupt);
            }
        } else if path == RELS {
            if self.rels.replace(entry).is_some() {
                return Err(MeshError::Corrupt);
            }
        } else if extension(&path, "gcode") || preview_rank(name).is_some() {
            self.sliced = true;
        }
        Ok(())
    }
}

type ParseXml<'a> = dyn FnMut(&mut dyn Read) -> MeshResult<()> + 'a;

fn parse_package<T, E: From<MeshError>>(
    catalog: Package<T>,
    mesh: &mut MeshBuilder,
    cancel: Option<&CancellationToken>,
    mut read: impl FnMut(&T, u64, &mut ParseXml<'_>) -> Result<u64, E>,
) -> Result<(), E> {
    let mut remaining = MAX_XML_BYTES;
    let mut root = None;
    if let Some(rels) = &catalog.rels {
        remaining -= read(rels, remaining, &mut |input| {
            root = parse_relationships(input, cancel)?;
            Ok(())
        })?;
    }
    let root = root.or_else(|| {
        let conventional = ROOT.to_ascii_lowercase();
        if catalog.models.contains_key(&conventional) {
            Some(conventional)
        } else if catalog.models.len() == 1 {
            catalog.models.keys().next().cloned()
        } else {
            None
        }
    });
    let root = root.ok_or(if catalog.models.is_empty() && catalog.sliced {
        MeshError::Unsupported
    } else {
        MeshError::Corrupt
    })?;
    let mut budget = GeometryBudget::new(mesh.limit);
    let load = |path: &str| -> Result<&Part, E> {
        let (entry, cached) = catalog.models.get(path).ok_or(MeshError::Corrupt)?;
        if let Some(part) = cached.get() {
            return Ok(part);
        }
        remaining -= read(entry, remaining, &mut |input| {
            let part = parse_part(input, cancel, &mut budget)?;
            cached.set(part).map_err(|_| MeshError::Corrupt)
        })?;
        Ok(cached.get().ok_or(MeshError::Corrupt)?)
    };
    traverse(&root, load, mesh)
}

struct Frame<'a> {
    path: &'a str,
    object: Option<u32>,
    scale: f32,
    matrix: Matrix,
    children: std::slice::Iter<'a, Instance>,
}

// Walk only the root build and reachable components. Keep one iterator per
// ancestor rather than queuing an entire assembly or fetching unused parts.
fn traverse<'a, E: From<MeshError>>(
    root: &'a str,
    mut load: impl FnMut(&str) -> Result<&'a Part, E>,
    mesh: &mut MeshBuilder,
) -> Result<(), E> {
    let model = load(root)?;
    let mut stack = vec![Frame {
        path: root,
        object: None,
        scale: model.scale,
        matrix: IDENTITY,
        children: model.build.iter(),
    }];
    let mut remaining = MAX_INSTANCES;
    let mut saw_triangle = false;
    while let Some(frame) = stack.last_mut() {
        let Some(instance) = frame.children.next() else {
            stack.pop();
            continue;
        };
        spend(&mut remaining)?;
        check_cancel(mesh.cancel.as_ref())?;
        let path = instance.part.as_deref().unwrap_or(frame.path);
        let mut local = instance.matrix;
        for coord in &mut local[3][..3] {
            *coord *= frame.scale;
        }
        let matrix = multiply(frame.matrix, local);
        if stack.len() > 64
            || stack
                .iter()
                .any(|f| f.path == path && f.object == Some(instance.id))
        {
            return Err(MeshError::Corrupt.into());
        }
        let part = load(path)?;
        let object = part.objects.get(&instance.id).ok_or(MeshError::Corrupt)?;
        mesh.budget(object.triangles.len() as u64)?;
        saw_triangle |= !object.triangles.is_empty();
        for indices in &object.triangles {
            let mut face = [[0.0; 3]; 3];
            for (&i, vertex) in indices.iter().zip(&mut face) {
                let point = object.vertices.get(i).ok_or(MeshError::Corrupt)?;
                *vertex = transform(matrix, point.map(|n| n * part.scale));
            }
            mesh.push(face)?;
        }
        if !object.components.is_empty() {
            stack.push(Frame {
                path,
                object: Some(instance.id),
                scale: part.scale,
                matrix,
                children: object.components.iter(),
            });
        }
    }
    if !saw_triangle {
        return Err(MeshError::Unsupported.into());
    }
    Ok(())
}

struct GeometryBudget {
    triangles: u64,
    triangle_limit: u64,
    vertices: u64,
    records: u64,
}

impl GeometryBudget {
    fn new(limit: u64) -> Self {
        let linear = limit.saturating_mul(3).clamp(1024, u64::from(u32::MAX));
        Self {
            triangles: 0,
            triangle_limit: limit,
            vertices: linear,
            records: linear.min(MAX_INSTANCES),
        }
    }
}

fn spend(remaining: &mut u64) -> MeshResult<()> {
    *remaining = remaining.checked_sub(1).ok_or(MeshError::Corrupt)?;
    Ok(())
}

#[derive(Clone, Copy, Default)]
enum Node {
    Model,
    Resources,
    Object(u32),
    Mesh(u32),
    Vertices(u32),
    Triangles(u32),
    Components(u32),
    Build,
    #[default]
    Ignored,
}

fn parse_part(
    input: &mut dyn Read,
    cancel: Option<&CancellationToken>,
    budget: &mut GeometryBudget,
) -> MeshResult<Part> {
    let mut part = Part {
        scale: 1.0,
        objects: HashMap::new(),
        build: Vec::new(),
    };
    walk_xml(
        input,
        cancel,
        CORE,
        b"model",
        |namespace, name, element, stack| {
            let parent = stack.last().copied();
            let node = match (parent, name) {
                (None, b"model") => {
                    part.scale = match attribute(element, b"unit")?
                        .as_deref()
                        .unwrap_or("millimeter")
                        .trim()
                        .to_ascii_lowercase()
                        .as_str()
                    {
                        "millimeter" => 1.0,
                        "centimeter" => 10.0,
                        "meter" => 1000.0,
                        "inch" => 25.4,
                        "foot" => 304.8,
                        "micron" => 0.001,
                        _ => return Err(MeshError::Corrupt),
                    };
                    Node::Model
                }
                (Some(Node::Model), b"resources") => Node::Resources,
                (Some(Node::Resources), b"object") => {
                    spend(&mut budget.records)?;
                    let id = number(element, b"id")?;
                    part.objects
                        .try_reserve(1)
                        .map_err(|_| MeshError::TooLarge)?;
                    if part.objects.insert(id, Object::default()).is_some() {
                        return Err(MeshError::Corrupt);
                    }
                    Node::Object(id)
                }
                (Some(Node::Object(id)), b"mesh") => Node::Mesh(id),
                (Some(Node::Object(id)), b"components") => Node::Components(id),
                (Some(Node::Mesh(id)), b"vertices") => Node::Vertices(id),
                (Some(Node::Mesh(id)), b"triangles") => Node::Triangles(id),
                (Some(Node::Vertices(id)), b"vertex") => {
                    spend(&mut budget.vertices)?;
                    let vertex = [
                        number(element, b"x")?,
                        number(element, b"y")?,
                        number(element, b"z")?,
                    ];
                    push(
                        &mut part
                            .objects
                            .get_mut(&id)
                            .ok_or(MeshError::Corrupt)?
                            .vertices,
                        vertex,
                    )?;
                    Node::Ignored
                }
                (Some(Node::Triangles(id)), b"triangle") => {
                    budget.triangles += 1;
                    if budget.triangles > budget.triangle_limit {
                        return Err(MeshError::TriangleLimit(budget.triangles));
                    }
                    msh1_layout(budget.triangles.checked_mul(3).ok_or(MeshError::TooLarge)?)?;
                    let indices = [
                        number(element, b"v1")?,
                        number(element, b"v2")?,
                        number(element, b"v3")?,
                    ];
                    push(
                        &mut part
                            .objects
                            .get_mut(&id)
                            .ok_or(MeshError::Corrupt)?
                            .triangles,
                        indices,
                    )?;
                    Node::Ignored
                }
                (Some(Node::Components(id)), b"component") => {
                    spend(&mut budget.records)?;
                    let value = instance(element, namespace)?;
                    push(
                        &mut part
                            .objects
                            .get_mut(&id)
                            .ok_or(MeshError::Corrupt)?
                            .components,
                        value,
                    )?;
                    Node::Ignored
                }
                (Some(Node::Model), b"build") => Node::Build,
                (Some(Node::Build), b"item") => {
                    spend(&mut budget.records)?;
                    push(&mut part.build, instance(element, namespace)?)?;
                    Node::Ignored
                }
                _ => Node::Ignored,
            };
            Ok(node)
        },
    )?;
    Ok(part)
}

fn push<T>(vec: &mut Vec<T>, value: T) -> MeshResult<()> {
    vec.try_reserve(1).map_err(|_| MeshError::TooLarge)?;
    vec.push(value);
    Ok(())
}

fn parse_relationships(
    input: &mut dyn Read,
    cancel: Option<&CancellationToken>,
) -> MeshResult<Option<String>> {
    let mut target = None;
    walk_xml(
        input,
        cancel,
        RELATIONSHIPS,
        b"Relationships",
        |_, name, element, stack: &[()]| {
            if stack.len() == 1
                && name == b"Relationship"
                && attribute(element, b"Type")?.is_some_and(|kind| kind.ends_with("/3dmodel"))
            {
                if attribute(element, b"TargetMode")?
                    .is_some_and(|mode| !mode.eq_ignore_ascii_case("Internal"))
                {
                    return Err(MeshError::Corrupt);
                }
                let path =
                    part_reference(&attribute(element, b"Target")?.ok_or(MeshError::Corrupt)?)?;
                if target.is_none() || path.eq_ignore_ascii_case(ROOT) {
                    target = Some(path);
                }
            }
            Ok(())
        },
    )?;
    Ok(target)
}

// Plain character data is not used by the mesh parser. Skip it between markup/ref events
// without collecting it, and cap the size of events quick_xml must buffer (tags, comments, etc.).
struct XmlInput<'a> {
    input: BufReader<&'a mut dyn Read>,
    remaining: usize,
    cancel: Option<&'a CancellationToken>,
}

impl Read for XmlInput<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let input = self.fill_buf()?;
        let n = input.len().min(out.len());
        out[..n].copy_from_slice(&input[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for XmlInput<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err(io::Error::other("3MF parsing cancelled"));
        }
        let bytes = self.input.fill_buf()?;
        if self.remaining == 0 && !bytes.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "3MF XML token too large",
            ));
        }
        Ok(&bytes[..bytes.len().min(self.remaining)])
    }

    fn consume(&mut self, amount: usize) {
        self.remaining -= amount;
        self.input.consume(amount);
    }
}

fn walk_xml<N: Default>(
    input: &mut dyn Read,
    cancel: Option<&CancellationToken>,
    namespace: &[u8],
    root_name: &[u8],
    mut visit: impl FnMut(&NamespaceResolver, &[u8], &BytesStart<'_>, &[N]) -> MeshResult<N>,
) -> MeshResult<()> {
    let mut reader = Reader::from_reader(XmlInput {
        input: BufReader::with_capacity(64 * 1024, input),
        remaining: MAX_XML_TOKEN,
        cancel,
    });
    reader.config_mut().trim_text(true);
    let mut resolver = NamespaceResolver::default();
    let mut buf = Vec::new();
    let mut stack = Vec::new();
    let mut root = None;
    let mut after_markup_or_reference = false;
    loop {
        if after_markup_or_reference && !stack.is_empty() {
            reader.get_mut().remaining = usize::MAX;
            let mut stream = reader.stream();
            loop {
                let data = stream.fill_buf().map_err(|_| MeshError::Corrupt)?;
                if data.is_empty() {
                    break;
                }
                let boundary = data.iter().position(|&b| matches!(b, b'<' | b'&'));
                let advance = boundary.unwrap_or(data.len());
                stream.consume(advance);
                if boundary.is_some() {
                    break;
                }
            }
        }
        reader.get_mut().remaining = MAX_XML_TOKEN;
        buf.clear();
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|_| MeshError::Corrupt)?;
        let empty = matches!(event, Event::Empty(_));
        after_markup_or_reference = !matches!(event, Event::Text(_));
        match event {
            Event::Start(element) | Event::Empty(element) => {
                if stack.len() == MAX_XML_DEPTH {
                    return Err(MeshError::Corrupt);
                }
                resolver.push(&element).map_err(|_| MeshError::Corrupt)?;
                let (ns, name) = resolver.resolve_element(element.name());
                let namespaced = match ns {
                    ResolveResult::Unbound => Some(false),
                    ResolveResult::Bound(ns)
                        if ns.0.as_bytes() == namespace
                            || (namespace == CORE
                                && matches!(ns.0.as_bytes(),
                        b"http://schemas.microsoft.com/3dmanufacturing/2013/01" |
                        b"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel")) =>
                    {
                        Some(true)
                    }
                    _ => None,
                };
                if stack.is_empty() {
                    if root.is_some() || name.as_ref().as_bytes() != root_name {
                        return Err(MeshError::Corrupt);
                    }
                    root = Some(namespaced.ok_or(MeshError::Corrupt)?);
                }
                let node = if namespaced == root {
                    visit(&resolver, name.as_ref().as_bytes(), &element, &stack)?
                } else {
                    N::default()
                };
                if empty {
                    resolver.pop();
                } else {
                    stack.push(node);
                }
            }
            Event::End(_) => {
                stack.pop().ok_or(MeshError::Corrupt)?;
                resolver.pop();
            }
            Event::DocType(_) => return Err(MeshError::Corrupt),
            Event::Text(_) | Event::GeneralRef(_) | Event::CData(_) if stack.is_empty() => {
                return Err(MeshError::Corrupt)
            }
            Event::Eof if stack.is_empty() && root.is_some() => return Ok(()),
            Event::Eof => return Err(MeshError::Corrupt),
            _ => (),
        }
    }
}

fn attribute(element: &BytesStart<'_>, name: &[u8]) -> MeshResult<Option<String>> {
    find_attribute(element, |key| key.as_ref().as_bytes() == name)
}

fn find_attribute(
    element: &BytesStart<'_>,
    matches: impl Fn(quick_xml::name::QName<'_>) -> bool,
) -> MeshResult<Option<String>> {
    let mut value = None;
    for attr in element.attributes() {
        let attr = attr.map_err(|_| MeshError::Corrupt)?;
        if matches(attr.key) {
            if value.is_some() {
                return Err(MeshError::Corrupt);
            }
            value = Some(
                attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                    .map_err(|_| MeshError::Corrupt)?
                    .into_owned(),
            );
        }
    }
    Ok(value)
}

fn number<T: std::str::FromStr>(element: &BytesStart<'_>, name: &[u8]) -> MeshResult<T> {
    attribute(element, name)?
        .ok_or(MeshError::Corrupt)?
        .trim()
        .parse()
        .map_err(|_| MeshError::Corrupt)
}

fn instance(element: &BytesStart<'_>, resolver: &NamespaceResolver) -> MeshResult<Instance> {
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
    let part = find_attribute(element, |key| {
        if key.as_ref() == "path" || key.as_ref() == "p:path" {
            return true;
        }
        let (ns, name) = resolver.resolve_attribute(key);
        name.as_ref() == "path"
            && matches!(ns, ResolveResult::Bound(ns) if ns.0.as_bytes() == PRODUCTION)
    })?
    .as_deref()
    .map(part_reference)
    .transpose()?;
    Ok(Instance {
        id: number(element, b"objectid")?,
        part,
        matrix,
    })
}
