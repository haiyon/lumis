use std::fs;
use std::io::Read;
use std::path::Path;

use crate::api::{GlosoError, ImageFormat};
use crate::limits::{validate_image_dimensions, MAX_INPUT_BYTES};
use crate::probe::{is_avif_signature, precheck_container_metadata, ContainerPrecheck};

pub(crate) fn validate_input_path(input: &Path) -> Result<(), GlosoError> {
    if !input.exists() {
        return Err(GlosoError::InvalidInput(format!(
            "input file does not exist: {}",
            input.display()
        )));
    }

    if !input.is_file() {
        return Err(GlosoError::InvalidInput(format!(
            "input path is not a file: {}",
            input.display()
        )));
    }

    Ok(())
}

pub(crate) fn read_bounded_input_bytes(input: &Path) -> Result<Vec<u8>, GlosoError> {
    validate_input_path(input)?;
    let file_size = fs::metadata(input)?.len();
    if file_size > MAX_INPUT_BYTES {
        return Err(GlosoError::InvalidInput(format!(
            "input file exceeds the {MAX_INPUT_BYTES}-byte limit: {}",
            input.display()
        )));
    }

    let mut file = fs::File::open(input)?;
    let mut bytes = Vec::with_capacity((file_size as usize).min(MAX_INPUT_BYTES as usize));
    let limited = (&mut file).take(MAX_INPUT_BYTES + 1);
    let mut reader = std::io::BufReader::new(limited);
    reader.read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(GlosoError::InvalidInput(format!(
            "input file exceeds the {MAX_INPUT_BYTES}-byte limit: {}",
            input.display()
        )));
    }

    Ok(bytes)
}

#[cfg(test)]
pub(crate) fn validate_input_resources(
    input: &Path,
    format: ImageFormat,
) -> Result<(), GlosoError> {
    let bytes = read_bounded_input_bytes(input)?;
    validate_input_bytes(input, &bytes, format).map(|_| ())
}

pub(crate) fn validate_input_bytes(
    input: &Path,
    bytes: &[u8],
    format: ImageFormat,
) -> Result<Option<ContainerPrecheck>, GlosoError> {
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(GlosoError::InvalidInput(format!(
            "input file exceeds the {MAX_INPUT_BYTES}-byte limit: {}",
            input.display()
        )));
    }

    let precheck = precheck_container_metadata(bytes, format)?;
    if format == ImageFormat::Avif && precheck.is_none() {
        return Err(GlosoError::InvalidInput(format!(
            "AVIF input lacks verifiable container dimensions before decoding: {}",
            input.display()
        )));
    }
    if let Some(info) = precheck {
        let context = format!("input {}", input.display());
        validate_image_dimensions(&context, info.width, info.height)?;

        if info.is_animated {
            match format {
                ImageFormat::Gif => {}
                ImageFormat::Png => {
                    return Err(GlosoError::UnsupportedFormat(format!(
                        "animated PNG (APNG) input is unsupported: {}",
                        input.display()
                    )));
                }
                ImageFormat::WebP => {
                    return Err(GlosoError::UnsupportedFormat(format!(
                        "animated WebP input is unsupported: {}",
                        input.display()
                    )));
                }
                _ => {
                    return Err(GlosoError::UnsupportedFormat(format!(
                        "animated image input is unsupported: {}",
                        input.display()
                    )));
                }
            }
        }
    }

    Ok(precheck)
}

#[cfg(test)]
pub(crate) fn detect_format(path: &Path) -> Result<ImageFormat, GlosoError> {
    if let Some(format) = detect_format_from_signature(path)? {
        return Ok(format);
    }

    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| {
            GlosoError::UnsupportedFormat(format!("missing file extension for {}", path.display()))
        })?;

    detect_format_from_extension(&extension)
}

pub(crate) fn detect_format_from_bytes_or_path(
    bytes: &[u8],
    path: &Path,
) -> Result<ImageFormat, GlosoError> {
    if let Some(format) = detect_format_from_header(bytes) {
        return Ok(format);
    }

    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| {
            GlosoError::UnsupportedFormat(format!("missing file extension for {}", path.display()))
        })?;

    detect_format_from_extension(&extension)
}

#[cfg(test)]
pub(crate) fn detect_format_from_signature(path: &Path) -> Result<Option<ImageFormat>, GlosoError> {
    const SIGNATURE_READ_SIZE: usize = 32;

    let mut file = fs::File::open(path)?;
    let mut bytes = [0_u8; SIGNATURE_READ_SIZE];
    let bytes_read = file.read(&mut bytes)?;
    Ok(detect_format_from_header(&bytes[..bytes_read]))
}

pub(crate) fn detect_format_from_header(header: &[u8]) -> Option<ImageFormat> {
    let probe = &header[..header.len().min(64)];
    if probe.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(ImageFormat::Png);
    }
    if probe.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageFormat::Jpeg);
    }
    if probe.starts_with(b"GIF87a") || probe.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if probe.len() >= 12 && &probe[0..4] == b"RIFF" && &probe[8..12] == b"WEBP" {
        return Some(ImageFormat::WebP);
    }
    if is_avif_signature(probe) {
        return Some(ImageFormat::Avif);
    }
    None
}

pub(crate) fn detect_format_from_extension(extension: &str) -> Result<ImageFormat, GlosoError> {
    match extension {
        "png" => Ok(ImageFormat::Png),
        "jpg" | "jpeg" | "jpe" | "jfif" => Ok(ImageFormat::Jpeg),
        "gif" => Ok(ImageFormat::Gif),
        "webp" => Ok(ImageFormat::WebP),
        "avif" => Ok(ImageFormat::Avif),
        _ => Err(GlosoError::UnsupportedFormat(format!(
            "Gloso currently supports png, jpeg, gif, webp, and avif inputs, got .{extension}"
        ))),
    }
}

pub(crate) fn supports_output_format(_format: ImageFormat) -> bool {
    true
}

pub(crate) fn fallback_static_output_format(has_alpha: bool) -> ImageFormat {
    if has_alpha {
        ImageFormat::Png
    } else {
        ImageFormat::Jpeg
    }
}

pub(crate) fn resolve_target_format(
    requested: Option<ImageFormat>,
    detected: ImageFormat,
    output: &Path,
    has_alpha: bool,
) -> Result<ImageFormat, GlosoError> {
    if let Some(format) = requested {
        if supports_output_format(format) {
            return Ok(format);
        }

        return Err(GlosoError::UnsupportedFormat(format!(
            "{} output is currently unsupported",
            image_format_label(format)
        )));
    }

    let format_from_output_path = output
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .and_then(|extension| detect_format_from_extension(&extension).ok())
        .filter(|format| supports_output_format(*format));

    if let Some(format) = format_from_output_path {
        return Ok(format);
    }

    if supports_output_format(detected) {
        return Ok(detected);
    }

    Ok(fallback_static_output_format(has_alpha))
}

pub(crate) fn image_format_label(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WebP",
        ImageFormat::Avif => "AVIF",
    }
}
