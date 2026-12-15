use std::fs;
use std::io::Cursor;

use image::ImageDecoder;
use img_parts::{jpeg::Jpeg, png::Png, webp::WebP, Bytes, ImageEXIF, ImageICC};
use little_exif::{exif_tag::ExifTag, filetype::FileExtension, metadata::Metadata};
use tempfile::TempDir;

use super::fixtures::{
    sample_icc_profile, sample_options, write_sample_jpeg_with_exif_and_gps, write_sample_png,
    write_sample_png_with_icc, write_sample_png_with_icc_and_exif,
};
use crate::api::{CompressionOptions, ImageFormat, LumisError, Optimizer};
use crate::formats::validate_input_resources;
use crate::limits::{
    validate_image_dimensions, validate_max_dimension, validate_metadata_size, MAX_EXIF_BYTES,
    MAX_IMAGE_HEIGHT, MAX_IMAGE_WIDTH, MAX_INPUT_BYTES, MAX_JPEG_APP1_PAYLOAD_BYTES,
};
use crate::metadata::{encode_exif_for_target, prepare_exif_for_output};

#[test]
fn test_zero_max_dimension_is_invalid() {
    let error = validate_max_dimension(Some(0)).unwrap_err();
    assert!(matches!(error, LumisError::InvalidInput(_)));
}

#[test]
fn test_missing_input_path_is_invalid() {
    let temp_dir = TempDir::new().unwrap();
    let missing = temp_dir.path().join("missing.png");

    let error = Optimizer::new()
        .analyze(missing.display().to_string())
        .unwrap_err();

    assert!(matches!(error, LumisError::InvalidInput(_)));
}

#[test]
fn test_rejects_oversized_png_dimensions_before_decode() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("oversized.png");
    write_sample_png(&input, MAX_IMAGE_WIDTH + 1, 1);

    let error = Optimizer::new()
        .analyze(input.display().to_string())
        .unwrap_err();

    assert!(matches!(error, LumisError::InvalidInput(message) if message.contains("limit")));
}

#[test]
fn test_image_limit_boundaries() {
    // Tall scrolling captures (e.g., 2400x9548) and high-res photos should be accepted.
    assert!(validate_image_dimensions("test", 2_400, 9_548).is_ok());
    assert!(validate_image_dimensions("test", 16_000, 16_000).is_ok());
    let error = validate_image_dimensions("test", 16_001, 16_001).unwrap_err();
    assert!(matches!(error, LumisError::InvalidInput(message) if message.contains("pixel")));
    assert!(validate_image_dimensions("test", MAX_IMAGE_WIDTH, MAX_IMAGE_HEIGHT).is_err());
}

#[test]
fn test_input_file_byte_limit_boundary() {
    let temp_dir = TempDir::new().unwrap();
    let within_limit = temp_dir.path().join("within-limit.png");
    let over_limit = temp_dir.path().join("over-limit.png");
    fs::File::create(&within_limit)
        .unwrap()
        .set_len(MAX_INPUT_BYTES)
        .unwrap();
    fs::File::create(&over_limit)
        .unwrap()
        .set_len(MAX_INPUT_BYTES + 1)
        .unwrap();

    assert!(validate_input_resources(&within_limit, ImageFormat::Png).is_ok());
    assert!(matches!(
        validate_input_resources(&over_limit, ImageFormat::Png),
        Err(LumisError::InvalidInput(message)) if message.contains("byte limit")
    ));
}

#[test]
fn test_metadata_limit_boundary() {
    let at_limit = vec![0_u8; MAX_EXIF_BYTES];
    let over_limit = vec![0_u8; MAX_EXIF_BYTES + 1];

    assert!(validate_metadata_size("EXIF", Some(&at_limit), MAX_EXIF_BYTES).is_ok());
    assert!(matches!(
        validate_metadata_size("EXIF", Some(&over_limit), MAX_EXIF_BYTES),
        Err(LumisError::InvalidInput(message)) if message.contains("metadata")
    ));
}

#[test]
fn test_oversized_exif_is_rejected_before_jpeg_app1_write() {
    let oversized_exif = vec![0x42_u8; MAX_JPEG_APP1_PAYLOAD_BYTES];
    let error = encode_exif_for_target(Some(&oversized_exif), ImageFormat::Jpeg).unwrap_err();
    assert!(matches!(error, LumisError::InvalidInput(msg) if msg.contains("APP1")));
}

#[test]
fn test_strip_gps_fails_closed_on_malformed_exif() {
    let malformed_exif = vec![0xff, 0x00, 0x12, 0x34];
    let error = prepare_exif_for_output(
        b"not-a-valid-jpeg-with-exif",
        ImageFormat::Jpeg,
        Some(malformed_exif),
        false,
        true,
        image::metadata::Orientation::NoTransforms,
    )
    .unwrap_err();

    assert!(matches!(error, LumisError::Compression(msg) if msg.contains("GPS")));
}

#[test]
fn test_strip_exif_removes_metadata_from_jpeg_output() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("source.jpg");
    let output = temp_dir.path().join("stripped.jpg");
    write_sample_jpeg_with_exif_and_gps(&input);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                format: Some(ImageFormat::Jpeg),
                prefer_smaller_output: false,
                strip_exif: true,
                ..sample_options(Some(ImageFormat::Jpeg))
            },
        )
        .unwrap();

    let output_bytes = fs::read(&output).unwrap();
    let jpeg = Jpeg::from_bytes(Bytes::from(output_bytes)).unwrap();

    assert_eq!(result.output_format, ImageFormat::Jpeg);
    assert!(jpeg.exif().is_none());
}

#[test]
fn test_strip_gps_preserves_non_gps_exif_fields() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("source.jpg");
    let output = temp_dir.path().join("gps-stripped.jpg");
    write_sample_jpeg_with_exif_and_gps(&input);

    Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                format: Some(ImageFormat::Jpeg),
                prefer_smaller_output: false,
                strip_gps: true,
                ..sample_options(Some(ImageFormat::Jpeg))
            },
        )
        .unwrap();

    let output_bytes = fs::read(&output).unwrap();
    let metadata = Metadata::new_from_vec(&output_bytes, FileExtension::JPEG).unwrap();

    assert!(metadata
        .get_tag(&ExifTag::ImageDescription(String::new()))
        .next()
        .is_some());
    assert!(metadata
        .get_tag(&ExifTag::GPSLatitudeRef(String::new()))
        .next()
        .is_none());
    assert!(metadata
        .get_tag(&ExifTag::GPSLongitudeRef(String::new()))
        .next()
        .is_none());
}

#[test]
fn test_preserve_icc_embeds_profile_in_webp_output() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("source.png");
    let output = temp_dir.path().join("with-profile.webp");
    write_sample_png_with_icc(&input, 16, 16);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                format: Some(ImageFormat::WebP),
                preserve_icc: true,
                ..sample_options(Some(ImageFormat::WebP))
            },
        )
        .unwrap();

    let output_bytes = fs::read(&output).unwrap();
    let webp = WebP::from_bytes(Bytes::from(output_bytes)).unwrap();

    assert_eq!(result.output_format, ImageFormat::WebP);
    assert_eq!(
        webp.icc_profile().map(|profile| profile.to_vec()),
        Some(sample_icc_profile().to_vec())
    );
}

#[test]
fn test_preserve_icc_and_exif_embeds_both_in_avif_output() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("source.png");
    let output = temp_dir.path().join("with-metadata.avif");
    write_sample_png_with_icc_and_exif(&input, 16, 16);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                format: Some(ImageFormat::Avif),
                prefer_smaller_output: false,
                preserve_icc: true,
                ..sample_options(Some(ImageFormat::Avif))
            },
        )
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::Avif);

    let output_bytes = fs::read(&output).unwrap();
    let mut avif_decoder =
        image::codecs::avif::AvifDecoder::new(Cursor::new(&output_bytes)).unwrap();
    assert_eq!(
        avif_decoder.icc_profile().unwrap(),
        Some(sample_icc_profile().to_vec())
    );

    let parsed_exif = Metadata::new_from_vec(&output_bytes, FileExtension::HEIF).unwrap();
    assert!(parsed_exif
        .get_tag(&ExifTag::ImageDescription(String::new()))
        .next()
        .is_some());
}

#[test]
fn test_png_no_resize_drops_icc_when_preserve_icc_is_false() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("with-icc.png");
    let output = temp_dir.path().join("without-icc.png");
    write_sample_png_with_icc(&input, 16, 16);

    Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                format: Some(ImageFormat::Png),
                prefer_smaller_output: false,
                preserve_icc: false,
                ..sample_options(Some(ImageFormat::Png))
            },
        )
        .unwrap();

    let output_bytes = fs::read(&output).unwrap();
    let png = Png::from_bytes(Bytes::from(output_bytes)).unwrap();
    assert!(png.icc_profile().is_none());
}

#[test]
fn test_prefer_smaller_output_strips_icc_when_preserve_icc_is_false() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("small-q10-with-icc.jpg");
    let output = temp_dir.path().join("larger-q100-without-icc.jpg");

    let mut image = image::RgbImage::new(32, 32);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = image::Rgb([
            ((x * 37 + y * 13) % 256) as u8,
            ((x * 17 + y * 53) % 256) as u8,
            ((x * 29 + y * 41) % 256) as u8,
        ]);
    }
    let mut raw = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut raw, 10);
    encoder
        .encode(image.as_raw(), 32, 32, image::ExtendedColorType::Rgb8)
        .unwrap();
    let mut jpeg = Jpeg::from_bytes(Bytes::from(raw)).unwrap();
    jpeg.set_icc_profile(Some(Bytes::copy_from_slice(sample_icc_profile())));
    fs::write(&input, jpeg.encoder().bytes()).unwrap();

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                quality: 100,
                format: Some(ImageFormat::Jpeg),
                prefer_smaller_output: true,
                preserve_icc: false,
                ..sample_options(Some(ImageFormat::Jpeg))
            },
        )
        .unwrap();

    assert!(!result.skipped_because_larger);
    assert!(result.optimized_size > result.original_size);
    let output_bytes = fs::read(&output).unwrap();
    let out_jpeg = Jpeg::from_bytes(Bytes::from(output_bytes)).unwrap();
    assert!(out_jpeg.icc_profile().is_none());
}

#[cfg(unix)]
#[test]
fn test_compressed_output_permissions_are_private() {
    use std::os::unix::fs::PermissionsExt;

    use super::fixtures::write_sample_jpeg;

    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("source.jpg");
    let output = temp_dir.path().join("out.jpg");
    write_sample_jpeg(&input, 16, 16);

    Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                prefer_smaller_output: false,
                ..sample_options(Some(ImageFormat::Jpeg))
            },
        )
        .unwrap();

    let mode = fs::metadata(&output).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn test_png_fast_path_strips_icc_and_exif_when_metrics_disabled() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("with-meta.png");
    let output = temp_dir.path().join("clean.png");
    write_sample_png_with_icc_and_exif(&input, 16, 16);

    let result = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            CompressionOptions {
                format: Some(ImageFormat::Png),
                prefer_smaller_output: false,
                preserve_icc: false,
                strip_exif: true,
                compute_metrics: false,
                ..sample_options(Some(ImageFormat::Png))
            },
        )
        .unwrap();

    assert_eq!(result.output_format, ImageFormat::Png);
    assert!(result.ssim.is_none());
    assert!(result.psnr.is_none());

    let out_bytes = fs::read(&output).unwrap();
    let png = Png::from_bytes(Bytes::from(out_bytes)).unwrap();
    assert!(png.icc_profile().is_none());
    assert!(png.exif().is_none());
}
