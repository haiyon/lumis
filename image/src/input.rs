use std::io::Cursor;
use std::path::Path;

use image::{
    metadata::Orientation, AnimationDecoder, DynamicImage, GenericImageView, ImageDecoder,
};

use crate::api::{GlosoError, ImageFormat, ImageMetadata};
use crate::formats::{
    detect_format_from_bytes_or_path, read_bounded_input_bytes, validate_input_bytes,
};
use crate::limits::{
    decoder_limits, validate_decoder_resources, validate_metadata_size, EXIF_HEADER_PREFIX,
    MAX_ICC_BYTES,
};
use crate::metadata::extract_exif_from_bytes;

pub(crate) struct InspectedInput {
    pub metadata: ImageMetadata,
    pub image: DynamicImage,
    pub bytes: Vec<u8>,
    pub icc_profile: Option<Vec<u8>>,
    pub exif_payload: Option<Vec<u8>>,
    pub orientation: Orientation,
    pub is_animated: bool,
}

pub(crate) fn analyze_input(input: &Path) -> Result<ImageMetadata, GlosoError> {
    let bytes = read_bounded_input_bytes(input)?;
    let file_size = bytes.len() as u64;
    let detected_format = detect_format_from_bytes_or_path(&bytes, input)?;
    let precheck = validate_input_bytes(input, &bytes, detected_format)?;

    if let Some(info) = precheck {
        if let Some(has_alpha) = info.has_alpha_hint {
            let exif_payload = extract_exif_from_bytes(&bytes, detected_format)?;
            let orientation = orientation_from_exif(exif_payload.as_deref());
            let (width, height) = oriented_dimensions((info.width, info.height), orientation);
            return Ok(ImageMetadata {
                input_path: input.display().to_string(),
                detected_format,
                file_size,
                width,
                height,
                has_alpha,
            });
        }
    }

    inspect_bytes(input, bytes, detected_format).map(|inspected| inspected.metadata)
}

pub(crate) fn inspect_input(input: &Path) -> Result<InspectedInput, GlosoError> {
    let bytes = read_bounded_input_bytes(input)?;
    let detected_format = detect_format_from_bytes_or_path(&bytes, input)?;
    inspect_bytes(input, bytes, detected_format)
}

pub(crate) fn inspect_bytes_loaded(
    input: &Path,
    bytes: Vec<u8>,
    detected_format: ImageFormat,
) -> Result<InspectedInput, GlosoError> {
    inspect_bytes(input, bytes, detected_format)
}

fn inspect_bytes(
    input: &Path,
    bytes: Vec<u8>,
    detected_format: ImageFormat,
) -> Result<InspectedInput, GlosoError> {
    let file_size = bytes.len() as u64;
    let precheck = validate_input_bytes(input, &bytes, detected_format)?;
    let is_animated = precheck.is_some_and(|info| info.is_animated);

    let exif_payload = extract_exif_from_bytes(&bytes, detected_format)?;
    let (decoded_image, icc_profile, decoder_orientation) =
        load_image_from_bytes(input, &bytes, detected_format)?;

    let orientation = if decoder_orientation != Orientation::NoTransforms {
        decoder_orientation
    } else {
        orientation_from_exif(exif_payload.as_deref())
    };
    let (width, height) = oriented_dimensions(decoded_image.dimensions(), orientation);
    let has_alpha = decoded_image.color().has_alpha();

    Ok(InspectedInput {
        metadata: ImageMetadata {
            input_path: input.display().to_string(),
            detected_format,
            file_size,
            width,
            height,
            has_alpha,
        },
        image: decoded_image,
        bytes,
        icc_profile,
        exif_payload,
        orientation,
        is_animated,
    })
}

pub(crate) fn load_image_from_bytes(
    input: &Path,
    bytes: &[u8],
    detected_format: ImageFormat,
) -> Result<(DynamicImage, Option<Vec<u8>>, Orientation), GlosoError> {
    match detected_format {
        ImageFormat::Gif => return decode_gif_from_bytes(input, bytes),
        ImageFormat::WebP => return decode_webp_from_bytes(input, bytes),
        _ => {}
    }

    let image_format = match detected_format {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::WebP => image::ImageFormat::WebP,
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Avif => image::ImageFormat::Avif,
    };
    let mut image_reader = image::ImageReader::with_format(Cursor::new(bytes), image_format);
    image_reader.limits(decoder_limits());
    let mut decoder = image_reader.into_decoder().map_err(|error| {
        GlosoError::InvalidInput(format!(
            "decoder rejected {} under configured resource limits: {error}",
            input.display()
        ))
    })?;
    validate_decoder_resources(input, decoder.dimensions(), decoder.total_bytes())?;
    let _ = decoder.set_limits(decoder_limits());

    let icc_profile = decoder.icc_profile().ok().flatten();
    validate_metadata_size("ICC", icc_profile.as_deref(), MAX_ICC_BYTES)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);

    let image = DynamicImage::from_decoder(decoder).map_err(|error| {
        GlosoError::Compression(format!("failed to decode {}: {error}", input.display()))
    })?;

    Ok((image, icc_profile, orientation))
}

fn decode_gif_from_bytes(
    input: &Path,
    bytes: &[u8],
) -> Result<(DynamicImage, Option<Vec<u8>>, Orientation), GlosoError> {
    let mut decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(|error| {
        GlosoError::Compression(format!(
            "failed to create GIF decoder for {}: {error}",
            input.display()
        ))
    })?;
    validate_decoder_resources(input, decoder.dimensions(), decoder.total_bytes())?;
    let _ = decoder.set_limits(decoder_limits());
    let icc_profile = decoder.icc_profile().ok().flatten();
    validate_metadata_size("ICC", icc_profile.as_deref(), MAX_ICC_BYTES)?;
    let frame = decoder
        .into_frames()
        .next()
        .transpose()
        .map_err(|error| {
            GlosoError::Compression(format!(
                "failed to decode first GIF frame for {}: {error}",
                input.display()
            ))
        })?
        .ok_or_else(|| {
            GlosoError::Compression(format!("GIF contains no frames: {}", input.display()))
        })?;

    Ok((
        DynamicImage::ImageRgba8(frame.into_buffer()),
        icc_profile,
        Orientation::NoTransforms,
    ))
}

fn decode_webp_from_bytes(
    input: &Path,
    bytes: &[u8],
) -> Result<(DynamicImage, Option<Vec<u8>>, Orientation), GlosoError> {
    let mut decoder =
        image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).map_err(|error| {
            GlosoError::Compression(format!(
                "failed to create WebP decoder for {}: {error}",
                input.display()
            ))
        })?;
    validate_decoder_resources(input, decoder.dimensions(), decoder.total_bytes())?;
    let icc_profile = decoder.icc_profile().ok().flatten();
    validate_metadata_size("ICC", icc_profile.as_deref(), MAX_ICC_BYTES)?;

    if decoder.has_animation() {
        return Err(GlosoError::UnsupportedFormat(format!(
            "animated WebP input is unsupported: {}",
            input.display()
        )));
    }

    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let image = DynamicImage::from_decoder(decoder).map_err(|error| {
        GlosoError::Compression(format!("failed to decode {}: {error}", input.display()))
    })?;

    Ok((image, icc_profile, orientation))
}

pub(crate) fn orientation_from_exif(exif_payload: Option<&[u8]>) -> Orientation {
    let Some(bytes) = exif_payload else {
        return Orientation::NoTransforms;
    };
    let raw_tiff = bytes.strip_prefix(EXIF_HEADER_PREFIX).unwrap_or(bytes);
    Orientation::from_exif_chunk(raw_tiff).unwrap_or(Orientation::NoTransforms)
}

pub(crate) fn oriented_dimensions(
    (width, height): (u32, u32),
    orientation: Orientation,
) -> (u32, u32) {
    match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (height, width),
        _ => (width, height),
    }
}
