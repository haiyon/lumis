use std::fs::File;
use std::io::Read;
use std::path::Path;

use mp4parse::{CodecType, SampleEntry, TrackType};
use sha2::{Digest, Sha256};
use symphonia::core::codecs::{CodecType as SymphoniaCodec, CODEC_TYPE_NULL};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::error::VideoError;
use crate::ffprobe::inspect_with_ffprobe;
use crate::limits::validate_video_input;
use crate::sniff::{sniff_video_container, VideoSignature};
use crate::toolchain::FfmpegToolchain;
use crate::types::{AudioTrackInfo, VideoMetadata, VideoTrackInfo};

/// Computes streaming SHA-256 hex digest of a file.
pub fn sha256_file(path: &Path) -> Result<String, VideoError> {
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

/// Fast pure-Rust video container probe (supports MP4/MOV via `mp4parse`, and MKV/WebM via `symphonia`).
pub fn probe_video_builtin(path: &Path) -> Result<VideoMetadata, VideoError> {
    let file_size = validate_video_input(path)?;
    let sha256 = sha256_file(path)?;
    let sniffed = sniff_video_container(path);

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    let is_isobmff = matches!(sniffed, Some(VideoSignature::Mp4 | VideoSignature::Mov))
        || (sniffed.is_none() && matches!(ext.as_str(), "mp4" | "m4v" | "mov"));

    if is_isobmff {
        let container_label = sniffed
            .map(|s| s.container_label().to_string())
            .unwrap_or_else(|| ext.to_ascii_uppercase());
        if let Ok(meta) = probe_mp4_container(path, &container_label, file_size, sha256.clone()) {
            return Ok(meta);
        }
    }

    // Fallback: Symphonia for MKV / WebM / ISO BMFF audio & container timing.
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(sig) = sniffed {
        hint.with_extension(sig.extension_hint());
    } else if !ext.is_empty() {
        hint.with_extension(&ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| {
            VideoError::UnsupportedFormat(format!("built-in container probe unsupported: {err}"))
        })?;

    let mut audio_track = None;
    let mut duration_seconds: Option<f64> = None;

    for track in probed.format.tracks() {
        let params = &track.codec_params;
        if params.codec == CODEC_TYPE_NULL {
            continue;
        }
        let track_dur = match (params.n_frames, params.sample_rate) {
            (Some(frames), Some(sr)) if sr > 0 => Some(frames as f64 / sr as f64),
            _ => None,
        };
        if duration_seconds.is_none() {
            duration_seconds = track_dur;
        }
        if audio_track.is_none() && params.sample_rate.is_some() {
            audio_track = Some(AudioTrackInfo {
                codec: symphonia_codec_label(params.codec).to_string(),
                sample_rate: params.sample_rate,
                channels: params.channels.map(|c| c.count() as u16),
                channel_layout: None,
                bits_per_sample: params.bits_per_sample,
                bitrate_kbps: None,
            });
        }
    }

    let bitrate_kbps = duration_seconds.and_then(|dur| {
        if dur > 0.0 {
            Some(((file_size as f64 * 8.0) / (dur * 1000.0)).round() as u32)
        } else {
            None
        }
    });

    let container = sniffed
        .map(|s| s.container_label().to_string())
        .or_else(|| (!ext.is_empty()).then(|| ext.to_ascii_uppercase()))
        .unwrap_or_else(|| "UNKNOWN".to_string());

    Ok(VideoMetadata {
        input_path: path.display().to_string(),
        probe_backend: "builtin".to_string(),
        container,
        file_size,
        sha256,
        duration_seconds,
        bitrate_kbps,
        video: None,
        audio: audio_track,
    })
}

/// Dual-layer video inspection: pure-Rust fast-path first, automatically enriched or backed up by
/// `ffprobe` when `deep` is true or when built-in probing lacks video stream details.
pub fn probe_video(path: &Path, deep: bool) -> Result<VideoMetadata, VideoError> {
    let file_size = validate_video_input(path)?;
    let builtin = probe_video_builtin(path);

    let need_ffprobe = deep
        || builtin.is_err()
        || builtin
            .as_ref()
            .is_ok_and(|m| m.video.is_none() || m.duration_seconds.is_none());

    // Only probe host ffmpeg/ffprobe when the fast built-in path actually needs enrichment.
    let ffprobe_result = if need_ffprobe {
        FfmpegToolchain::detect()
            .ffprobe_binary()
            .as_deref()
            .and_then(|bin| inspect_with_ffprobe(bin, path).ok())
    } else {
        None
    };

    match (builtin, ffprobe_result) {
        (Ok(b), Some(fp)) => Ok(VideoMetadata {
            input_path: b.input_path,
            probe_backend: "builtin+ffprobe".to_string(),
            container: if b.container != "UNKNOWN" {
                b.container
            } else {
                fp.container.unwrap_or_else(|| "UNKNOWN".to_string())
            },
            file_size: b.file_size,
            sha256: b.sha256,
            duration_seconds: fp.duration_seconds.or(b.duration_seconds),
            bitrate_kbps: fp.bitrate_kbps.or(b.bitrate_kbps),
            video: fp.video.or(b.video),
            audio: fp.audio.or(b.audio),
        }),
        (Ok(b), None) => Ok(b),
        (Err(_), Some(fp)) => {
            let sha256 = sha256_file(path)?;
            Ok(VideoMetadata {
                input_path: path.display().to_string(),
                probe_backend: "ffprobe".to_string(),
                container: fp.container.unwrap_or_else(|| "UNKNOWN".to_string()),
                file_size,
                sha256,
                duration_seconds: fp.duration_seconds,
                bitrate_kbps: fp.bitrate_kbps,
                video: fp.video,
                audio: fp.audio,
            })
        }
        (Err(err), None) => Err(VideoError::Probe(format!(
            "{err}. Install `ffmpeg`/`ffprobe` for full container inspection."
        ))),
    }
}

fn probe_mp4_container(
    path: &Path,
    container_label: &str,
    file_size: u64,
    sha256: String,
) -> Result<VideoMetadata, VideoError> {
    let mut file = File::open(path)?;
    let ctx = mp4parse::read_mp4(&mut file)
        .map_err(|err| VideoError::Probe(format!("mp4parse failed: {err:?}")))?;

    let mut video: Option<VideoTrackInfo> = None;
    let mut audio: Option<AudioTrackInfo> = None;
    let mut max_duration: Option<f64> = None;

    for track in &ctx.tracks {
        let track_dur = match (track.duration, track.timescale) {
            (Some(d), Some(ts)) if ts.0 > 0 => Some(d.0 as f64 / ts.0 as f64),
            _ => None,
        };
        if let Some(d) = track_dur {
            max_duration = Some(max_duration.map_or(d, |cur| cur.max(d)));
        }

        match track.track_type {
            TrackType::Video if video.is_none() => {
                let (mut codec, width, height) = track
                    .stsd
                    .as_ref()
                    .and_then(|stsd| stsd.descriptions.first())
                    .map(|entry| match entry {
                        SampleEntry::Video(v) => (
                            mp4_codec_label(v.codec_type).to_string(),
                            Some(u32::from(v.width)),
                            Some(u32::from(v.height)),
                        ),
                        _ => ("Unknown".to_string(), None, None),
                    })
                    .unwrap_or_else(|| ("Unknown".to_string(), None, None));

                // mp4parse 0.17 does not expose a dedicated HEVC enum variant; check for hvc1/hev1/hvcC boxes.
                if codec == "Unknown" && detect_hevc_box_marker(path) {
                    codec = "HEVC".to_string();
                }

                video = Some(VideoTrackInfo {
                    codec,
                    profile: None,
                    width,
                    height,
                    fps: None,
                    pixel_format: None,
                    bitrate_kbps: None,
                });
            }
            TrackType::Audio if audio.is_none() => {
                let (codec, sample_rate, channels) = track
                    .stsd
                    .as_ref()
                    .and_then(|stsd| stsd.descriptions.first())
                    .map(|entry| match entry {
                        SampleEntry::Audio(a) => (
                            mp4_codec_label(a.codec_type).to_string(),
                            Some(a.samplerate as u32),
                            Some(a.channelcount as u16),
                        ),
                        _ => ("Unknown".to_string(), None, None),
                    })
                    .unwrap_or_else(|| ("Unknown".to_string(), None, None));

                audio = Some(AudioTrackInfo {
                    codec,
                    sample_rate,
                    channels,
                    channel_layout: None,
                    bits_per_sample: None,
                    bitrate_kbps: None,
                });
            }
            _ => {}
        }
    }

    let bitrate_kbps = max_duration.and_then(|dur| {
        if dur > 0.0 {
            Some(((file_size as f64 * 8.0) / (dur * 1000.0)).round() as u32)
        } else {
            None
        }
    });

    Ok(VideoMetadata {
        input_path: path.display().to_string(),
        probe_backend: "builtin".to_string(),
        container: container_label.to_string(),
        file_size,
        sha256,
        duration_seconds: max_duration,
        bitrate_kbps,
        video,
        audio,
    })
}

/// Scans leading/trailing MP4 metadata windows (up to 64 KiB each) for HEVC sample entry markers
/// (`hvc1`, `hev1`, `hvcC`) when `mp4parse` reports an unknown video codec.
fn detect_hevc_box_marker(path: &Path) -> bool {
    use std::io::{Seek, SeekFrom};

    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return false;
    };

    let has_marker = |buf: &[u8]| {
        buf.windows(4)
            .any(|w| w == b"hvc1" || w == b"hev1" || w == b"hvcC")
    };

    let head_len = len.min(64 * 1024) as usize;
    let mut head = vec![0u8; head_len];
    if file.read_exact(&mut head).is_ok() && has_marker(&head) {
        return true;
    }

    if len > 64 * 1024 {
        let tail_start = len.saturating_sub(64 * 1024);
        let tail_len = (len - tail_start) as usize;
        let mut tail = vec![0u8; tail_len];
        if file.seek(SeekFrom::Start(tail_start)).is_ok()
            && file.read_exact(&mut tail).is_ok()
            && has_marker(&tail)
        {
            return true;
        }
    }

    false
}

fn mp4_codec_label(codec: CodecType) -> &'static str {
    match codec {
        CodecType::H264 => "H.264",
        CodecType::AV1 => "AV1",
        CodecType::VP9 => "VP9",
        CodecType::VP8 => "VP8",
        CodecType::AAC => "AAC",
        CodecType::MP3 => "MP3",
        CodecType::FLAC => "FLAC",
        CodecType::Opus => "Opus",
        CodecType::ALAC => "ALAC",
        CodecType::LPCM => "PCM",
        _ => "Unknown",
    }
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
