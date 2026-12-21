use std::path::Path;
use std::process::Command;

use crate::error::VideoError;
use crate::limits::{summarize_stderr, validate_video_input};
use crate::toolchain::{
    detect_vaapi_device, missing_ffmpeg_error, FfmpegToolchain, ResolvedVideoCodec,
};
use crate::types::{
    FfmpegAudioEffort, FfmpegAudioFormat, FfmpegAudioOptions, FfmpegAudioResult, HwAccelMode,
    VideoCodec, VideoCompressionOptions, VideoCompressionResult, VideoFormat, VideoPreset,
};

/// Transcodes an audio file using `ffmpeg`, writing the finalized output to `staged_output`.
///
/// Callers in CLI or applications can pass a temporary sibling path to `staged_output` and
/// atomically rename it into place after this function succeeds.
pub fn transcode_audio_ffmpeg_to_path(
    toolchain: &FfmpegToolchain,
    input: &Path,
    staged_output: &Path,
    options: &FfmpegAudioOptions,
) -> Result<FfmpegAudioResult, VideoError> {
    validate_ffmpeg_audio_options(options)?;
    let original_size = validate_video_input(input)?;
    let ffmpeg = toolchain
        .ffmpeg_binary()
        .ok_or_else(|| missing_ffmpeg_error("FFmpeg audio transcoding"))?;

    let (codec, muxer, default_bitrate) = match options.format {
        FfmpegAudioFormat::Opus => ("libopus", "opus", if options.speech { 32 } else { 96 }),
        FfmpegAudioFormat::Flac => ("flac", "flac", 0),
        FfmpegAudioFormat::Wav => ("pcm_s16le", "wav", 0),
        FfmpegAudioFormat::Mp3 => ("libmp3lame", "mp3", if options.speech { 64 } else { 160 }),
        // Use standard MP4 muxer with +faststart for .m4a AAC output (more portable than `ipod`).
        FfmpegAudioFormat::Aac => ("aac", "mp4", if options.speech { 64 } else { 128 }),
        FfmpegAudioFormat::Ogg => ("libvorbis", "ogg", if options.speech { 64 } else { 128 }),
    };

    let same_format = input
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(options.format.extension()));

    let mut cmd = Command::new(&ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args(["-vn", "-c:a", codec]);

    if options.strip_metadata {
        cmd.args(["-map_metadata", "-1"]);
    }

    if let Some(channels) = options.channels {
        cmd.args(["-ac", &channels.to_string()]);
    } else if options.speech {
        cmd.args(["-ac", "1"]);
    }

    if let Some(sr) = options.sample_rate {
        cmd.args(["-ar", &sr.to_string()]);
    }

    if default_bitrate > 0 {
        let kbps = options.bitrate_kbps.unwrap_or(default_bitrate);
        cmd.args(["-b:a", &format!("{kbps}k")]);
    }

    match options.format {
        FfmpegAudioFormat::Opus => {
            if options.speech {
                cmd.args(["-application", "voip"]);
            }
            let level = match options.effort {
                FfmpegAudioEffort::Fast => "4",
                FfmpegAudioEffort::Balanced => "8",
                FfmpegAudioEffort::Best => "10",
            };
            cmd.args(["-compression_level", level]);
        }
        FfmpegAudioFormat::Flac => {
            let level = match options.effort {
                FfmpegAudioEffort::Fast => "2",
                FfmpegAudioEffort::Balanced => "5",
                FfmpegAudioEffort::Best => "8",
            };
            cmd.args(["-compression_level", level]);
        }
        FfmpegAudioFormat::Aac => {
            cmd.args(["-movflags", "+faststart"]);
        }
        _ => {}
    }

    if options.normalize {
        cmd.args(["-af", "loudnorm=I=-16:TP=-1.5:LRA=11"]);
    }

    cmd.args(["-f", muxer]).arg(staged_output);

    let output = cmd.output()?;
    if !output.status.success() {
        return Err(VideoError::Transcode(format!(
            "ffmpeg audio transcoding failed: {}",
            summarize_stderr(&output.stderr)
        )));
    }

    let mut skipped_because_larger = false;
    let staged_size = std::fs::metadata(staged_output)?.len();
    if options.prefer_smaller_output && same_format && staged_size >= original_size {
        std::fs::copy(input, staged_output)?;
        skipped_because_larger = true;
    }

    let optimized_size = std::fs::metadata(staged_output)?.len();
    let savings_bytes = original_size as i64 - optimized_size as i64;
    let savings_percent = if original_size > 0 {
        (savings_bytes as f64 / original_size as f64) * 100.0
    } else {
        0.0
    };

    Ok(FfmpegAudioResult {
        original_size,
        optimized_size,
        savings_bytes,
        savings_percent,
        skipped_because_larger,
    })
}

/// Compresses or converts a video file using `ffmpeg`, writing the result to `staged_output`.
pub fn compress_video_to_path(
    toolchain: &FfmpegToolchain,
    input: &Path,
    staged_output: &Path,
    options: &VideoCompressionOptions,
) -> Result<VideoCompressionResult, VideoError> {
    let resolved_codec = if options.format == VideoFormat::Gif {
        None
    } else {
        Some(resolve_video_codec(
            options.format,
            options.preset,
            options.codec,
        )?)
    };
    validate_video_options(options, resolved_codec)?;
    let original_size = validate_video_input(input)?;
    let ffmpeg = toolchain
        .ffmpeg_binary()
        .ok_or_else(|| missing_ffmpeg_error("Video compression"))?;

    let same_format = input
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(options.format.extension()));

    if options.format == VideoFormat::Gif {
        run_ffmpeg_gif(&ffmpeg, input, staged_output, options)?;
        let mut skipped_because_larger = false;
        let staged_size = std::fs::metadata(staged_output)?.len();
        if options.prefer_smaller_output && same_format && staged_size >= original_size {
            std::fs::copy(input, staged_output)?;
            skipped_because_larger = true;
        }
        let optimized_size = std::fs::metadata(staged_output)?.len();
        let savings_bytes = original_size as i64 - optimized_size as i64;
        let savings_percent = if original_size > 0 {
            (savings_bytes as f64 / original_size as f64) * 100.0
        } else {
            0.0
        };
        return Ok(VideoCompressionResult {
            original_size,
            optimized_size,
            savings_bytes,
            savings_percent,
            encoder_used: "gif(palettegen+paletteuse)".to_string(),
            hw_accelerated: false,
            skipped_because_larger,
        });
    }

    let resolved_codec = resolved_codec.expect("non-GIF format always resolves a video codec");
    let hw_candidate = match options.hw {
        HwAccelMode::Off => None,
        HwAccelMode::Auto => toolchain
            .pick_hw_encoder(resolved_codec)
            .map(str::to_string),
        HwAccelMode::On => {
            let Some(enc) = toolchain.pick_hw_encoder(resolved_codec) else {
                return Err(VideoError::Transcode(format!(
                    "no hardware encoder found for {} on this machine (detected: {}); retry with --hw auto or --hw off",
                    resolved_codec.label(),
                    if toolchain.hw_encoders.is_empty() {
                        "none".to_string()
                    } else {
                        toolchain.hw_encoders.join(", ")
                    }
                )));
            };
            Some(enc.to_string())
        }
    };

    let (encoder_used, hw_accelerated) = if let Some(hw_enc) = hw_candidate.as_deref() {
        match run_ffmpeg_video(
            &ffmpeg,
            input,
            staged_output,
            options,
            resolved_codec,
            Some(hw_enc),
        ) {
            Ok(()) => (hw_enc.to_string(), true),
            Err(hw_err) => {
                if options.hw == HwAccelMode::On {
                    return Err(hw_err);
                }
                run_ffmpeg_video(&ffmpeg, input, staged_output, options, resolved_codec, None)?;
                (software_encoder_name(resolved_codec).to_string(), false)
            }
        }
    } else {
        run_ffmpeg_video(&ffmpeg, input, staged_output, options, resolved_codec, None)?;
        (software_encoder_name(resolved_codec).to_string(), false)
    };

    let mut skipped_because_larger = false;
    let staged_size = std::fs::metadata(staged_output)?.len();
    if options.prefer_smaller_output && same_format && staged_size >= original_size {
        std::fs::copy(input, staged_output)?;
        skipped_because_larger = true;
    }

    let optimized_size = std::fs::metadata(staged_output)?.len();
    let savings_bytes = original_size as i64 - optimized_size as i64;
    let savings_percent = if original_size > 0 {
        (savings_bytes as f64 / original_size as f64) * 100.0
    } else {
        0.0
    };

    Ok(VideoCompressionResult {
        original_size,
        optimized_size,
        savings_bytes,
        savings_percent,
        encoder_used,
        hw_accelerated,
        skipped_because_larger,
    })
}

pub fn resolve_video_codec(
    format: VideoFormat,
    preset: VideoPreset,
    codec: VideoCodec,
) -> Result<ResolvedVideoCodec, VideoError> {
    let resolved = match codec {
        VideoCodec::Auto => match format {
            VideoFormat::Webm => ResolvedVideoCodec::Vp9,
            VideoFormat::Mp4 | VideoFormat::Mov | VideoFormat::Mkv => match preset {
                VideoPreset::Small => ResolvedVideoCodec::Hevc,
                VideoPreset::Web | VideoPreset::Balanced | VideoPreset::Archive => {
                    ResolvedVideoCodec::H264
                }
            },
            VideoFormat::Gif => unreachable!(),
        },
        VideoCodec::H264 => ResolvedVideoCodec::H264,
        VideoCodec::Hevc => ResolvedVideoCodec::Hevc,
        VideoCodec::Av1 => ResolvedVideoCodec::Av1,
        VideoCodec::Vp9 => ResolvedVideoCodec::Vp9,
    };

    if format == VideoFormat::Webm
        && !matches!(resolved, ResolvedVideoCodec::Vp9 | ResolvedVideoCodec::Av1)
    {
        return Err(VideoError::UnsupportedFormat(format!(
            "WebM container only supports VP9 or AV1 video codecs (requested {})",
            resolved.label()
        )));
    }

    Ok(resolved)
}

fn software_encoder_name(codec: ResolvedVideoCodec) -> &'static str {
    match codec {
        ResolvedVideoCodec::H264 => "libx264",
        ResolvedVideoCodec::Hevc => "libx265",
        ResolvedVideoCodec::Av1 => "libsvtav1",
        ResolvedVideoCodec::Vp9 => "libvpx-vp9",
    }
}

fn preset_defaults(preset: VideoPreset) -> (u8, Option<u32>, u32) {
    match preset {
        VideoPreset::Web => (24, Some(1080), 128),
        VideoPreset::Balanced => (23, None, 128),
        VideoPreset::Small => (28, Some(720), 96),
        VideoPreset::Archive => (18, None, 192),
    }
}

fn run_ffmpeg_video(
    ffmpeg: &Path,
    input: &Path,
    staged: &Path,
    options: &VideoCompressionOptions,
    codec: ResolvedVideoCodec,
    hw_encoder: Option<&str>,
) -> Result<(), VideoError> {
    let (default_crf, default_max_height, default_audio_kbps) = preset_defaults(options.preset);
    let crf = options.crf.unwrap_or(default_crf);
    let max_height = options.max_height.or(default_max_height);
    let audio_kbps = options.audio_bitrate_kbps.unwrap_or(default_audio_kbps);
    let is_vaapi = hw_encoder.is_some_and(|hw| hw.ends_with("_vaapi"));

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);

    if is_vaapi {
        let Some(device) = detect_vaapi_device() else {
            return Err(VideoError::Transcode(
                "VAAPI encoder requested but no /dev/dri/renderD* device was found".to_string(),
            ));
        };
        cmd.args(["-vaapi_device", device]);
    }

    cmd.arg("-i").arg(input);

    cmd.args(["-map", "0:v:0"]);
    if options.mute {
        cmd.arg("-an");
    } else {
        cmd.args(["-map", "0:a:0?"]);
    }

    if options.strip_metadata {
        cmd.args(["-map_metadata", "-1"]);
    }

    let mut filters = Vec::new();
    if let Some(max_h) = max_height {
        // Always round height down to an even number so yuv420p encoders accept odd-height sources.
        filters.push(format!(
            "scale=-2:'trunc(min({max_h},ih)/2)*2':flags=lanczos"
        ));
    } else {
        filters.push("scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string());
    }
    if let Some(fps) = options.fps {
        filters.push(format!("fps={fps}"));
    }
    if is_vaapi {
        filters.push("format=nv12,hwupload".to_string());
    }
    if !filters.is_empty() {
        cmd.args(["-vf", &filters.join(",")]);
    }

    if !is_vaapi {
        cmd.args(["-pix_fmt", "yuv420p"]);
    }

    if let Some(hw) = hw_encoder {
        cmd.args(["-c:v", hw]);
        if hw.ends_with("_videotoolbox") {
            let qv = (100_i32 - (i32::from(crf) * 2)).clamp(35, 85);
            cmd.args(["-q:v", &qv.to_string()]);
            if codec == ResolvedVideoCodec::Hevc {
                cmd.args(["-tag:v", "hvc1"]);
            }
        } else if hw.ends_with("_nvenc") {
            cmd.args(["-rc", "vbr", "-cq", &crf.to_string(), "-b:v", "0"]);
        } else if hw.ends_with("_qsv") {
            cmd.args(["-global_quality", &crf.to_string()]);
        } else {
            cmd.args(["-qp", &crf.to_string()]);
        }
    } else {
        let sw = software_encoder_name(codec);
        cmd.args(["-c:v", sw]);
        match codec {
            ResolvedVideoCodec::H264 => {
                let speed = match options.preset {
                    VideoPreset::Web | VideoPreset::Balanced => "medium",
                    VideoPreset::Small | VideoPreset::Archive => "slow",
                };
                cmd.args(["-preset", speed, "-crf", &crf.to_string()]);
            }
            ResolvedVideoCodec::Hevc => {
                let speed = match options.preset {
                    VideoPreset::Web | VideoPreset::Balanced => "medium",
                    VideoPreset::Small | VideoPreset::Archive => "slow",
                };
                cmd.args(["-preset", speed, "-crf", &crf.to_string(), "-tag:v", "hvc1"]);
            }
            ResolvedVideoCodec::Av1 => {
                let speed = match options.preset {
                    VideoPreset::Archive => "5",
                    _ => "7",
                };
                cmd.args(["-preset", speed, "-crf", &crf.to_string()]);
            }
            ResolvedVideoCodec::Vp9 => {
                cmd.args(["-b:v", "0", "-crf", &crf.to_string(), "-row-mt", "1"]);
            }
        }
    }

    if !options.mute {
        match options.format {
            VideoFormat::Webm => {
                cmd.args(["-c:a", "libopus", "-b:a", &format!("{audio_kbps}k")]);
            }
            VideoFormat::Mp4 | VideoFormat::Mov | VideoFormat::Mkv => {
                cmd.args(["-c:a", "aac", "-b:a", &format!("{audio_kbps}k")]);
            }
            VideoFormat::Gif => {}
        }
    }

    let muxer = match options.format {
        VideoFormat::Mp4 => {
            cmd.args(["-movflags", "+faststart"]);
            "mp4"
        }
        VideoFormat::Mov => {
            cmd.args(["-movflags", "+faststart"]);
            "mov"
        }
        VideoFormat::Webm => "webm",
        VideoFormat::Mkv => "matroska",
        VideoFormat::Gif => "gif",
    };

    cmd.args(["-f", muxer]).arg(staged);

    let output = cmd.output()?;
    if !output.status.success() {
        return Err(VideoError::Transcode(format!(
            "ffmpeg video compression failed: {}",
            summarize_stderr(&output.stderr)
        )));
    }
    Ok(())
}

fn run_ffmpeg_gif(
    ffmpeg: &Path,
    input: &Path,
    staged: &Path,
    options: &VideoCompressionOptions,
) -> Result<(), VideoError> {
    let fps = options.fps.unwrap_or(15.0);
    let max_h = options.max_height.unwrap_or(480);
    let filter = format!(
        "fps={fps},scale=-2:'trunc(min({max_h},ih)/2)*2':flags=lanczos,split[s0][s1];[s0]palettegen=stats_mode=diff[p];[s1][p]paletteuse=dither=sierra2_4a"
    );

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args(["-filter_complex", &filter, "-loop", "0", "-f", "gif"])
        .arg(staged);

    let output = cmd.output()?;
    if !output.status.success() {
        return Err(VideoError::Transcode(format!(
            "ffmpeg GIF conversion failed: {}",
            summarize_stderr(&output.stderr)
        )));
    }
    Ok(())
}

/// Validates FFmpeg audio transcode parameters before spawning a subprocess.
pub fn validate_ffmpeg_audio_options(options: &FfmpegAudioOptions) -> Result<(), VideoError> {
    if let Some(kbps) = options.bitrate_kbps {
        if !(8..=1536).contains(&kbps) {
            return Err(VideoError::InvalidInput(format!(
                "audio bitrate must be between 8 and 1536 kbps (got {kbps})"
            )));
        }
    }
    if let Some(sr) = options.sample_rate {
        if !(8_000..=384_000).contains(&sr) {
            return Err(VideoError::InvalidInput(format!(
                "sample rate must be between 8000 and 384000 Hz (got {sr})"
            )));
        }
    }
    if let Some(ch) = options.channels {
        if !(1..=8).contains(&ch) {
            return Err(VideoError::InvalidInput(format!(
                "channel count must be between 1 and 8 (got {ch})"
            )));
        }
    }
    Ok(())
}

/// Validates video compression parameters before spawning `ffmpeg`.
pub fn validate_video_options(
    options: &VideoCompressionOptions,
    resolved_codec: Option<ResolvedVideoCodec>,
) -> Result<(), VideoError> {
    if let Some(crf) = options.crf {
        let max_crf = match resolved_codec {
            Some(ResolvedVideoCodec::Av1 | ResolvedVideoCodec::Vp9) => 63,
            _ => 51,
        };
        if crf > max_crf {
            return Err(VideoError::InvalidInput(format!(
                "CRF must be in 0..={max_crf} for the selected codec (got {crf})"
            )));
        }
    }
    if let Some(max_h) = options.max_height {
        if !(16..=8640).contains(&max_h) {
            return Err(VideoError::InvalidInput(format!(
                "target height must be between 16 and 8640 pixels (got {max_h})"
            )));
        }
    }
    if let Some(fps) = options.fps {
        if !fps.is_finite() || fps <= 0.0 || fps > 240.0 {
            return Err(VideoError::InvalidInput(format!(
                "fps must be finite and within (0, 240] (got {fps})"
            )));
        }
    }
    if let Some(kbps) = options.audio_bitrate_kbps {
        if !(8..=1536).contains(&kbps) {
            return Err(VideoError::InvalidInput(format!(
                "audio bitrate must be between 8 and 1536 kbps (got {kbps})"
            )));
        }
    }
    Ok(())
}
