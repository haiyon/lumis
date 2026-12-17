use std::fs;
use std::io::{BufReader, Read};
use std::path::Path;

use image::imageops::FilterType;
use image::{metadata::Orientation, DynamicImage, GenericImageView};

use crate::api::{AssetFingerprint, ImageInspectionResult, LumisError};
use crate::formats::{
    detect_format_from_bytes_or_path, read_bounded_input_bytes, validate_input_path,
};
use crate::input::inspect_bytes_loaded;
use crate::limits::MAX_INPUT_BYTES;

pub(crate) fn sha256_validated_file(path: &Path) -> Result<String, LumisError> {
    validate_input_path(path)?;
    sha256_file_hex(path)
}

pub(crate) fn analyze_and_fingerprint_file(
    input_path: String,
) -> Result<ImageInspectionResult, LumisError> {
    let path = Path::new(&input_path);
    validate_input_path(path)?;

    let bytes = read_bounded_input_bytes(path)?;
    let sha256 = sha256_bytes_hex(&bytes);
    let detected_format = detect_format_from_bytes_or_path(&bytes, path)?;
    let inspected = inspect_bytes_loaded(path, bytes, detected_format)?;

    let mut image = inspected.image;
    if inspected.orientation != Orientation::NoTransforms {
        image.apply_orientation(inspected.orientation);
    }

    let dhash = compute_dhash_hex(&image);
    let dominant_color = compute_dominant_color_hex(&image);

    Ok(ImageInspectionResult {
        metadata: inspected.metadata,
        sha256,
        dhash,
        dominant_color,
    })
}

pub(crate) fn fingerprint_file(input_path: String) -> Result<AssetFingerprint, LumisError> {
    let path = Path::new(&input_path);
    validate_input_path(path)?;

    let file_size = fs::metadata(path)?.len();
    let (sha256, inspected_result) = if file_size <= MAX_INPUT_BYTES {
        let bytes = read_bounded_input_bytes(path)?;
        let sha256 = sha256_bytes_hex(&bytes);
        let inspected = detect_format_from_bytes_or_path(&bytes, path)
            .and_then(|fmt| inspect_bytes_loaded(path, bytes, fmt))
            .ok();
        (sha256, inspected)
    } else {
        (sha256_file_hex(path)?, None)
    };

    let (dhash, dominant_color, width, height, detected_format, has_alpha) = match inspected_result
    {
        Some(inspected) => {
            let mut image = inspected.image;
            if inspected.orientation != Orientation::NoTransforms {
                image.apply_orientation(inspected.orientation);
            }
            let (w, h) = image.dimensions();
            (
                Some(compute_dhash_hex(&image)),
                compute_dominant_color_hex(&image),
                Some(w),
                Some(h),
                Some(inspected.metadata.detected_format),
                Some(inspected.metadata.has_alpha),
            )
        }
        None => (None, None, None, None, None, None),
    };

    Ok(AssetFingerprint {
        input_path,
        file_size,
        sha256,
        dhash,
        dominant_color,
        width,
        height,
        detected_format,
        has_alpha,
    })
}

pub(crate) fn dhash_hamming_distance(hash_a: &str, hash_b: &str) -> Result<u32, LumisError> {
    let a = parse_dhash_hex(hash_a)?;
    let b = parse_dhash_hex(hash_b)?;
    Ok((a ^ b).count_ones())
}

fn parse_dhash_hex(value: &str) -> Result<u64, LumisError> {
    let trimmed = value.trim();
    if trimmed.len() != 16 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(LumisError::InvalidInput(format!(
            "dHash must be a 16-character hexadecimal string, got '{trimmed}'"
        )));
    }
    u64::from_str_radix(trimmed, 16)
        .map_err(|error| LumisError::InvalidInput(format!("invalid dHash '{trimmed}': {error}")))
}

pub(crate) fn compute_dhash_hex(image: &DynamicImage) -> String {
    let resized = image.resize_exact(9, 8, FilterType::Triangle).to_luma8();
    let raw = resized.as_raw();
    let mut hash: u64 = 0;

    for y in 0..8_usize {
        let row = y * 9;
        for x in 0..8_usize {
            if raw[row + x] > raw[row + x + 1] {
                let bit_index = y * 8 + x;
                hash |= 1_u64 << bit_index;
            }
        }
    }

    format!("{hash:016x}")
}

pub(crate) fn compute_dominant_color_hex(image: &DynamicImage) -> Option<String> {
    let sample = image.resize_exact(24, 24, FilterType::Triangle).to_rgba8();
    let mut buckets: std::collections::HashMap<u16, (f64, f64, f64, f64)> =
        std::collections::HashMap::with_capacity(64);

    for pixel in sample.pixels() {
        let [r, g, b, a] = pixel.0;
        if a < 32 {
            continue;
        }
        let alpha_weight = f64::from(a) / 255.0;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let saturation = f64::from(max_c - min_c) / 255.0;
        let weight = alpha_weight * (1.0 + saturation * 2.5);

        let idx = ((u16::from(r) >> 4) << 8) | ((u16::from(g) >> 4) << 4) | (u16::from(b) >> 4);
        let entry = buckets.entry(idx).or_insert((0.0, 0.0, 0.0, 0.0));
        entry.0 += weight;
        entry.1 += f64::from(r) * weight;
        entry.2 += f64::from(g) * weight;
        entry.3 += f64::from(b) * weight;
    }

    let (_, (weight_sum, r_sum, g_sum, b_sum)) = buckets.into_iter().max_by(|lhs, rhs| {
        lhs.1
             .0
            .total_cmp(&rhs.1 .0)
            .then_with(|| lhs.0.cmp(&rhs.0))
    })?;

    if weight_sum <= 0.0 {
        return None;
    }

    let r = (r_sum / weight_sum).clamp(0.0, 255.0).round() as u8;
    let g = (g_sum / weight_sum).clamp(0.0, 255.0).round() as u8;
    let b = (b_sum / weight_sum).clamp(0.0, 255.0).round() as u8;
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

pub(crate) fn sha256_file_hex(path: &Path) -> Result<String, LumisError> {
    let file = fs::File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 65_536];

    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }

    Ok(hasher.finalize_hex())
}

pub(crate) fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize_hex()
}

struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buffer_len: usize,
    total_bytes: u64,
}

impl Sha256 {
    const INITIAL_STATE: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];

    fn new() -> Self {
        Self {
            state: Self::INITIAL_STATE,
            buffer: [0_u8; 64],
            buffer_len: 0,
            total_bytes: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);

        if self.buffer_len > 0 {
            let needed = 64 - self.buffer_len;
            let take = needed.min(data.len());
            self.buffer[self.buffer_len..self.buffer_len + take].copy_from_slice(&data[..take]);
            self.buffer_len += take;
            data = &data[take..];

            if self.buffer_len == 64 {
                let block = self.buffer;
                self.compress_block(&block);
                self.buffer_len = 0;
            }
        }

        while data.len() >= 64 {
            let block: [u8; 64] = data[..64].try_into().expect("64-byte slice");
            self.compress_block(&block);
            data = &data[64..];
        }

        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buffer_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let total_bits = self.total_bytes.wrapping_mul(8);
        self.buffer[self.buffer_len] = 0x80;
        self.buffer_len += 1;

        if self.buffer_len > 56 {
            self.buffer[self.buffer_len..64].fill(0);
            let block = self.buffer;
            self.compress_block(&block);
            self.buffer_len = 0;
        }

        self.buffer[self.buffer_len..56].fill(0);
        self.buffer[56..64].copy_from_slice(&total_bits.to_be_bytes());
        let block = self.buffer;
        self.compress_block(&block);

        let mut hex = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{word:08x}");
        }
        hex
    }

    fn compress_block(&mut self, block: &[u8; 64]) {
        let mut w = [0_u32; 64];
        for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;

        for (&k, &word) in Self::K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k)
                .wrapping_add(word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}
