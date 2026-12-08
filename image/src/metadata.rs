use image::metadata::Orientation;

use crate::api::{GlosoError, ImageFormat};
use crate::limits::{
    validate_metadata_size, EXIF_HEADER_PREFIX, MAX_EXIF_BYTES, MAX_JPEG_APP1_PAYLOAD_BYTES,
};

pub(crate) fn extract_exif_from_bytes(
    bytes: &[u8],
    detected_format: ImageFormat,
) -> Result<Option<Vec<u8>>, GlosoError> {
    let exif = match detected_format {
        ImageFormat::Jpeg => extract_jpeg_exif(bytes),
        ImageFormat::Png => extract_png_exif(bytes),
        ImageFormat::WebP => extract_webp_exif(bytes),
        ImageFormat::Avif => little_exif::metadata::Metadata::new_from_vec(
            &bytes.to_vec(),
            little_exif::filetype::FileExtension::HEIF,
        )
        .ok()
        .and_then(|meta| meta.encode().ok()),
        ImageFormat::Gif => None,
    };
    validate_metadata_size("EXIF", exif.as_deref(), MAX_EXIF_BYTES)?;
    Ok(exif)
}

fn extract_jpeg_exif(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 4 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return None;
    }

    let mut offset = 2_usize;
    while offset < bytes.len() {
        while offset < bytes.len() && bytes[offset] != 0xff {
            offset += 1;
        }
        while offset < bytes.len() && bytes[offset] == 0xff {
            offset += 1;
        }
        if offset >= bytes.len() {
            return None;
        }
        let marker = bytes[offset];
        offset += 1;

        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        if marker == 0x00 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }

        if offset + 2 > bytes.len() {
            return None;
        }
        let segment_len = usize::from(u16::from_be_bytes([bytes[offset], bytes[offset + 1]]));
        if segment_len < 2 || offset + segment_len > bytes.len() {
            return None;
        }

        if marker == 0xe1 {
            let payload = &bytes[offset + 2..offset + segment_len];
            if let Some(exif_body) = payload.strip_prefix(EXIF_HEADER_PREFIX) {
                return Some(exif_body.to_vec());
            }
        }

        offset += segment_len;
    }

    None
}

fn extract_png_exif(bytes: &[u8]) -> Option<Vec<u8>> {
    png_chunk_payload(bytes, b"eXIf").map(<[u8]>::to_vec)
}

pub(crate) fn png_chunk_payload<'a>(bytes: &'a [u8], target: &[u8; 4]) -> Option<&'a [u8]> {
    const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < PNG_SIGNATURE.len() || &bytes[..8] != PNG_SIGNATURE {
        return None;
    }

    let mut offset = 8_usize;
    while offset.saturating_add(12) <= bytes.len() {
        let len = u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) as usize;
        let chunk_type = &bytes[offset + 4..offset + 8];
        let data_start = offset + 8;
        let data_end = data_start.checked_add(len)?;
        let next_offset = data_end.checked_add(4)?;
        if next_offset > bytes.len() {
            return None;
        }
        if chunk_type == target {
            return Some(&bytes[data_start..data_end]);
        }
        if chunk_type == b"IEND" {
            break;
        }
        offset = next_offset;
    }

    None
}

fn extract_webp_exif(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 16 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }

    let mut offset = 12_usize;
    while offset + 8 <= bytes.len() {
        let fourcc = &bytes[offset..offset + 4];
        let chunk_len = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let data_start = offset + 8;
        let data_end = data_start.checked_add(chunk_len)?;
        if data_end > bytes.len() {
            return None;
        }
        if fourcc == b"EXIF" {
            return Some(bytes[data_start..data_end].to_vec());
        }
        offset = data_end.saturating_add(chunk_len & 1);
    }

    None
}

pub(crate) fn encode_exif_for_target(
    raw_exif: Option<&[u8]>,
    target_format: ImageFormat,
) -> Result<Option<Vec<u8>>, GlosoError> {
    let Some(raw_exif) = raw_exif else {
        return Ok(None);
    };

    match target_format {
        ImageFormat::Jpeg => {
            let total_len = EXIF_HEADER_PREFIX.len() + raw_exif.len();
            if total_len > MAX_JPEG_APP1_PAYLOAD_BYTES {
                return Err(GlosoError::InvalidInput(format!(
                    "EXIF metadata ({total_len} bytes) exceeds JPEG APP1 segment limit ({MAX_JPEG_APP1_PAYLOAD_BYTES} bytes)"
                )));
            }
            let mut wrapped = Vec::with_capacity(total_len);
            wrapped.extend_from_slice(EXIF_HEADER_PREFIX);
            wrapped.extend_from_slice(raw_exif);
            Ok(Some(wrapped))
        }
        ImageFormat::Png | ImageFormat::WebP | ImageFormat::Avif | ImageFormat::Gif => {
            Ok(Some(raw_exif.to_vec()))
        }
    }
}

pub(crate) fn prepare_exif_for_output(
    input_bytes: &[u8],
    detected_format: ImageFormat,
    original_payload: Option<Vec<u8>>,
    strip_exif: bool,
    strip_gps: bool,
    applied_orientation: Orientation,
) -> Result<Option<Vec<u8>>, GlosoError> {
    if strip_exif {
        return Ok(None);
    }

    let mut prepared = if strip_gps {
        match original_payload {
            None => None,
            Some(_) => {
                // Fail closed when GPS scrubbing is requested: never fall back to raw un-scrubbed EXIF.
                let scrubbed = scrub_gps_exif_payload_from_bytes(input_bytes, detected_format)
                    .ok_or_else(|| {
                        GlosoError::Compression(
                            "failed to remove GPS metadata from EXIF payload safely".to_string(),
                        )
                    })?;
                Some(scrubbed)
            }
        }
    } else {
        original_payload
    };

    if applied_orientation != Orientation::NoTransforms {
        if let Some(ref mut payload) = prepared {
            clear_exif_orientation_in_payload(payload);
        }
    }

    Ok(prepared)
}

pub(crate) fn scrub_gps_exif_payload_from_bytes(
    input_bytes: &[u8],
    detected_format: ImageFormat,
) -> Option<Vec<u8>> {
    let ext = exif_file_extension(detected_format)?;
    let mut meta =
        little_exif::metadata::Metadata::new_from_vec(&input_bytes.to_vec(), ext).ok()?;
    remove_gps_tags(&mut meta);
    meta.encode().ok()
}

pub(crate) fn clear_exif_orientation_in_payload(payload: &mut [u8]) {
    let raw_tiff = if payload.starts_with(EXIF_HEADER_PREFIX) {
        &mut payload[EXIF_HEADER_PREFIX.len()..]
    } else {
        payload
    };
    let _ = Orientation::remove_from_exif_chunk(raw_tiff);
}

fn exif_file_extension(format: ImageFormat) -> Option<little_exif::filetype::FileExtension> {
    match format {
        ImageFormat::Jpeg => Some(little_exif::filetype::FileExtension::JPEG),
        ImageFormat::Png => Some(little_exif::filetype::FileExtension::PNG {
            as_zTXt_chunk: false,
        }),
        ImageFormat::WebP => Some(little_exif::filetype::FileExtension::WEBP),
        ImageFormat::Avif => Some(little_exif::filetype::FileExtension::HEIF),
        ImageFormat::Gif => None,
    }
}

fn remove_gps_tags(meta: &mut little_exif::metadata::Metadata) {
    meta.remove_tag(little_exif::exif_tag::ExifTag::GPSInfo(vec![0]));

    let tags_to_remove = [
        little_exif::exif_tag::ExifTag::GPSVersionID(vec![]),
        little_exif::exif_tag::ExifTag::GPSLatitudeRef(String::new()),
        little_exif::exif_tag::ExifTag::GPSLatitude(vec![]),
        little_exif::exif_tag::ExifTag::GPSLongitudeRef(String::new()),
        little_exif::exif_tag::ExifTag::GPSLongitude(vec![]),
        little_exif::exif_tag::ExifTag::GPSAltitudeRef(vec![]),
        little_exif::exif_tag::ExifTag::GPSAltitude(vec![]),
        little_exif::exif_tag::ExifTag::GPSTimeStamp(vec![]),
        little_exif::exif_tag::ExifTag::GPSSatellites(String::new()),
        little_exif::exif_tag::ExifTag::GPSStatus(String::new()),
        little_exif::exif_tag::ExifTag::GPSMeasureMode(String::new()),
        little_exif::exif_tag::ExifTag::GPSDOP(vec![]),
        little_exif::exif_tag::ExifTag::GPSSpeedRef(String::new()),
        little_exif::exif_tag::ExifTag::GPSSpeed(vec![]),
        little_exif::exif_tag::ExifTag::GPSTrackRef(String::new()),
        little_exif::exif_tag::ExifTag::GPSTrack(vec![]),
        little_exif::exif_tag::ExifTag::GPSImgDirectionRef(String::new()),
        little_exif::exif_tag::ExifTag::GPSImgDirection(vec![]),
        little_exif::exif_tag::ExifTag::GPSMapDatum(String::new()),
        little_exif::exif_tag::ExifTag::GPSDestLatitudeRef(String::new()),
        little_exif::exif_tag::ExifTag::GPSDestLatitude(vec![]),
        little_exif::exif_tag::ExifTag::GPSDestLongitudeRef(String::new()),
        little_exif::exif_tag::ExifTag::GPSDestLongitude(vec![]),
        little_exif::exif_tag::ExifTag::GPSDestBearingRef(String::new()),
        little_exif::exif_tag::ExifTag::GPSDestBearing(vec![]),
        little_exif::exif_tag::ExifTag::GPSDestDistanceRef(String::new()),
        little_exif::exif_tag::ExifTag::GPSDestDistance(vec![]),
        little_exif::exif_tag::ExifTag::GPSProcessingMethod(vec![]),
        little_exif::exif_tag::ExifTag::GPSAreaInformation(vec![]),
        little_exif::exif_tag::ExifTag::GPSDateStamp(String::new()),
        little_exif::exif_tag::ExifTag::GPSDifferential(vec![]),
        little_exif::exif_tag::ExifTag::GPSHPositioningError(vec![]),
    ];

    for tag in tags_to_remove {
        meta.remove_tag(tag);
    }
}
