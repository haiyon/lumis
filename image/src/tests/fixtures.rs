use std::fs;
use std::path::Path;

use image::{
    codecs::gif::GifEncoder, codecs::png::PngEncoder, Delay, Frame, ImageEncoder, RgbImage,
    RgbaImage,
};
use img_parts::{png::Png, Bytes, ImageEXIF, ImageICC};
use little_exif::{exif_tag::ExifTag, filetype::FileExtension, metadata::Metadata, rational::uR64};

use crate::api::{CompressionEffort, CompressionOptions, ImageFormat};

pub(super) fn sample_options(format: Option<ImageFormat>) -> CompressionOptions {
    CompressionOptions {
        quality: 82,
        format,
        prefer_smaller_output: true,
        max_dimension: None,
        effort: CompressionEffort::Balanced,
        strip_metadata: false,
        strip_exif: false,
        strip_gps: false,
        preserve_icc: false,
        compute_metrics: true,
        lossy_png: false,
    }
}

pub(super) fn write_sample_png(path: &Path, width: u32, height: u32) {
    let mut image = RgbaImage::new(width, height);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = image::Rgba([(x * 8) as u8, (y * 8) as u8, 180, 220]);
    }
    image.save(path).unwrap();
}

pub(super) fn write_sample_jpeg(path: &Path, width: u32, height: u32) {
    let mut image = RgbImage::new(width, height);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = image::Rgb([(x * 8) as u8, (y * 8) as u8, 160]);
    }
    image.save(path).unwrap();
}

pub(super) fn write_sample_animated_gif(path: &Path) {
    let first = RgbaImage::from_pixel(12, 12, image::Rgba([255, 0, 0, 255]));
    let second = RgbaImage::from_pixel(12, 12, image::Rgba([0, 0, 255, 255]));
    let frames = vec![
        Frame::from_parts(first, 0, 0, Delay::from_numer_denom_ms(80, 1)),
        Frame::from_parts(second, 0, 0, Delay::from_numer_denom_ms(80, 1)),
    ];

    let file = fs::File::create(path).unwrap();
    let mut encoder = GifEncoder::new(file);
    encoder.encode_frames(frames).unwrap();
}

pub(super) fn write_sample_static_gif(path: &Path) {
    let frame = RgbaImage::from_pixel(12, 12, image::Rgba([255, 0, 0, 255]));
    let file = fs::File::create(path).unwrap();
    GifEncoder::new(file)
        .encode_frame(Frame::new(frame))
        .unwrap();
}

pub(super) fn write_sample_animated_webp(path: &Path) {
    let mut config = webp::WebPConfig::new().unwrap();
    config.lossless = 1;
    let mut encoder = webp::AnimEncoder::new(12, 12, &config);
    let first = sample_rgba_frame([255, 0, 0, 255], 12, 12);
    let second = sample_rgba_frame([0, 0, 255, 255], 12, 12);

    encoder.add_frame(webp::AnimFrame::from_rgba(&first, 12, 12, 0));
    encoder.add_frame(webp::AnimFrame::from_rgba(&second, 12, 12, 80));

    let encoded = encoder.encode();
    fs::write(path, &*encoded).unwrap();
}

pub(super) fn write_sample_static_webp(path: &Path) {
    let pixels = sample_rgba_frame([255, 0, 0, 255], 12, 12);
    let encoded = webp::Encoder::from_rgba(&pixels, 12, 12).encode_lossless();
    fs::write(path, &*encoded).unwrap();
}

pub(super) fn write_sample_jpeg_with_exif_and_gps(path: &Path) {
    write_sample_jpeg(path, 16, 16);

    let mut bytes = fs::read(path).unwrap();
    let mut metadata = Metadata::new();
    metadata.set_tag(ExifTag::ImageDescription(
        "Gloso metadata sample".to_string(),
    ));
    metadata.set_tag(ExifTag::GPSLatitudeRef("N".to_string()));
    metadata.set_tag(ExifTag::GPSLatitude(vec![
        uR64 {
            nominator: 31,
            denominator: 1,
        },
        uR64 {
            nominator: 12,
            denominator: 1,
        },
        uR64 {
            nominator: 0,
            denominator: 1,
        },
    ]));
    metadata.set_tag(ExifTag::GPSLongitudeRef("E".to_string()));
    metadata.set_tag(ExifTag::GPSLongitude(vec![
        uR64 {
            nominator: 121,
            denominator: 1,
        },
        uR64 {
            nominator: 28,
            denominator: 1,
        },
        uR64 {
            nominator: 0,
            denominator: 1,
        },
    ]));
    metadata
        .write_to_vec(&mut bytes, FileExtension::JPEG)
        .unwrap();

    fs::write(path, bytes).unwrap();
}

pub(super) fn write_sample_jpeg_with_exif_and_orientation(
    path: &Path,
    width: u32,
    height: u32,
    orientation: u16,
) {
    write_sample_jpeg(path, width, height);

    let mut bytes = fs::read(path).unwrap();
    let mut metadata = Metadata::new();
    metadata.set_tag(ExifTag::ImageDescription("Oriented sample".to_string()));
    metadata.set_tag(ExifTag::Orientation(vec![orientation]));
    metadata
        .write_to_vec(&mut bytes, FileExtension::JPEG)
        .unwrap();

    fs::write(path, bytes).unwrap();
}

pub(super) fn write_sample_png_with_icc(path: &Path, width: u32, height: u32) {
    write_sample_png(path, width, height);

    let bytes = fs::read(path).unwrap();
    let mut png = Png::from_bytes(Bytes::from(bytes)).unwrap();
    png.set_icc_profile(Some(Bytes::copy_from_slice(sample_icc_profile())));

    let mut output = Vec::new();
    png.encoder().write_to(&mut output).unwrap();
    fs::write(path, output).unwrap();
}

pub(super) fn write_sample_png_with_icc_and_exif(path: &Path, width: u32, height: u32) {
    write_sample_png_with_icc(path, width, height);

    let mut metadata = Metadata::new();
    metadata.set_tag(ExifTag::ImageDescription("AVIF metadata test".to_string()));
    let raw_exif = metadata.encode().unwrap();

    let bytes = fs::read(path).unwrap();
    let mut png = Png::from_bytes(Bytes::from(bytes)).unwrap();
    png.set_exif(Some(Bytes::copy_from_slice(&raw_exif)));

    let mut output = Vec::new();
    png.encoder().write_to(&mut output).unwrap();
    fs::write(path, output).unwrap();
}

pub(super) fn write_sample_grayscale_png(path: &Path, width: u32, height: u32) {
    let mut gray = image::GrayImage::new(width, height);
    for (x, y, pixel) in gray.enumerate_pixels_mut() {
        *pixel = image::Luma([((x + y) * 8) as u8]);
    }
    let file = fs::File::create(path).unwrap();
    PngEncoder::new(file)
        .write_image(&gray, width, height, image::ExtendedColorType::L8)
        .unwrap();
}

pub(super) fn write_minimal_apng(path: &Path, width: u32, height: u32) {
    write_sample_png(path, width, height);
    let png_bytes = fs::read(path).unwrap();
    let mut png = Png::from_bytes(Bytes::from(png_bytes)).unwrap();
    let mut actl_data = Vec::with_capacity(8);
    actl_data.extend_from_slice(&2_u32.to_be_bytes());
    actl_data.extend_from_slice(&0_u32.to_be_bytes());
    let chunk = img_parts::png::PngChunk::new(*b"acTL", Bytes::from(actl_data));
    png.chunks_mut().insert(1, chunk);

    let mut out = Vec::new();
    png.encoder().write_to(&mut out).unwrap();
    fs::write(path, out).unwrap();
}

pub(super) fn write_oversized_avif_header(path: &Path, width: u32, height: u32) {
    let mut ispe = Vec::new();
    ispe.extend_from_slice(&20_u32.to_be_bytes());
    ispe.extend_from_slice(b"ispe");
    ispe.extend_from_slice(&[0, 0, 0, 0]);
    ispe.extend_from_slice(&width.to_be_bytes());
    ispe.extend_from_slice(&height.to_be_bytes());

    let ipco_len = 8 + ispe.len() as u32;
    let mut ipco = Vec::new();
    ipco.extend_from_slice(&ipco_len.to_be_bytes());
    ipco.extend_from_slice(b"ipco");
    ipco.extend_from_slice(&ispe);

    let iprp_len = 8 + ipco.len() as u32;
    let mut iprp = Vec::new();
    iprp.extend_from_slice(&iprp_len.to_be_bytes());
    iprp.extend_from_slice(b"iprp");
    iprp.extend_from_slice(&ipco);

    let meta_len = 12 + iprp.len() as u32;
    let mut meta = Vec::new();
    meta.extend_from_slice(&meta_len.to_be_bytes());
    meta.extend_from_slice(b"meta");
    meta.extend_from_slice(&[0, 0, 0, 0]);
    meta.extend_from_slice(&iprp);

    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(&20_u32.to_be_bytes());
    ftyp.extend_from_slice(b"ftyp");
    ftyp.extend_from_slice(b"avif");
    ftyp.extend_from_slice(&0_u32.to_be_bytes());
    ftyp.extend_from_slice(b"mif1");

    let mut data = Vec::new();
    data.extend_from_slice(&ftyp);
    data.extend_from_slice(&meta);
    fs::write(path, data).unwrap();
}

pub(super) fn encode_av1_sequence_header_obu(width: u32, height: u32) -> Vec<u8> {
    let mut bits = Vec::new();
    let push_bits = |bits: &mut Vec<u8>, value: u32, count: usize| {
        for shift in (0..count).rev() {
            bits.push(((value >> shift) & 1) as u8);
        }
    };
    push_bits(&mut bits, 0, 3); // seq_profile
    push_bits(&mut bits, 1, 1); // still_picture
    push_bits(&mut bits, 1, 1); // reduced_still_picture_header
    push_bits(&mut bits, 4, 5); // seq_level_idx[0]
    push_bits(&mut bits, 15, 4); // frame_width_bits_minus_1
    push_bits(&mut bits, 15, 4); // frame_height_bits_minus_1
    push_bits(&mut bits, width - 1, 16);
    push_bits(&mut bits, height - 1, 16);

    let mut payload = vec![0_u8; bits.len().div_ceil(8)];
    for (idx, bit) in bits.into_iter().enumerate() {
        payload[idx / 8] |= bit << (7 - (idx % 8));
    }

    let mut obu = Vec::with_capacity(2 + payload.len());
    obu.push(0x0a); // forbidden=0, type=1 (OBU_SEQUENCE_HEADER), ext=0, has_size=1
    obu.push(payload.len() as u8);
    obu.extend_from_slice(&payload);
    obu
}

pub(super) fn encode_av1_padding_obu(payload_len: usize) -> Vec<u8> {
    let mut obu = Vec::with_capacity(8 + payload_len);
    obu.push((15 << 3) | (1 << 1)); // OBU_PADDING with size field
    let mut remaining = payload_len as u64;
    loop {
        let mut byte = (remaining & 0x7f) as u8;
        remaining >>= 7;
        if remaining != 0 {
            byte |= 0x80;
        }
        obu.push(byte);
        if remaining == 0 {
            break;
        }
    }
    obu.resize(obu.len() + payload_len, 0);
    obu
}

pub(super) fn write_avif_with_mismatched_sequence_header(
    path: &Path,
    ispe_width: u32,
    ispe_height: u32,
    seq_width: u32,
    seq_height: u32,
    include_ispe: bool,
) {
    // Include valid pitm/iinf/iloc AND 128KiB leading OBU_PADDING so mp4parse resolves
    // the full coded item beyond any fixed byte prefix cap.
    let mut primary_stream = encode_av1_padding_obu(128 * 1024);
    let obu = encode_av1_sequence_header_obu(seq_width, seq_height);
    primary_stream.extend_from_slice(&obu);

    let mut ipco_children = Vec::new();
    if include_ispe {
        ipco_children.extend_from_slice(&20_u32.to_be_bytes());
        ipco_children.extend_from_slice(b"ispe");
        ipco_children.extend_from_slice(&[0, 0, 0, 0]);
        ipco_children.extend_from_slice(&ispe_width.to_be_bytes());
        ipco_children.extend_from_slice(&ispe_height.to_be_bytes());
    }
    // Small benign 16x16 av1C configOBUs to prove precheck does NOT trust av1C alone.
    let small_obu = encode_av1_sequence_header_obu(16, 16);
    let mut av1c_payload = vec![0x81, 0x04, 0x0c, 0x00];
    av1c_payload.extend_from_slice(&small_obu);
    let av1c_len = 8 + av1c_payload.len() as u32;
    ipco_children.extend_from_slice(&av1c_len.to_be_bytes());
    ipco_children.extend_from_slice(b"av1C");
    ipco_children.extend_from_slice(&av1c_payload);
    // Required by mp4parse ParseStrictness::Normal
    ipco_children.extend_from_slice(&16_u32.to_be_bytes());
    ipco_children.extend_from_slice(b"pixi");
    ipco_children.extend_from_slice(&[0, 0, 0, 0, 3, 8, 8, 8]);

    let mut ipco = Vec::new();
    ipco.extend_from_slice(&(8 + ipco_children.len() as u32).to_be_bytes());
    ipco.extend_from_slice(b"ipco");
    ipco.extend_from_slice(&ipco_children);

    let mut ipma = Vec::new();
    let assoc_count: u8 = if include_ispe { 3 } else { 2 };
    let ipma_len = 19 + usize::from(assoc_count);
    ipma.extend_from_slice(&(ipma_len as u32).to_be_bytes());
    ipma.extend_from_slice(b"ipma");
    ipma.extend_from_slice(&[0, 0, 0, 0]);
    ipma.extend_from_slice(&1_u32.to_be_bytes()); // entry_count=1
    ipma.extend_from_slice(&1_u16.to_be_bytes()); // item_id=1
    ipma.push(assoc_count);
    if include_ispe {
        ipma.push(0x01); // property 1: ispe
        ipma.push(0x82); // property 2: av1C (essential)
        ipma.push(0x03); // property 3: pixi
    } else {
        ipma.push(0x81); // property 1: av1C (essential)
        ipma.push(0x02); // property 2: pixi
    }

    let mut iprp = Vec::new();
    iprp.extend_from_slice(&(8 + ipco.len() as u32 + ipma.len() as u32).to_be_bytes());
    iprp.extend_from_slice(b"iprp");
    iprp.extend_from_slice(&ipco);
    iprp.extend_from_slice(&ipma);

    let mut infe = Vec::new();
    infe.extend_from_slice(&21_u32.to_be_bytes());
    infe.extend_from_slice(b"infe");
    infe.extend_from_slice(&[2, 0, 0, 0]); // version=2
    infe.extend_from_slice(&1_u16.to_be_bytes()); // item_id=1
    infe.extend_from_slice(&0_u16.to_be_bytes()); // protection
    infe.extend_from_slice(b"av01");
    infe.push(0);

    let mut iinf = Vec::new();
    iinf.extend_from_slice(&(14 + infe.len() as u32).to_be_bytes());
    iinf.extend_from_slice(b"iinf");
    iinf.extend_from_slice(&[0, 0, 0, 0]);
    iinf.extend_from_slice(&1_u16.to_be_bytes());
    iinf.extend_from_slice(&infe);

    let mut pitm = Vec::new();
    pitm.extend_from_slice(&14_u32.to_be_bytes());
    pitm.extend_from_slice(b"pitm");
    pitm.extend_from_slice(&[0, 0, 0, 0]);
    pitm.extend_from_slice(&1_u16.to_be_bytes());

    let ftyp_len = 20_usize;
    let iloc_len = 30_usize;
    let hdlr: [u8; 33] = [
        0, 0, 0, 33, b'h', b'd', b'l', b'r', 0, 0, 0, 0, 0, 0, 0, 0, b'p', b'i', b'c', b't', 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let meta_children_len = hdlr.len() + pitm.len() + iinf.len() + iprp.len() + iloc_len;
    let meta_len = 12 + meta_children_len;
    let primary_offset = (ftyp_len + meta_len + 8) as u32;

    let mut iloc = Vec::with_capacity(iloc_len);
    iloc.extend_from_slice(&(iloc_len as u32).to_be_bytes());
    iloc.extend_from_slice(b"iloc");
    iloc.extend_from_slice(&[0, 0, 0, 0]);
    iloc.push(0x44); // offset_size=4, length_size=4
    iloc.push(0x00); // base_offset_size=0
    iloc.extend_from_slice(&1_u16.to_be_bytes()); // item_count=1
    iloc.extend_from_slice(&1_u16.to_be_bytes()); // item_id=1
    iloc.extend_from_slice(&0_u16.to_be_bytes()); // data_ref=0
    iloc.extend_from_slice(&1_u16.to_be_bytes()); // extent_count=1
    iloc.extend_from_slice(&primary_offset.to_be_bytes());
    iloc.extend_from_slice(&(primary_stream.len() as u32).to_be_bytes());

    let mut meta = Vec::with_capacity(meta_len);
    meta.extend_from_slice(&(meta_len as u32).to_be_bytes());
    meta.extend_from_slice(b"meta");
    meta.extend_from_slice(&[0, 0, 0, 0]);
    meta.extend_from_slice(&hdlr);
    meta.extend_from_slice(&pitm);
    meta.extend_from_slice(&iinf);
    meta.extend_from_slice(&iprp);
    meta.extend_from_slice(&iloc);

    let mut data = Vec::new();
    data.extend_from_slice(&20_u32.to_be_bytes());
    data.extend_from_slice(b"ftyp");
    data.extend_from_slice(b"avif");
    data.extend_from_slice(&0_u32.to_be_bytes());
    data.extend_from_slice(b"mif1");
    data.extend_from_slice(&meta);
    data.extend_from_slice(&(8 + primary_stream.len() as u32).to_be_bytes());
    data.extend_from_slice(b"mdat");
    data.extend_from_slice(&primary_stream);
    fs::write(path, data).unwrap();
}

pub(super) fn sample_rgba_frame(color: [u8; 4], width: u32, height: u32) -> Vec<u8> {
    let mut frame = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..(width * height) {
        frame.extend_from_slice(&color);
    }
    frame
}

pub(super) fn sample_icc_profile() -> &'static [u8] {
    b"gloso-test-icc-profile"
}
