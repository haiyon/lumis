use std::path::Path;
use std::sync::OnceLock;

use image::imageops::FilterType;
use image::{metadata::Orientation, DynamicImage, GenericImageView};

use crate::api::{ColorPaletteResult, LumisError, PaletteSwatch};
use crate::formats::validate_input_path;
use crate::input::inspect_input;

fn radial_weights() -> &'static [f64; 64 * 64] {
    static WEIGHTS: OnceLock<[f64; 64 * 64]> = OnceLock::new();
    WEIGHTS.get_or_init(|| {
        let mut table = [0.0_f64; 64 * 64];
        for (idx, slot) in table.iter_mut().enumerate() {
            let px = (idx % 64) as f64 / 63.0 - 0.5;
            let py = (idx / 64) as f64 / 63.0 - 0.5;
            *slot = 1.15 - 0.3 * (px * px + py * py).sqrt();
        }
        table
    })
}

pub(crate) fn extract_palette_file(
    input_path: String,
    max_colors: u32,
) -> Result<ColorPaletteResult, LumisError> {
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

    let sample = image.resize_exact(64, 64, FilterType::Triangle).to_rgba8();

    #[derive(Clone, Copy)]
    struct SamplePoint {
        l: f64,
        a: f64,
        b: f64,
        weight: f64,
    }

    fn srgb_to_linear(c: f64) -> f64 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn linear_to_srgb(c: f64) -> f64 {
        let clamped = c.clamp(0.0, 1.0);
        if clamped <= 0.0031308 {
            12.92 * clamped
        } else {
            1.055 * clamped.powf(1.0 / 2.4) - 0.055
        }
    }

    fn rgb_to_oklab(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
        let lr = srgb_to_linear(r / 255.0);
        let lg = srgb_to_linear(g / 255.0);
        let lb = srgb_to_linear(b / 255.0);

        let l = 0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb;
        let m = 0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb;
        let s = 0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb;

        let l_ = l.cbrt();
        let m_ = m.cbrt();
        let s_ = s.cbrt();

        let okl = 0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_;
        let oka = 1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_;
        let okb = 0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_;
        (okl, oka, okb)
    }

    fn oklab_to_rgb(okl: f64, oka: f64, okb: f64) -> (u8, u8, u8) {
        let l_ = okl + 0.3963377774 * oka + 0.2158037573 * okb;
        let m_ = okl - 0.1055613458 * oka - 0.0638541728 * okb;
        let s_ = okl - 0.0894841775 * oka - 1.2914855480 * okb;

        let l = l_ * l_ * l_;
        let m = m_ * m_ * m_;
        let s = s_ * s_ * s_;

        let lr = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
        let lg = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
        let lb = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;

        let r = (linear_to_srgb(lr) * 255.0).clamp(0.0, 255.0).round() as u8;
        let g = (linear_to_srgb(lg) * 255.0).clamp(0.0, 255.0).round() as u8;
        let b = (linear_to_srgb(lb) * 255.0).clamp(0.0, 255.0).round() as u8;
        (r, g, b)
    }

    // Deterministic, zero-SipHash quantization into 5-bit RGB cells (max 64*64 = 4096 pixels).
    let mut raw_cells: Vec<(u32, f64, f64, f64, f64)> = Vec::with_capacity(64 * 64);
    let weights = radial_weights();

    for (idx_px, pixel) in sample.pixels().enumerate() {
        let [r, g, b, a] = pixel.0;
        if a < 64 {
            continue;
        }
        let alpha = f64::from(a) / 255.0;
        let rf = f64::from(r);
        let gf = f64::from(g);
        let bf = f64::from(b);

        let key = ((u32::from(r) >> 3) << 10) | ((u32::from(g) >> 3) << 5) | (u32::from(b) >> 3);
        let w = alpha * weights[idx_px];
        raw_cells.push((key, w, rf * w, gf * w, bf * w));
    }

    if raw_cells.is_empty() {
        return Vec::new();
    }

    raw_cells.sort_unstable_by_key(|c| c.0);

    let mut points: Vec<SamplePoint> = Vec::with_capacity(256);
    let mut idx = 0;
    while idx < raw_cells.len() {
        let key = raw_cells[idx].0;
        let mut w = 0.0;
        let mut rs = 0.0;
        let mut gs = 0.0;
        let mut bs = 0.0;
        while idx < raw_cells.len() && raw_cells[idx].0 == key {
            w += raw_cells[idx].1;
            rs += raw_cells[idx].2;
            gs += raw_cells[idx].3;
            bs += raw_cells[idx].4;
            idx += 1;
        }
        if w > 0.0 {
            let (l, a, b) = rgb_to_oklab(rs / w, gs / w, bs / w);
            let chroma = (a * a + b * b).sqrt();
            let chroma_boost = 1.0 + (chroma * 5.5).min(2.2);
            let tone_factor = if l > 0.10 && l < 0.94 { 1.0 } else { 0.65 };
            points.push(SamplePoint {
                l,
                a,
                b,
                weight: w * chroma_boost * tone_factor,
            });
        }
    }

    let cluster_k = (max_colors * 2).clamp(2, 16).min(points.len());
    let mut centers: Vec<(f64, f64, f64)> = Vec::with_capacity(cluster_k);

    if let Some(first) = points.iter().max_by(|x, y| x.weight.total_cmp(&y.weight)) {
        centers.push((first.l, first.a, first.b));
    }

    // Incremental O(K * P) k-means++ initialization: each step only measures against the newest center.
    let mut min_d2 = vec![f64::INFINITY; points.len()];
    while centers.len() < cluster_k {
        let (cl, ca, cb) = *centers.last().unwrap();
        let mut best_idx = 0;
        let mut best_score = -1.0;
        for (i, pt) in points.iter().enumerate() {
            let dl = pt.l - cl;
            let da = pt.a - ca;
            let db = pt.b - cb;
            let d2 = dl * dl + da * da + db * db;
            if d2 < min_d2[i] {
                min_d2[i] = d2;
            }
            let score = min_d2[i] * pt.weight;
            if score > best_score {
                best_score = score;
                best_idx = i;
            }
        }
        let chosen_pt = points[best_idx];
        centers.push((chosen_pt.l, chosen_pt.a, chosen_pt.b));
    }

    let mut assignments = vec![0_usize; points.len()];
    let mut sums = [(0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64); 16];
    for _ in 0..6 {
        for (i, pt) in points.iter().enumerate() {
            let mut best_c = 0;
            let mut best_d2 = f64::INFINITY;
            for (ci, &(cl, ca, cb)) in centers.iter().enumerate() {
                let dl = pt.l - cl;
                let da = pt.a - ca;
                let db = pt.b - cb;
                let d2 = dl * dl + da * da + db * db;
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_c = ci;
                }
            }
            assignments[i] = best_c;
        }

        sums[..cluster_k].fill((0.0, 0.0, 0.0, 0.0));
        for (i, pt) in points.iter().enumerate() {
            let s = &mut sums[assignments[i]];
            s.0 += pt.l * pt.weight;
            s.1 += pt.a * pt.weight;
            s.2 += pt.b * pt.weight;
            s.3 += pt.weight;
        }
        for (ci, &s) in sums[..cluster_k].iter().enumerate() {
            if s.3 > 0.0 {
                centers[ci] = (s.0 / s.3, s.1 / s.3, s.2 / s.3);
            }
        }
    }

    let mut ranked: Vec<(f64, f64, f64, f64)> = sums[..cluster_k]
        .iter()
        .copied()
        .filter(|st| st.3 > 0.0)
        .map(|st| (st.0 / st.3, st.1 / st.3, st.2 / st.3, st.3))
        .collect();
    ranked.sort_by(|lhs, rhs| rhs.3.total_cmp(&lhs.3));

    let min_oklab_dist_sq = 0.085 * 0.085;
    let mut chosen: Vec<(f64, f64, f64, f64)> = Vec::with_capacity(max_colors);
    for candidate in &ranked {
        let too_close = chosen.iter().any(|existing| {
            let dl = candidate.0 - existing.0;
            let da = candidate.1 - existing.1;
            let db = candidate.2 - existing.2;
            (dl * dl + da * da + db * db) < min_oklab_dist_sq
        });
        if !too_close {
            chosen.push(*candidate);
            if chosen.len() >= max_colors {
                break;
            }
        }
    }

    if chosen.len() < max_colors {
        let relaxed_dist_sq = 0.045 * 0.045;
        for candidate in &ranked {
            if chosen.len() >= max_colors {
                break;
            }
            let too_close = chosen.iter().any(|existing| {
                let dl = candidate.0 - existing.0;
                let da = candidate.1 - existing.1;
                let db = candidate.2 - existing.2;
                (dl * dl + da * da + db * db) < relaxed_dist_sq
            });
            if !too_close {
                chosen.push(*candidate);
            }
        }
    }

    let total_weight: f64 = chosen.iter().map(|c| c.3).sum();
    chosen
        .into_iter()
        .map(|(l, a, b, w)| {
            let (r, g, b_u8) = oklab_to_rgb(l, a, b);
            let coverage = if total_weight > 0.0 {
                w / total_weight
            } else {
                0.0
            };
            PaletteSwatch {
                hex: format!("#{r:02X}{g:02X}{b_u8:02X}"),
                r,
                g,
                b: b_u8,
                coverage,
            }
        })
        .collect()
}
