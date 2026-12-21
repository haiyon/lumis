use std::path::Path;
use std::process::Command;

use serde::Deserialize;

use crate::error::VideoError;
use crate::limits::summarize_stderr;
use crate::types::{AudioTrackInfo, FfprobeMetadata, VideoTrackInfo};

#[derive(Debug, Deserialize)]
struct RawFfprobeOutput {
    #[serde(default)]
    streams: Vec<RawFfprobeStream>,
    format: Option<RawFfprobeFormat>,
}

#[derive(Debug, Deserialize)]
struct RawFfprobeFormat {
    format_name: Option<String>,
    duration: Option<String>,
    bit_rate: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawFfprobeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    profile: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    pix_fmt: Option<String>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u16>,
    channel_layout: Option<String>,
    bits_per_raw_sample: Option<String>,
    bit_rate: Option<String>,
    duration: Option<String>,
}

/// Runs `ffprobe -print_format json -show_format -show_streams` and parses structured metadata.
pub fn inspect_with_ffprobe(ffprobe: &Path, input: &Path) -> Result<FfprobeMetadata, VideoError> {
    let output = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(input)
        .output()?;

    if !output.status.success() {
        return Err(VideoError::Probe(format!(
            "ffprobe failed: {}",
            summarize_stderr(&output.stderr)
        )));
    }

    let raw: RawFfprobeOutput = serde_json::from_slice(&output.stdout)
        .map_err(|err| VideoError::Probe(format!("failed to parse ffprobe JSON: {err}")))?;

    let container = raw
        .format
        .as_ref()
        .and_then(|f| f.format_name.as_deref())
        .map(|names| normalize_ffprobe_container(names, input));

    let format_duration = raw
        .format
        .as_ref()
        .and_then(|f| f.duration.as_deref())
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.0);

    let format_bitrate_kbps = raw
        .format
        .as_ref()
        .and_then(|f| f.bit_rate.as_deref())
        .and_then(|s| s.parse::<u64>().ok())
        .map(|bps| ((bps as f64) / 1000.0).round() as u32);

    let mut video: Option<VideoTrackInfo> = None;
    let mut audio: Option<AudioTrackInfo> = None;
    let mut fallback_duration: Option<f64> = None;

    for stream in raw.streams {
        let stream_dur = stream
            .duration
            .as_deref()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|d| d.is_finite() && *d > 0.0);
        if fallback_duration.is_none() {
            fallback_duration = stream_dur;
        }

        match stream.codec_type.as_deref() {
            Some("video") if video.is_none() => {
                let fps = stream
                    .avg_frame_rate
                    .as_deref()
                    .and_then(parse_fraction)
                    .or_else(|| stream.r_frame_rate.as_deref().and_then(parse_fraction));
                let bitrate_kbps = stream
                    .bit_rate
                    .as_deref()
                    .and_then(|s| s.parse::<u64>().ok())
                    .map(|bps| ((bps as f64) / 1000.0).round() as u32);

                video = Some(VideoTrackInfo {
                    codec: pretty_codec_name(stream.codec_name.as_deref().unwrap_or("unknown")),
                    profile: stream.profile,
                    width: stream.width,
                    height: stream.height,
                    fps,
                    pixel_format: stream.pix_fmt,
                    bitrate_kbps,
                });
            }
            Some("audio") if audio.is_none() => {
                let sample_rate = stream
                    .sample_rate
                    .as_deref()
                    .and_then(|s| s.parse::<u32>().ok());
                let bits_per_sample = stream
                    .bits_per_raw_sample
                    .as_deref()
                    .and_then(|s| s.parse::<u32>().ok())
                    .filter(|&b| b > 0);
                let bitrate_kbps = stream
                    .bit_rate
                    .as_deref()
                    .and_then(|s| s.parse::<u64>().ok())
                    .map(|bps| ((bps as f64) / 1000.0).round() as u32);

                audio = Some(AudioTrackInfo {
                    codec: pretty_codec_name(stream.codec_name.as_deref().unwrap_or("unknown")),
                    sample_rate,
                    channels: stream.channels,
                    channel_layout: stream.channel_layout,
                    bits_per_sample,
                    bitrate_kbps,
                });
            }
            _ => {}
        }
    }

    Ok(FfprobeMetadata {
        container,
        duration_seconds: format_duration.or(fallback_duration),
        bitrate_kbps: format_bitrate_kbps,
        video,
        audio,
    })
}

fn normalize_ffprobe_container(format_names: &str, input: &Path) -> String {
    let parts: Vec<&str> = format_names.split(',').collect();
    if let Some(ext) = input.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if parts.iter().any(|p| p.eq_ignore_ascii_case(&lower)) {
            return lower.to_ascii_uppercase();
        }
        if lower == "mkv" && parts.contains(&"matroska") {
            return "MKV".to_string();
        }
    }
    match parts.first().copied().unwrap_or("unknown") {
        "matroska" => "MKV".to_string(),
        other => other.to_ascii_uppercase(),
    }
}

fn parse_fraction(raw: &str) -> Option<f64> {
    if let Some((num, den)) = raw.split_once('/') {
        let n: f64 = num.parse().ok()?;
        let d: f64 = den.parse().ok()?;
        if d > 0.0 && n > 0.0 {
            let val = n / d;
            if val.is_finite() {
                return Some((val * 1000.0).round() / 1000.0);
            }
        }
        None
    } else {
        raw.parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
    }
}

fn pretty_codec_name(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "h264" => "H.264".to_string(),
        "hevc" | "h265" => "HEVC".to_string(),
        "av1" => "AV1".to_string(),
        "vp9" => "VP9".to_string(),
        "vp8" => "VP8".to_string(),
        "aac" => "AAC".to_string(),
        "mp3" => "MP3".to_string(),
        "opus" => "Opus".to_string(),
        "flac" => "FLAC".to_string(),
        "vorbis" => "Vorbis".to_string(),
        "alac" => "ALAC".to_string(),
        other if other.starts_with("pcm_") => "PCM".to_string(),
        other => other.to_ascii_uppercase(),
    }
}
