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
