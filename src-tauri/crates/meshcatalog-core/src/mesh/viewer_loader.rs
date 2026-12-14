use std::io::Cursor;

use image::{ImageFormat, ImageReader};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    is_mesh_ext, is_sliced_3mf_name, parse_with_builder,
    threemf::{parse_remote_three_mf_with_builder, RemoteMeshError as ViewerMeshError},
    MeshBuilder, MeshError, MAX_VIEWER_TRIANGLES,
};
use crate::{
    archive::remote_zip::RemoteZip,
    db::{
        assets::{remote_zip_error, CatalogAsset},
        Database,
    },
    dropbox::account::DropboxConnector,
    error::IpcError,
    scanner::attr_guard::EntryMetadataInspector,
    thumbs::extractors::{extract_viewer_png, lychee_preview, plate, preview_format, preview_rank},
};

const DIRECT_MESH_BYTES: u64 = 1 << 30;
const MAX_MESH_BYTES: u64 = 2 << 30;
const MAX_IMAGE_BYTES: u64 = 52_428_800;

#[derive(Default)]
pub struct ViewerConsent {
    pub allow_remote_fetch: bool,
    pub expected_size_bytes: Option<u64>,
}

impl From<bool> for ViewerConsent {
    fn from(allow_remote_fetch: bool) -> Self {
        Self {
            allow_remote_fetch,
            expected_size_bytes: None,
        }
    }
}

impl ViewerConsent {
    fn check(&self, size: u64) -> Result<(), IpcError> {
        if !self.allow_remote_fetch
            || self
                .expected_size_bytes
                .is_some_and(|expected| size != expected)
        {
            return Err(remote_confirmation(size));
        }
        Ok(())
    }
}

fn viewer_asset(db: &Database, id: i64) -> Result<CatalogAsset, IpcError> {
    if id <= 0 {
        return Err(IpcError::FileNotFound);
    }
    let file = db.catalog_asset(id)?;
    if !matches!(
        file.storage.as_str(),
        "local_resident" | "zip_entry" | "dropbox_remote"
    ) {
        return Err(IpcError::CloudPlaceholderBlocked);
    }
    Ok(file)
}

/// Validates the live local identity without opening it, or uses only SQLite for Dropbox.
pub fn validate_viewer_cache(
    db: &Database,
    id: i64,
    inspector: &impl EntryMetadataInspector,
) -> Result<Option<String>, IpcError> {
    let file = viewer_asset(db, id)?;
    if file.storage == "dropbox_remote" {
        return file.remote_stamp();
    }
    let root = db.local_source_root(file.source_id)?;
    file.viewer_cache_stamp(&root, inspector)
}

pub fn load_resident_mesh_msh1(
    db: &Database,
    id: i64,
    _allow_remote_fetch: bool,
    confirm_large: bool,
    inspector: &impl EntryMetadataInspector,
) -> Result<Vec<u8>, IpcError> {
    load_mesh_msh1(
        db,
        id,
        ViewerConsent::default(),
        confirm_large,
        inspector,
        None,
        &CancellationToken::new(),
    )
}

pub fn load_mesh_msh1(
    db: &Database,
    id: i64,
    consent: ViewerConsent,
    confirm_large: bool,
    inspector: &impl EntryMetadataInspector,
    connector: Option<&DropboxConnector>,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, IpcError> {
    let file = viewer_asset(db, id)?;
    let remote = file.storage == "dropbox_remote";
    if !is_mesh_ext(&file.ext) {
        return Err(IpcError::UnsupportedViewerFormat);
    }
    if is_sliced_3mf_name(&file.ext, &file.filename) {
        if !remote {
            file.check_container(&db.local_source_root(file.source_id)?, inspector)?;
        }
        return Err(IpcError::UnsupportedViewerFormat);
    }
    if file.size > MAX_MESH_BYTES {
        return Err(IpcError::MeshTooLargeBlocked);
    }
    let confirmed = confirm_large
        && consent
            .expected_size_bytes
            .is_none_or(|size| size == file.size);
    if file.size > DIRECT_MESH_BYTES && !confirmed {
        return Err(large_confirmation(file.size, None));
    }
    check_cancel(cancel)?;
    let builder = MeshBuilder::for_viewer(confirmed);
    let mesh = if remote {
        let connector = connector.ok_or(IpcError::DropboxAuthRequired)?;
        if file.ext == "3mf" && !file.is_archive_entry() {
            let reader = file.remote_reader(db, connector, cancel)?;
            let mut zip = RemoteZip::for_viewer(&*reader, MAX_MESH_BYTES);
            parse_remote_three_mf_with_builder(&mut zip, builder, cancel)
        } else {
            let bytes = file.read_remote(db, connector, cancel, MAX_MESH_BYTES)?;
            check_cancel(cancel)?;
            parse_with_builder(&file.ext, &bytes, builder).map_err(ViewerMeshError::from)
        }
    } else {
        let bytes = file.read(
            &db.local_source_root(file.source_id)?,
            inspector,
            MAX_MESH_BYTES,
        )?;
        parse_with_builder(&file.ext, &bytes, builder).map_err(ViewerMeshError::from)
    }
    .map_err(|error| match error {
        ViewerMeshError::Ipc(error) => error,
        ViewerMeshError::Archive(error) => remote_zip_error(error),
        ViewerMeshError::Mesh(MeshError::TriangleLimit(count))
            if !confirmed && count <= MAX_VIEWER_TRIANGLES =>
        {
            large_confirmation(file.size, Some(count))
        }
        ViewerMeshError::Mesh(MeshError::TriangleLimit(_) | MeshError::TooLarge) => {
            IpcError::MeshTooLargeBlocked
        }
        ViewerMeshError::Mesh(MeshError::Unsupported) => IpcError::UnsupportedViewerFormat,
        ViewerMeshError::Mesh(MeshError::Corrupt) => IpcError::CorruptMeshOrAsset,
    })?;
    check_cancel(cancel)?;
    let bytes = mesh
        .msh1_bytes()
        .map_err(|_| IpcError::CorruptMeshOrAsset)?;
    check_cancel(cancel)?;
    Ok(bytes)
}

fn remote_confirmation(size: u64) -> IpcError {
    IpcError::ConfirmationRequired(json!({"sizeBytes": size, "reason": "remote_fetch"}).to_string())
}

fn large_confirmation(size: u64, triangles: Option<u64>) -> IpcError {
    IpcError::ConfirmationRequired(
        json!({"sizeBytes": size, "triangleCount": triangles, "reason": "large_size"}).to_string(),
    )
}

fn check_cancel(cancel: &CancellationToken) -> Result<(), IpcError> {
    if cancel.is_cancelled() {
        Err(IpcError::InternalError)
    } else {
        Ok(())
    }
}

pub fn load_resident_image_bytes(
    db: &Database,
    id: i64,
    inspector: &impl EntryMetadataInspector,
) -> Result<Vec<u8>, IpcError> {
    load_image_bytes(
        db,
        id,
        ViewerConsent::default(),
        inspector,
        None,
        &CancellationToken::new(),
    )
}

pub fn load_image_bytes(
    db: &Database,
    id: i64,
    consent: ViewerConsent,
    inspector: &impl EntryMetadataInspector,
    connector: Option<&DropboxConnector>,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, IpcError> {
    let file = viewer_asset(db, id)?;
    let remote = file.storage == "dropbox_remote";
    let embedded = matches!(file.ext.as_str(), "3mf" | "lys");
    let format = if embedded {
        None
    } else {
        Some(
            ImageFormat::from_extension(&file.ext)
                .filter(|format| {
                    matches!(
                        format,
                        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
                    )
                })
                .ok_or(IpcError::UnsupportedViewerFormat)?,
        )
    };
    if (remote || !embedded) && file.size > MAX_IMAGE_BYTES {
        return Err(IpcError::MeshTooLargeBlocked);
    }
    let bytes = if remote {
        consent.check(file.size)?;
        check_cancel(cancel)?;
        let connector = connector.ok_or(IpcError::DropboxAuthRequired)?;
        if file.ext == "3mf" && !file.is_archive_entry() {
            let reader = file.remote_reader(db, connector, cancel)?;
            let mut zip = RemoteZip::for_viewer(&*reader, file.size);
            let entries = zip.inspect().map_err(remote_zip_error)?;
            let entry = entries
                .iter()
                .filter_map(|entry| preview_rank(&entry.path).map(|rank| (rank, entry)))
                .min_by_key(|(rank, _)| *rank)
                .map(|(_, entry)| entry)
                .ok_or(IpcError::UnsupportedViewerFormat)?;
            if entry.size > MAX_IMAGE_BYTES {
                return Err(IpcError::MeshTooLargeBlocked);
            }
            zip.extract(entry, MAX_IMAGE_BYTES)
                .map_err(remote_zip_error)?
        } else {
            let bytes = file.read_remote(db, connector, cancel, MAX_IMAGE_BYTES)?;
            match file.ext.as_str() {
                "3mf" => plate(Cursor::new(bytes))?
                    .map(|(png, _)| png)
                    .ok_or(IpcError::UnsupportedViewerFormat)?,
                "lys" => lychee_preview(&bytes)?.ok_or(IpcError::UnsupportedViewerFormat)?,
                _ => bytes,
            }
        }
    } else {
        let root = db.local_source_root(file.source_id)?;
        if embedded {
            extract_viewer_png(&root, &file, inspector)?.ok_or(IpcError::UnsupportedViewerFormat)?
        } else {
            file.read(&root, inspector, MAX_IMAGE_BYTES)?
        }
    };
    check_cancel(cancel)?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(IpcError::MeshTooLargeBlocked);
    }
    let format = match format {
        Some(format) => format,
        None => preview_format(&bytes)?,
    };
    let (w, h) = ImageReader::with_format(Cursor::new(&bytes), format)
        .into_dimensions()
        .map_err(|_| IpcError::CorruptMeshOrAsset)?;
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    Ok(bytes)
}
