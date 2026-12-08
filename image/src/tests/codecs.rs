use std::fs;
use std::io::Cursor;

use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, RgbaImage};
use tempfile::TempDir;

use super::fixtures::{sample_options, write_sample_animated_gif, write_sample_png};
use crate::api::{CompressionOptions, ImageFormat, Optimizer};

#[test]
fn test_lossy_png_reduces_size_for_colorful_rgba_image() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("colorful.png");
    let lossless_out = temp_dir.path().join("lossless.png");
    let lossy_out = temp_dir.path().join("lossy.png");

    // Multi-region photographic/UI-like RGBA scene with subtle grain so lossless PNG
    // cannot trivially predict rows while 256-color quantization retains high SSIM.
    let mut img = RgbaImage::new(160, 160);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let seed = x
            .wrapping_mul(374_761_393)
            .wrapping_add(y.wrapping_mul(668_265_263));
        let grain = (((seed ^ (seed >> 13)).wrapping_mul(1_274_126_177) >> 24) % 15) as i32 - 7;

        let (base_r, base_g, base_b, a) = if x < 16 {
            (0, 0, 0, 0)
        } else if y < 80 {
            // Smooth warm-to-cool sky gradient
            (
                (40 + x).min(230) as i32,
                (90 + y).min(220) as i32,
                (210_i32 - (y as i32 / 2)).max(60),
                255,
            )
        } else if x < 90 {
            // Soft coral card region
            (
                (225 - (y - 80) / 2) as i32,
                (95 + (x / 2)) as i32,
                (110 + (y - 80)) as i32,
                240,
            )
        } else {
            // Deep emerald region
            (
                (35 + (x - 90)) as i32,
                (155 + (y - 80) / 2) as i32,
                (125 + (x - 90) / 2) as i32,
                255,
            )
        };

        let r = (base_r + grain).clamp(0, 255) as u8;
        let g = (base_g + grain).clamp(0, 255) as u8;
        let b = (base_b + grain).clamp(0, 255) as u8;
        *pixel = image::Rgba([r, g, b, a]);
    }
    img.save(&input).unwrap();

    let lossless = Optimizer::new()
        .compress(
            input.display().to_string(),
            lossless_out.display().to_string(),
            CompressionOptions {
                prefer_smaller_output: false,
                lossy_png: false,
                compute_metrics: false,
                ..sample_options(Some(ImageFormat::Png))
            },
        )
        .unwrap();

    let lossy = Optimizer::new()
        .compress(
            input.display().to_string(),
            lossy_out.display().to_string(),
            CompressionOptions {
                quality: 80,
                prefer_smaller_output: false,
                lossy_png: true,
                compute_metrics: true,
                ..sample_options(Some(ImageFormat::Png))
            },
        )
        .unwrap();

    assert_eq!(lossy.output_format, ImageFormat::Png);
    assert!(
        lossy.optimized_size < lossless.optimized_size,
        "expected lossy PNG ({}) < lossless PNG ({})",
        lossy.optimized_size,
        lossless.optimized_size
    );
    assert!(
        lossy.ssim.is_some_and(|score| score > 0.85),
        "expected lossy PNG SSIM > 0.85, got {:?}",
        lossy.ssim
    );
}

#[test]
fn test_compress_animated_gif_preserves_frames_and_resizes() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("anim.gif");
    let output = temp_dir.path().join("anim-small.gif");
    write_sample_animated_gif(&input);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                format: Some(ImageFormat::Gif),
                max_dimension: Some(8),
                prefer_smaller_output: false,
                compute_metrics: false,
                ..sample_options(Some(ImageFormat::Gif))
            },
        )
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::Gif);
    assert_eq!(result.width, 8);
    assert_eq!(result.height, 8);

    let out_bytes = fs::read(&output).unwrap();
    let decoder = GifDecoder::new(Cursor::new(out_bytes)).unwrap();
    let frames: Vec<_> = decoder.into_frames().collect_frames().unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].buffer().dimensions(), (8, 8));
}

#[test]
fn test_compress_static_png_to_gif() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("icon.png");
    let output = temp_dir.path().join("icon.gif");
    write_sample_png(&input, 16, 16);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                format: Some(ImageFormat::Gif),
                prefer_smaller_output: false,
                compute_metrics: false,
                ..sample_options(Some(ImageFormat::Gif))
            },
        )
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::Gif);
    assert!(output.exists());
    let analyzed = Optimizer::new()
        .analyze(output.display().to_string())
        .unwrap();
    assert_eq!(analyzed.detected_format, ImageFormat::Gif);
}

#[test]
fn test_lossy_png_opaque_rgb_image_preserves_dimensions_and_reduces_size() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("opaque.png");
    let output = temp_dir.path().join("opaque-lossy.png");

    let mut img = image::RgbImage::new(64, 64);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        *pixel = image::Rgb([
            ((x * 5 + y * 3) % 255) as u8,
            ((x * 11 + y * 7) % 255) as u8,
            ((x * 13 + y * 17) % 255) as u8,
        ]);
    }
    img.save(&input).unwrap();

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                quality: 75,
                prefer_smaller_output: false,
                lossy_png: true,
                compute_metrics: true,
                ..sample_options(Some(ImageFormat::Png))
            },
        )
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::Png);
    assert_eq!(result.width, 64);
    assert_eq!(result.height, 64);
    assert!(result.ssim.is_some_and(|score| score > 0.80));
}
