use std::borrow::Cow;
use std::path::Path;

use image::{ColorType, DynamicImage};
use img_parts::{webp::WebP, Bytes, ImageEXIF, ImageICC};

use crate::api::LumisError;
use crate::limits::{validate_image_dimensions, MAX_WEBP_DIMENSION};
use crate::output::write_staged_bytes;

pub(crate) fn compress_webp(
    image: &DynamicImage,
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
    output: &Path,
    quality: u8,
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

    let webp_data = encoder
        .encode_simple(false, f32::from(quality))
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
