use std::io::Cursor;

use image::{codecs::webp::WebPDecoder, ColorType, ImageDecoder};

use crate::error::IpcError;

pub(crate) const VERSION: i64 = 1;
const SIDE: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Analysis {
    pub preferred_frame: Option<u8>,
    pub visual_quality: i64,
}

fn width(frame_count: u8) -> Result<usize, IpcError> {
    match frame_count {
        1 | 4 => Ok(usize::from(frame_count) * SIDE),
        _ => Err(IpcError::CorruptMeshOrAsset),
    }
}

pub fn analyze_webp(bytes: &[u8], frame_count: u8) -> Result<Analysis, IpcError> {
    let width = width(frame_count)?;
    if bytes.len() as u64 > super::MAX_WEBP_BYTES
        || !bytes.starts_with(b"RIFF")
        || bytes.get(8..16) != Some(b"WEBPVP8L")
        || bytes
            .get(4..8)
            .map(|size| u32::from_le_bytes(size.try_into().unwrap()) as usize)
            != bytes.len().checked_sub(8)
    {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    let decoder = WebPDecoder::new(Cursor::new(bytes)).map_err(|_| IpcError::CorruptMeshOrAsset)?;
    if decoder.has_animation() || decoder.dimensions() != (width as u32, SIDE as u32) {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    let channels = match decoder.color_type() {
        ColorType::Rgba8 => 4,
        ColorType::Rgb8 => 3,
        _ => return Err(IpcError::CorruptMeshOrAsset),
    };
    let mut pixels = vec![0; width * SIDE * channels];
    decoder
        .read_image(&mut pixels)
        .map_err(|_| IpcError::CorruptMeshOrAsset)?;
    Ok(analyze(&pixels, frame_count, width, channels))
}

pub fn analyze_rgba(pixels: &[u8], frame_count: u8) -> Result<Analysis, IpcError> {
    let width = width(frame_count)?;
    if pixels.len() != width * SIDE * 4 {
        return Err(IpcError::CorruptMeshOrAsset);
    }
    Ok(analyze(pixels, frame_count, width, 4))
}

fn distance(a: &[u8], b: &[u8]) -> u32 {
    a[..3]
        .iter()
        .zip(&b[..3])
        .map(|(x, y)| u32::from(x.abs_diff(*y)))
        .sum()
}

fn frame_quality(pixels: &[u8], width: usize, channels: usize, frame: usize) -> i64 {
    let pixel = |x: usize, y: usize| {
        let i = (y * width + frame * SIDE + x) * channels;
        &pixels[i..i + channels]
    };
    let corners = [
        pixel(0, 0),
        pixel(0, SIDE - 1),
        pixel(SIDE - 1, 0),
        pixel(SIDE - 1, SIDE - 1),
    ];
    let transparent = channels == 4 && corners.iter().filter(|p| p[3] < 32).count() >= 2;
    let background = corners
        .iter()
        .min_by_key(|p| corners.iter().map(|q| distance(p, q)).sum::<u32>())
        .unwrap();
    let mask: Vec<_> = (0..SIDE * SIDE)
        .map(|i| {
            let p = pixel(i % SIDE, i / SIDE);
            (channels != 4 || p[3] >= 32) && (transparent || distance(p, background) >= 48)
        })
        .collect();
    let mut bounds = [SIDE, SIDE, 0, 0];
    let (mut area, mut edges, mut clipping) = (0i64, 0i64, 0i64);
    for (i, &marked) in mask.iter().enumerate() {
        if !marked {
            continue;
        }
        let (x, y) = (i % SIDE, i / SIDE);
        let adjacent = [
            x.checked_sub(1).map(|_| i - 1),
            (x + 1 < SIDE).then_some(i + 1),
            y.checked_sub(1).map(|_| i - SIDE),
            (y + 1 < SIDE).then_some(i + SIDE),
        ];
        if adjacent.into_iter().flatten().filter(|&j| mask[j]).count() < 2 {
            continue;
        }
        area += 1;
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x);
        bounds[3] = bounds[3].max(y);
        if x < 2 || y < 2 || x >= SIDE - 2 || y >= SIDE - 2 {
            clipping += 1;
        }
        for j in adjacent.into_iter().flatten().filter(|&j| j > i && mask[j]) {
            if distance(pixel(x, y), pixel(j % SIDE, j / SIDE)) >= 48 {
                edges += 1;
            }
        }
    }
    if !(96..60_000).contains(&area) {
        return 0;
    }
    let w = (bounds[2] - bounds[0] + 1) as i64;
    let h = (bounds[3] - bounds[1] + 1) as i64;
    let margins = bounds[0]
        .min(bounds[1])
        .min(SIDE - 1 - bounds[2])
        .min(SIDE - 1 - bounds[3]) as i64;
    let edge_density = edges * 1_000 / area;
    // One quantized score across representations. Balance shape, separation
    // from the atlas edge and restrained internal detail, not raw pixel area.
    (250 + 3 * w.max(h)
        + w.min(h)
        + area.min(21_000) / 80
        + margins.min(24) * 4
        + edge_density.min(65) * 2
        - (edge_density - 200).max(0)
        - clipping * 5)
        .clamp(0, 1536)
}

fn analyze(pixels: &[u8], count: u8, width: usize, channels: usize) -> Analysis {
    let mut best = Analysis {
        preferred_frame: None,
        visual_quality: 0,
    };
    for frame in 0..count {
        let quality = frame_quality(pixels, width, channels, usize::from(frame));
        if quality > best.visual_quality {
            best.visual_quality = quality;
            best.preferred_frame = (count == 4).then_some(frame);
        }
    }
    best
}
