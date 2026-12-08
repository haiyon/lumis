use std::path::Path;

use image::imageops::FilterType;
use image::{metadata::Orientation, DynamicImage, GenericImageView};

use crate::api::{ColorPaletteResult, GlosoError, PaletteSwatch};
use crate::formats::validate_input_path;
use crate::input::inspect_input;

pub(crate) fn extract_palette_file(
    input_path: String,
    max_colors: u32,
) -> Result<ColorPaletteResult, GlosoError> {
    let path = Path::new(&input_path);
    validate_input_path(path)?;

    let inspected = inspect_input(path)?;
    let mut image = inspected.image;
    if inspected.orientation != Orientation::NoTransforms {
        image.apply_orientation(inspected.orientation);
    }
    let (width, height) = image.dimensions();
    let clamped_max = (max_colors as usize).clamp(1, 16);
    let swatches = extract_palette_from_image(&image, clamped_max);
    let dominant_color = swatches.first().map(|swatch| swatch.hex.clone());

    Ok(ColorPaletteResult {
        input_path,
        width,
        height,
        dominant_color,
        swatches,
    })
}

pub(crate) fn extract_palette_from_image(
    image: &DynamicImage,
    max_colors: usize,
) -> Vec<PaletteSwatch> {
    if max_colors == 0 {
        return Vec::new();
    }

    let sample = image.resize_exact(32, 32, FilterType::Triangle).to_rgba8();
    let mut buckets = vec![(0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64); 4096];

    for pixel in sample.pixels() {
        let [r, g, b, a] = pixel.0;
        if a < 64 {
            continue;
        }
        let alpha = f64::from(a) / 255.0;
        let rf = f64::from(r);
        let gf = f64::from(g);
        let bf = f64::from(b);

        let max_c = rf.max(gf).max(bf) / 255.0;
        let min_c = rf.min(gf).min(bf) / 255.0;
        let sat = if max_c > 0.0 {
            (max_c - min_c) / max_c
        } else {
            0.0
        };
        let lum = (0.299 * rf + 0.587 * gf + 0.114 * bf) / 255.0;
        let vibrancy = if lum > 0.08 && lum < 0.94 {
            1.0 + sat * 1.45
        } else {
            0.45
        };
        let weight = alpha * vibrancy;

        let idx =
            ((usize::from(r) >> 4) << 8) | ((usize::from(g) >> 4) << 4) | (usize::from(b) >> 4);
        let entry = &mut buckets[idx];
        entry.0 += weight;
        entry.1 += rf * weight;
        entry.2 += gf * weight;
        entry.3 += bf * weight;
    }

    let mut candidates: Vec<(f64, f64, f64, f64)> = buckets
        .into_iter()
        .filter(|(w, _, _, _)| *w > 0.0)
        .map(|(w, rs, gs, bs)| (rs / w, gs / w, bs / w, w))
        .collect();

    candidates.sort_by(|lhs, rhs| rhs.3.total_cmp(&lhs.3));

    let min_dist_sq = 38.0 * 38.0;
    let mut chosen: Vec<(f64, f64, f64, f64)> = Vec::with_capacity(max_colors);

    for candidate in candidates {
        let too_close = chosen.iter().any(|existing| {
            let dr = candidate.0 - existing.0;
            let dg = candidate.1 - existing.1;
            let db = candidate.2 - existing.2;
            (dr * dr + dg * dg + db * db) < min_dist_sq
        });
        if !too_close {
            chosen.push(candidate);
            if chosen.len() >= max_colors {
                break;
            }
        }
    }

    let total_weight: f64 = chosen.iter().map(|c| c.3).sum();
    chosen
        .into_iter()
        .map(|(rf, gf, bf, w)| {
            let r = rf.clamp(0.0, 255.0).round() as u8;
            let g = gf.clamp(0.0, 255.0).round() as u8;
            let b = bf.clamp(0.0, 255.0).round() as u8;
            let coverage = if total_weight > 0.0 {
                w / total_weight
            } else {
                0.0
            };
            PaletteSwatch {
                hex: format!("#{r:02X}{g:02X}{b:02X}"),
                r,
                g,
                b,
                coverage,
            }
        })
        .collect()
}
