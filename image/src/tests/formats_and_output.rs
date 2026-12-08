use std::fs;
use std::path::Path;

use tempfile::TempDir;

use super::fixtures::{
    sample_options, write_avif_with_mismatched_sequence_header, write_minimal_apng,
    write_oversized_avif_header, write_sample_animated_gif, write_sample_animated_webp,
    write_sample_jpeg, write_sample_png, write_sample_static_gif, write_sample_static_webp,
};
use crate::api::{GlosoError, ImageFormat, Optimizer};
use crate::formats::{detect_format, resolve_target_format};
use crate::limits::MAX_IMAGE_WIDTH;
use crate::output::{replace_file, staged_output_path, StagedOutput};

#[test]
fn test_detect_gif() {
    let temp_dir = TempDir::new().unwrap();
    let gif_path = temp_dir.path().join("sample.gif");
    write_sample_animated_gif(&gif_path);

    assert_eq!(detect_format(&gif_path).unwrap(), ImageFormat::Gif);
}

#[test]
fn test_signature_detection_allows_mismatched_extension() {
    let temp_dir = TempDir::new().unwrap();
    let source = temp_dir.path().join("sample.png");
    let input = temp_dir.path().join("sample.notpng");
    write_sample_png(&source, 16, 16);
    fs::copy(source, &input).unwrap();

    let metadata = Optimizer::new()
        .analyze(input.display().to_string())
        .unwrap();

    assert_eq!(metadata.detected_format, ImageFormat::Png);
}

#[test]
fn test_signature_detection_takes_precedence_over_extension() {
    let temp_dir = TempDir::new().unwrap();
    let source = temp_dir.path().join("sample.jpg");
    let input = temp_dir.path().join("sample.png");
    write_sample_jpeg(&source, 16, 16);
    fs::copy(source, &input).unwrap();

    let metadata = Optimizer::new()
        .analyze(input.display().to_string())
        .unwrap();

    assert_eq!(metadata.detected_format, ImageFormat::Jpeg);
}

#[test]
fn test_staged_output_paths_are_reserved_and_unique() {
    let temp_dir = TempDir::new().unwrap();
    let output = temp_dir.path().join("output.png");
    let first = staged_output_path(&output).unwrap();
    let second = staged_output_path(&output).unwrap();

    assert_ne!(first, second);
    assert!(first.is_file());
    assert!(second.is_file());
}

#[test]
fn test_staged_output_raii_drop_cleans_up_temp_file() {
    let temp_dir = TempDir::new().unwrap();
    let output = temp_dir.path().join("output.png");
    let staged_path = {
        let staged = StagedOutput::reserve(&output).unwrap();
        let path = staged.path().to_path_buf();
        assert!(path.exists());
        path
    };

    assert!(!staged_path.exists());
}

#[test]
fn test_replace_file_overwrites_existing_output_without_predeleting_it() {
    let temp_dir = TempDir::new().unwrap();
    let output = temp_dir.path().join("output.png");
    let staged = staged_output_path(&output).unwrap();
    fs::write(&output, b"old").unwrap();
    fs::write(&staged, b"new").unwrap();

    replace_file(&staged, &output).unwrap();

    assert_eq!(fs::read(&output).unwrap(), b"new");
    assert!(!staged.exists());
}

#[test]
fn test_gif_output_format_is_supported() {
    assert_eq!(
        resolve_target_format(
            Some(ImageFormat::Gif),
            ImageFormat::Png,
            Path::new("output.gif"),
            false,
        )
        .unwrap(),
        ImageFormat::Gif
    );
    assert_eq!(
        resolve_target_format(None, ImageFormat::Gif, Path::new("output.png"), false).unwrap(),
        ImageFormat::Png
    );
    assert_eq!(
        resolve_target_format(None, ImageFormat::Gif, Path::new("output.gif"), true).unwrap(),
        ImageFormat::Gif
    );
}

#[test]
fn test_output_extension_overrides_detected_format_when_supported() {
    assert_eq!(
        resolve_target_format(None, ImageFormat::Jpeg, Path::new("output.webp"), false).unwrap(),
        ImageFormat::WebP
    );
    assert_eq!(
        resolve_target_format(None, ImageFormat::Png, Path::new("output.avif"), true).unwrap(),
        ImageFormat::Avif
    );
}

#[test]
fn test_rejects_animated_gif_input() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("sample.gif");
    let output = temp_dir.path().join("sample.png");
    write_sample_animated_gif(&input);

    let error = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            sample_options(Some(ImageFormat::Png)),
        )
        .unwrap_err();

    assert!(
        matches!(error, GlosoError::UnsupportedFormat(message) if message.contains("animated GIF"))
    );
    assert!(!output.exists());
}

#[test]
fn test_rejects_animated_png_apng_input() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("animated.png");
    let output = temp_dir.path().join("out.png");
    write_minimal_apng(&input, 12, 12);

    let error = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            sample_options(Some(ImageFormat::Png)),
        )
        .unwrap_err();

    assert!(matches!(error, GlosoError::UnsupportedFormat(message) if message.contains("APNG")));
    assert!(!output.exists());
}

#[test]
fn test_rejects_animated_webp_input() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("sample.webp");
    let output = temp_dir.path().join("sample.png");
    write_sample_animated_webp(&input);

    let error = Optimizer::new()
        .compress(
            input.display().to_string(),
            output.display().to_string(),
            sample_options(Some(ImageFormat::Png)),
        )
        .unwrap_err();

    assert!(
        matches!(error, GlosoError::UnsupportedFormat(message) if message.contains("animated WebP"))
    );
    assert!(!output.exists());
}

#[test]
fn test_rejects_oversized_avif_ispe_before_decode() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("oversized.avif");
    write_oversized_avif_header(&input, MAX_IMAGE_WIDTH + 1, 16);

    let error = Optimizer::new()
        .analyze(input.display().to_string())
        .unwrap_err();

    assert!(
        matches!(&error, GlosoError::InvalidInput(message) if message.contains("limit")),
        "unexpected error: {error:?}"
    );
}

#[test]
fn test_rejects_lying_ispe_when_av1_sequence_header_exceeds_limits() {
    let temp_dir = TempDir::new().unwrap();
    let lying = temp_dir.path().join("lying.avif");
    write_avif_with_mismatched_sequence_header(&lying, 16, 16, MAX_IMAGE_WIDTH + 1, 16, true);

    let error = Optimizer::new()
        .analyze(lying.display().to_string())
        .unwrap_err();

    assert!(
        matches!(&error, GlosoError::InvalidInput(message) if message.contains("limit")),
        "unexpected error: {error:?}"
    );

    let missing_ispe = temp_dir.path().join("missing-ispe.avif");
    write_avif_with_mismatched_sequence_header(&missing_ispe, 16, 16, 16, 16, false);

    let missing_err = Optimizer::new()
        .analyze(missing_ispe.display().to_string())
        .unwrap_err();

    assert!(matches!(missing_err, GlosoError::InvalidInput(_)));
}

#[test]
fn test_static_gif_and_webp_inputs_are_accepted() {
    let temp_dir = TempDir::new().unwrap();
    let gif = temp_dir.path().join("static.gif");
    let webp = temp_dir.path().join("static.webp");
    write_sample_static_gif(&gif);
    write_sample_static_webp(&webp);

    assert_eq!(
        Optimizer::new()
            .analyze(gif.display().to_string())
            .unwrap()
            .width,
        12
    );
    assert_eq!(
        Optimizer::new()
            .analyze(webp.display().to_string())
            .unwrap()
            .height,
        12
    );
}
