use std::fmt::Write as _;
use std::fs;
use std::io::{BufReader, Read};
use std::path::Path;

use image::imageops::FilterType;
use image::{metadata::Orientation, DynamicImage, GenericImageView};
use sha2::{Digest, Sha256};

use crate::api::{AssetFingerprint, ImageInspectionResult, LumisError, PaletteSwatch};
use crate::formats::{
    detect_format_from_bytes_or_path, read_bounded_input_bytes, validate_input_path,
};
use crate::input::inspect_bytes_loaded;
use crate::limits::MAX_INPUT_BYTES;
use crate::palette::extract_palette_from_image;

pub(crate) fn sha256_validated_file(path: &Path) -> Result<String, LumisError> {
    validate_input_path(path)?;
    sha256_file_hex(path)
}

pub(crate) fn analyze_and_fingerprint_file(
    input_path: String,
) -> Result<ImageInspectionResult, LumisError> {
    let (inspection, _) = inspect_image_with_palette(input_path, None)?;
    Ok(inspection)
}

/// Inspects an image file (metadata, SHA-256, dHash, dominant color) and optionally
/// extracts a perceptual color palette in a single read and single decode pass.
pub fn inspect_image_with_palette(
    input_path: String,
    palette_colors: Option<u32>,
) -> Result<(ImageInspectionResult, Option<Vec<PaletteSwatch>>), LumisError> {
    let path = Path::new(&input_path);
    validate_input_path(path)?;

    let bytes = read_bounded_input_bytes(path)?;
    let sha256 = sha256_bytes_hex(&bytes);
    let detected_format = detect_format_from_bytes_or_path(&bytes, path)?;
    let inspected = inspect_bytes_loaded(path, bytes, detected_format)?;

    let mut image = inspected.image;
    if inspected.orientation != Orientation::NoTransforms {
        image.apply_orientation(inspected.orientation);
    }

    let dhash = compute_dhash_hex(&image);
    let dominant_color = compute_dominant_color_hex(&image);
    let palette = palette_colors
        .map(|colors| extract_palette_from_image(&image, (colors as usize).clamp(1, 16)));

    Ok((
        ImageInspectionResult {
            metadata: inspected.metadata,
            sha256,
            dhash,
            dominant_color,
        },
        palette,
    ))
}

pub(crate) fn fingerprint_file(input_path: String) -> Result<AssetFingerprint, LumisError> {
    let path = Path::new(&input_path);
    validate_input_path(path)?;

    let file_size = fs::metadata(path)?.len();
    let (sha256, inspected_result) = if file_size <= MAX_INPUT_BYTES {
        let bytes = read_bounded_input_bytes(path)?;
        let sha256 = sha256_bytes_hex(&bytes);
        let inspected = detect_format_from_bytes_or_path(&bytes, path)
            .and_then(|fmt| inspect_bytes_loaded(path, bytes, fmt))
            .ok();
        (sha256, inspected)
    } else {
        (sha256_file_hex(path)?, None)
    };

    let (dhash, dominant_color, width, height, detected_format, has_alpha) = match inspected_result
    {
        Some(inspected) => {
            let mut image = inspected.image;
            if inspected.orientation != Orientation::NoTransforms {
                image.apply_orientation(inspected.orientation);
            }
            let (w, h) = image.dimensions();
            (
                Some(compute_dhash_hex(&image)),
                compute_dominant_color_hex(&image),
                Some(w),
                Some(h),
                Some(inspected.metadata.detected_format),
                Some(inspected.metadata.has_alpha),
            )
        }
        None => (None, None, None, None, None, None),
    };

    Ok(AssetFingerprint {
        input_path,
        file_size,
        sha256,
        dhash,
        dominant_color,
        width,
        height,
        detected_format,
        has_alpha,
    })
}

pub(crate) fn dhash_hamming_distance(hash_a: &str, hash_b: &str) -> Result<u32, LumisError> {
    let a = parse_dhash_hex(hash_a)?;
    let b = parse_dhash_hex(hash_b)?;
    Ok((a ^ b).count_ones())
}

fn parse_dhash_hex(value: &str) -> Result<u64, LumisError> {
    let trimmed = value.trim();
    if trimmed.len() != 16 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(LumisError::InvalidInput(format!(
            "dHash must be a 16-character hexadecimal string, got '{trimmed}'"
        )));
    }
    u64::from_str_radix(trimmed, 16)
        .map_err(|error| LumisError::InvalidInput(format!("invalid dHash '{trimmed}': {error}")))
}

pub(crate) fn compute_dhash_hex(image: &DynamicImage) -> String {
    let resized = image.resize_exact(9, 8, FilterType::Triangle).to_luma8();
    let raw = resized.as_raw();
    let mut hash: u64 = 0;

    for y in 0..8_usize {
        let row = y * 9;
        for x in 0..8_usize {
            if raw[row + x] > raw[row + x + 1] {
                let bit_index = y * 8 + x;
                hash |= 1_u64 << bit_index;
            }
        }
    }

    format!("{hash:016x}")
}

pub(crate) fn compute_dominant_color_hex(image: &DynamicImage) -> Option<String> {
    let sample = image.resize_exact(24, 24, FilterType::Triangle).to_rgba8();

    // Stack-allocated buffer for at most 24*24 = 576 sampled pixels (zero heap allocations, no SipHash).
    let mut entries = [(0_u16, [0_u8; 4]); 24 * 24];
    let mut len = 0_usize;

    for pixel in sample.pixels() {
        let rgba = pixel.0;
        if rgba[3] < 32 {
            continue;
        }
        let idx = ((u16::from(rgba[0]) >> 4) << 8)
            | ((u16::from(rgba[1]) >> 4) << 4)
            | (u16::from(rgba[2]) >> 4);
        entries[len] = (idx, rgba);
        len += 1;
    }

    if len == 0 {
        return None;
    }

    let active = &mut entries[..len];
    active.sort_unstable_by_key(|&(idx, _)| idx);

    let mut best_idx = 0_u16;
    let mut best_weight = 0.0_f64;
    let mut best_rgb = (0.0_f64, 0.0_f64, 0.0_f64);

    let mut i = 0;
    while i < active.len() {
        let bucket_idx = active[i].0;
        let mut weight_sum = 0.0_f64;
        let mut r_sum = 0.0_f64;
        let mut g_sum = 0.0_f64;
        let mut b_sum = 0.0_f64;

        while i < active.len() && active[i].0 == bucket_idx {
            let [r, g, b, a] = active[i].1;
            let alpha_weight = f64::from(a) / 255.0;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let saturation = f64::from(max_c - min_c) / 255.0;
            let weight = alpha_weight * (1.0 + saturation * 2.5);

            weight_sum += weight;
            r_sum += f64::from(r) * weight;
            g_sum += f64::from(g) * weight;
            b_sum += f64::from(b) * weight;
            i += 1;
        }

        if weight_sum
            .total_cmp(&best_weight)
            .then_with(|| bucket_idx.cmp(&best_idx))
            .is_gt()
        {
            best_idx = bucket_idx;
            best_weight = weight_sum;
            best_rgb = (r_sum, g_sum, b_sum);
        }
    }

    if best_weight <= 0.0 {
        return None;
    }

    let r = (best_rgb.0 / best_weight).clamp(0.0, 255.0).round() as u8;
    let g = (best_rgb.1 / best_weight).clamp(0.0, 255.0).round() as u8;
    let b = (best_rgb.2 / best_weight).clamp(0.0, 255.0).round() as u8;
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

pub(crate) fn sha256_file_hex(path: &Path) -> Result<String, LumisError> {
    let file = fs::File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 65_536];

    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }

    Ok(encode_hex(&hasher.finalize()))
}

pub(crate) fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    encode_hex(&digest)
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}
