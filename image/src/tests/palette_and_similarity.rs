use image::{ImageBuffer, Rgba};
use tempfile::TempDir;

use crate::Optimizer;

fn write_two_tone_png(
    path: &std::path::Path,
    left: [u8; 4],
    right: [u8; 4],
    width: u32,
    height: u32,
) {
    let mut img = ImageBuffer::<Rgba<u8>, Vec<u8>>::new(width, height);
    for (x, _y, pixel) in img.enumerate_pixels_mut() {
        *pixel = if x < width / 2 {
            Rgba(left)
        } else {
            Rgba(right)
        };
    }
    img.save(path).unwrap();
}

#[test]
fn extract_palette_returns_distinct_swatches_with_normalized_coverage() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("two-tone.png");
    write_two_tone_png(&path, [220, 40, 40, 255], [30, 110, 230, 255], 40, 40);

    let optimizer = Optimizer::new();
    let result = optimizer
        .extract_palette(path.display().to_string(), Some(6))
        .unwrap();

    assert_eq!(result.width, 40);
    assert_eq!(result.height, 40);
    assert!(result.dominant_color.is_some());
    assert!(result.swatches.len() >= 2);
    assert!(result.swatches.len() <= 6);

    let coverage_sum: f64 = result.swatches.iter().map(|s| s.coverage).sum();
    assert!((coverage_sum - 1.0).abs() < 0.01);
}

#[test]
fn compare_similarity_ranks_matching_image_above_distant_image() {
    let temp = TempDir::new().unwrap();
    let target_path = temp.path().join("target.png");
    let close_path = temp.path().join("close.png");
    let distant_path = temp.path().join("distant.png");

    write_two_tone_png(
        &target_path,
        [40, 120, 235, 255],
        [20, 80, 190, 255],
        48,
        32,
    );
    write_two_tone_png(&close_path, [46, 124, 230, 255], [24, 84, 188, 255], 48, 32);
    write_two_tone_png(
        &distant_path,
        [245, 210, 30, 255],
        [230, 80, 30, 255],
        32,
        64,
    );

    let optimizer = Optimizer::new();
    let target_fp = optimizer
        .fingerprint(target_path.display().to_string())
        .unwrap();
    let close_fp = optimizer
        .fingerprint(close_path.display().to_string())
        .unwrap();
    let distant_fp = optimizer
        .fingerprint(distant_path.display().to_string())
        .unwrap();

    let close_sim = optimizer.compare_similarity(target_fp.clone(), close_fp);
    let distant_sim = optimizer.compare_similarity(target_fp, distant_fp);

    assert!(
        close_sim.score > 0.85,
        "expected high similarity, got {}",
        close_sim.score
    );
    assert!(close_sim.score > distant_sim.score);
}
