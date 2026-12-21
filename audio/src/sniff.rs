use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Detected audio container signature from leading file bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioSignature {
    OggOpus,
    OggVorbis,
    OggOther,
    Flac,
    Wav,
    Aiff,
    Caf,
    Mp3,
    M4a,
}

impl AudioSignature {
    pub fn container_label(self) -> &'static str {
        match self {
            AudioSignature::OggOpus | AudioSignature::OggVorbis | AudioSignature::OggOther => "OGG",
            AudioSignature::Flac => "FLAC",
            AudioSignature::Wav => "WAV",
            AudioSignature::Aiff => "AIFF",
            AudioSignature::Caf => "CAF",
            AudioSignature::Mp3 => "MP3",
            AudioSignature::M4a => "M4A",
        }
    }

    pub fn symphonia_extension_hint(self) -> &'static str {
        match self {
            AudioSignature::OggOpus => "opus",
            AudioSignature::OggVorbis | AudioSignature::OggOther => "ogg",
            AudioSignature::Flac => "flac",
            AudioSignature::Wav => "wav",
            AudioSignature::Aiff => "aiff",
            AudioSignature::Caf => "caf",
            AudioSignature::Mp3 => "mp3",
            AudioSignature::M4a => "m4a",
        }
    }
}

/// Inspects the leading magic bytes of a file to identify known audio containers.
pub fn sniff_audio_bytes(header: &[u8]) -> Option<AudioSignature> {
    if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WAVE" {
        return Some(AudioSignature::Wav);
    }
    if header.len() >= 4 && &header[0..4] == b"fLaC" {
        return Some(AudioSignature::Flac);
    }
    if header.len() >= 12
        && &header[0..4] == b"FORM"
        && (&header[8..12] == b"AIFF" || &header[8..12] == b"AIFC")
    {
        return Some(AudioSignature::Aiff);
    }
    if header.len() >= 4 && &header[0..4] == b"caff" {
        return Some(AudioSignature::Caf);
    }
    if header.len() >= 4 && &header[0..4] == b"OggS" {
        // Ogg page header: 26 bytes + page_segments (byte 26) + segment_table -> payload start.
        if header.len() >= 27 {
            let seg_count = usize::from(header[26]);
            let payload_start = 27 + seg_count;
            if header.len() >= payload_start + 8
                && &header[payload_start..payload_start + 8] == b"OpusHead"
            {
                return Some(AudioSignature::OggOpus);
            }
            if header.len() >= payload_start + 7
                && &header[payload_start..payload_start + 7] == b"\x01vorbis"
            {
                return Some(AudioSignature::OggVorbis);
            }
        }
        if header.windows(8).any(|w| w == b"OpusHead") {
            return Some(AudioSignature::OggOpus);
        }
        if header.windows(7).any(|w| w == b"\x01vorbis") {
            return Some(AudioSignature::OggVorbis);
        }
        return Some(AudioSignature::OggOther);
    }
    if header.len() >= 3 && &header[0..3] == b"ID3" {
        return Some(AudioSignature::Mp3);
    }
    // MPEG-1/2 Layer III frame sync (11 set bits, valid layer/bitrate/sample-rate).
    if header.len() >= 4
        && header[0] == 0xFF
        && (header[1] & 0xE0) == 0xE0
        && (header[1] & 0x18) != 0x08
        && (header[1] & 0x06) == 0x02
        && (header[2] & 0xF0) != 0xF0
        && (header[2] & 0x0C) != 0x0C
    {
        return Some(AudioSignature::Mp3);
    }
    // ISO BMFF audio-only brands (M4A, M4B, F4A).
    if header.len() >= 12 && &header[4..8] == b"ftyp" {
        let brand = &header[8..12];
        if matches!(brand, b"M4A " | b"M4B " | b"F4A " | b"M4P ") {
            return Some(AudioSignature::M4a);
        }
    }
    None
}

/// Reads up to 128 leading bytes from `path` and sniffs its audio container signature.
pub fn sniff_audio_container(path: &Path) -> Option<AudioSignature> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 128];
    let n = file.read(&mut buf).ok()?;
    sniff_audio_bytes(&buf[..n])
}

/// Returns true if `path` matches a known audio signature (magic bytes) or audio extension.
pub fn is_likely_audio_file(path: &Path) -> bool {
    if sniff_audio_container(path).is_some() {
        return true;
    }
    crate::probe::is_audio_extension(path)
}
