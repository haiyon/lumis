use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Detected video container signature from leading magic bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoSignature {
    Mp4,
    Mov,
    Mkv,
    Webm,
    Avi,
    Flv,
    MpegTs,
}

impl VideoSignature {
    pub fn container_label(self) -> &'static str {
        match self {
            VideoSignature::Mp4 => "MP4",
            VideoSignature::Mov => "MOV",
            VideoSignature::Mkv => "MKV",
            VideoSignature::Webm => "WEBM",
            VideoSignature::Avi => "AVI",
            VideoSignature::Flv => "FLV",
            VideoSignature::MpegTs => "MPEG-TS",
        }
    }

    pub fn extension_hint(self) -> &'static str {
        match self {
            VideoSignature::Mp4 => "mp4",
            VideoSignature::Mov => "mov",
            VideoSignature::Mkv => "mkv",
            VideoSignature::Webm => "webm",
            VideoSignature::Avi => "avi",
            VideoSignature::Flv => "flv",
            VideoSignature::MpegTs => "ts",
        }
    }
}

pub fn is_video_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "flv" | "ts" | "m2ts" | "wmv"
            )
        })
}

/// Inspects leading file bytes to identify known video containers.
///
/// Explicitly excludes audio-only ISO BMFF brands (`M4A `, `M4B `, `F4A `, `M4P `) so audio files
/// are not misclassified as video.
pub fn sniff_video_bytes(header: &[u8]) -> Option<VideoSignature> {
    // ISO Base Media File Format (MP4 / MOV / M4V)
    if header.len() >= 12 && &header[4..8] == b"ftyp" {
        let brand = &header[8..12];
        // Exclude audio-only ISO BMFF brands and HEIF/AVIF image brands.
        if matches!(
            brand,
            b"M4A "
                | b"M4B "
                | b"F4A "
                | b"M4P "
                | b"avif"
                | b"avis"
                | b"heic"
                | b"heix"
                | b"mif1"
                | b"msf1"
        ) {
            return None;
        }
        if brand == b"qt  " {
            return Some(VideoSignature::Mov);
        }
        return Some(VideoSignature::Mp4);
    }

    // EBML header (Matroska / WebM)
    if header.len() >= 4 && header[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        if header.windows(4).any(|w| w == b"webm") {
            return Some(VideoSignature::Webm);
        }
        return Some(VideoSignature::Mkv);
    }

    // RIFF AVI
    if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"AVI " {
        return Some(VideoSignature::Avi);
    }

    // Flash Video
    if header.len() >= 4 && &header[0..3] == b"FLV" && header[3] == 0x01 {
        return Some(VideoSignature::Flv);
    }

    // MPEG Transport Stream (188-byte packets starting with 0x47 sync byte)
    if header.len() >= 377 && header[0] == 0x47 && header[188] == 0x47 && header[376] == 0x47 {
        return Some(VideoSignature::MpegTs);
    }

    None
}

/// Reads up to 512 leading bytes from `path` and sniffs its video container signature.
pub fn sniff_video_container(path: &Path) -> Option<VideoSignature> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 512];
    let n = file.read(&mut buf).ok()?;
    sniff_video_bytes(&buf[..n])
}

/// Returns true if `path` matches a known video container signature (magic bytes) or video extension.
pub fn is_likely_video_file(path: &Path) -> bool {
    if sniff_video_container(path).is_some() {
        return true;
    }
    is_video_extension(path)
}
