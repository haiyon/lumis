use crate::api::GlosoError;

pub(crate) const BOX_ILOC: [u8; 4] = *b"iloc";

pub(crate) struct ParsedIloc {
    pub items: Vec<IlocItemRecord>,
}

pub(crate) struct IlocItemRecord {
    pub item_id: u16,
    pub data_reference_index: u16,
    pub base_offset: u32,
    pub extents: Vec<IlocExtentRecord>,
}

pub(crate) struct IlocExtentRecord {
    pub offset: u32,
    pub length: u32,
}

pub(crate) fn parse_iloc_box(payload: &[u8]) -> Result<ParsedIloc, GlosoError> {
    if payload.len() < 8 {
        return Err(GlosoError::Compression(
            "AVIF iloc box is truncated".to_string(),
        ));
    }
    let version = payload[0];
    if version != 0 {
        return Err(GlosoError::Compression(format!(
            "unsupported AVIF iloc version {version} during metadata muxing"
        )));
    }
    let offset_size = payload[4] >> 4;
    let length_size = payload[4] & 0x0f;
    let base_offset_size = payload[5] >> 4;
    if offset_size != 4 || length_size != 4 || (base_offset_size != 0 && base_offset_size != 4) {
        return Err(GlosoError::Compression(
            "unsupported AVIF iloc field sizes during metadata muxing".to_string(),
        ));
    }

    let item_count = u16::from_be_bytes([payload[6], payload[7]]) as usize;
    let mut cursor = 8;
    let mut items = Vec::with_capacity(item_count);

    for _ in 0..item_count {
        if cursor + 6 > payload.len() {
            return Err(GlosoError::Compression(
                "AVIF iloc item entry is truncated".to_string(),
            ));
        }
        let item_id = u16::from_be_bytes([payload[cursor], payload[cursor + 1]]);
        let data_reference_index = u16::from_be_bytes([payload[cursor + 2], payload[cursor + 3]]);
        cursor += 4;

        let base_offset = if base_offset_size == 4 {
            if cursor + 4 > payload.len() {
                return Err(GlosoError::Compression(
                    "AVIF iloc base offset is truncated".to_string(),
                ));
            }
            let value = u32::from_be_bytes([
                payload[cursor],
                payload[cursor + 1],
                payload[cursor + 2],
                payload[cursor + 3],
            ]);
            cursor += 4;
            value
        } else {
            0
        };

        if cursor + 2 > payload.len() {
            return Err(GlosoError::Compression(
                "AVIF iloc extent count is truncated".to_string(),
            ));
        }
        let extent_count = u16::from_be_bytes([payload[cursor], payload[cursor + 1]]) as usize;
        cursor += 2;

        let mut extents = Vec::with_capacity(extent_count);
        for _ in 0..extent_count {
            if cursor + 8 > payload.len() {
                return Err(GlosoError::Compression(
                    "AVIF iloc extent record is truncated".to_string(),
                ));
            }
            let offset = u32::from_be_bytes([
                payload[cursor],
                payload[cursor + 1],
                payload[cursor + 2],
                payload[cursor + 3],
            ]);
            let length = u32::from_be_bytes([
                payload[cursor + 4],
                payload[cursor + 5],
                payload[cursor + 6],
                payload[cursor + 7],
            ]);
            cursor += 8;
            extents.push(IlocExtentRecord { offset, length });
        }

        items.push(IlocItemRecord {
            item_id,
            data_reference_index,
            base_offset,
            extents,
        });
    }

    Ok(ParsedIloc { items })
}

pub(crate) fn serialize_iloc_box(iloc: &ParsedIloc) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x44); // offset_size=4, length_size=4
    body.push(0x00); // base_offset_size=0, reserved=0
    body.extend_from_slice(&(iloc.items.len() as u16).to_be_bytes());
    for item in &iloc.items {
        body.extend_from_slice(&item.item_id.to_be_bytes());
        body.extend_from_slice(&item.data_reference_index.to_be_bytes());
        body.extend_from_slice(&(item.extents.len() as u16).to_be_bytes());
        for extent in &item.extents {
            let effective_offset = item.base_offset.saturating_add(extent.offset);
            body.extend_from_slice(&effective_offset.to_be_bytes());
            body.extend_from_slice(&extent.length.to_be_bytes());
        }
    }

    let total_len = 12 + body.len();
    let mut box_bytes = Vec::with_capacity(total_len);
    box_bytes.extend_from_slice(&(total_len as u32).to_be_bytes());
    box_bytes.extend_from_slice(&BOX_ILOC);
    box_bytes.extend_from_slice(&[0, 0, 0, 0]);
    box_bytes.extend_from_slice(&body);
    box_bytes
}

pub(crate) fn append_basic_box_header(
    out: &mut Vec<u8>,
    box_type: [u8; 4],
    total_len: usize,
) -> Result<(), GlosoError> {
    let size32 = u32::try_from(total_len)
        .map_err(|_| GlosoError::InvalidInput("AVIF box exceeds 4 GiB size limit".to_string()))?;
    out.extend_from_slice(&size32.to_be_bytes());
    out.extend_from_slice(&box_type);
    Ok(())
}

pub(crate) fn append_full_box_header(
    out: &mut Vec<u8>,
    box_type: [u8; 4],
    total_len: usize,
    version: u8,
    flags: u32,
) -> Result<(), GlosoError> {
    append_basic_box_header(out, box_type, total_len)?;
    out.push(version);
    let flag_bytes = flags.to_be_bytes();
    out.extend_from_slice(&flag_bytes[1..4]);
    Ok(())
}
