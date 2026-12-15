use std::path::Path;

use image::Limits;

use crate::api::{CompressionOptions, LumisError};

pub(crate) const EXIF_HEADER_PREFIX: &[u8] = b"Exif\0\0";
// Generous desktop safety bounds that support ultra-tall captures and high-megapixel photos
// while still guarding against decompression bombs and address-space exhaustion.
pub(crate) const MAX_INPUT_BYTES: u64 = 512 * 1024 * 1024;
pub(crate) const MAX_IMAGE_WIDTH: u32 = 65_535;
pub(crate) const MAX_IMAGE_HEIGHT: u32 = 65_535;
pub(crate) const MAX_IMAGE_PIXELS: u64 = 256_000_000;
pub(crate) const MAX_DECODED_WORKING_SET_BYTES: u64 = 1024 * 1024 * 1024;
pub(crate) const MAX_WEBP_DIMENSION: u32 = 16_383;
pub(crate) const MAX_ICC_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_EXIF_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_JPEG_APP1_PAYLOAD_BYTES: usize = 65_533;
pub(crate) const MAX_QUALITY_METRIC_PIXELS: u64 = 16_000_000;

pub(crate) fn decoder_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_WIDTH);
    limits.max_image_height = Some(MAX_IMAGE_HEIGHT);
    limits.max_alloc = Some(MAX_DECODED_WORKING_SET_BYTES);
    limits
}

pub(crate) fn image_pixel_count((width, height): (u32, u32)) -> Option<u64> {
    u64::from(width).checked_mul(u64::from(height))
}

pub(crate) fn validate_image_dimensions(
    context: &str,
    width: u32,
    height: u32,
) -> Result<(), LumisError> {
    if width == 0 || height == 0 {
        return Err(LumisError::InvalidInput(format!(
            "{context} dimensions {width}x{height} must be non-zero"
        )));
    }
    let pixels = image_pixel_count((width, height)).ok_or_else(|| {
        LumisError::InvalidInput(format!("{context} dimensions overflow pixel count"))
    })?;
    let decoded_bytes = pixels.checked_mul(4).ok_or_else(|| {
        LumisError::InvalidInput(format!("{context} dimensions overflow working-set size"))
    })?;

    if width > MAX_IMAGE_WIDTH || height > MAX_IMAGE_HEIGHT {
        return Err(LumisError::InvalidInput(format!(
            "{context} dimensions {width}x{height} exceed the {MAX_IMAGE_WIDTH}x{MAX_IMAGE_HEIGHT} limit"
        )));
    }
    if pixels > MAX_IMAGE_PIXELS {
        return Err(LumisError::InvalidInput(format!(
            "{context} has {pixels} pixels, exceeding the {MAX_IMAGE_PIXELS}-pixel limit"
        )));
    }
    if decoded_bytes > MAX_DECODED_WORKING_SET_BYTES {
        return Err(LumisError::InvalidInput(format!(
            "{context} needs {decoded_bytes} decoded bytes, exceeding the {MAX_DECODED_WORKING_SET_BYTES}-byte limit"
        )));
    }

    Ok(())
}

pub(crate) fn validate_decoder_resources(
    input: &Path,
    dimensions: (u32, u32),
    decoded_bytes: u64,
) -> Result<(), LumisError> {
    let context = format!("input {}", input.display());
    validate_image_dimensions(&context, dimensions.0, dimensions.1)?;
    if decoded_bytes > MAX_DECODED_WORKING_SET_BYTES {
        return Err(LumisError::InvalidInput(format!(
            "{context} needs {decoded_bytes} decoded bytes, exceeding the {MAX_DECODED_WORKING_SET_BYTES}-byte limit"
        )));
    }
    Ok(())
}

pub(crate) fn validate_metadata_size(
    kind: &str,
    bytes: Option<&[u8]>,
    limit: usize,
) -> Result<(), LumisError> {
    if let Some(bytes) = bytes {
        if bytes.len() > limit {
            return Err(LumisError::InvalidInput(format!(
                "{kind} metadata exceeds the {limit}-byte limit"
            )));
        }
    }
    Ok(())
}

pub(crate) fn validate_options(options: &CompressionOptions) -> Result<(), LumisError> {
    validate_quality(options.quality)?;
    validate_max_dimension(options.max_dimension)?;
    Ok(())
}

pub(crate) fn validate_quality(quality: u8) -> Result<(), LumisError> {
    if !(1..=100).contains(&quality) {
        return Err(LumisError::InvalidInput(format!(
            "quality must be between 1 and 100, got {quality}"
        )));
    }

    Ok(())
}

pub(crate) fn validate_max_dimension(max_dimension: Option<u32>) -> Result<(), LumisError> {
    if max_dimension == Some(0) {
        return Err(LumisError::InvalidInput(
            "max_dimension must be greater than 0 when provided".to_string(),
        ));
    }

    Ok(())
}
