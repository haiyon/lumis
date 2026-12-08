use crate::api::GlosoError;
use crate::codecs::isobmff::{
    append_basic_box_header, append_full_box_header, parse_iloc_box, serialize_iloc_box,
    IlocExtentRecord, IlocItemRecord, BOX_ILOC,
};
use crate::probe::read_isobmff_box;

const CONTAINER_TYPE_AVIF: [u8; 4] = *b"avif";
const BOX_FTYP: [u8; 4] = *b"ftyp";
const BOX_META: [u8; 4] = *b"meta";
const BOX_MDAT: [u8; 4] = *b"mdat";
const BOX_PITM: [u8; 4] = *b"pitm";
const BOX_IINF: [u8; 4] = *b"iinf";
const BOX_INFE: [u8; 4] = *b"infe";
const BOX_IREF: [u8; 4] = *b"iref";
const BOX_IPRP: [u8; 4] = *b"iprp";
const BOX_IPCO: [u8; 4] = *b"ipco";
const BOX_IPMA: [u8; 4] = *b"ipma";

pub(crate) fn mux_avif_metadata(
    avif_bytes: &[u8],
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
) -> Result<Vec<u8>, GlosoError> {
    if icc.is_none() && exif.is_none() {
        return Ok(avif_bytes.to_vec());
    }

    let top_boxes = parse_top_level_boxes(avif_bytes)?;
    let Some(ftyp_box) = top_boxes.ftyp else {
        return Err(GlosoError::Compression(
            "AVIF encoder output is missing required ftyp box".to_string(),
        ));
    };
    let Some(meta_slice) = top_boxes.meta_slice else {
        return Err(GlosoError::Compression(
            "AVIF encoder output is missing required meta box".to_string(),
        ));
    };
    let Some(old_mdat) = top_boxes.mdat else {
        return Err(GlosoError::Compression(
            "AVIF encoder output is missing required mdat box".to_string(),
        ));
    };
    if !ftyp_box.starts_with(&CONTAINER_TYPE_AVIF)
        && !avif_bytes[..ftyp_box.len()]
            .windows(4)
            .any(|w| w == CONTAINER_TYPE_AVIF)
    {
        return Err(GlosoError::Compression(
            "AVIF metadata muxer received non-AVIF container bytes".to_string(),
        ));
    }

    let meta_children = parse_meta_children(meta_slice)?;
    let pitm_id = extract_pitm_item_id(&meta_children, old_mdat.start)?;
    let mut parsed_iloc =
        parse_iloc_box(meta_children.iloc_payload.ok_or_else(|| {
            GlosoError::Compression("AVIF meta box is missing iloc".to_string())
        })?)?;

    let exif_block = exif.map(build_exif_item_block);
    let next_item_id = parsed_iloc
        .items
        .iter()
        .map(|item| item.item_id)
        .chain(std::iter::once(pitm_id))
        .max()
        .unwrap_or(1)
        .checked_add(1)
        .ok_or_else(|| GlosoError::Compression("AVIF item ID overflow".to_string()))?;

    if let Some(ref block) = exif_block {
        let len = u32::try_from(block.len()).map_err(|_| {
            GlosoError::InvalidInput("EXIF metadata exceeds AVIF 32-bit iloc range".to_string())
        })?;
        parsed_iloc.items.push(IlocItemRecord {
            item_id: next_item_id,
            data_reference_index: 0,
            base_offset: 0,
            extents: vec![IlocExtentRecord {
                offset: 0, // Filled once new meta size is known.
                length: len,
            }],
        });
    }

    let iinf_box = if exif_block.is_some() {
        let existing_iinf = meta_children
            .iinf_payload
            .ok_or_else(|| GlosoError::Compression("AVIF meta box is missing iinf".to_string()))?;
        Some(append_exif_infe(existing_iinf, next_item_id)?)
    } else {
        meta_children.iinf_box.map(|s| s.to_vec())
    };

    let iref_box = if exif_block.is_some() {
        Some(build_updated_iref(
            meta_children.iref_payload,
            next_item_id,
            pitm_id,
        )?)
    } else {
        meta_children.iref_box.map(|s| s.to_vec())
    };

    let iprp_box = if let Some(icc_bytes) = icc {
        let existing_iprp = meta_children
            .iprp_payload
            .ok_or_else(|| GlosoError::Compression("AVIF meta box is missing iprp".to_string()))?;
        Some(append_icc_to_iprp(existing_iprp, pitm_id, icc_bytes)?)
    } else {
        meta_children.iprp_box.map(|s| s.to_vec())
    };

    let iloc_serialized_len = serialize_iloc_box(&parsed_iloc).len();
    let other_boxes_len: usize = meta_children.others.iter().map(|b| b.len()).sum();
    let new_meta_payload_len = 4
        + other_boxes_len
        + iinf_box.as_ref().map_or(0, Vec::len)
        + iref_box.as_ref().map_or(0, Vec::len)
        + iprp_box.as_ref().map_or(0, Vec::len)
        + iloc_serialized_len;
    let new_meta_total_len = 8 + new_meta_payload_len;

    let new_mdat_payload_start = ftyp_box.len() + new_meta_total_len + 8;
    let delta = i64::try_from(new_mdat_payload_start)
        .map_err(|_| GlosoError::Compression("AVIF mdat offset overflow".to_string()))?
        - i64::try_from(old_mdat.payload_start)
            .map_err(|_| GlosoError::Compression("AVIF mdat offset overflow".to_string()))?;

    let existing_count = if exif_block.is_some() {
        parsed_iloc.items.len() - 1
    } else {
        parsed_iloc.items.len()
    };
    for item in &mut parsed_iloc.items[..existing_count] {
        if item.base_offset != 0 {
            let shifted_base = i64::from(item.base_offset) + delta;
            item.base_offset = u32::try_from(shifted_base).map_err(|_| {
                GlosoError::Compression("AVIF iloc base offset overflow".to_string())
            })?;
        } else {
            for extent in &mut item.extents {
                let shifted = i64::from(extent.offset) + delta;
                extent.offset = u32::try_from(shifted).map_err(|_| {
                    GlosoError::Compression("AVIF iloc extent offset overflow".to_string())
                })?;
            }
        }
    }

    if exif_block.is_some() {
        let exif_file_offset = new_mdat_payload_start
            .checked_add(old_mdat.payload.len())
            .ok_or_else(|| GlosoError::Compression("AVIF EXIF mdat offset overflow".to_string()))?;
        let exif_offset_u32 = u32::try_from(exif_file_offset).map_err(|_| {
            GlosoError::InvalidInput("AVIF file exceeds 4 GiB offset limit".to_string())
        })?;
        if let Some(exif_item) = parsed_iloc.items.last_mut() {
            exif_item.extents[0].offset = exif_offset_u32;
        }
    }

    let final_iloc_box = serialize_iloc_box(&parsed_iloc);
    let mut new_meta_box = Vec::with_capacity(new_meta_total_len);
    append_full_box_header(&mut new_meta_box, BOX_META, new_meta_total_len, 0, 0)?;
    for &box_slice in &meta_children.before_iloc {
        new_meta_box.extend_from_slice(box_slice);
    }
    new_meta_box.extend_from_slice(&final_iloc_box);
    if let Some(iinf) = iinf_box {
        new_meta_box.extend_from_slice(&iinf);
    }
    if let Some(iref) = iref_box {
        new_meta_box.extend_from_slice(&iref);
    }
    if let Some(iprp) = iprp_box {
        new_meta_box.extend_from_slice(&iprp);
    }
    for &box_slice in &meta_children.trailing {
        new_meta_box.extend_from_slice(box_slice);
    }
    debug_assert_eq!(new_meta_box.len(), new_meta_total_len);

    let extra_mdat_bytes = exif_block.as_deref().map_or(0, <[u8]>::len);
    let new_mdat_total_len = 8 + old_mdat.payload.len() + extra_mdat_bytes;

    let mut output = Vec::with_capacity(ftyp_box.len() + new_meta_box.len() + new_mdat_total_len);
    output.extend_from_slice(ftyp_box);
    output.extend_from_slice(&new_meta_box);
    append_basic_box_header(&mut output, BOX_MDAT, new_mdat_total_len)?;
    output.extend_from_slice(old_mdat.payload);
    if let Some(ref block) = exif_block {
        output.extend_from_slice(block);
    }
    Ok(output)
}

struct TopLevelBoxes<'a> {
    ftyp: Option<&'a [u8]>,
    meta_slice: Option<&'a [u8]>,
    mdat: Option<MdatSlice<'a>>,
}

struct MdatSlice<'a> {
    start: usize,
    payload_start: usize,
    payload: &'a [u8],
}

fn parse_top_level_boxes(data: &[u8]) -> Result<TopLevelBoxes<'_>, GlosoError> {
    let mut offset = 0;
    let mut ftyp = None;
    let mut meta_slice = None;
    let mut mdat = None;

    while let Some((box_type, payload, next)) = read_isobmff_box(data, offset) {
        if box_type == BOX_FTYP {
            ftyp = Some(&data[offset..next]);
        } else if box_type == BOX_META {
            meta_slice = Some(payload);
        } else if box_type == BOX_MDAT {
            let header_len = next - offset - payload.len();
            mdat = Some(MdatSlice {
                start: offset,
                payload_start: offset + header_len,
                payload,
            });
        }
        if next <= offset {
            break;
        }
        offset = next;
    }

    Ok(TopLevelBoxes {
        ftyp,
        meta_slice,
        mdat,
    })
}

struct MetaChildren<'a> {
    pitm_payload: Option<&'a [u8]>,
    iloc_payload: Option<&'a [u8]>,
    iinf_box: Option<&'a [u8]>,
    iinf_payload: Option<&'a [u8]>,
    iref_box: Option<&'a [u8]>,
    iref_payload: Option<&'a [u8]>,
    iprp_box: Option<&'a [u8]>,
    iprp_payload: Option<&'a [u8]>,
    before_iloc: Vec<&'a [u8]>,
    trailing: Vec<&'a [u8]>,
    others: Vec<&'a [u8]>,
}

fn parse_meta_children(meta_payload: &[u8]) -> Result<MetaChildren<'_>, GlosoError> {
    if meta_payload.len() < 4 {
        return Err(GlosoError::Compression(
            "AVIF meta box is truncated".to_string(),
        ));
    }

    let mut children = MetaChildren {
        pitm_payload: None,
        iloc_payload: None,
        iinf_box: None,
        iinf_payload: None,
        iref_box: None,
        iref_payload: None,
        iprp_box: None,
        iprp_payload: None,
        before_iloc: Vec::new(),
        trailing: Vec::new(),
        others: Vec::new(),
    };

    let mut seen_iloc = false;
    let mut offset = 4;
    while let Some((box_type, payload, next)) = read_isobmff_box(meta_payload, offset) {
        let full_slice = &meta_payload[offset..next];
        if box_type == BOX_PITM {
            children.pitm_payload = Some(payload);
            if seen_iloc {
                children.trailing.push(full_slice);
            } else {
                children.before_iloc.push(full_slice);
            }
            children.others.push(full_slice);
        } else if box_type == BOX_ILOC {
            seen_iloc = true;
            children.iloc_payload = Some(payload);
        } else if box_type == BOX_IINF {
            children.iinf_box = Some(full_slice);
            children.iinf_payload = Some(payload);
        } else if box_type == BOX_IREF {
            children.iref_box = Some(full_slice);
            children.iref_payload = Some(payload);
        } else if box_type == BOX_IPRP {
            children.iprp_box = Some(full_slice);
            children.iprp_payload = Some(payload);
        } else {
            if seen_iloc {
                children.trailing.push(full_slice);
            } else {
                children.before_iloc.push(full_slice);
            }
            children.others.push(full_slice);
        }

        if next <= offset {
            break;
        }
        offset = next;
    }

    Ok(children)
}

fn extract_pitm_item_id(meta: &MetaChildren<'_>, _mdat_start: usize) -> Result<u16, GlosoError> {
    let Some(payload) = meta.pitm_payload else {
        return Ok(1);
    };
    if payload.len() < 6 {
        return Err(GlosoError::Compression(
            "AVIF pitm box is truncated".to_string(),
        ));
    }
    let version = payload[0];
    if version == 0 {
        Ok(u16::from_be_bytes([payload[4], payload[5]]))
    } else if payload.len() >= 8 {
        let id = u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]);
        u16::try_from(id)
            .map_err(|_| GlosoError::Compression("AVIF primary item ID exceeds u16".to_string()))
    } else {
        Err(GlosoError::Compression(
            "AVIF pitm v1 box is truncated".to_string(),
        ))
    }
}

fn append_exif_infe(iinf_payload: &[u8], exif_item_id: u16) -> Result<Vec<u8>, GlosoError> {
    if iinf_payload.len() < 6 {
        return Err(GlosoError::Compression(
            "AVIF iinf box is truncated".to_string(),
        ));
    }
    let version = iinf_payload[0];
    if version != 0 {
        return Err(GlosoError::Compression(format!(
            "unsupported AVIF iinf version {version} during metadata muxing"
        )));
    }
    let existing_count = u16::from_be_bytes([iinf_payload[4], iinf_payload[5]]);
    let updated_count = existing_count
        .checked_add(1)
        .ok_or_else(|| GlosoError::Compression("AVIF iinf entry count overflow".to_string()))?;

    // Build infe v2 box: 12-byte full header + 2(id) + 2(protection=0) + 4("Exif") + 1(nul) = 21 bytes
    let mut infe = Vec::with_capacity(21);
    append_full_box_header(&mut infe, BOX_INFE, 21, 2, 0)?;
    infe.extend_from_slice(&exif_item_id.to_be_bytes());
    infe.extend_from_slice(&0_u16.to_be_bytes());
    infe.extend_from_slice(b"Exif");
    infe.push(0);

    let new_total_len = 8 + iinf_payload.len() + infe.len();
    let mut out = Vec::with_capacity(new_total_len);
    append_full_box_header(&mut out, BOX_IINF, new_total_len, 0, 0)?;
    out.extend_from_slice(&updated_count.to_be_bytes());
    out.extend_from_slice(&iinf_payload[6..]);
    out.extend_from_slice(&infe);
    Ok(out)
}

fn build_updated_iref(
    existing_iref_payload: Option<&[u8]>,
    exif_item_id: u16,
    pitm_id: u16,
) -> Result<Vec<u8>, GlosoError> {
    let mut cdsc = Vec::with_capacity(14);
    append_basic_box_header(&mut cdsc, *b"cdsc", 14)?;
    cdsc.extend_from_slice(&exif_item_id.to_be_bytes());
    cdsc.extend_from_slice(&1_u16.to_be_bytes());
    cdsc.extend_from_slice(&pitm_id.to_be_bytes());

    let existing_entries = match existing_iref_payload {
        Some(payload) if payload.len() >= 4 => &payload[4..],
        Some(_) => {
            return Err(GlosoError::Compression(
                "AVIF iref box is truncated".to_string(),
            ));
        }
        None => &[],
    };

    let total_len = 12 + existing_entries.len() + cdsc.len();
    let mut out = Vec::with_capacity(total_len);
    append_full_box_header(&mut out, BOX_IREF, total_len, 0, 0)?;
    out.extend_from_slice(existing_entries);
    out.extend_from_slice(&cdsc);
    Ok(out)
}

fn append_icc_to_iprp(
    iprp_payload: &[u8],
    pitm_id: u16,
    icc_bytes: &[u8],
) -> Result<Vec<u8>, GlosoError> {
    let mut ipco_payload: Option<&[u8]> = None;
    let mut ipma_payload: Option<&[u8]> = None;
    let mut offset = 0;

    while let Some((box_type, payload, next)) = read_isobmff_box(iprp_payload, offset) {
        if box_type == BOX_IPCO {
            ipco_payload = Some(payload);
        } else if box_type == BOX_IPMA {
            ipma_payload = Some(payload);
        }
        if next <= offset {
            break;
        }
        offset = next;
    }

    let ipco_payload = ipco_payload
        .ok_or_else(|| GlosoError::Compression("AVIF iprp is missing ipco".to_string()))?;
    let ipma_payload = ipma_payload
        .ok_or_else(|| GlosoError::Compression("AVIF iprp is missing ipma".to_string()))?;

    let mut existing_prop_count = 0_usize;
    let mut prop_offset = 0;
    while let Some((_, _, next)) = read_isobmff_box(ipco_payload, prop_offset) {
        existing_prop_count += 1;
        if next <= prop_offset {
            break;
        }
        prop_offset = next;
    }

    let new_prop_index = u8::try_from(existing_prop_count + 1)
        .ok()
        .filter(|index| *index <= 0x7f)
        .ok_or_else(|| GlosoError::Compression("AVIF ipco property index overflow".to_string()))?;

    // Build colr('prof') box: 8 header + 4 "prof" + icc_bytes
    let colr_len = 12 + icc_bytes.len();
    let mut colr_box = Vec::with_capacity(colr_len);
    append_basic_box_header(&mut colr_box, *b"colr", colr_len)?;
    colr_box.extend_from_slice(b"prof");
    colr_box.extend_from_slice(icc_bytes);

    let new_ipco_len = 8 + ipco_payload.len() + colr_box.len();
    let mut new_ipco = Vec::with_capacity(new_ipco_len);
    append_basic_box_header(&mut new_ipco, BOX_IPCO, new_ipco_len)?;
    new_ipco.extend_from_slice(ipco_payload);
    new_ipco.extend_from_slice(&colr_box);

    let new_ipma = append_ipma_association(ipma_payload, pitm_id, new_prop_index)?;
    let new_iprp_len = 8 + new_ipco.len() + new_ipma.len();
    let mut new_iprp = Vec::with_capacity(new_iprp_len);
    append_basic_box_header(&mut new_iprp, BOX_IPRP, new_iprp_len)?;
    new_iprp.extend_from_slice(&new_ipco);
    new_iprp.extend_from_slice(&new_ipma);
    Ok(new_iprp)
}

fn append_ipma_association(
    ipma_payload: &[u8],
    target_item_id: u16,
    prop_index_1based: u8,
) -> Result<Vec<u8>, GlosoError> {
    if ipma_payload.len() < 8 {
        return Err(GlosoError::Compression(
            "AVIF ipma box is truncated".to_string(),
        ));
    }
    let version = ipma_payload[0];
    let flags = u32::from_be_bytes([0, ipma_payload[1], ipma_payload[2], ipma_payload[3]]);
    if version != 0 || (flags & 1) != 0 {
        return Err(GlosoError::Compression(
            "unsupported AVIF ipma box encoding during metadata muxing".to_string(),
        ));
    }

    let entry_count = u32::from_be_bytes([
        ipma_payload[4],
        ipma_payload[5],
        ipma_payload[6],
        ipma_payload[7],
    ]);
    let mut cursor = 8;
    let mut rebuilt_entries = Vec::with_capacity(ipma_payload.len() + 4);
    let mut updated_entry_count = entry_count;
    let mut found_target = false;

    for _ in 0..entry_count {
        if cursor + 3 > ipma_payload.len() {
            return Err(GlosoError::Compression(
                "AVIF ipma entry is truncated".to_string(),
            ));
        }
        let item_id = u16::from_be_bytes([ipma_payload[cursor], ipma_payload[cursor + 1]]);
        let assoc_count = ipma_payload[cursor + 2];
        let props_start = cursor + 3;
        let props_end = props_start + usize::from(assoc_count);
        if props_end > ipma_payload.len() {
            return Err(GlosoError::Compression(
                "AVIF ipma associations are truncated".to_string(),
            ));
        }

        rebuilt_entries.extend_from_slice(&item_id.to_be_bytes());
        if item_id == target_item_id {
            found_target = true;
            let next_assoc = assoc_count.checked_add(1).ok_or_else(|| {
                GlosoError::Compression("AVIF ipma association count overflow".to_string())
            })?;
            rebuilt_entries.push(next_assoc);
            rebuilt_entries.extend_from_slice(&ipma_payload[props_start..props_end]);
            rebuilt_entries.push(prop_index_1based & 0x7f);
        } else {
            rebuilt_entries.push(assoc_count);
            rebuilt_entries.extend_from_slice(&ipma_payload[props_start..props_end]);
        }

        cursor = props_end;
    }

    if !found_target {
        updated_entry_count = entry_count
            .checked_add(1)
            .ok_or_else(|| GlosoError::Compression("AVIF ipma entry count overflow".to_string()))?;
        rebuilt_entries.extend_from_slice(&target_item_id.to_be_bytes());
        rebuilt_entries.push(1);
        rebuilt_entries.push(prop_index_1based & 0x7f);
    }

    let total_len = 16 + rebuilt_entries.len();
    let mut out = Vec::with_capacity(total_len);
    append_full_box_header(&mut out, BOX_IPMA, total_len, 0, 0)?;
    out.extend_from_slice(&updated_entry_count.to_be_bytes());
    out.extend_from_slice(&rebuilt_entries);
    Ok(out)
}

fn build_exif_item_block(raw_exif: &[u8]) -> Vec<u8> {
    let tiff_bytes = raw_exif.strip_prefix(b"Exif\0\0").unwrap_or(raw_exif);
    let mut block = Vec::with_capacity(10 + tiff_bytes.len());
    // ISO/IEC 23008-12 ExifDataBlock: 4-byte offset past "Exif\0\0" to TIFF header
    block.extend_from_slice(&6_u32.to_be_bytes());
    block.extend_from_slice(b"Exif\0\0");
    block.extend_from_slice(tiff_bytes);
    block
}
