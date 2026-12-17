use std::borrow::Cow;
use std::path::Path;

use image::{DynamicImage, GenericImageView, RgbaImage};

use crate::api::ImageFormat;
use crate::input::load_image_from_bytes;
use crate::limits::{image_pixel_count, MAX_QUALITY_METRIC_PIXELS};
use crate::probe::precheck_container_metadata;

pub(crate) fn compute_quality_metrics(
    reference: &DynamicImage,
    candidate_path: &Path,
    candidate_format: ImageFormat,
) -> (Option<f64>, Option<f64>) {
    // Check pixel cap before loading/decoding the candidate file into memory.
    let (ref_width, ref_height) = reference.dimensions();
    if image_pixel_count((ref_width, ref_height))
        .is_none_or(|pixels| pixels > MAX_QUALITY_METRIC_PIXELS)
    {
        return (None, None);
    }

    let Ok(candidate_bytes) = std::fs::read(candidate_path) else {
        return (None, None);
    };
    if let Ok(Some(header)) = precheck_container_metadata(&candidate_bytes, candidate_format) {
        if image_pixel_count((header.width, header.height))
            .is_none_or(|pixels| pixels > MAX_QUALITY_METRIC_PIXELS)
        {
            return (None, None);
        }
    }

    let Ok((candidate, _, orientation)) =
        load_image_from_bytes(candidate_path, &candidate_bytes, candidate_format)
    else {
        return (None, None);
    };

    let oriented_candidate = if orientation == image::metadata::Orientation::NoTransforms {
        candidate
    } else {
        let mut copy = candidate;
        copy.apply_orientation(orientation);
        copy
    };

    compute_quality_metrics_from_images(reference, &oriented_candidate)
}

pub(crate) fn compute_quality_metrics_from_images(
    reference: &DynamicImage,
    candidate: &DynamicImage,
) -> (Option<f64>, Option<f64>) {
    if reference.dimensions() != candidate.dimensions() {
        return (None, None);
    }
    if image_pixel_count(reference.dimensions())
        .is_none_or(|pixels| pixels > MAX_QUALITY_METRIC_PIXELS)
    {
        return (None, None);
    }

    let reference_rgba: Cow<'_, RgbaImage> = match reference {
        DynamicImage::ImageRgba8(img) => Cow::Borrowed(img),
        _ => Cow::Owned(reference.to_rgba8()),
    };
    let candidate_rgba: Cow<'_, RgbaImage> = match candidate {
        DynamicImage::ImageRgba8(img) => Cow::Borrowed(img),
        _ => Cow::Owned(candidate.to_rgba8()),
    };
    let reference_bytes = reference_rgba.as_raw();
    let candidate_bytes = candidate_rgba.as_raw();

    if reference_bytes.len() != candidate_bytes.len() || reference_bytes.is_empty() {
        return (None, None);
    }

    let psnr = compute_psnr(reference_bytes, candidate_bytes);
    if psnr.is_infinite() {
        return (Some(1.0), Some(psnr));
    }
    let ssim = compute_ssim(
        reference_bytes,
        candidate_bytes,
        reference_rgba.width(),
        reference_rgba.height(),
    );

    (Some(ssim), Some(psnr))
}

fn compute_psnr(reference: &[u8], candidate: &[u8]) -> f64 {
    let mut sq_err_sum: u64 = 0;
    let (ref_chunks, ref_rem) = reference.as_chunks::<4>();
    let (cmp_chunks, cmp_rem) = candidate.as_chunks::<4>();

    for (&r, &c) in ref_chunks.iter().zip(cmp_chunks.iter()) {
        let d0 = i32::from(r[0]) - i32::from(c[0]);
        let d1 = i32::from(r[1]) - i32::from(c[1]);
        let d2 = i32::from(r[2]) - i32::from(c[2]);
        let d3 = i32::from(r[3]) - i32::from(c[3]);
        sq_err_sum += (d0 * d0 + d1 * d1 + d2 * d2 + d3 * d3) as u64;
    }
    for (&lhs, &rhs) in ref_rem.iter().zip(cmp_rem.iter()) {
        let delta = i32::from(lhs) - i32::from(rhs);
        sq_err_sum += (delta * delta) as u64;
    }

    if sq_err_sum == 0 {
        return f64::INFINITY;
    }

    let mse = sq_err_sum as f64 / reference.len() as f64;
    10.0 * ((255.0 * 255.0) / mse).log10()
}

fn compute_ssim(reference: &[u8], candidate: &[u8], width: u32, height: u32) -> f64 {
    const WINDOW_SIZE: usize = 8;
    let c1 = (0.01_f64 * 255.0).powi(2);
    let c2 = (0.03_f64 * 255.0).powi(2);
    let width_usize = width as usize;
    let height_usize = height as usize;
    let row_stride = width_usize * 4;

    let mut total = 0.0;
    let mut blocks = 0_u32;

    for y0 in (0..height_usize).step_by(WINDOW_SIZE) {
        let y1 = (y0 + WINDOW_SIZE).min(height_usize);
        for x0 in (0..width_usize).step_by(WINDOW_SIZE) {
            let x1 = (x0 + WINDOW_SIZE).min(width_usize);
            let sample_count = ((x1 - x0) * (y1 - y0)) as f64;

            if sample_count == 0.0 {
                continue;
            }

            let mut sum_ref = 0.0;
            let mut sum_cmp = 0.0;
            let mut sum_ref_sq = 0.0;
            let mut sum_cmp_sq = 0.0;
            let mut sum_cross = 0.0;

            let x_byte_start = x0 * 4;
            let x_byte_end = x1 * 4;
            for y in y0..y1 {
                let row_offset = y * row_stride;
                let ref_row = &reference[row_offset + x_byte_start..row_offset + x_byte_end];
                let cmp_row = &candidate[row_offset + x_byte_start..row_offset + x_byte_end];
                for (ref_px, cmp_px) in ref_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(cmp_row.as_chunks::<4>().0.iter())
                {
                    let ref_luma = luma_over_white(ref_px);
                    let cmp_luma = luma_over_white(cmp_px);
                    sum_ref += ref_luma;
                    sum_cmp += cmp_luma;
                    sum_ref_sq += ref_luma * ref_luma;
                    sum_cmp_sq += cmp_luma * cmp_luma;
                    sum_cross += ref_luma * cmp_luma;
                }
            }

            let mean_ref = sum_ref / sample_count;
            let mean_cmp = sum_cmp / sample_count;
            let variance_ref = (sum_ref_sq / sample_count - mean_ref * mean_ref).max(0.0);
            let variance_cmp = (sum_cmp_sq / sample_count - mean_cmp * mean_cmp).max(0.0);
            let covariance = if variance_ref == 0.0 || variance_cmp == 0.0 {
                0.0
            } else {
                sum_cross / sample_count - mean_ref * mean_cmp
            };

            let numerator = (2.0 * mean_ref * mean_cmp + c1) * (2.0 * covariance + c2);
            let denominator = (mean_ref * mean_ref + mean_cmp * mean_cmp + c1)
                * (variance_ref + variance_cmp + c2);

            let block_ssim = if denominator > 0.0 {
                numerator / denominator
            } else {
                1.0
            };

            total += block_ssim;
            blocks += 1;
        }
    }

    if blocks == 0 {
        return 1.0;
    }

    (total / blocks as f64).clamp(0.0, 1.0)
}

#[inline(always)]
fn luma_over_white(pixel: &[u8; 4]) -> f64 {
    if pixel[3] == 255 {
        return 0.299 * f64::from(pixel[0])
            + 0.587 * f64::from(pixel[1])
            + 0.114 * f64::from(pixel[2]);
    }
    let alpha = f64::from(pixel[3]) / 255.0;
    let inv_white = 255.0 * (1.0 - alpha);
    let red = f64::from(pixel[0]) * alpha + inv_white;
    let green = f64::from(pixel[1]) * alpha + inv_white;
    let blue = f64::from(pixel[2]) * alpha + inv_white;

    0.299 * red + 0.587 * green + 0.114 * blue
}
