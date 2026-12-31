use std::borrow::Cow;
use std::path::Path;

use image::{ColorType, DynamicImage};
use img_parts::{webp::WebP, Bytes, ImageEXIF, ImageICC};

use crate::api::{CompressionEffort, LumisError};
use crate::limits::{validate_image_dimensions, MAX_WEBP_DIMENSION};
use crate::output::write_staged_bytes;

pub(crate) fn compress_webp(
    image: &DynamicImage,
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
    output: &Path,
    quality: u8,
    effort: CompressionEffort,
) -> Result<(), LumisError> {
    validate_image_dimensions("WebP encoding", image.width(), image.height())?;
    if image.width() > MAX_WEBP_DIMENSION || image.height() > MAX_WEBP_DIMENSION {
        return Err(LumisError::InvalidInput(format!(
            "WebP encoding dimensions {}x{} exceed the WebP format limit of {MAX_WEBP_DIMENSION}x{MAX_WEBP_DIMENSION}",
            image.width(),
            image.height()
        )));
    }

    // webp::Encoder::from_image only supports Rgb8 and Rgba8; normalize grayscale/16-bit formats.
    let normalized: Cow<'_, DynamicImage> = match image.color() {
        ColorType::Rgb8 | ColorType::Rgba8 => Cow::Borrowed(image),
        color if color.has_alpha() => Cow::Owned(DynamicImage::ImageRgba8(image.to_rgba8())),
        _ => Cow::Owned(DynamicImage::ImageRgb8(image.to_rgb8())),
    };

    let encoder = webp::Encoder::from_image(normalized.as_ref()).map_err(|error| {
        LumisError::Compression(format!("failed to create WebP encoder: {error}"))
    })?;

    let config = build_webp_config(quality, effort)?;

    let webp_data = encoder
        .encode_advanced(&config)
        .map_err(|error| LumisError::Compression(format!("WebP encoding failed: {error:?}")))?;
    let mut final_data: Vec<u8> = webp_data.to_vec();

    if icc.is_some() || exif.is_some() {
        let mut webp_img = WebP::from_bytes(Bytes::from(final_data)).map_err(|error| {
            LumisError::Compression(format!("failed to parse encoded WebP metadata: {error}"))
        })?;
        if let Some(icc_data) = icc {
            webp_img.set_icc_profile(Some(Bytes::copy_from_slice(icc_data)));
        }
        if let Some(exif_data) = exif {
            webp_img.set_exif(Some(Bytes::copy_from_slice(exif_data)));
        }

        let mut out = Vec::new();
        webp_img.encoder().write_to(&mut out).map_err(|error| {
            LumisError::Compression(format!("failed to embed WebP metadata: {error}"))
        })?;
        final_data = out;
    }

    write_staged_bytes(output, &final_data)
}

pub(crate) fn build_webp_config(
    quality: u8,
    effort: CompressionEffort,
) -> Result<webp::WebPConfig, LumisError> {
    let mut config = webp::WebPConfig::new().map_err(|_| {
        LumisError::Compression("failed to initialize WebP encoder config".to_string())
    })?;

    let lossless = quality >= 100;
    config.lossless = i32::from(lossless);
    config.quality = f32::from(quality);
    config.method = map_webp_method(effort);
    config.alpha_compression = 1;
    config.alpha_filtering = i32::from(effort != CompressionEffort::Fast);
    config.alpha_quality = if lossless || quality >= 95 {
        100
    } else {
        i32::from(quality)
    };
    config.exact = i32::from(lossless);
    config.use_sharp_yuv = i32::from(!lossless && effort != CompressionEffort::Fast);

    Ok(config)
}

fn map_webp_method(effort: CompressionEffort) -> i32 {
    match effort {
        CompressionEffort::Fast => 2,
        CompressionEffort::Balanced => 4,
        CompressionEffort::Best => 6,
    }
}
