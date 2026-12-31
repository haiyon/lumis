use std::collections::HashMap;
use std::path::Path;

use image::{metadata::Orientation, DynamicImage, GenericImageView};
use img_parts::{png::Png, Bytes, ImageEXIF, ImageICC};
use oxipng::{Options, StripChunks};

use crate::api::{CompressionEffort, ImageFormat, LumisError};
use crate::limits::validate_image_dimensions;
use crate::metadata::{encode_exif_for_target, png_chunk_payload, prepare_exif_for_output};
use crate::output::write_staged_bytes;

#[allow(clippy::too_many_arguments)]
pub(crate) fn compress_png_file(
    input_bytes: &[u8],
    output: &Path,
    effort: CompressionEffort,
    strip_metadata: bool,
    strip_exif: bool,
    strip_gps: bool,
    preserve_icc: bool,
) -> Result<(), LumisError> {
    let mut options = match effort {
        CompressionEffort::Fast => Options::from_preset(1),
        CompressionEffort::Balanced => Options::from_preset(3),
        CompressionEffort::Best => Options::max_compression(),
    };
    options.force = true;
    options.strip = if strip_metadata {
        StripChunks::Safe
    } else {
        StripChunks::None
    };

    let mut out = oxipng::optimize_from_memory(input_bytes, &options)
        .map_err(|error| LumisError::Compression(error.to_string()))?;

    let should_remove_icc = strip_metadata || !preserve_icc;
    let should_modify_exif = strip_metadata || strip_exif || strip_gps;
    let needs_icc_strip = should_remove_icc && png_chunk_payload(&out, b"iCCP").is_some();
    let needs_exif_update = should_modify_exif && png_chunk_payload(&out, b"eXIf").is_some();
    if needs_icc_strip || needs_exif_update {
        let mut png_img = Png::from_bytes(Bytes::from(out)).map_err(|error| {
            LumisError::Compression(format!("failed to parse optimized PNG metadata: {error}"))
        })?;

        if needs_icc_strip {
            png_img.set_icc_profile(None);
        }

        if needs_exif_update {
            let existing_exif = png_img.exif().map(|bytes| bytes.to_vec());
            let prepared_exif = prepare_exif_for_output(
                input_bytes,
                ImageFormat::Png,
                existing_exif,
                strip_metadata || strip_exif,
                strip_gps,
                Orientation::NoTransforms,
            )?;
            let encoded = encode_exif_for_target(prepared_exif.as_deref(), ImageFormat::Png)?;
            png_img.set_exif(encoded.map(|bytes| Bytes::copy_from_slice(&bytes)));
        }

        let mut rewritten = Vec::new();
        png_img
            .encoder()
            .write_to(&mut rewritten)
            .map_err(|error| {
                LumisError::Compression(format!(
                    "failed to rewrite optimized PNG metadata: {error}"
                ))
            })?;
        out = rewritten;
    }

    write_staged_bytes(output, &out)
}

pub(crate) fn compress_png_image(
    image: &DynamicImage,
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
    output: &Path,
    effort: CompressionEffort,
) -> Result<(), LumisError> {
    let (width, height) = image.dimensions();
    validate_image_dimensions("PNG encoding", width, height)?;

    let (color_type, bit_depth, raw_data) = if image.color().has_alpha() {
        let rgba = image.to_rgba8();
        (
            oxipng::ColorType::RGBA,
            oxipng::BitDepth::Eight,
            rgba.into_raw(),
        )
    } else {
        let rgb = image.to_rgb8();
        (
            oxipng::ColorType::RGB {
                transparent_color: None,
            },
            oxipng::BitDepth::Eight,
            rgb.into_raw(),
        )
    };

    let mut raw_image = oxipng::RawImage::new(width, height, color_type, bit_depth, raw_data)
        .map_err(|e| LumisError::Compression(format!("PNG raw image creation failed: {e}")))?;

    if let Some(icc_data) = icc {
        raw_image.add_icc_profile(icc_data);
    }

    let mut options = match effort {
        CompressionEffort::Fast => Options::from_preset(1),
        CompressionEffort::Balanced => Options::from_preset(3),
        CompressionEffort::Best => Options::max_compression(),
    };
    options.force = true;

    let mut optimized_png = raw_image
        .create_optimized_png(&options)
        .map_err(|e| LumisError::Compression(format!("PNG optimization failed: {e}")))?;

    if let Some(exif_data) = exif {
        let mut png_img = Png::from_bytes(Bytes::from(optimized_png)).map_err(|error| {
            LumisError::Compression(format!("failed to parse encoded PNG metadata: {error}"))
        })?;
        png_img.set_exif(Some(Bytes::copy_from_slice(exif_data)));
        let mut out = Vec::new();
        png_img.encoder().write_to(&mut out).map_err(|error| {
            LumisError::Compression(format!("failed to write encoded PNG metadata: {error}"))
        })?;
        optimized_png = out;
    }

    write_staged_bytes(output, &optimized_png)
}

pub(crate) fn compress_png_lossy(
    image: &DynamicImage,
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
    output: &Path,
    quality: u8,
    effort: CompressionEffort,
) -> Result<(), LumisError> {
    let (width, height) = image.dimensions();
    validate_image_dimensions("lossy PNG encoding", width, height)?;

    if quality >= 100 {
        return compress_png_image(image, icc, exif, output, effort);
    }

    let max_colors = target_palette_size(quality);
    let quantized = quantize_image_median_cut(image, max_colors)?;
    compress_png_image(&quantized, icc, exif, output, effort)
}

fn target_palette_size(quality: u8) -> usize {
    if quality >= 80 {
        256
    } else {
        (16 + (u32::from(quality) * 240) / 80).clamp(16, 256) as usize
    }
}

fn quantize_image_median_cut(
    image: &DynamicImage,
    max_colors: usize,
) -> Result<DynamicImage, LumisError> {
    let has_alpha = image.color().has_alpha();
    if has_alpha {
        let rgba = image.to_rgba8();
        let (width, height) = rgba.dimensions();
        let total_pixels = (width as usize).saturating_mul(height as usize);
        if total_pixels == 0 || max_colors == 0 {
            return Ok(image.clone());
        }

        let raw = rgba.as_raw();
        let palette = build_median_cut_palette(raw, 4, max_colors);
        if palette.is_empty() {
            return Ok(image.clone());
        }

        let dithered = apply_floyd_steinberg(raw, 4, width as usize, height as usize, &palette);
        let out = image::RgbaImage::from_raw(width, height, dithered).ok_or_else(|| {
            LumisError::Compression("quantized RGBA buffer dimensions mismatch".to_string())
        })?;
        Ok(DynamicImage::ImageRgba8(out))
    } else {
        let rgb_owned;
        let rgb = match image {
            DynamicImage::ImageRgb8(existing) => existing,
            _ => {
                rgb_owned = image.to_rgb8();
                &rgb_owned
            }
        };
        let (width, height) = rgb.dimensions();
        let total_pixels = (width as usize).saturating_mul(height as usize);
        if total_pixels == 0 || max_colors == 0 {
            return Ok(image.clone());
        }

        let raw = rgb.as_raw();
        let palette = build_median_cut_palette(raw, 3, max_colors);
        if palette.is_empty() {
            return Ok(image.clone());
        }

        let dithered = apply_floyd_steinberg(raw, 3, width as usize, height as usize, &palette);
        let out = image::RgbImage::from_raw(width, height, dithered).ok_or_else(|| {
            LumisError::Compression("quantized RGB buffer dimensions mismatch".to_string())
        })?;
        Ok(DynamicImage::ImageRgb8(out))
    }
}

struct PaletteBox {
    entries: Vec<([u8; 4], u32)>,
    population: u64,
    split_channel: usize,
    score: u128,
}

impl PaletteBox {
    fn from_entries(entries: Vec<([u8; 4], u32)>) -> Self {
        let population: u64 = entries.iter().map(|(_, count)| u64::from(*count)).sum();
        let (split_channel, range) = if entries.len() <= 1 {
            (0, 0)
        } else {
            dominant_channel_range(&entries)
        };
        let score = if range == 0 {
            0
        } else {
            u128::from(range) * u128::from(population.max(1))
        };
        Self {
            entries,
            population,
            split_channel,
            score,
        }
    }
}

fn build_median_cut_palette(pixels: &[u8], channels: usize, max_colors: usize) -> Vec<[u8; 4]> {
    let pixel_count = pixels.len() / channels;
    let stride = (pixel_count / 65_536).max(1);
    let mut histogram: HashMap<[u8; 4], u32> =
        HashMap::with_capacity((pixel_count / stride).min(16_384));

    for idx in (0..pixel_count).step_by(stride) {
        let base = idx * channels;
        let pixel = if channels == 4 {
            if pixels[base + 3] == 0 {
                [0, 0, 0, 0]
            } else {
                [
                    pixels[base],
                    pixels[base + 1],
                    pixels[base + 2],
                    pixels[base + 3],
                ]
            }
        } else {
            [pixels[base], pixels[base + 1], pixels[base + 2], 255]
        };
        *histogram.entry(pixel).or_insert(0) += 1;
    }

    let entries: Vec<([u8; 4], u32)> = histogram.into_iter().collect();
    if entries.len() <= max_colors {
        return entries.into_iter().map(|(color, _)| color).collect();
    }

    let mut boxes: Vec<PaletteBox> = Vec::with_capacity(max_colors);
    boxes.push(PaletteBox::from_entries(entries));

    while boxes.len() < max_colors {
        let Some((best_idx, _)) = boxes
            .iter()
            .enumerate()
            .filter(|(_, b)| b.score > 0)
            .max_by_key(|(_, b)| b.score)
        else {
            break;
        };

        let mut chosen = boxes.swap_remove(best_idx);
        chosen
            .entries
            .sort_unstable_by_key(|(color, _)| color[chosen.split_channel]);

        let half_weight = chosen.population / 2;
        let mut acc = 0_u64;
        let mut split_at = 1_usize;
        for (i, (_, count)) in chosen.entries.iter().enumerate() {
            acc += u64::from(*count);
            if acc >= half_weight && i + 1 < chosen.entries.len() {
                split_at = (i + 1).max(1);
                break;
            }
        }

        let right_entries = chosen.entries.split_off(split_at);
        boxes.push(PaletteBox::from_entries(chosen.entries));
        boxes.push(PaletteBox::from_entries(right_entries));
    }

    boxes
        .into_iter()
        .filter(|b| !b.entries.is_empty())
        .map(|b| weighted_average_color(&b.entries))
        .collect()
}

fn dominant_channel_range(bucket: &[([u8; 4], u32)]) -> (usize, u32) {
    let mut min_c = [255_u8; 4];
    let mut max_c = [0_u8; 4];

    for (color, _) in bucket {
        for ch in 0..4 {
            min_c[ch] = min_c[ch].min(color[ch]);
            max_c[ch] = max_c[ch].max(color[ch]);
        }
    }

    let ranges = [
        u32::from(max_c[0] - min_c[0]) * 3,
        u32::from(max_c[1] - min_c[1]) * 6,
        u32::from(max_c[2] - min_c[2]) * 2,
        u32::from(max_c[3] - min_c[3]) * 5,
    ];

    let mut best_ch = 0;
    let mut best_score = ranges[0];
    for (ch, &score) in ranges.iter().enumerate().skip(1) {
        if score > best_score {
            best_ch = ch;
            best_score = score;
        }
    }
    (best_ch, best_score)
}

fn weighted_average_color(bucket: &[([u8; 4], u32)]) -> [u8; 4] {
    let mut sums = [0_u64; 4];
    let mut total = 0_u64;
    for (color, count) in bucket {
        let w = u64::from(*count);
        for ch in 0..4 {
            sums[ch] += u64::from(color[ch]) * w;
        }
        total += w;
    }
    if total == 0 {
        return [0, 0, 0, 0];
    }
    [
        ((sums[0] + total / 2) / total) as u8,
        ((sums[1] + total / 2) / total) as u8,
        ((sums[2] + total / 2) / total) as u8,
        ((sums[3] + total / 2) / total) as u8,
    ]
}

fn apply_floyd_steinberg(
    pixels: &[u8],
    channels: usize,
    width: usize,
    height: usize,
    palette: &[[u8; 4]],
) -> Vec<u8> {
    let mut output = vec![0_u8; width * height * channels];
    let mut err_curr = vec![[0.0_f32; 4]; width + 2];
    let mut err_next = vec![[0.0_f32; 4]; width + 2];

    const CACHE_SIZE: usize = 4096;
    const CACHE_MASK: usize = CACHE_SIZE - 1;
    const DITHER_DAMPING: f32 = 0.75;
    let mut cache: Vec<(u64, usize)> = vec![(u64::MAX, 0); CACHE_SIZE];

    for y in 0..height {
        err_next.fill([0.0_f32; 4]);
        for x in 0..width {
            let base = (y * width + x) * channels;
            let (target, diffuse) = if channels == 4 {
                let src_a = pixels[base + 3];
                if src_a == 0 {
                    ([0_u8, 0, 0, 0], false)
                } else {
                    let e = err_curr[x + 1];
                    let r = (f32::from(pixels[base]) + e[0]).clamp(0.0, 255.0).round() as u8;
                    let g = (f32::from(pixels[base + 1]) + e[1])
                        .clamp(0.0, 255.0)
                        .round() as u8;
                    let b = (f32::from(pixels[base + 2]) + e[2])
                        .clamp(0.0, 255.0)
                        .round() as u8;
                    let a = (f32::from(src_a) + e[3]).clamp(0.0, 255.0).round() as u8;
                    ([r, g, b, a], true)
                }
            } else {
                let e = err_curr[x + 1];
                let r = (f32::from(pixels[base]) + e[0]).clamp(0.0, 255.0).round() as u8;
                let g = (f32::from(pixels[base + 1]) + e[1])
                    .clamp(0.0, 255.0)
                    .round() as u8;
                let b = (f32::from(pixels[base + 2]) + e[2])
                    .clamp(0.0, 255.0)
                    .round() as u8;
                ([r, g, b, 255], true)
            };

            let key = u64::from(u32::from_ne_bytes(target));
            let slot = (((usize::from(target[0]) * 7)
                ^ (usize::from(target[1]) * 13)
                ^ (usize::from(target[2]) * 29)
                ^ (usize::from(target[3]) * 53))
                + (usize::from(target[0]) << 4))
                & CACHE_MASK;

            let best_idx = if cache[slot].0 == key {
                cache[slot].1
            } else {
                let idx = nearest_palette_index(target, palette);
                cache[slot] = (key, idx);
                idx
            };

            let chosen = palette[best_idx];
            output[base..base + channels].copy_from_slice(&chosen[..channels]);

            if diffuse {
                let active_channels = if channels == 4 { 4 } else { 3 };
                for ch in 0..active_channels {
                    let diff = (f32::from(target[ch]) - f32::from(chosen[ch])) * DITHER_DAMPING;
                    err_curr[x + 2][ch] += diff * (7.0 / 16.0);
                    err_next[x][ch] += diff * (3.0 / 16.0);
                    err_next[x + 1][ch] += diff * (5.0 / 16.0);
                    err_next[x + 2][ch] += diff * (1.0 / 16.0);
                }
            }
        }
        std::mem::swap(&mut err_curr, &mut err_next);
    }

    output
}

fn nearest_palette_index(target: [u8; 4], palette: &[[u8; 4]]) -> usize {
    let mut best_idx = 0;
    let mut best_dist = u32::MAX;

    for (idx, candidate) in palette.iter().enumerate() {
        let dr = i32::from(target[0]) - i32::from(candidate[0]);
        let dg = i32::from(target[1]) - i32::from(candidate[1]);
        let db = i32::from(target[2]) - i32::from(candidate[2]);
        let da = i32::from(target[3]) - i32::from(candidate[3]);
        let dist = (dr * dr * 3 + dg * dg * 6 + db * db + da * da * 4) as u32;
        if dist < best_dist {
            best_dist = dist;
            best_idx = idx;
            if dist == 0 {
                break;
            }
        }
    }

    best_idx
}
