use std::io::Cursor;

use image::{ImageFormat, ImageReader};
use serde_json::json;

use super::{
    is_mesh_ext, is_sliced_3mf_name, parse_mesh, MeshError, AUTOMATIC_TRIANGLE_LIMIT,
    MAX_VIEWER_TRIANGLES,
};
use crate::{
    db::{assets::CatalogAsset, Database},
    error::IpcError,
    scanner::attr_guard::EntryMetadataInspector,
};

const DIRECT_MESH_BYTES: u64 = 104_857_600;
const MAX_MESH_BYTES: u64 = 524_288_000;
const MAX_IMAGE_BYTES: u64 = 52_428_800;

fn resident_asset(db: &Database, id: i64) -> Result<CatalogAsset, IpcError> {
    if id <= 0 {
        return Err(IpcError::FileNotFound);
    }
    let file = db.catalog_asset(id)?;
    if !matches!(file.storage.as_str(), "local_resident" | "zip_entry") {
        return Err(IpcError::CloudPlaceholderBlocked);
    }
    Ok(file)
}

/// Checks live metadata without opening the asset. A resident asset without a reliable
/// live timestamp can be read by the guarded loader, but cannot be cached.
pub fn validate_viewer_cache(
    db: &Database,
    id: i64,
    inspector: &impl EntryMetadataInspector,
) -> Result<Option<String>, IpcError> {
    let file = resident_asset(db, id)?;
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
    let file = resident_asset(db, id)?;
    if !is_mesh_ext(&file.ext) {
        return Err(IpcError::UnsupportedViewerFormat);
    }
    if is_sliced_3mf_name(&file.ext, &file.filename) {
        let root = db.local_source_root(file.source_id)?;
        file.check_container(&root, inspector)?;
        return Err(IpcError::UnsupportedViewerFormat);
    }
    if file.size > MAX_MESH_BYTES {
        return Err(IpcError::MeshTooLargeBlocked);
    }
    if file.size > DIRECT_MESH_BYTES && !confirm_large {
        return Err(confirmation(file.size, None, "large_size"));
    }
    let root = db.local_source_root(file.source_id)?;
    let bytes = file.read(&root, inspector, MAX_MESH_BYTES)?;
    let triangles = if confirm_large {
        MAX_VIEWER_TRIANGLES
    } else {
        AUTOMATIC_TRIANGLE_LIMIT
    };
    let mesh = parse_mesh(&file.ext, &bytes, triangles).map_err(|error| match error {
        MeshError::TriangleLimit(count) if !confirm_large && count <= MAX_VIEWER_TRIANGLES => {
            confirmation(file.size, Some(count), "high_triangle_count")
        }
        MeshError::TriangleLimit(_) => IpcError::MeshTooLargeBlocked,
        MeshError::Unsupported => IpcError::UnsupportedViewerFormat,
        MeshError::Corrupt => IpcError::CorruptMeshOrAsset,
    })?;
    drop(bytes);
    mesh.msh1_bytes().map_err(|_| IpcError::CorruptMeshOrAsset)
}

fn confirmation(size: u64, triangles: Option<u64>, reason: &str) -> IpcError {
    IpcError::ConfirmationRequired(
        json!({"sizeBytes": size, "triangleCount": triangles, "reason": reason}).to_string(),
    )
}

pub fn load_resident_image_bytes(
    db: &Database,
    id: i64,
    inspector: &impl EntryMetadataInspector,
) -> Result<Vec<u8>, IpcError> {
    let file = resident_asset(db, id)?;
    let root = db.local_source_root(file.source_id)?;
    let (bytes, format) = if matches!(file.ext.as_str(), "3mf" | "lys") {
        let png = crate::thumbs::extractors::extract_viewer_png(&root, &file, inspector)?
            .ok_or(IpcError::UnsupportedViewerFormat)?;
        if png.len() as u64 > MAX_IMAGE_BYTES {
            return Err(IpcError::MeshTooLargeBlocked);
        }
        (png, ImageFormat::Png)
    } else {
        let format = ImageFormat::from_extension(&file.ext)
            .filter(|format| {
                matches!(
                    format,
                    ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
                )
            })
            .ok_or(IpcError::UnsupportedViewerFormat)?;
        if file.size > MAX_IMAGE_BYTES {
            return Err(IpcError::MeshTooLargeBlocked);
        }
        (file.read(&root, inspector, MAX_IMAGE_BYTES)?, format)
    };
    let (w, h) = ImageReader::with_format(Cursor::new(&bytes), format)
        .into_dimensions()
        .map_err(|_| IpcError::CorruptMeshOrAsset)?;
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    Ok(bytes)
}
