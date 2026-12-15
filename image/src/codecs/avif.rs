use std::path::Path;

use image::DynamicImage;
use ravif::{Img, RGBA8};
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
    let rgba = image.to_rgba8();
    let pixels: &[RGBA8] = rgba.as_raw().as_rgba();
    let image_ref = Img::new(pixels, rgba.width() as usize, rgba.height() as usize);

    let encoded = ravif::Encoder::new()
        .with_quality(f32::from(quality))
        .with_alpha_quality(f32::from(quality))
        .with_speed(map_avif_speed(effort))
        .encode_rgba(image_ref)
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
