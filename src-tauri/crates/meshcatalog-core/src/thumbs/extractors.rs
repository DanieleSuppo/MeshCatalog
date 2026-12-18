use std::{
    io::{BufReader, Cursor, Read, Seek},
    path::Path,
    sync::LazyLock,
};

use base64::{engine::general_purpose::STANDARD, read::DecoderReader};
use image::{ImageFormat, ImageReader, Limits};
use regex::Regex;
use tokio_util::sync::CancellationToken;
use zip::ZipArchive;

use super::{lookup_cached_image, store_rgba, CachedImage};
use crate::{
    db::{
        assets::{read_bounded, read_bounded_with_progress, CatalogAsset},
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
    cancel: &CancellationToken,
) -> Result<Option<Vec<u8>>, IpcError> {
    match asset.ext.as_str() {
        "3mf" if asset.storage != "zip_entry" => viewer_plate(
            BufReader::new(asset.open_container(root, inspector)?),
            cancel,
        ),
        "3mf" | "lys" => {
            let bytes = asset.read_with_progress(root, inspector, u64::MAX, cancel, |_| {})?;
            if asset.ext == "3mf" {
                viewer_plate(Cursor::new(bytes), cancel)
            } else {
                viewer_lychee_preview(&bytes, cancel)
            }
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

#[test]
fn cancelled_preview_without_match_is_not_reported_as_missing() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    for bytes in [&b"nothing here"[..], &b"\xffPNG?"[..]] {
        assert!(matches!(
            viewer_lychee_preview(bytes, &cancel),
            Err(IpcError::InternalError)
        ));
    }
}

#[test]
fn cancellation_during_zip_open_wins_over_missing_plate() {
    use std::io::{self, SeekFrom, Write};
    struct CancelOnRead<'a>(Cursor<Vec<u8>>, &'a CancellationToken);
    impl Read for CancelOnRead<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            self.1.cancel();
            self.0.read(out)
        }
    }
    impl Seek for CancelOnRead<'_> {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.0.seek(pos)
        }
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("other.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"other").unwrap();
    let archive = zip.finish().unwrap();
    let cancel = CancellationToken::new();
    assert!(matches!(
        viewer_plate(CancelOnRead(archive, &cancel), &cancel),
        Err(IpcError::InternalError)
    ));
}

#[test]
fn lychee_viewer_preserves_background_preview_matching() {
    let cancel = CancellationToken::new();
    for bytes in [
        &br#"{"preview":"?", "preview":"QUJD"}"#[..],
        br#"{"preview": "data:image/png;base64,%%", "preview":"QQ=="}"#,
        br#"{"preview": "QUJD"}"#,
        br#"{"preview": "QUJ"}"#,
        b"\"preview\":\"QUJD\"\xff",
    ] {
        assert_eq!(
            viewer_lychee_preview(bytes, &cancel).ok(),
            lychee_preview(bytes).ok()
        );
    }
}

#[test]
fn lychee_viewer_finds_split_utf8_keys_values_and_png_signatures() {
    let cancel = CancellationToken::new();
    for boundary in [64 * 1024, 128 * 1024] {
        let mut json = "x".repeat(boundary - 1);
        json.push_str("é "); // UTF-8 scalar straddles the boundary.
        json.extend(std::iter::repeat_n('x', boundary - 5));
        json.push_str("\"preview\""); // Key straddles the next boundary.
        json.extend(std::iter::repeat_n('\u{2003}', boundary));
        json.push_str(": \"data:image/png;base64,");
        json.extend(std::iter::repeat_n('A', boundary));
        json.push('"');
        assert_eq!(
            viewer_lychee_preview(json.as_bytes(), &cancel).unwrap(),
            Some(vec![0; boundary / 4 * 3])
        );

        let png = b"\x89PNG\r\n\x1a\n\0\0\0\0IEND\0\0\0\0";
        let mut raw = vec![0; boundary - 3];
        raw.extend(png);
        assert_eq!(
            viewer_lychee_preview(&raw, &cancel).unwrap().as_deref(),
            Some(png.as_slice())
        );
    }
}

pub(crate) fn plate(reader: impl Read + Seek) -> Result<Option<(Vec<u8>, bool)>, IpcError> {
    plate_with_limit(reader, IMAGE_LIMIT, None)
}

pub(crate) fn viewer_plate(
    reader: impl Read + Seek,
    cancel: &CancellationToken,
) -> Result<Option<Vec<u8>>, IpcError> {
    Ok(plate_with_limit(reader, u64::MAX, Some(cancel))?.map(|(bytes, _)| bytes))
}

fn plate_with_limit(
    reader: impl Read + Seek,
    limit: u64,
    cancel: Option<&CancellationToken>,
) -> Result<Option<(Vec<u8>, bool)>, IpcError> {
    let mut zip = open_preview_zip(reader, cancel)?.map_err(corrupt)?;
    let mut choice = None;
    for name in zip.file_names() {
        check_preview_cancel(cancel)?;
        let Ok(name) = name else { continue };
        if let Some(rank) = preview_rank(&name) {
            let candidate = (rank, name);
            if choice.as_ref().is_none_or(|current| &candidate < current) {
                choice = Some(candidate);
            }
        }
    }
    check_preview_cancel(cancel)?;
    let Some((rank, name)) = choice.map(|(rank, name)| (rank, name.into_owned())) else {
        return Ok(None);
    };
    let entry = zip.by_name(&name).map_err(corrupt)?;
    let size = entry.size();
    Ok(Some((
        read_bounded_with_progress(entry, size, limit, cancel, |_| {})?,
        rank == PreviewRank::FirstPlate,
    )))
}

pub(crate) fn lychee_preview(bytes: &[u8]) -> Result<Option<Vec<u8>>, IpcError> {
    lychee_preview_with_limit(bytes, LYCHEE_LIMIT, None)
}

pub(crate) fn viewer_lychee_preview(
    bytes: &[u8],
    cancel: &CancellationToken,
) -> Result<Option<Vec<u8>>, IpcError> {
    lychee_preview_with_limit(bytes, u64::MAX, Some(cancel))
}

fn lychee_preview_with_limit(
    bytes: &[u8],
    limit: u64,
    cancel: Option<&CancellationToken>,
) -> Result<Option<Vec<u8>>, IpcError> {
    if let Ok(mut zip) = open_preview_zip(Cursor::new(bytes), cancel)? {
        let mut name = None;
        for candidate in zip.file_names() {
            check_preview_cancel(cancel)?;
            let Ok(candidate) = candidate else { continue };
            if candidate.rsplit('/').next() == Some("preview.png")
                && name.as_ref().is_none_or(|current| &candidate < current)
            {
                name = Some(candidate);
            }
        }
        check_preview_cancel(cancel)?;
        if let Some(name) = name.map(|name| name.into_owned()) {
            let entry = zip.by_name(&name).map_err(corrupt)?;
            let size = entry.size();
            return read_bounded_with_progress(entry, size, limit, cancel, |_| {}).map(Some);
        }
    }
    static BASE64: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#""preview"\s*:\s*"(?:data:image/png;base64,)?([A-Za-z0-9+/=]+)""#).unwrap()
    });
    let data = if let Some(token) = cancel {
        cancellable_base64_preview(bytes, token)?
    } else {
        std::str::from_utf8(bytes).ok().and_then(|text| {
            BASE64
                .captures(text)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().as_bytes())
        })
    };
    if let Some(data) = data {
        if data.len() % 4 != 0 {
            return Err(IpcError::CorruptMeshOrAsset);
        }
        let pad = data
            .iter()
            .rev()
            .take(2)
            .take_while(|&&b| b == b'=')
            .count();
        let size = (data.len() / 4 * 3 - pad) as u64;
        return read_bounded_with_progress(
            DecoderReader::new(data, &STANDARD),
            size,
            limit,
            cancel,
            |_| {},
        )
        .map(Some);
    }
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
    let mut from = 0;
    for _ in 0..16 {
        let Some(start) = find_preview_signature(bytes, from, PNG, cancel)? else {
            break;
        };
        from = start + 1;
        let png = &bytes[start..];
        let mut offset = PNG.len();
        while let Some(header) = png.get(offset..).and_then(|tail| tail.get(..8)) {
            check_preview_cancel(cancel)?;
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
                return read_bounded_with_progress(&png[..end], end as u64, limit, cancel, |_| {})
                    .map(Some);
            }
            offset = end;
        }
    }
    check_preview_cancel(cancel)?;
    Ok(None)
}

const PREVIEW_SCAN_BLOCK: usize = 64 * 1024;

fn check_preview_cancel(cancel: Option<&CancellationToken>) -> Result<(), IpcError> {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err(IpcError::InternalError);
    }
    Ok(())
}

fn open_preview_zip<R: Read + Seek>(
    reader: R,
    cancel: Option<&CancellationToken>,
) -> Result<zip::result::ZipResult<ZipArchive<R>>, IpcError> {
    check_preview_cancel(cancel)?;
    let archive = ZipArchive::new(reader);
    check_preview_cancel(cancel)?;
    Ok(archive)
}

fn find_preview_signature(
    bytes: &[u8],
    from: usize,
    signature: &[u8],
    cancel: Option<&CancellationToken>,
) -> Result<Option<usize>, IpcError> {
    let Some(last) = bytes.len().checked_sub(signature.len()) else {
        return Ok(None);
    };
    for start in (from..=last).step_by(PREVIEW_SCAN_BLOCK) {
        check_preview_cancel(cancel)?;
        let count = PREVIEW_SCAN_BLOCK.min(last - start + 1);
        // Scan only this block's start positions, with enough lookahead for a split signature.
        let end = start + count + (signature.len() - 1);
        if let Some(index) = bytes[start..end]
            .windows(signature.len())
            .position(|candidate| candidate == signature)
        {
            return Ok(Some(start + index));
        }
    }
    Ok(None)
}

fn cancellable_base64_preview<'a>(
    bytes: &'a [u8],
    cancel: &CancellationToken,
) -> Result<Option<&'a [u8]>, IpcError> {
    // Validate the entire input, as the background regex does, without a whole-file UTF-8 pass.
    let mut rest = bytes;
    while !rest.is_empty() {
        check_preview_cancel(Some(cancel))?;
        let length = rest.len().min(PREVIEW_SCAN_BLOCK);
        let valid = match std::str::from_utf8(&rest[..length]) {
            Ok(_) => length,
            Err(err) if err.error_len().is_none() && length < rest.len() => err.valid_up_to(),
            Err(_) => return Ok(None),
        };
        rest = &rest[valid..];
    }
    const KEY: &[u8] = b"\"preview\"";
    const PREFIX: &[u8] = b"data:image/png;base64,";
    let mut from = 0;
    while let Some(start) = find_preview_signature(bytes, from, KEY, Some(cancel))? {
        from = start + 1;
        let value = skip_preview_whitespace(&bytes[start + KEY.len()..], cancel)?;
        let Some(value) = value.strip_prefix(b":") else {
            continue;
        };
        let value = skip_preview_whitespace(value, cancel)?;
        let Some(value) = value.strip_prefix(b"\"") else {
            continue;
        };
        let value = value.strip_prefix(PREFIX).unwrap_or(value);
        let mut length = 0;
        for block in value.chunks(PREVIEW_SCAN_BLOCK) {
            check_preview_cancel(Some(cancel))?;
            if let Some(end) = block
                .iter()
                .position(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')))
            {
                length += end;
                if length > 0 && value[length] == b'"' {
                    return Ok(Some(&value[..length]));
                }
                break;
            }
            length += block.len();
        }
    }
    Ok(None)
}

fn skip_preview_whitespace<'a>(
    mut bytes: &'a [u8],
    cancel: &CancellationToken,
) -> Result<&'a [u8], IpcError> {
    while !bytes.is_empty() {
        check_preview_cancel(Some(cancel))?;
        let length = bytes.len().min(PREVIEW_SCAN_BLOCK);
        // Input was validated; only a trailing partial scalar can fail here.
        let text = match std::str::from_utf8(&bytes[..length]) {
            Ok(text) => text,
            Err(error) => std::str::from_utf8(&bytes[..error.valid_up_to()]).map_err(corrupt)?,
        };
        if let Some((index, _)) = text.char_indices().find(|&(_, c)| !c.is_whitespace()) {
            return Ok(&bytes[index..]);
        }
        bytes = &bytes[text.len()..];
    }
    Ok(bytes)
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
