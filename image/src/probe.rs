use crate::api::{ImageFormat, LumisError};
use crate::probe_avif::inspect_avif_header;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ContainerPrecheck {
    pub width: u32,
    pub height: u32,
    pub is_animated: bool,
    pub has_alpha_hint: Option<bool>,
}

pub(crate) fn precheck_container_metadata(
    bytes: &[u8],
    format: ImageFormat,
) -> Result<Option<ContainerPrecheck>, LumisError> {
    match format {
        ImageFormat::Png => inspect_png_header(bytes),
        ImageFormat::Gif => inspect_gif_header(bytes),
        ImageFormat::Jpeg => inspect_jpeg_header(bytes),
        ImageFormat::WebP => inspect_webp_header(bytes),
        ImageFormat::Avif => inspect_avif_header(bytes),
    }
}

pub(crate) fn is_avif_signature(header: &[u8]) -> bool {
    if header.len() < 12 || &header[4..8] != b"ftyp" {
        return false;
    }

    let ftyp_end = usize::try_from(u32::from_be_bytes([
        header[0], header[1], header[2], header[3],
    ]))
    .unwrap_or(header.len())
    .min(header.len());
    if ftyp_end < 12 {
        return false;
    }

    let brands = &header[8..ftyp_end];
    brands
        .chunks(4)
        .any(|brand| brand == b"avif" || brand == b"avis")
}

fn inspect_png_header(bytes: &[u8]) -> Result<Option<ContainerPrecheck>, LumisError> {
    const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < PNG_SIGNATURE.len() || &bytes[..8] != PNG_SIGNATURE {
        return Ok(None);
    }

    let mut offset = 8_usize;
    let mut dimensions: Option<(u32, u32)> = None;
    let mut color_type: Option<u8> = None;
    let mut has_trns = false;
    let mut is_animated = false;

    while offset.saturating_add(12) <= bytes.len() {
        let len = u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) as usize;
        let chunk_type = &bytes[offset + 4..offset + 8];
        let data_start = offset + 8;
        let Some(data_end) = data_start.checked_add(len) else {
            break;
        };
        let Some(next_offset) = data_end.checked_add(4) else {
            break;
        };
        if next_offset > bytes.len() {
            break;
        }
        let chunk_data = &bytes[data_start..data_end];

        match chunk_type {
            b"IHDR" if chunk_data.len() >= 13 => {
                let width = u32::from_be_bytes([
                    chunk_data[0],
                    chunk_data[1],
                    chunk_data[2],
                    chunk_data[3],
                ]);
                let height = u32::from_be_bytes([
                    chunk_data[4],
                    chunk_data[5],
                    chunk_data[6],
                    chunk_data[7],
                ]);
                dimensions = Some((width, height));
                color_type = Some(chunk_data[9]);
            }
            b"tRNS" => {
                has_trns = true;
            }
            b"acTL" => {
                // acTL before IDAT defines an APNG stream with frame animation.
                is_animated = true;
            }
            b"IDAT" | b"IEND" => break,
            _ => {}
        }

        offset = next_offset;
    }

    let Some((width, height)) = dimensions else {
        return Ok(None);
    };
    let has_alpha_hint = color_type.map(|ct| matches!(ct, 4 | 6) || has_trns);
    Ok(Some(ContainerPrecheck {
        width,
        height,
        is_animated,
        has_alpha_hint,
    }))
}

fn inspect_gif_header(bytes: &[u8]) -> Result<Option<ContainerPrecheck>, LumisError> {
    if bytes.len() < 13 || !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Err(LumisError::Compression("invalid GIF header".to_string()));
    }

    let width = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
    let height = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
    let is_animated = gif_bytes_are_animated(bytes)?;
    Ok(Some(ContainerPrecheck {
        width,
        height,
        is_animated,
        has_alpha_hint: Some(true),
    }))
}

fn gif_bytes_are_animated(bytes: &[u8]) -> Result<bool, LumisError> {
    let mut offset = 13_usize;
    if bytes[10] & 0x80 != 0 {
        let entries = 1_usize << (usize::from(bytes[10] & 0x07) + 1);
        offset = offset
            .checked_add(entries.checked_mul(3).ok_or_else(|| {
                LumisError::Compression("GIF global color table size overflow".to_string())
            })?)
            .ok_or_else(|| LumisError::Compression("GIF offset overflow".to_string()))?;
    }

    let mut frames = 0_u32;
    while offset < bytes.len() {
        match bytes[offset] {
            0x3b => return Ok(frames > 1),
            0x2c => {
                frames = frames.checked_add(1).ok_or_else(|| {
                    LumisError::Compression("GIF frame count overflow".to_string())
                })?;
                if frames > 1 {
                    return Ok(true);
                }
                offset = offset
                    .checked_add(10)
                    .ok_or_else(|| LumisError::Compression("GIF offset overflow".to_string()))?;
                let packed = *bytes.get(offset - 1).ok_or_else(|| {
                    LumisError::Compression("truncated GIF image descriptor".to_string())
                })?;
                if packed & 0x80 != 0 {
                    let entries = 1_usize << (usize::from(packed & 0x07) + 1);
                    offset = offset
                        .checked_add(entries.checked_mul(3).ok_or_else(|| {
                            LumisError::Compression(
                                "GIF local color table size overflow".to_string(),
                            )
                        })?)
                        .ok_or_else(|| {
                            LumisError::Compression("GIF offset overflow".to_string())
                        })?;
                }
                offset = offset
                    .checked_add(1)
                    .ok_or_else(|| LumisError::Compression("GIF offset overflow".to_string()))?;
                offset = skip_gif_sub_blocks(bytes, offset)?;
            }
            0x21 => {
                offset = offset
                    .checked_add(2)
                    .ok_or_else(|| LumisError::Compression("GIF offset overflow".to_string()))?;
                offset = skip_gif_sub_blocks(bytes, offset)?;
            }
            _ => return Err(LumisError::Compression("invalid GIF block".to_string())),
        }
    }

    Ok(false)
}

fn skip_gif_sub_blocks(bytes: &[u8], mut offset: usize) -> Result<usize, LumisError> {
    loop {
        let size = usize::from(
            *bytes
                .get(offset)
                .ok_or_else(|| LumisError::Compression("truncated GIF data block".to_string()))?,
        );
        offset = offset
            .checked_add(1)
            .ok_or_else(|| LumisError::Compression("GIF offset overflow".to_string()))?;
        if size == 0 {
            return Ok(offset);
        }
        offset = offset
            .checked_add(size)
            .ok_or_else(|| LumisError::Compression("GIF offset overflow".to_string()))?;
        if offset > bytes.len() {
            return Err(LumisError::Compression(
                "truncated GIF data block".to_string(),
            ));
        }
    }
}

fn inspect_jpeg_header(bytes: &[u8]) -> Result<Option<ContainerPrecheck>, LumisError> {
    if bytes.len() < 4 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return Ok(None);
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
            break;
        }
        let marker = bytes[offset];
        offset += 1;

        if marker == 0xd9 || marker == 0xda {
            break;
        }
        if marker == 0x00 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }

        if offset + 2 > bytes.len() {
            break;
        }
        let segment_len = usize::from(u16::from_be_bytes([bytes[offset], bytes[offset + 1]]));
        if segment_len < 2 || offset + segment_len > bytes.len() {
            break;
        }

        let is_sof = matches!(
            marker,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
        );
        if is_sof && segment_len >= 7 {
            let height = u32::from(u16::from_be_bytes([bytes[offset + 3], bytes[offset + 4]]));
            let width = u32::from(u16::from_be_bytes([bytes[offset + 5], bytes[offset + 6]]));
            return Ok(Some(ContainerPrecheck {
                width,
                height,
                is_animated: false,
                has_alpha_hint: Some(false),
            }));
        }

        offset += segment_len;
    }

    Ok(None)
}

fn inspect_webp_header(bytes: &[u8]) -> Result<Option<ContainerPrecheck>, LumisError> {
    if bytes.len() < 16 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return Ok(None);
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
        let Some(data_end) = data_start.checked_add(chunk_len) else {
            break;
        };
        if data_end > bytes.len() {
            break;
        }
        let data = &bytes[data_start..data_end];

        match fourcc {
            b"VP8X" if data.len() >= 10 => {
                let flags = data[0];
                let width = 1
                    + (u32::from(data[4]) | (u32::from(data[5]) << 8) | (u32::from(data[6]) << 16));
                let height = 1
                    + (u32::from(data[7]) | (u32::from(data[8]) << 8) | (u32::from(data[9]) << 16));
                let has_alpha = (flags & 0x10) != 0;
                let is_animated = (flags & 0x02) != 0;
                return Ok(Some(ContainerPrecheck {
                    width,
                    height,
                    is_animated,
                    has_alpha_hint: Some(has_alpha),
                }));
            }
            b"VP8 " if data.len() >= 10 => {
                if data[3] == 0x9d && data[4] == 0x01 && data[5] == 0x2a {
                    let width = u32::from(u16::from_le_bytes([data[6], data[7]]) & 0x3fff);
                    let height = u32::from(u16::from_le_bytes([data[8], data[9]]) & 0x3fff);
                    return Ok(Some(ContainerPrecheck {
                        width,
                        height,
                        is_animated: false,
                        has_alpha_hint: Some(false),
                    }));
                }
            }
            b"VP8L" if data.len() >= 5 && data[0] == 0x2f => {
                let packed = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
                let width = 1 + (packed & 0x3fff);
                let height = 1 + ((packed >> 14) & 0x3fff);
                let has_alpha = ((packed >> 28) & 1) != 0;
                return Ok(Some(ContainerPrecheck {
                    width,
                    height,
                    is_animated: false,
                    has_alpha_hint: Some(has_alpha),
                }));
            }
            _ => {}
        }

        // RIFF chunks are padded to even byte lengths.
        offset = data_end.saturating_add(chunk_len & 1);
    }

    Ok(None)
}

pub(crate) fn read_isobmff_box(data: &[u8], offset: usize) -> Option<([u8; 4], &[u8], usize)> {
    if offset + 8 > data.len() {
        return None;
    }
    let size32 = u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]);
    let box_type: [u8; 4] = [
        data[offset + 4],
        data[offset + 5],
        data[offset + 6],
        data[offset + 7],
    ];
    let (header_size, total_size) = if size32 == 1 {
        if offset + 16 > data.len() {
            return None;
        }
        let size64 = u64::from_be_bytes([
            data[offset + 8],
            data[offset + 9],
            data[offset + 10],
            data[offset + 11],
            data[offset + 12],
            data[offset + 13],
            data[offset + 14],
            data[offset + 15],
        ]);
        let size = usize::try_from(size64).ok()?;
        (16_usize, size)
    } else if size32 == 0 {
        (8_usize, data.len() - offset)
    } else {
        (8_usize, usize::try_from(size32).ok()?)
    };

    if total_size < header_size {
        return None;
    }
    let end = offset.checked_add(total_size)?;
    if end > data.len() {
        return None;
    }
    Some((box_type, &data[offset + header_size..end], end))
}
