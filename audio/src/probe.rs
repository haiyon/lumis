use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use sha2::{Digest, Sha256};
use symphonia::core::codecs::{CodecType as SymphoniaCodec, CODEC_TYPE_NULL};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::error::AudioError;
use crate::limits::MAX_AUDIO_INPUT_BYTES;
use crate::sniff::{sniff_audio_container, AudioSignature};
use crate::types::AudioMetadata;

pub fn is_audio_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "wav"
                    | "wave"
                    | "flac"
                    | "opus"
                    | "mp3"
                    | "m4a"
                    | "aac"
                    | "ogg"
                    | "oga"
                    | "aiff"
                    | "aif"
                    | "caf"
                    | "alac"
                    | "wma"
                    | "mka"
            )
        })
}

pub fn sha256_file(path: &Path) -> Result<String, AudioError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 128 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

pub(crate) fn validate_audio_input(path: &Path) -> Result<u64, AudioError> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(AudioError::InvalidInput(format!(
            "refusing to read symbolic link: {}",
            path.display()
        )));
    }
    if !meta.is_file() {
        return Err(AudioError::InvalidInput(format!(
            "input path is not a regular file: {}",
            path.display()
        )));
    }
    if meta.len() == 0 {
        return Err(AudioError::InvalidInput(format!(
            "input file is empty: {}",
            path.display()
        )));
    }
    if meta.len() > MAX_AUDIO_INPUT_BYTES {
        return Err(AudioError::InvalidInput(format!(
            "input file exceeds maximum safe size ({} bytes): {}",
            MAX_AUDIO_INPUT_BYTES,
            path.display()
        )));
    }
    Ok(meta.len())
}

pub fn probe_audio(path: &Path) -> Result<AudioMetadata, AudioError> {
    let file_size = validate_audio_input(path)?;
    let sha256 = sha256_file(path)?;
    let sniffed = sniff_audio_container(path);

    // Magic-byte-first fast path for Ogg Opus (covers `.opus`, `.ogg` containing Opus, or extensionless files).
    let is_opus = sniffed == Some(AudioSignature::OggOpus)
        || (sniffed.is_none()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("opus")));
    if is_opus {
        if let Ok(meta) = probe_ogg_opus(path, file_size, sha256.clone()) {
            return Ok(meta);
        }
    }

    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(sig) = sniffed {
        hint.with_extension(sig.symphonia_extension_hint());
    } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| AudioError::UnsupportedFormat(format!("unable to probe audio: {err}")))?;

    let track = probed
        .format
        .default_track()
        .or_else(|| {
            probed
                .format
                .tracks()
                .iter()
                .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        })
        .ok_or_else(|| AudioError::UnsupportedFormat("no audio track found".to_string()))?;

    let params = &track.codec_params;
    let sample_rate = params.sample_rate;
    let channels = params.channels.map(|c| c.count() as u16);
    let bits_per_sample = params.bits_per_sample;
    let duration_seconds = match (params.n_frames, params.sample_rate) {
        (Some(frames), Some(sr)) if sr > 0 => Some(frames as f64 / sr as f64),
        _ => None,
    };
    let bitrate_kbps = duration_seconds.and_then(|dur| {
        if dur > 0.0 {
            Some(((file_size as f64 * 8.0) / (dur * 1000.0)).round() as u32)
        } else {
            None
        }
    });

    let container = sniffed
        .map(|sig| sig.container_label().to_string())
        .or_else(|| {
            path.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_uppercase())
        })
        .unwrap_or_else(|| "UNKNOWN".to_string());

    Ok(AudioMetadata {
        input_path: path.display().to_string(),
        container,
        codec: symphonia_codec_label(params.codec).to_string(),
        file_size,
        sha256,
        duration_seconds,
        sample_rate,
        channels,
        bits_per_sample,
        bitrate_kbps,
    })
}

fn probe_ogg_opus(
    path: &Path,
    file_size: u64,
    sha256: String,
) -> Result<AudioMetadata, AudioError> {
    let file = File::open(path)?;
    let mut reader = opus_pure::OggOpusReader::new(BufReader::new(file))
        .map_err(|err| AudioError::Decode(format!("invalid Ogg Opus stream: {err:?}")))?;
    let head = reader.head().clone();
    let channels = u16::from(head.channel_count);
    let sample_rate = if head.input_sample_rate > 0 {
        head.input_sample_rate
    } else {
        48_000
    };

    // O(1) tail-seek for the final Ogg page granule position (avoids scanning multi-hour files);
    // falls back to full packet scanning only when no positive granule is present in the tail.
    let effective_samples = if let Some(granule) = find_final_ogg_granule_tail(path, file_size) {
        granule.saturating_sub(u64::from(head.pre_skip))
    } else {
        let mut total_samples_48k: u64 = 0;
        let mut final_granule: Option<i64> = None;
        let mut pkt = opus_pure::OggPacket::default();
        while reader
            .read_packet_into(&mut pkt)
            .map_err(|err| AudioError::Decode(format!("failed scanning Opus packet: {err:?}")))?
        {
            if pkt.page_granule > 0 {
                final_granule = Some(pkt.page_granule);
            }
            if let Ok(samples) = opus_pure::packet::samples_48k(&pkt.data) {
                total_samples_48k = total_samples_48k.saturating_add(samples as u64);
            }
        }
        final_granule
            .filter(|&g| g > 0)
            .map(|g| (g as u64).saturating_sub(u64::from(head.pre_skip)))
            .unwrap_or_else(|| total_samples_48k.saturating_sub(u64::from(head.pre_skip)))
    };
    let duration_seconds = if effective_samples > 0 {
        Some(effective_samples as f64 / 48_000.0)
    } else {
        None
    };
    let bitrate_kbps = duration_seconds.and_then(|dur| {
        if dur > 0.0 {
            Some(((file_size as f64 * 8.0) / (dur * 1000.0)).round() as u32)
        } else {
            None
        }
    });

    Ok(AudioMetadata {
        input_path: path.display().to_string(),
        container: "OGG".to_string(),
        codec: "Opus".to_string(),
        file_size,
        sha256,
        duration_seconds,
        sample_rate: Some(sample_rate),
        channels: Some(channels),
        bits_per_sample: None,
        bitrate_kbps,
    })
}

/// Reads up to the last 64 KiB of an Ogg stream and extracts the final valid page's granule
/// position in O(1) I/O without linearly decoding every page.
fn find_final_ogg_granule_tail(path: &Path, file_size: u64) -> Option<u64> {
    use std::io::{Seek, SeekFrom};

    let tail_len = file_size.min(64 * 1024) as usize;
    if tail_len < 27 {
        return None;
    }
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(file_size - tail_len as u64))
        .ok()?;
    let mut buf = vec![0u8; tail_len];
    file.read_exact(&mut buf).ok()?;

    // Scan backward for the last valid OggS capture pattern (version byte == 0).
    for i in (0..=tail_len - 27).rev() {
        if &buf[i..i + 4] == b"OggS" && buf[i + 4] == 0 {
            let granule = i64::from_le_bytes(buf[i + 6..i + 14].try_into().ok()?);
            if granule > 0 {
                return Some(granule as u64);
            }
        }
    }
    None
}

fn symphonia_codec_label(codec: SymphoniaCodec) -> &'static str {
    use symphonia::core::codecs::*;
    match codec {
        CODEC_TYPE_PCM_S16LE | CODEC_TYPE_PCM_S16BE | CODEC_TYPE_PCM_S24LE
        | CODEC_TYPE_PCM_S24BE | CODEC_TYPE_PCM_S32LE | CODEC_TYPE_PCM_S32BE
        | CODEC_TYPE_PCM_F32LE | CODEC_TYPE_PCM_F32BE | CODEC_TYPE_PCM_F64LE
        | CODEC_TYPE_PCM_F64BE | CODEC_TYPE_PCM_U8 => "PCM",
        CODEC_TYPE_FLAC => "FLAC",
        CODEC_TYPE_MP1 => "MP1",
        CODEC_TYPE_MP2 => "MP2",
        CODEC_TYPE_MP3 => "MP3",
        CODEC_TYPE_AAC => "AAC",
        CODEC_TYPE_VORBIS => "Vorbis",
        CODEC_TYPE_OPUS => "Opus",
        CODEC_TYPE_ALAC => "ALAC",
        _ => "Audio",
    }
}
