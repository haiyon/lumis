use image::{DynamicImage, RgbaImage};
use tempfile::TempDir;

use super::fixtures::{
    sample_options, write_sample_grayscale_png, write_sample_jpeg,
    write_sample_jpeg_with_exif_and_orientation, write_sample_png,
};
use crate::api::{CompressionOptions, ImageFormat, LumisError, Optimizer};
use crate::metrics::compute_quality_metrics_from_images;
use crate::pipeline::should_keep_original;

#[test]
fn test_optimizer_init() {
    let _ = Optimizer::new();
}

#[test]
fn test_identical_images_report_perfect_quality_metrics() {
    let image =
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(8, 8, image::Rgba([32, 64, 128, 255])));
    let (ssim, psnr) = compute_quality_metrics_from_images(&image, &image);

    assert_eq!(ssim, Some(1.0));
    assert!(psnr.unwrap().is_infinite());
}

#[test]
fn test_dimension_mismatch_skips_quality_metrics() {
    let lhs =
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(8, 8, image::Rgba([32, 64, 128, 255])));
    let rhs =
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, image::Rgba([32, 64, 128, 255])));
    let (ssim, psnr) = compute_quality_metrics_from_images(&lhs, &rhs);

    assert!(ssim.is_none());
    assert!(psnr.is_none());
}

#[test]
fn test_analyze_png() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("sample.png");
    write_sample_png(&input, 16, 16);

    let metadata = Optimizer::new()
        .analyze(input.display().to_string())
        .unwrap();

    assert_eq!(metadata.detected_format, ImageFormat::Png);
    assert_eq!(metadata.width, 16);
    assert_eq!(metadata.height, 16);
    assert!(metadata.has_alpha);
}

#[test]
fn test_compress_png_to_jpeg() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("sample.png");
    let output = temp_dir.path().join("sample.jpg");
    write_sample_png(&input, 16, 16);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            sample_options(Some(ImageFormat::Jpeg)),
        )
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::Jpeg);
    assert!(output.exists());
    assert!(result.optimized_size > 0);
    assert_eq!(result.width, 16);
    assert_eq!(result.height, 16);
    assert!(result.ssim.is_some());
    assert!(result.psnr.is_some());
}

#[test]
fn test_quality_validation() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("sample.png");
    let output = temp_dir.path().join("sample.webp");
    write_sample_png(&input, 16, 16);

    let error = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                quality: 0,
                ..sample_options(Some(ImageFormat::WebP))
            },
        )
        .unwrap_err();

    assert!(matches!(error, LumisError::InvalidInput(_)));
}

#[test]
fn test_resize_respects_max_dimension() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("large.png");
    let output = temp_dir.path().join("large.avif");
    write_sample_png(&input, 32, 16);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                format: Some(ImageFormat::Avif),
                max_dimension: Some(12),
                ..sample_options(Some(ImageFormat::Avif))
            },
        )
        .unwrap();

    assert_eq!(result.width, 12);
    assert_eq!(result.height, 6);
    assert!(output.exists());
}

#[test]
fn test_resize_bypasses_keep_original_protection() {
    assert!(!should_keep_original(
        100,
        140,
        ImageFormat::Png,
        ImageFormat::Png,
        (3000, 2000),
        (2000, 1333),
        true,
    ));
}

#[test]
fn test_compress_infers_output_format_from_target_path() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("sample.jpg");
    let output = temp_dir.path().join("sample.webp");
    write_sample_jpeg(&input, 24, 24);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            sample_options(None),
        )
        .unwrap();

    let analyzed = Optimizer::new()
        .analyze(output.display().to_string())
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::WebP);
    assert_eq!(analyzed.detected_format, ImageFormat::WebP);
    assert!(result.ssim.is_some());
    assert!(result.psnr.is_some());
}

#[test]
fn test_compress_to_avif_is_analyzable_and_reports_metrics() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("sample.jpg");
    let output = temp_dir.path().join("sample.avif");
    write_sample_jpeg(&input, 24, 24);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            sample_options(Some(ImageFormat::Avif)),
        )
        .unwrap();

    let analyzed = Optimizer::new()
        .analyze(output.display().to_string())
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::Avif);
    assert_eq!(analyzed.detected_format, ImageFormat::Avif);
    assert!(result.ssim.is_some());
    assert!(result.psnr.is_some());
}

#[test]
fn test_grayscale_png_compresses_to_webp_without_error() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("gray.png");
    let output = temp_dir.path().join("gray.webp");
    write_sample_grayscale_png(&input, 16, 16);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                prefer_smaller_output: false,
                ..sample_options(Some(ImageFormat::WebP))
            },
        )
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::WebP);
    assert_eq!(result.width, 16);
    assert_eq!(result.height, 16);
}

#[test]
fn test_exif_orientation_rotates_pixels_and_resets_tag_across_outputs() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("rotated.jpg");
    let output_webp = temp_dir.path().join("normalized.webp");
    write_sample_jpeg_with_exif_and_orientation(&input, 20, 12, 6);

    let analyzed = Optimizer::new()
        .analyze(input.display().to_string())
        .unwrap();
    assert_eq!(analyzed.width, 12);
    assert_eq!(analyzed.height, 20);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output_webp.display().to_string(),
            CompressionOptions {
                prefer_smaller_output: false,
                ..sample_options(Some(ImageFormat::WebP))
            },
        )
        .unwrap();

    assert_eq!(result.width, 12);
    assert_eq!(result.height, 20);

    let output_analyzed = Optimizer::new()
        .analyze(output_webp.display().to_string())
        .unwrap();
    assert_eq!(output_analyzed.width, 12);
    assert_eq!(output_analyzed.height, 20);

    use img_parts::ImageEXIF;
    let webp_bytes = std::fs::read(&output_webp).unwrap();
    let webp = img_parts::webp::WebP::from_bytes(img_parts::Bytes::from(webp_bytes)).unwrap();
    if let Some(exif) = webp.exif() {
        assert!(matches!(
            image::metadata::Orientation::from_exif_chunk(&exif),
            None | Some(image::metadata::Orientation::NoTransforms)
        ));
    }
}

#[test]
fn test_worker_thread_pool_is_bounded_and_initializes_safely() {
    let workers = crate::default_worker_threads();
    assert!((1..=6).contains(&workers));
    crate::init_worker_pool_once();
}

#[test]
fn test_compute_metrics_false_skips_ssim_and_psnr() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("sample.png");
    let output = temp_dir.path().join("sample.jpg");
    write_sample_png(&input, 24, 24);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                compute_metrics: false,
                ..sample_options(Some(ImageFormat::Jpeg))
            },
        )
        .unwrap();

    assert!(result.ssim.is_none());
    assert!(result.psnr.is_none());
    assert!(output.exists());
}

#[test]
fn test_effort_tiered_resize_filters_produce_exact_dimensions() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("wide.png");
    write_sample_png(&input, 48, 24);

    for effort in [
        crate::api::CompressionEffort::Fast,
        crate::api::CompressionEffort::Balanced,
        crate::api::CompressionEffort::Best,
    ] {
        let output = temp_dir.path().join(format!("out-{effort:?}.webp"));
        let result = Optimizer::new()
            .compress(
                input.display().to_string(),
                output.display().to_string(),
                CompressionOptions {
                    effort,
                    max_dimension: Some(16),
                    compute_metrics: false,
                    ..sample_options(Some(ImageFormat::WebP))
                },
            )
            .unwrap();

        assert_eq!(result.width, 16);
        assert_eq!(result.height, 8);
        assert!(output.exists());
    }
}

#[test]
fn test_webp_config_maps_effort_and_quality_tiers() {
    use crate::api::CompressionEffort;
    use crate::codecs::webp::build_webp_config;

    let fast_lossy = build_webp_config(75, CompressionEffort::Fast).unwrap();
    assert_eq!(fast_lossy.lossless, 0);
    assert_eq!(fast_lossy.method, 2);
    assert_eq!(fast_lossy.alpha_compression, 1);
    assert_eq!(fast_lossy.alpha_filtering, 0);
    assert_eq!(fast_lossy.alpha_quality, 75);
    assert_eq!(fast_lossy.exact, 0);
    assert_eq!(fast_lossy.use_sharp_yuv, 0);

    let balanced_default = build_webp_config(82, CompressionEffort::Balanced).unwrap();
    assert_eq!(balanced_default.lossless, 0);
    assert_eq!(balanced_default.method, 4);
    assert_eq!(balanced_default.alpha_filtering, 1);
    assert_eq!(balanced_default.alpha_quality, 82);
    assert_eq!(balanced_default.exact, 0);
    assert_eq!(balanced_default.use_sharp_yuv, 1);

    let best_high_lossy = build_webp_config(95, CompressionEffort::Best).unwrap();
    assert_eq!(best_high_lossy.lossless, 0);
    assert_eq!(best_high_lossy.method, 6);
    assert_eq!(best_high_lossy.alpha_quality, 100);
    assert_eq!(best_high_lossy.exact, 0);
    assert_eq!(best_high_lossy.use_sharp_yuv, 1);

    let lossless = build_webp_config(100, CompressionEffort::Best).unwrap();
    assert_eq!(lossless.lossless, 1);
    assert_eq!(lossless.method, 6);
    assert_eq!(lossless.alpha_compression, 1);
    assert_eq!(lossless.alpha_filtering, 1);
    assert_eq!(lossless.alpha_quality, 100);
    assert_eq!(lossless.exact, 1);
    assert_eq!(lossless.use_sharp_yuv, 0);
}

#[test]
fn test_webp_lossless_quality_100_preserves_transparent_rgb_and_alpha() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("sprite.png");
    let output = temp_dir.path().join("sprite.webp");

    let mut img = RgbaImage::new(8, 8);
    for y in 0..8 {
        for x in 0..8 {
            let pixel = if (x + y) % 2 == 0 {
                // Hidden RGB under fully transparent alpha must survive lossless exact=1.
                image::Rgba([200, 100, 50, 0])
            } else {
                image::Rgba([20, 140, 240, 180])
            };
            img.put_pixel(x, y, pixel);
        }
    }
    DynamicImage::ImageRgba8(img.clone()).save(&input).unwrap();

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                quality: 100,
                effort: crate::api::CompressionEffort::Best,
                prefer_smaller_output: false,
                ..sample_options(Some(ImageFormat::WebP))
            },
        )
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::WebP);
    let decoded = image::open(&output).unwrap().to_rgba8();
    assert_eq!(decoded, img);
}

#[test]
fn test_webp_lossy_output_is_smaller_than_lossless_on_noisy_rgba() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("noisy.png");
    let out_lossy = temp_dir.path().join("noisy-75.webp");
    let out_lossless = temp_dir.path().join("noisy-100.webp");

    let mut img = RgbaImage::new(64, 64);
    let mut seed: u32 = 0x1234_5678;
    for p in img.pixels_mut() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let r = (seed >> 16) as u8;
        let g = (seed >> 8) as u8;
        let b = seed as u8;
        let a = if (r ^ g) & 1 == 0 { 0 } else { 200 };
        *p = image::Rgba([r, g, b, a]);
    }
    DynamicImage::ImageRgba8(img).save(&input).unwrap();

    let lossy = Optimizer::new()
        .compress(
            input.display().to_string(),
            out_lossy.display().to_string(),
            CompressionOptions {
                quality: 75,
                effort: crate::api::CompressionEffort::Balanced,
                prefer_smaller_output: false,
                compute_metrics: false,
                ..sample_options(Some(ImageFormat::WebP))
            },
        )
        .unwrap();

    let lossless = Optimizer::new()
        .compress(
            input.display().to_string(),
            out_lossless.display().to_string(),
            CompressionOptions {
                quality: 100,
                effort: crate::api::CompressionEffort::Best,
                prefer_smaller_output: false,
                compute_metrics: false,
                ..sample_options(Some(ImageFormat::WebP))
            },
        )
        .unwrap();

    assert!(
        lossy.optimized_size < lossless.optimized_size,
        "expected lossy ({}) < lossless ({})",
        lossy.optimized_size,
        lossless.optimized_size
    );
}

#[test]
fn test_avif_opaque_and_transparent_images_roundtrip() {
    let temp_dir = TempDir::new().unwrap();
    let opaque_in = temp_dir.path().join("opaque.png");
    let opaque_out = temp_dir.path().join("opaque.avif");
    let alpha_in = temp_dir.path().join("alpha.png");
    let alpha_out = temp_dir.path().join("alpha.avif");

    let rgb = image::RgbImage::from_fn(24, 24, |x, y| {
        image::Rgb([(x * 10) as u8, (y * 10) as u8, ((x + y) * 5) as u8])
    });
    DynamicImage::ImageRgb8(rgb).save(&opaque_in).unwrap();

    let rgba = RgbaImage::from_fn(24, 24, |x, y| {
        let a = if x < 12 { 0 } else { 200 };
        image::Rgba([(x * 10) as u8, (y * 10) as u8, 128, a])
    });
    DynamicImage::ImageRgba8(rgba).save(&alpha_in).unwrap();

    for (input, output, quality) in [(&opaque_in, &opaque_out, 80), (&alpha_in, &alpha_out, 96)] {
        let result = Optimizer::new()
            .compress(
                input.display().to_string(),
                output.display().to_string(),
                CompressionOptions {
                    quality,
                    effort: crate::api::CompressionEffort::Fast,
                    prefer_smaller_output: false,
                    compute_metrics: false,
                    ..sample_options(Some(ImageFormat::Avif))
                },
            )
            .unwrap();

        assert_eq!(result.output_format, ImageFormat::Avif);
        assert_eq!(result.width, 24);
        assert_eq!(result.height, 24);
        assert!(result.optimized_size > 0);
    }
}

#[test]
fn test_jpeg_high_quality_encodes_with_444_chroma_subsampling() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("edges.png");
    let out_high = temp_dir.path().join("edges-96.jpg");

    let rgb = image::RgbImage::from_fn(32, 32, |x, _y| {
        if x % 2 == 0 {
            image::Rgb([255, 0, 0])
        } else {
            image::Rgb([0, 255, 255])
        }
    });
    DynamicImage::ImageRgb8(rgb).save(&input).unwrap();

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            out_high.display().to_string(),
            CompressionOptions {
                quality: 96,
                effort: crate::api::CompressionEffort::Balanced,
                prefer_smaller_output: false,
                compute_metrics: true,
                ..sample_options(Some(ImageFormat::Jpeg))
            },
        )
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::Jpeg);
    assert!(result.ssim.unwrap_or(0.0) > 0.95);
}

#[test]
fn test_lossy_png_quality_100_bypasses_quantization() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("gradient.png");
    let output = temp_dir.path().join("gradient-q100.png");

    // 32x32 = 1024 unique RGB colors; quantization to 256 colors would alter pixels.
    let rgb = image::RgbImage::from_fn(32, 32, |x, y| {
        image::Rgb([(x * 8) as u8, (y * 8) as u8, ((x * 7 + y * 5) % 256) as u8])
    });
    DynamicImage::ImageRgb8(rgb.clone()).save(&input).unwrap();

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                quality: 100,
                lossy_png: true,
                effort: crate::api::CompressionEffort::Fast,
                prefer_smaller_output: false,
                compute_metrics: false,
                ..sample_options(Some(ImageFormat::Png))
            },
        )
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::Png);
    let decoded = image::open(&output).unwrap().to_rgb8();
    assert_eq!(decoded, rgb);
}

#[test]
fn test_detect_gif_repeat_preserves_loop_modes() {
    use crate::codecs::gif::detect_gif_repeat;
    use image::codecs::gif::Repeat;

    assert!(detect_gif_repeat(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").is_none());

    let mut infinite = b"GIF89a".to_vec();
    infinite.extend_from_slice(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00");
    assert!(matches!(
        detect_gif_repeat(&infinite),
        Some(Repeat::Infinite)
    ));

    let mut finite = b"GIF89a".to_vec();
    finite.extend_from_slice(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\x03\x00\x00");
    assert!(matches!(
        detect_gif_repeat(&finite),
        Some(Repeat::Finite(3))
    ));

    let mut animexts = b"GIF89a".to_vec();
    animexts.extend_from_slice(b"\x21\xff\x0bANIMEXTS1.0\x03\x01\x05\x00\x00");
    assert!(matches!(
        detect_gif_repeat(&animexts),
        Some(Repeat::Finite(5))
    ));
}
