use std::io::Cursor;
use std::path::Path;

use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::imageops::{resize, FilterType};
use image::{AnimationDecoder, DynamicImage, Frame, GenericImageView, ImageDecoder};

use crate::api::{CompressionEffort, LumisError};
use crate::limits::{decoder_limits, validate_image_dimensions};
use crate::output::write_staged_bytes;

const MAX_GIF_FRAMES: usize = 1_000;

pub(crate) fn compress_static_gif(
    image: &DynamicImage,
    output: &Path,
    quality: u8,
    effort: CompressionEffort,
) -> Result<(), LumisError> {
    let (width, height) = image.dimensions();
    validate_image_dimensions("GIF encoding", width, height)?;

    let rgba = image.to_rgba8();
    let frame = Frame::new(rgba);
    let speed = gif_quantization_speed(quality, effort);

    let mut buffer = Vec::new();
    {
        let mut encoder = GifEncoder::new_with_speed(&mut buffer, speed);
        encoder
            .encode_frame(frame)
            .map_err(|error| LumisError::Compression(format!("GIF encoding failed: {error}")))?;
    }

    write_staged_bytes(output, &buffer)
}

pub(crate) fn compress_animated_gif(
    input_bytes: &[u8],
    output: &Path,
    max_dimension: Option<u32>,
    quality: u8,
    effort: CompressionEffort,
) -> Result<(u32, u32), LumisError> {
    let mut decoder = GifDecoder::new(Cursor::new(input_bytes))
        .map_err(|error| LumisError::Compression(format!("GIF decode failed: {error}")))?;
    let (src_width, src_height) = decoder.dimensions();
    validate_image_dimensions("animated GIF decoding", src_width, src_height)?;
    let _ = decoder.set_limits(decoder_limits());

    let (target_width, target_height) =
        compute_target_dimensions(src_width, src_height, max_dimension);
    let needs_resize = (target_width, target_height) != (src_width, src_height);
    let filter = resize_filter(effort);

    let mut optimized_frames = Vec::new();
    for frame_result in decoder.into_frames() {
        if optimized_frames.len() >= MAX_GIF_FRAMES {
            return Err(LumisError::InvalidInput(format!(
                "animated GIF exceeds the {MAX_GIF_FRAMES}-frame limit"
            )));
        }

        let frame = frame_result.map_err(|error| {
            LumisError::Compression(format!("GIF frame decode failed: {error}"))
        })?;
        let delay = frame.delay();
        let buffer = frame.into_buffer();

        let out_buffer = if needs_resize {
            resize(&buffer, target_width, target_height, filter)
        } else {
            buffer
        };

        optimized_frames.push(Frame::from_parts(out_buffer, 0, 0, delay));
    }

    if optimized_frames.is_empty() {
        return Err(LumisError::InvalidInput(
            "animated GIF contains no decodable frames".to_string(),
        ));
    }

    let speed = gif_quantization_speed(quality, effort);
    let repeat = detect_gif_repeat(input_bytes);
    let mut encoded = Vec::new();
    {
        let mut encoder = GifEncoder::new_with_speed(&mut encoded, speed);
        if let Some(repeat) = repeat {
            encoder.set_repeat(repeat).map_err(|error| {
                LumisError::Compression(format!("GIF repeat setup failed: {error}"))
            })?;
        }
        encoder.encode_frames(optimized_frames).map_err(|error| {
            LumisError::Compression(format!("animated GIF encode failed: {error}"))
        })?;
    }

    write_staged_bytes(output, &encoded)?;
    Ok((target_width, target_height))
}

pub(crate) fn detect_gif_repeat(input_bytes: &[u8]) -> Option<Repeat> {
    const NETSCAPE_SIGNATURE: &[u8] = b"\x21\xff\x0bNETSCAPE2.0\x03\x01";
    const ANIMEXTS_SIGNATURE: &[u8] = b"\x21\xff\x0bANIMEXTS1.0\x03\x01";

    for signature in [NETSCAPE_SIGNATURE, ANIMEXTS_SIGNATURE] {
        if let Some(pos) = input_bytes
            .windows(signature.len() + 2)
            .position(|window| window.starts_with(signature))
        {
            let count = u16::from_le_bytes([
                input_bytes[pos + signature.len()],
                input_bytes[pos + signature.len() + 1],
            ]);
            return Some(if count == 0 {
                Repeat::Infinite
            } else {
                Repeat::Finite(count)
            });
        }
    }
    None
}

fn gif_quantization_speed(quality: u8, effort: CompressionEffort) -> i32 {
    let base = match effort {
        CompressionEffort::Best => 1,
        CompressionEffort::Balanced => 10,
        CompressionEffort::Fast => 20,
    };
    let quality_penalty = i32::from(100_u8.saturating_sub(quality)) / 10;
    (base + quality_penalty).clamp(1, 30)
}

fn resize_filter(effort: CompressionEffort) -> FilterType {
    match effort {
        CompressionEffort::Fast => FilterType::Triangle,
        CompressionEffort::Balanced => FilterType::CatmullRom,
        CompressionEffort::Best => FilterType::Lanczos3,
    }
}

fn compute_target_dimensions(width: u32, height: u32, max_dimension: Option<u32>) -> (u32, u32) {
    let Some(max_dim) = max_dimension else {
        return (width, height);
    };
    let longest = width.max(height);
    if longest <= max_dim || longest == 0 {
        return (width, height);
    }
    let scale = f64::from(max_dim) / f64::from(longest);
    let new_w = ((f64::from(width) * scale).round() as u32).max(1);
    let new_h = ((f64::from(height) * scale).round() as u32).max(1);
    (new_w, new_h)
}
