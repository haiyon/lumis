use std::path::Path;

use image::DynamicImage;
use mozjpeg::{ColorSpace, Compress};

use crate::api::{CompressionEffort, LumisError};
use crate::codecs::pixels::flattened_rgb;
use crate::limits::{validate_image_dimensions, MAX_JPEG_APP1_PAYLOAD_BYTES};
use crate::output::write_staged_bytes;

pub(crate) fn compress_jpeg(
    image: &DynamicImage,
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
    output: &Path,
    quality: u8,
    effort: CompressionEffort,
) -> Result<(), LumisError> {
    validate_image_dimensions("JPEG encoding", image.width(), image.height())?;
    if let Some(exif_data) = exif {
        if exif_data.len() > MAX_JPEG_APP1_PAYLOAD_BYTES {
            return Err(LumisError::InvalidInput(format!(
                "EXIF metadata ({} bytes) exceeds JPEG APP1 segment limit ({MAX_JPEG_APP1_PAYLOAD_BYTES} bytes)",
                exif_data.len()
            )));
        }
    }

    let rgb = flattened_rgb(image);
    let (width, height) = rgb.dimensions();

    let mut compressor = Compress::new(ColorSpace::JCS_RGB);
    compressor.set_size(width as usize, height as usize);
    compressor.set_quality(f32::from(quality));
    compressor.set_optimize_coding(true);

    if quality >= 95 && effort != CompressionEffort::Fast {
        // Use 4:4:4 chroma sampling at near-lossless quality to keep sharp color edges on text and UI.
        compressor.set_chroma_sampling_pixel_sizes((1, 1), (1, 1));
    }

    if effort != CompressionEffort::Fast {
        compressor.set_progressive_mode();
    }
    if effort == CompressionEffort::Best {
        compressor.set_optimize_scans(true);
    }

    let mut started = compressor
        .start_compress(Vec::new())
        .map_err(|error| LumisError::Compression(format!("JPEG encoding failed: {error}")))?;

    if let Some(icc_data) = icc {
        started.write_icc_profile(icc_data);
    }

    if let Some(exif_data) = exif {
        started.write_marker(mozjpeg::Marker::APP(1), exif_data);
    }

    started
        .write_scanlines(rgb.as_raw())
        .map_err(|error| LumisError::Compression(format!("JPEG scanline write failed: {error}")))?;

    let jpeg = started
        .finish()
        .map_err(|error| LumisError::Compression(format!("JPEG finalize failed: {error}")))?;

    write_staged_bytes(output, &jpeg)
}
