use std::borrow::Cow;
use std::path::Path;

use image::{DynamicImage, RgbImage};
use ravif::{Img, RGB8, RGBA8};
use rgb::FromSlice;

use crate::api::{CompressionEffort, LumisError};
use crate::codecs::avif_metadata::mux_avif_metadata;
use crate::limits::validate_image_dimensions;
use crate::output::write_staged_bytes;

pub(crate) fn compress_avif(
    image: &DynamicImage,
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
    output: &Path,
    quality: u8,
    effort: CompressionEffort,
) -> Result<(), LumisError> {
    validate_image_dimensions("AVIF encoding", image.width(), image.height())?;

    let alpha_quality = if quality >= 95 { 100 } else { quality };
    let encoder = ravif::Encoder::new()
        .with_quality(f32::from(quality))
        .with_alpha_quality(f32::from(alpha_quality))
        .with_speed(map_avif_speed(effort));

    let encoded = if image.color().has_alpha() {
        let rgba = image.to_rgba8();
        let pixels: &[RGBA8] = rgba.as_raw().as_rgba();
        let image_ref = Img::new(pixels, rgba.width() as usize, rgba.height() as usize);
        encoder.encode_rgba(image_ref)
    } else {
        let rgb: Cow<'_, RgbImage> = match image {
            DynamicImage::ImageRgb8(existing) => Cow::Borrowed(existing),
            _ => Cow::Owned(image.to_rgb8()),
        };
        let pixels: &[RGB8] = rgb.as_raw().as_rgb();
        let image_ref = Img::new(pixels, rgb.width() as usize, rgb.height() as usize);
        encoder.encode_rgb(image_ref)
    }
    .map_err(|error| LumisError::Compression(format!("AVIF encoding failed: {error:?}")))?;

    let final_bytes = mux_avif_metadata(&encoded.avif_file, icc, exif)?;
    write_staged_bytes(output, &final_bytes)
}

fn map_avif_speed(effort: CompressionEffort) -> u8 {
    match effort {
        CompressionEffort::Fast => 8,
        CompressionEffort::Balanced => 5,
        CompressionEffort::Best => 2,
    }
}
