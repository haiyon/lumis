use std::fs;
use std::path::Path;

use image::{
    imageops::FilterType as ResizeFilterType, metadata::Orientation, DynamicImage, GenericImageView,
};

use crate::api::{
    CompressionEffort, CompressionOptions, CompressionResult, ImageFormat, LumisError,
};
use crate::codecs::{avif, gif, jpeg, png, webp};
use crate::formats::{
    detect_format_from_bytes_or_path, image_format_label, read_bounded_input_bytes,
    resolve_target_format, validate_input_bytes,
};
use crate::input::{inspect_bytes_loaded, orientation_from_exif, oriented_dimensions};
use crate::limits::validate_options;
use crate::metadata::{encode_exif_for_target, extract_exif_from_bytes, prepare_exif_for_output};
use crate::metrics::compute_quality_metrics;
use crate::output::{copy_original_to_output, StagedOutput};

struct PreparedImage {
    image: DynamicImage,
    width: u32,
    height: u32,
    icc_profile: Option<Vec<u8>>,
    exif_payload: Option<Vec<u8>>,
}

pub(crate) fn compress_image(
    input_path: String,
    output_path: String,
    options: CompressionOptions,
) -> Result<CompressionResult, LumisError> {
    crate::init_worker_pool_once();
    validate_options(&options)?;

    let input = Path::new(&input_path);
    let output = Path::new(&output_path);

    let raw_bytes = read_bounded_input_bytes(input)?;
    let original_file_size = raw_bytes.len() as u64;
    let detected_format = detect_format_from_bytes_or_path(&raw_bytes, input)?;
    let precheck = validate_input_bytes(input, &raw_bytes, detected_format)?;

    // Fast path: lossless PNG optimization or animated GIF optimization without full pixel decoding.
    if !options.compute_metrics {
        if let Some(info) = precheck {
            if let Some(has_alpha) = info.has_alpha_hint {
                let fast_target =
                    resolve_target_format(options.format, detected_format, output, has_alpha)?;
                if info.is_animated && fast_target != ImageFormat::Gif {
                    return Err(LumisError::UnsupportedFormat(format!(
                        "animated GIF input cannot be converted to {}; choose GIF output: {}",
                        image_format_label(fast_target),
                        input.display()
                    )));
                }

                let needs_resize = options
                    .max_dimension
                    .is_some_and(|max_dim| info.width.max(info.height) > max_dim);

                if detected_format == ImageFormat::Png
                    && fast_target == ImageFormat::Png
                    && !options.lossy_png
                    && !needs_resize
                {
                    let exif_payload = extract_exif_from_bytes(&raw_bytes, detected_format)?;
                    let orientation = orientation_from_exif(exif_payload.as_deref());
                    if orientation == Orientation::NoTransforms {
                        let staged = StagedOutput::reserve(output)?;
                        png::compress_png_file(
                            &raw_bytes,
                            staged.path(),
                            options.effort,
                            options.strip_metadata,
                            options.strip_exif,
                            options.strip_gps,
                            options.preserve_icc,
                        )?;
                        drop(raw_bytes);
                        let dims = oriented_dimensions((info.width, info.height), orientation);
                        return finalize_staged_result(
                            input_path,
                            output_path,
                            staged,
                            original_file_size,
                            detected_format,
                            fast_target,
                            dims,
                            dims,
                            &options,
                            None,
                        );
                    }
                } else if detected_format == ImageFormat::Gif
                    && fast_target == ImageFormat::Gif
                    && info.is_animated
                {
                    let staged = StagedOutput::reserve(output)?;
                    let output_dimensions = gif::compress_animated_gif(
                        &raw_bytes,
                        staged.path(),
                        options.max_dimension,
                        options.quality,
                        options.effort,
                    )?;
                    drop(raw_bytes);
                    return finalize_staged_result(
                        input_path,
                        output_path,
                        staged,
                        original_file_size,
                        detected_format,
                        fast_target,
                        (info.width, info.height),
                        output_dimensions,
                        &options,
                        None,
                    );
                }
            }
        }
    }

    let inspected = inspect_bytes_loaded(input, raw_bytes, detected_format)?;
    let target_format = resolve_target_format(
        options.format,
        inspected.metadata.detected_format,
        output,
        inspected.metadata.has_alpha,
    )?;

    if inspected.is_animated && target_format != ImageFormat::Gif {
        return Err(LumisError::UnsupportedFormat(format!(
            "animated GIF input cannot be converted to {}; choose GIF output: {}",
            image_format_label(target_format),
            input.display()
        )));
    }

    let staged = StagedOutput::reserve(output)?;
    let prepared_image = prepare_image(
        inspected.image,
        inspected.icc_profile,
        inspected.exif_payload,
        inspected.orientation,
        options.max_dimension,
        options.effort,
    );
    let mut output_dimensions = (prepared_image.width, prepared_image.height);
    let can_optimize_existing_png = target_format == ImageFormat::Png
        && !options.lossy_png
        && inspected.metadata.detected_format == ImageFormat::Png
        && inspected.orientation == Orientation::NoTransforms
        && output_dimensions == (inspected.metadata.width, inspected.metadata.height);

    let strip_exif = options.strip_metadata || options.strip_exif;
    let final_exif = prepare_exif_for_output(
        &inspected.bytes,
        inspected.metadata.detected_format,
        prepared_image.exif_payload,
        strip_exif,
        options.strip_gps,
        inspected.orientation,
    )?;
    let encoded_exif = encode_exif_for_target(final_exif.as_deref(), target_format)?;

    let keep_source_bytes_for_encoder = can_optimize_existing_png
        || (target_format == ImageFormat::Gif
            && inspected.metadata.detected_format == ImageFormat::Gif
            && inspected.is_animated);
    let source_bytes = if keep_source_bytes_for_encoder {
        Some(inspected.bytes)
    } else {
        drop(inspected.bytes);
        None
    };

    let icc_ref = if options.preserve_icc && !options.strip_metadata {
        prepared_image.icc_profile.as_deref()
    } else {
        None
    };
    let exif_ref = encoded_exif.as_deref();

    match target_format {
        ImageFormat::Jpeg => jpeg::compress_jpeg(
            &prepared_image.image,
            icc_ref,
            exif_ref,
            staged.path(),
            options.quality,
            options.effort,
        )?,
        ImageFormat::Png => {
            if options.lossy_png {
                png::compress_png_lossy(
                    &prepared_image.image,
                    icc_ref,
                    exif_ref,
                    staged.path(),
                    options.quality,
                    options.effort,
                )?;
            } else if can_optimize_existing_png {
                png::compress_png_file(
                    source_bytes.as_deref().unwrap_or(&[]),
                    staged.path(),
                    options.effort,
                    options.strip_metadata,
                    options.strip_exif,
                    options.strip_gps,
                    options.preserve_icc,
                )?;
            } else {
                png::compress_png_image(
                    &prepared_image.image,
                    icc_ref,
                    exif_ref,
                    staged.path(),
                    options.effort,
                )?;
            }
        }
        ImageFormat::WebP => webp::compress_webp(
            &prepared_image.image,
            icc_ref,
            exif_ref,
            staged.path(),
            options.quality,
            options.effort,
        )?,
        ImageFormat::Avif => avif::compress_avif(
            &prepared_image.image,
            icc_ref,
            exif_ref,
            staged.path(),
            options.quality,
            options.effort,
        )?,
        ImageFormat::Gif => {
            if inspected.metadata.detected_format == ImageFormat::Gif && inspected.is_animated {
                output_dimensions = gif::compress_animated_gif(
                    source_bytes.as_deref().unwrap_or(&[]),
                    staged.path(),
                    options.max_dimension,
                    options.quality,
                    options.effort,
                )?;
            } else {
                gif::compress_static_gif(
                    &prepared_image.image,
                    staged.path(),
                    options.quality,
                    options.effort,
                )?;
            }
        }
    }
    drop(source_bytes);

    finalize_staged_result(
        input_path,
        output_path,
        staged,
        inspected.metadata.file_size,
        inspected.metadata.detected_format,
        target_format,
        (inspected.metadata.width, inspected.metadata.height),
        output_dimensions,
        &options,
        options.compute_metrics.then_some(&prepared_image.image),
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_staged_result(
    input_path: String,
    output_path: String,
    staged: StagedOutput,
    original_file_size: u64,
    detected_format: ImageFormat,
    target_format: ImageFormat,
    original_dimensions: (u32, u32),
    output_dimensions: (u32, u32),
    options: &CompressionOptions,
    metric_reference: Option<&DynamicImage>,
) -> Result<CompressionResult, LumisError> {
    let input = Path::new(&input_path);
    let output = Path::new(&output_path);
    let staged_size = fs::metadata(staged.path())?.len();
    let skipped_because_larger = should_keep_original(
        original_file_size,
        staged_size,
        detected_format,
        target_format,
        original_dimensions,
        output_dimensions,
        options.prefer_smaller_output
            && options.preserve_icc
            && !options.strip_metadata
            && !options.strip_exif
            && !options.strip_gps,
    );

    if skipped_because_larger {
        staged.discard()?;
        copy_original_to_output(input, output)?;
    } else {
        staged.commit_to(output)?;
    }

    let optimized_size = if skipped_because_larger {
        original_file_size
    } else {
        fs::metadata(output)?.len()
    };

    let savings_bytes = original_file_size as i64 - optimized_size as i64;
    let savings_percent = if original_file_size > 0 {
        savings_bytes as f64 / original_file_size as f64 * 100.0
    } else {
        0.0
    };
    let (ssim, psnr) = if let Some(reference) = metric_reference {
        compute_quality_metrics(reference, output, target_format)
    } else {
        (None, None)
    };

    Ok(CompressionResult {
        input_path,
        output_path,
        output_format: target_format,
        original_size: original_file_size,
        optimized_size,
        savings_bytes,
        savings_percent,
        width: output_dimensions.0,
        height: output_dimensions.1,
        ssim,
        psnr,
        skipped_because_larger,
    })
}

fn resize_filter_for_effort(effort: CompressionEffort) -> ResizeFilterType {
    match effort {
        CompressionEffort::Fast => ResizeFilterType::Triangle,
        CompressionEffort::Balanced => ResizeFilterType::CatmullRom,
        CompressionEffort::Best => ResizeFilterType::Lanczos3,
    }
}

fn prepare_image(
    mut decoded: DynamicImage,
    icc_profile: Option<Vec<u8>>,
    exif_payload: Option<Vec<u8>>,
    orientation: Orientation,
    max_dimension: Option<u32>,
    effort: CompressionEffort,
) -> PreparedImage {
    if orientation != Orientation::NoTransforms {
        decoded.apply_orientation(orientation);
    }

    let original_dimensions = decoded.dimensions();
    if let Some(max_dimension) = max_dimension {
        let longest_edge = original_dimensions.0.max(original_dimensions.1);
        if longest_edge > max_dimension {
            let filter = resize_filter_for_effort(effort);
            let resized = decoded.resize(max_dimension, max_dimension, filter);
            let (width, height) = resized.dimensions();
            return PreparedImage {
                image: resized,
                width,
                height,
                icc_profile,
                exif_payload,
            };
        }
    }

    PreparedImage {
        image: decoded,
        width: original_dimensions.0,
        height: original_dimensions.1,
        icc_profile,
        exif_payload,
    }
}

pub(crate) fn should_keep_original(
    original_size: u64,
    staged_size: u64,
    detected_format: ImageFormat,
    target_format: ImageFormat,
    original_dimensions: (u32, u32),
    output_dimensions: (u32, u32),
    prefer_smaller_output: bool,
) -> bool {
    prefer_smaller_output
        && target_format == detected_format
        && output_dimensions == original_dimensions
        && staged_size >= original_size
}
