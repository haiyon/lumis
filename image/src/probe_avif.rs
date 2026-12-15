use std::io::Cursor;

use mp4parse::{read_avif, ParseStrictness};

use crate::api::LumisError;
use crate::limits::validate_image_dimensions;
use crate::probe::{is_avif_signature, read_isobmff_box, ContainerPrecheck};

pub(crate) fn inspect_avif_header(bytes: &[u8]) -> Result<Option<ContainerPrecheck>, LumisError> {
    if !is_avif_signature(bytes) {
        return Ok(None);
    }

    let is_animated = has_avis_brand(bytes);
    let mut ispe_dims: Vec<(u32, u32)> = Vec::new();
    let mut av1c_seq_dims: Vec<(u32, u32)> = Vec::new();

    let mut offset = 0_usize;
    while let Some((box_type, payload, next)) = read_isobmff_box(bytes, offset) {
        if &box_type == b"meta" && payload.len() >= 4 {
            collect_meta_boxes(&payload[4..], &mut ispe_dims, &mut av1c_seq_dims)?;
        }
        if next <= offset {
            break;
        }
        offset = next;
    }

    for &(width, height) in ispe_dims.iter().chain(av1c_seq_dims.iter()) {
        validate_image_dimensions("AVIF precheck", width, height)?;
    }
    let Some((iw, ih)) = max_by_pixels(&ispe_dims) else {
        return Err(LumisError::InvalidInput(
            "AVIF container is missing required ispe box".to_string(),
        ));
    };

    let ctx = read_avif(&mut Cursor::new(bytes), ParseStrictness::Normal).map_err(|error| {
        LumisError::InvalidInput(format!(
            "failed to precheck AVIF container structure: {error}"
        ))
    })?;
    let primary_coded = ctx.primary_item_coded_data().unwrap_or_default();
    if primary_coded.is_empty() {
        return Err(LumisError::InvalidInput(
            "AVIF container is missing primary coded item data".to_string(),
        ));
    }

    let primary_dims = inspect_coded_av1_stream("AVIF primary item", primary_coded)?;
    let mut max_dims = (iw.max(primary_dims.0), ih.max(primary_dims.1));

    let alpha_coded = ctx.alpha_item_coded_data().unwrap_or_default();
    if !alpha_coded.is_empty() {
        let alpha_dims = inspect_coded_av1_stream("AVIF alpha item", alpha_coded)?;
        if u64::from(alpha_dims.0) * u64::from(alpha_dims.1)
            > u64::from(max_dims.0) * u64::from(max_dims.1)
        {
            max_dims = (max_dims.0.max(alpha_dims.0), max_dims.1.max(alpha_dims.1));
        }
    }

    validate_image_dimensions("AVIF precheck", max_dims.0, max_dims.1)?;

    Ok(Some(ContainerPrecheck {
        width: max_dims.0,
        height: max_dims.1,
        is_animated,
        has_alpha_hint: None,
    }))
}

fn inspect_coded_av1_stream(context: &str, data: &[u8]) -> Result<(u32, u32), LumisError> {
    let mut seq_dims: Vec<(u32, u32)> = Vec::new();
    collect_obu_sequence_dimensions(data, &mut seq_dims, true)?;
    if seq_dims.is_empty() {
        return Err(LumisError::InvalidInput(format!(
            "{context} is missing a valid AV1 sequence header"
        )));
    }
    for &(width, height) in &seq_dims {
        validate_image_dimensions(context, width, height)?;
    }
    Ok(max_by_pixels(&seq_dims).expect("checked non-empty"))
}

fn has_avis_brand(bytes: &[u8]) -> bool {
    if bytes.len() < 12 {
        return false;
    }
    let ftyp_end = usize::try_from(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        .unwrap_or(0)
        .min(bytes.len());
    ftyp_end >= 12 && bytes[8..ftyp_end].chunks(4).any(|b| b == b"avis")
}

fn collect_meta_boxes(
    meta_children: &[u8],
    ispe_dims: &mut Vec<(u32, u32)>,
    av1c_seq_dims: &mut Vec<(u32, u32)>,
) -> Result<(), LumisError> {
    let mut offset = 0_usize;
    while let Some((child_type, child_payload, next)) = read_isobmff_box(meta_children, offset) {
        if &child_type == b"iprp" {
            collect_iprp_boxes(child_payload, ispe_dims, av1c_seq_dims)?;
        }
        if next <= offset {
            break;
        }
        offset = next;
    }
    Ok(())
}

fn collect_iprp_boxes(
    iprp_payload: &[u8],
    ispe_dims: &mut Vec<(u32, u32)>,
    av1c_seq_dims: &mut Vec<(u32, u32)>,
) -> Result<(), LumisError> {
    let mut p_off = 0_usize;
    while let Some((ip_type, ip_payload, p_next)) = read_isobmff_box(iprp_payload, p_off) {
        if &ip_type == b"ipco" {
            let mut c_off = 0_usize;
            while let Some((prop_type, prop_payload, c_next)) = read_isobmff_box(ip_payload, c_off)
            {
                if &prop_type == b"ispe" && prop_payload.len() >= 12 {
                    let width = u32::from_be_bytes([
                        prop_payload[4],
                        prop_payload[5],
                        prop_payload[6],
                        prop_payload[7],
                    ]);
                    let height = u32::from_be_bytes([
                        prop_payload[8],
                        prop_payload[9],
                        prop_payload[10],
                        prop_payload[11],
                    ]);
                    ispe_dims.push((width, height));
                } else if &prop_type == b"av1C" && prop_payload.len() > 4 {
                    collect_obu_sequence_dimensions(&prop_payload[4..], av1c_seq_dims, true)?;
                }
                if c_next <= c_off {
                    break;
                }
                c_off = c_next;
            }
        }
        if p_next <= p_off {
            break;
        }
        p_off = p_next;
    }
    Ok(())
}

fn collect_obu_sequence_dimensions(
    data: &[u8],
    seq_dims: &mut Vec<(u32, u32)>,
    strict: bool,
) -> Result<(), LumisError> {
    let mut offset = 0_usize;
    while offset < data.len() {
        let header = data[offset];
        offset += 1;
        if (header >> 7) & 1 != 0 {
            if strict {
                return Err(LumisError::InvalidInput(
                    "AV1 bitstream contains invalid OBU forbidden bit".to_string(),
                ));
            }
            break;
        }
        let obu_type = (header >> 3) & 0x0f;
        let has_extension = ((header >> 2) & 1) != 0;
        let has_size = ((header >> 1) & 1) != 0;
        if has_extension {
            if offset >= data.len() {
                if strict {
                    return Err(LumisError::InvalidInput(
                        "AV1 bitstream OBU extension header is truncated".to_string(),
                    ));
                }
                break;
            }
            offset += 1;
        }
        let payload_len = if has_size {
            let Some((len, bytes_read)) = read_leb128(&data[offset..]) else {
                if strict {
                    return Err(LumisError::InvalidInput(
                        "AV1 bitstream OBU size header is malformed".to_string(),
                    ));
                }
                break;
            };
            offset += bytes_read;
            usize::try_from(len).unwrap_or(usize::MAX)
        } else {
            data.len().saturating_sub(offset)
        };
        let Some(end) = offset.checked_add(payload_len) else {
            return Err(LumisError::InvalidInput(
                "AV1 bitstream OBU length overflows buffer".to_string(),
            ));
        };
        if end > data.len() {
            if strict {
                return Err(LumisError::InvalidInput(
                    "AV1 bitstream OBU payload is truncated".to_string(),
                ));
            }
            break;
        }
        if obu_type == 1 {
            let dims = parse_sequence_header_dimensions(&data[offset..end]).ok_or_else(|| {
                LumisError::InvalidInput("AV1 sequence header could not be parsed".to_string())
            })?;
            seq_dims.push(dims);
        }
        offset = end;
    }
    Ok(())
}

fn read_leb128(data: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0_u64;
    for (idx, &byte) in data.iter().take(8).enumerate() {
        value |= u64::from(byte & 0x7f) << (idx * 7);
        if (byte & 0x80) == 0 {
            return Some((value, idx + 1));
        }
    }
    None
}

fn parse_sequence_header_dimensions(payload: &[u8]) -> Option<(u32, u32)> {
    let mut reader = BitReader::new(payload);
    let _seq_profile = reader.read_bits(3)?;
    let _still_picture = reader.read_bit()?;
    let reduced_still_picture_header = reader.read_bit()?;

    if reduced_still_picture_header != 0 {
        let _seq_level_idx_0 = reader.read_bits(5)?;
    } else {
        let timing_info_present = reader.read_bit()?;
        let mut decoder_model_info_present = 0_u32;
        let mut buffer_delay_length_minus_1 = 0_u8;
        if timing_info_present != 0 {
            reader.skip_bits(64)?;
            let equal_picture_interval = reader.read_bit()?;
            if equal_picture_interval != 0 {
                reader.skip_uvlc()?;
            }
            decoder_model_info_present = reader.read_bit()?;
            if decoder_model_info_present != 0 {
                buffer_delay_length_minus_1 = reader.read_bits(5)? as u8;
                reader.skip_bits(42)?;
            }
        }
        let initial_display_delay_present = reader.read_bit()?;
        let operating_points_cnt_minus_1 = reader.read_bits(5)?;
        for _ in 0..=operating_points_cnt_minus_1 {
            reader.skip_bits(12)?;
            let seq_level_idx = reader.read_bits(5)?;
            if seq_level_idx > 7 {
                reader.skip_bits(1)?;
            }
            if decoder_model_info_present != 0 && reader.read_bit()? != 0 {
                let op_delay_bits = usize::from(buffer_delay_length_minus_1) + 1;
                reader.skip_bits(op_delay_bits * 2 + 1)?;
            }
            if initial_display_delay_present != 0 && reader.read_bit()? != 0 {
                reader.skip_bits(4)?;
            }
        }
    }

    let width_bits = reader.read_bits(4)? as usize + 1;
    let height_bits = reader.read_bits(4)? as usize + 1;
    let max_width = reader.read_bits(width_bits)?.checked_add(1)?;
    let max_height = reader.read_bits(height_bits)?.checked_add(1)?;
    Some((max_width, max_height))
}

fn max_by_pixels(dims: &[(u32, u32)]) -> Option<(u32, u32)> {
    dims.iter()
        .copied()
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))
}

struct BitReader<'a> {
    data: &'a [u8],
    bit_offset: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            bit_offset: 0,
        }
    }

    fn read_bit(&mut self) -> Option<u32> {
        let byte_idx = self.bit_offset / 8;
        if byte_idx >= self.data.len() {
            return None;
        }
        let shift = 7 - (self.bit_offset % 8);
        self.bit_offset += 1;
        Some(u32::from((self.data[byte_idx] >> shift) & 1))
    }

    fn read_bits(&mut self, count: usize) -> Option<u32> {
        if count > 32 || self.bit_offset.checked_add(count)? > self.data.len() * 8 {
            return None;
        }
        let mut out = 0_u32;
        for _ in 0..count {
            out = (out << 1) | self.read_bit()?;
        }
        Some(out)
    }

    fn skip_bits(&mut self, count: usize) -> Option<()> {
        let next = self.bit_offset.checked_add(count)?;
        if next > self.data.len() * 8 {
            return None;
        }
        self.bit_offset = next;
        Some(())
    }

    fn skip_uvlc(&mut self) -> Option<()> {
        let mut leading_zeros = 0_usize;
        while self.read_bit()? == 0 {
            leading_zeros += 1;
            if leading_zeros >= 32 {
                return Some(());
            }
        }
        self.skip_bits(leading_zeros)
    }
}
