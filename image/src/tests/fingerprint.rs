use std::fs;

use tempfile::TempDir;

use super::fixtures::{sample_options, write_sample_png};
use crate::api::{CompressionOptions, ImageFormat, Optimizer};
use crate::fingerprint::sha256_bytes_hex;

#[test]
fn test_sha256_matches_nist_vectors() {
    assert_eq!(
        sha256_bytes_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_bytes_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_bytes_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

#[test]
fn test_fingerprint_image_and_hamming_distance() {
    let temp_dir = TempDir::new().unwrap();
    let png_path = temp_dir.path().join("sample.png");
    let jpg_path = temp_dir.path().join("sample.jpg");
    write_sample_png(&png_path, 32, 32);

    Optimizer::new()
        .compress(
            png_path.display().to_string(),
            jpg_path.display().to_string(),
            CompressionOptions {
                compute_metrics: false,
                ..sample_options(Some(ImageFormat::Jpeg))
            },
        )
        .unwrap();

    let optimizer = Optimizer::new();
    let fp_png = optimizer
        .fingerprint(png_path.display().to_string())
        .unwrap();
    let fp_jpg = optimizer
        .fingerprint(jpg_path.display().to_string())
        .unwrap();

    assert_eq!(fp_png.sha256.len(), 64);
    assert_eq!(fp_jpg.sha256.len(), 64);
    assert_ne!(fp_png.sha256, fp_jpg.sha256);

    let dhash_png = fp_png.dhash.expect("PNG should have dHash");
    let dhash_jpg = fp_jpg.dhash.expect("JPEG should have dHash");
    assert_eq!(dhash_png.len(), 16);
    assert_eq!(dhash_jpg.len(), 16);

    assert_eq!(
        optimizer
            .hamming_distance(dhash_png.clone(), dhash_png.clone())
            .unwrap(),
        0
    );
    assert!(
        optimizer.hamming_distance(dhash_png, dhash_jpg).unwrap() <= 8,
        "re-encoded JPEG should stay perceptually similar to source PNG"
    );

    let color = fp_png
        .dominant_color
        .expect("PNG should have dominant color");
    assert_eq!(color.len(), 7);
    assert!(color.starts_with('#'));
}

#[test]
fn test_fingerprint_non_image_file_returns_sha256_only() {
    let temp_dir = TempDir::new().unwrap();
    let txt_path = temp_dir.path().join("note.txt");
    fs::write(&txt_path, b"abc").unwrap();

    let fp = Optimizer::new()
        .fingerprint(txt_path.display().to_string())
        .unwrap();

    assert_eq!(
        fp.sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(fp.file_size, 3);
    assert!(fp.dhash.is_none());
    assert!(fp.dominant_color.is_none());
    assert!(fp.detected_format.is_none());
    assert!(fp.has_alpha.is_none());
}

#[test]
fn test_inspect_single_pass_matches_individual_apis_and_extracts_palette() {
    let temp_dir = TempDir::new().unwrap();
    let png_path = temp_dir.path().join("single_pass.png");
    write_sample_png(&png_path, 48, 32);

    let optimizer = Optimizer::new();
    let path_str = png_path.display().to_string();

    let combined = optimizer.inspect(path_str.clone(), None).unwrap();
    let combined_with_palette = optimizer.inspect(path_str.clone(), Some(4)).unwrap();
    let meta = optimizer.analyze(path_str.clone()).unwrap();
    let fp = optimizer.fingerprint(path_str.clone()).unwrap();
    let palette = optimizer
        .extract_palette(path_str.clone(), Some(4))
        .unwrap();
    let sha = optimizer.sha256_file(path_str).unwrap();

    assert_eq!(combined.metadata.width, meta.width);
    assert_eq!(combined.metadata.height, meta.height);
    assert_eq!(combined.metadata.file_size, meta.file_size);
    assert_eq!(combined.metadata.detected_format, meta.detected_format);
    assert_eq!(combined.metadata.has_alpha, meta.has_alpha);
    assert_eq!(combined.sha256, sha);
    assert_eq!(combined.sha256, fp.sha256);
    assert_eq!(Some(combined.dhash.clone()), fp.dhash);
    assert_eq!(combined.dominant_color, fp.dominant_color);
    assert!(combined.palette.is_none());
    assert_eq!(combined_with_palette.palette, Some(palette.swatches));
    assert_eq!(fp.has_alpha, Some(meta.has_alpha));
}

#[test]
fn test_sha256_file_handles_arbitrary_binary() {
    let temp_dir = TempDir::new().unwrap();
    let bin_path = temp_dir.path().join("payload.bin");
    fs::write(&bin_path, b"abc").unwrap();

    let sha = Optimizer::new()
        .sha256_file(bin_path.display().to_string())
        .unwrap();
    assert_eq!(
        sha,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
