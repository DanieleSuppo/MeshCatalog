use image::{codecs::webp::WebPEncoder, ExtendedColorType};
use meshcatalog_core::thumbs::analysis::{analyze_rgba, analyze_webp};

fn sprite(frames: u8) -> Vec<u8> {
    [245, 245, 245, 255].repeat(usize::from(frames) * 256 * 256)
}

fn paint(
    pixels: &mut [u8],
    frame: usize,
    x: std::ops::Range<usize>,
    y: std::ops::Range<usize>,
    color: u8,
) {
    let width = pixels.len() / (256 * 4);
    for y in y {
        for x in x.clone() {
            let start = (y * width + frame * 256 + x) * 4;
            pixels[start..start + 4].copy_from_slice(&[color, 78, 104, 255]);
        }
    }
}

#[test]
fn prefers_profile_and_accepts_identical_lossless_pixels() {
    let mut pixels = sprite(4);
    paint(&mut pixels, 0, 104..152, 84..172, 48);
    paint(&mut pixels, 1, 43..213, 94..162, 48);
    let result = analyze_rgba(&pixels, 4).unwrap();
    assert_eq!(result.preferred_frame, Some(1));
    let mut encoded = Vec::new();
    WebPEncoder::new_lossless(&mut encoded)
        .encode(&pixels, 1024, 256, ExtendedColorType::Rgba8)
        .unwrap();
    assert_eq!(analyze_webp(&encoded, 4).unwrap(), result);
    assert!(analyze_webp(&encoded, 1).is_err());
    assert!(analyze_webp(&encoded[..24], 4).is_err());
}

#[test]
fn rejects_clipped_and_noisy_views_and_breaks_ties_by_index() {
    let mut pixels = sprite(4);
    paint(&mut pixels, 0, 0..230, 40..210, 48);
    for frame in [1, 2] {
        paint(&mut pixels, frame, 45..211, 90..166, 48);
        paint(&mut pixels, frame, 90..93, 94..162, 120);
    }
    for i in (0..256).step_by(9) {
        paint(&mut pixels, 3, i..i + 1, i..i + 1, 48);
    }
    assert_eq!(analyze_rgba(&pixels, 4).unwrap().preferred_frame, Some(1));
    assert_eq!(analyze_rgba(&sprite(4), 4).unwrap().preferred_frame, None);
}

#[test]
fn never_chooses_a_single_frame_and_uses_new_sprite_contents() {
    let mut single = sprite(1);
    paint(&mut single, 0, 45..211, 90..166, 48);
    assert_eq!(analyze_rgba(&single, 1).unwrap().preferred_frame, None);
    assert!(analyze_rgba(&single, 1).unwrap().visual_quality > 0);
    assert!(analyze_rgba(&single, 4).is_err());
    let mut replacement = sprite(4);
    paint(&mut replacement, 0, 104..152, 84..172, 48);
    paint(&mut replacement, 3, 43..213, 94..162, 48);
    assert_eq!(
        analyze_rgba(&replacement, 4).unwrap().preferred_frame,
        Some(3)
    );
}
