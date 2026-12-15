use std::{
    io::{BufReader, Cursor, Read, Seek},
    path::Path,
    sync::LazyLock,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader, Limits};
use regex::Regex;
use zip::ZipArchive;

use super::{lookup_cached_image, store_rgba, CachedImage};
use crate::{
    db::{
        assets::{read_bounded, CatalogAsset},
        Database,
    },
    error::IpcError,
    scanner::attr_guard::{CheckedReadError, EntryMetadataInspector},
};

const MIB: u64 = 1024 * 1024;
pub(crate) const IMAGE_LIMIT: u64 = 50 * MIB;
pub(crate) const LYCHEE_LIMIT: u64 = 32 * MIB;

pub(crate) enum Preview {
    Thumbnail {
        image: CachedImage,
        origin: &'static str,
        rank: i64,
    },
    References(Vec<String>),
    Skipped,
    NotApplicable,
}

fn read_three_mf_plate(
    root: &Path,
    asset: &CatalogAsset,
    inspector: &impl EntryMetadataInspector,
) -> Result<Option<(Vec<u8>, bool)>, CheckedReadError> {
    if asset.storage == "zip_entry" {
        plate(Cursor::new(asset.read(root, inspector, 100 * MIB)?)).map_err(CheckedReadError::from)
    } else {
        plate(BufReader::new(asset.open_container(root, inspector)?))
            .map_err(CheckedReadError::from)
    }
}

pub(crate) fn extract_viewer_png(
    root: &Path,
    asset: &CatalogAsset,
    inspector: &impl EntryMetadataInspector,
) -> Result<Option<Vec<u8>>, IpcError> {
    match asset.ext.as_str() {
        "3mf" => Ok(read_three_mf_plate(root, asset, inspector)?.map(|(png, _)| png)),
        "lys" => {
            if asset.size > LYCHEE_LIMIT {
                return Err(IpcError::MeshTooLargeBlocked);
            }
            let bytes = asset.read(root, inspector, LYCHEE_LIMIT)?;
            lychee_preview(&bytes)
        }
        _ => Ok(None),
    }
}

pub(crate) fn extract_preview(
    db: &Database,
    cache: &Path,
    root: &Path,
    asset: &CatalogAsset,
    inspector: &impl EntryMetadataInspector,
) -> Result<Preview, CheckedReadError> {
    if asset.storage == "cloud_placeholder" {
        return Ok(Preview::NotApplicable);
    }
    let (origin, key, bytes, format, rank) = match asset.ext.as_str() {
        "jpg" | "jpeg" | "png" | "webp" => {
            if ignored_name(&asset.filename) || asset.size > IMAGE_LIMIT {
                return Ok(Preview::Skipped);
            }
            let format =
                ImageFormat::from_extension(&asset.ext).ok_or(IpcError::CorruptMeshOrAsset)?;
            (
                "creator_image",
                "img",
                asset.read(root, inspector, IMAGE_LIMIT)?,
                format,
                0,
            )
        }
        "3mf" => {
            if asset.storage == "zip_entry" && asset.size > 100 * MIB {
                return Ok(Preview::Skipped);
            }
            let Some((png, first)) = read_three_mf_plate(root, asset, inspector)? else {
                return Ok(Preview::NotApplicable);
            };
            let format = preview_format(&png)?;
            ("3mf_plate", "3mf_plate", png, format, i64::from(first))
        }
        "lys" => {
            if asset.size > LYCHEE_LIMIT {
                return Ok(Preview::Skipped);
            }
            let bytes = asset.read(root, inspector, LYCHEE_LIMIT)?;
            let Some(png) = lychee_preview(&bytes)? else {
                return Ok(Preview::NotApplicable);
            };
            ("lys_preview", "lys_preview", png, ImageFormat::Png, 0)
        }
        "lyt" => {
            if asset.size > LYCHEE_LIMIT {
                return Ok(Preview::Skipped);
            }
            let bytes = asset.read(root, inspector, LYCHEE_LIMIT)?;
            let content = lychee_layout(&bytes)?;
            let refs = layout_references(content.as_deref().unwrap_or(&bytes));
            return if refs.is_empty() {
                Ok(Preview::NotApplicable)
            } else {
                Ok(Preview::References(refs))
            };
        }
        _ => return Ok(Preview::NotApplicable),
    };

    cache_preview(db, cache, (origin, key), &bytes, format, rank).map_err(Into::into)
}

pub(crate) fn preview_format(bytes: &[u8]) -> Result<ImageFormat, IpcError> {
    let format = image::guess_format(bytes).map_err(corrupt)?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    Ok(format)
}

pub(crate) fn remote_thumbnail(
    db: &Database,
    cache: &Path,
    bytes: &[u8],
) -> Result<Preview, IpcError> {
    let format = preview_format(bytes)?;
    cache_preview(
        db,
        cache,
        ("dropbox_thumb", "dropbox_thumb"),
        bytes,
        format,
        0,
    )
}

pub(crate) fn remote_preview(
    db: &Database,
    cache: &Path,
    ext: &str,
    bytes: &[u8],
    first_plate: bool,
) -> Result<Preview, IpcError> {
    let lys;
    let (keys, bytes, format, rank) = match ext {
        "3mf" => (
            ("3mf_plate", "3mf_plate"),
            bytes,
            preview_format(bytes)?,
            i64::from(first_plate),
        ),
        "lys_png" => (("lys_preview", "lys_preview"), bytes, ImageFormat::Png, 0),
        "lys" => {
            let Some(png) = lychee_preview(bytes)? else {
                return Ok(Preview::NotApplicable);
            };
            lys = png;
            (
                ("lys_preview", "lys_preview"),
                lys.as_slice(),
                ImageFormat::Png,
                0,
            )
        }
        "lyt" => {
            let content = lychee_layout(bytes)?;
            let refs = layout_references(content.as_deref().unwrap_or(bytes));
            return if refs.is_empty() {
                Ok(Preview::NotApplicable)
            } else {
                Ok(Preview::References(refs))
            };
        }
        "jpg" | "jpeg" | "png" | "webp" => (
            ("creator_image", "img"),
            bytes,
            ImageFormat::from_extension(ext).ok_or(IpcError::CorruptMeshOrAsset)?,
            0,
        ),
        _ => return Ok(Preview::NotApplicable),
    };
    cache_preview(db, cache, keys, bytes, format, rank)
}

fn cache_preview(
    db: &Database,
    cache: &Path,
    (origin, key): (&'static str, &str),
    bytes: &[u8],
    format: ImageFormat,
    mut rank: i64,
) -> Result<Preview, IpcError> {
    if matches!(origin, "creator_image" | "dropbox_thumb") {
        let (w, h) = image_reader(bytes, format)
            .into_dimensions()
            .map_err(corrupt)?;
        if w < 48
            || h < 48
            || f64::from(w) / f64::from(h) > 4.5
            || f64::from(w) / f64::from(h) < 0.22
        {
            return Ok(Preview::Skipped);
        }
        rank = i64::from(w) * i64::from(h);
    }
    let key = format!("{key}:{}", blake3::hash(bytes).to_hex());
    let image = match lookup_cached_image(db, cache, &key)? {
        Some(image) => image,
        None => {
            let decoded = image_reader(bytes, format).decode().map_err(corrupt)?;
            let thumb = decoded
                .resize(256, 256, image::imageops::FilterType::Triangle)
                .into_rgba8();
            let mut square = image::RgbaImage::new(256, 256);
            image::imageops::overlay(
                &mut square,
                &thumb,
                ((256 - thumb.width()) / 2).into(),
                ((256 - thumb.height()) / 2).into(),
            );
            store_rgba(cache, key, square.as_raw(), 1)?
        }
    };
    Ok(Preview::Thumbnail {
        image,
        origin,
        rank,
    })
}

fn corrupt(_: impl std::fmt::Debug) -> IpcError {
    IpcError::CorruptMeshOrAsset
}

fn image_reader(bytes: &[u8], format: ImageFormat) -> ImageReader<Cursor<&[u8]>> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * MIB);
    reader.limits(limits);
    reader
}

pub(crate) fn ignored_name(filename: &str) -> bool {
    filename.split(|c: char| !c.is_alphanumeric()).any(|token| {
        [
            "logo",
            "banner",
            "icon",
            "watermark",
            "avatar",
            "qr",
            "patreon",
            "socials",
            "badge",
        ]
        .iter()
        .any(|bad| token.eq_ignore_ascii_case(bad))
    })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PreviewRank {
    FirstPlate,
    Plate(u32),
    Thumbnail(usize),
}

pub(crate) fn preview_rank(name: &str) -> Option<PreviewRank> {
    let name = name.trim_start_matches('/');
    const PREFIX: &str = "Metadata/plate_";
    if let Some(number) = name
        .split_at_checked(PREFIX.len())
        .filter(|(prefix, _)| prefix.eq_ignore_ascii_case(PREFIX))
        .and_then(|(_, suffix)| suffix.rsplit_once('.'))
        .filter(|(_, ext)| ext.eq_ignore_ascii_case("png"))
        .and_then(|(digits, _)| digits.parse::<u32>().ok())
    {
        return Some(if number == 1 {
            PreviewRank::FirstPlate
        } else {
            PreviewRank::Plate(number)
        });
    }
    [
        "Auxiliaries/.thumbnails/thumbnail_3mf.png",
        "Metadata/thumbnail.png",
        "Metadata/thumbnail.jpg",
        "Metadata/thumbnail.jpeg",
        "Thumbnails/thumbnail.png",
        "3D/Metadata/thumbnail.png",
        "Auxiliaries/.thumbnails/thumbnail_middle.png",
    ]
    .iter()
    .position(|path| name.eq_ignore_ascii_case(path))
    .map(PreviewRank::Thumbnail)
}

#[test]
fn three_mf_preview_order_is_numeric_then_vendor_priority() {
    let names = [
        "/METADATA/Plate_1.PNG",
        "Metadata/plate_2.png",
        "Metadata/plate_10.png",
        "/Auxiliaries/.thumbnails/thumbnail_3mf.png",
        "Metadata/thumbnail.png",
        "Metadata/thumbnail.jpg",
        "Metadata/thumbnail.jpeg",
        "Thumbnails/thumbnail.png",
        "3D/Metadata/thumbnail.png",
        "Auxiliaries/.thumbnails/thumbnail_middle.png",
    ];
    let ranks = names.map(|name| preview_rank(name).unwrap());
    assert!(ranks.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(preview_rank("Metadata/../thumbnail.png").is_none());
}

pub(crate) fn plate(reader: impl Read + Seek) -> Result<Option<(Vec<u8>, bool)>, IpcError> {
    let mut zip = ZipArchive::new(reader).map_err(corrupt)?;
    let choice = zip
        .file_names()
        .filter_map(Result::ok)
        .filter_map(|name| Some((preview_rank(&name)?, name.into_owned())))
        .min();
    let Some((rank, name)) = choice else {
        return Ok(None);
    };
    let entry = zip.by_name(&name).map_err(corrupt)?;
    let size = entry.size();
    Ok(Some((
        read_bounded(entry, size, IMAGE_LIMIT)?,
        rank == PreviewRank::FirstPlate,
    )))
}

pub(crate) fn lychee_preview(bytes: &[u8]) -> Result<Option<Vec<u8>>, IpcError> {
    if let Ok(mut zip) = ZipArchive::new(Cursor::new(bytes)) {
        let name = zip
            .file_names()
            .filter_map(Result::ok)
            .filter(|name| name.rsplit('/').next() == Some("preview.png"))
            .map(|name| name.into_owned())
            .min();
        if let Some(name) = name {
            let entry = zip.by_name(&name).map_err(corrupt)?;
            let size = entry.size();
            return read_bounded(entry, size, LYCHEE_LIMIT).map(Some);
        }
    }
    static BASE64: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#""preview"\s*:\s*"(?:data:image/png;base64,)?([A-Za-z0-9+/=]+)""#).unwrap()
    });
    if let Ok(text) = std::str::from_utf8(bytes) {
        if let Some(preview) = BASE64.captures(text).and_then(|c| c.get(1)) {
            return STANDARD.decode(preview.as_str()).map(Some).map_err(corrupt);
        }
    }
    for start in bytes
        .windows(8)
        .enumerate()
        .filter_map(|(start, signature)| (signature == b"\x89PNG\r\n\x1a\n").then_some(start))
        .take(16)
    {
        let png = &bytes[start..];
        let mut offset = 8;
        while let Some(header) = png.get(offset..offset + 8) {
            let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
            let Some(end) = offset
                .checked_add(12)
                .and_then(|offset| offset.checked_add(size))
            else {
                break;
            };
            if end > png.len() {
                break;
            }
            if &header[4..8] == b"IEND" && size == 0 {
                return Ok(Some(png[..end].to_vec()));
            }
            offset = end;
        }
    }
    Ok(None)
}

fn lychee_layout(bytes: &[u8]) -> Result<Option<Vec<u8>>, IpcError> {
    let Ok(mut zip) = ZipArchive::new(Cursor::new(bytes)) else {
        return Ok(None);
    };
    let name = zip
        .file_names()
        .filter_map(Result::ok)
        .filter(|name| {
            [".json", ".lyt", ".txt"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        })
        .map(|name| name.into_owned())
        .min();
    let Some(name) = name else {
        return Ok(None);
    };
    let entry = zip.by_name(&name).map_err(corrupt)?;
    let size = entry.size();
    read_bounded(entry, size, LYCHEE_LIMIT).map(Some)
}

fn layout_references(bytes: &[u8]) -> Vec<String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    static PATHS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""(?:[^"\\]|\\.)*"|[^\s,;={}\[\]"<>]+"#).unwrap());
    PATHS
        .find_iter(text)
        .filter_map(|m| {
            let raw = m.as_str();
            let path = if raw.starts_with('"') {
                serde_json::from_str::<String>(raw).ok()?
            } else {
                raw.to_owned()
            };
            let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
            (path.len() <= 4096 && matches!(ext.as_str(), "stl" | "obj" | "3mf")).then_some(path)
        })
        .take(10_000)
        .collect()
}
