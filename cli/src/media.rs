use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use lumis_audio::{
    compress_audio, is_audio_extension, probe_audio, sha256_file, sniff_audio_container,
    AudioCompressionOptions, AudioEffort, AudioFormat,
};
use lumis_video::{
    compress_video_to_path, inspect_with_ffprobe, is_video_extension, missing_ffmpeg_error,
    probe_video, sniff_video_container, transcode_audio_ffmpeg_to_path, validate_video_input,
    AudioTrackInfo, FfmpegAudioEffort, FfmpegAudioFormat, FfmpegAudioOptions, FfmpegToolchain,
    HwAccelMode, VideoCodec, VideoCompressionOptions, VideoFormat, VideoPreset, VideoTrackInfo,
};
use serde::Serialize;

use crate::args::{
    AudioBackendArg, AudioEffortArg, AudioFormatArg, HwAccelArg, VideoCodecArg, VideoFormatArg,
    VideoPresetArg,
};
use crate::safety;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaKind {
    Image,
    Audio,
    Video,
}

/// Classifies a media file using magic-byte container sniffing first, falling back to extension.
pub(crate) fn classify_media_kind(path: &Path) -> MediaKind {
    if sniff_audio_container(path).is_some() {
        return MediaKind::Audio;
    }
    if sniff_video_container(path).is_some() {
        return MediaKind::Video;
    }
    if is_audio_extension(path) {
        MediaKind::Audio
    } else if is_video_extension(path) {
        MediaKind::Video
    } else {
        MediaKind::Image
    }
}

// ---------------------------------------------------------------------------
// Unified Audio & Video Inspection (Dual-Layer: Built-in + FFprobe)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub(crate) struct AudioInspectJsonOutput {
    pub(crate) input: String,
    pub(crate) media_type: &'static str,
    pub(crate) probe_backend: String,
    pub(crate) container: String,
    pub(crate) codec: String,
    pub(crate) file_size: u64,
    pub(crate) sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) duration_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sample_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) channels: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) channel_layout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bits_per_sample: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bitrate_kbps: Option<u32>,
}

#[derive(Serialize)]
pub(crate) struct VideoInspectJsonOutput {
    pub(crate) input: String,
    pub(crate) media_type: &'static str,
    pub(crate) probe_backend: String,
    pub(crate) container: String,
    pub(crate) file_size: u64,
    pub(crate) sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) duration_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bitrate_kbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) video: Option<VideoTrackInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) audio: Option<AudioTrackInfo>,
}

pub(crate) fn inspect_audio_dual_layer(input: &Path, deep: bool) -> Result<AudioInspectJsonOutput> {
    let file_size = validate_video_input(input).map_err(|err| anyhow::anyhow!("{err}"))?;
    let builtin = probe_audio(input);

    let need_ffprobe = deep
        || builtin.is_err()
        || builtin
            .as_ref()
            .is_ok_and(|m| m.duration_seconds.is_none() || m.sample_rate.is_none());

    // Defer host toolchain discovery unless ffprobe enrichment is actually needed.
    let ffprobe_result = if need_ffprobe {
        FfmpegToolchain::detect()
            .ffprobe_binary()
            .as_deref()
            .and_then(|bin| inspect_with_ffprobe(bin, input).ok())
    } else {
        None
    };

    match (builtin, ffprobe_result) {
        (Ok(b), Some(fp)) => {
            let audio_stream = fp.audio;
            Ok(AudioInspectJsonOutput {
                input: b.input_path,
                media_type: "audio",
                probe_backend: "builtin+ffprobe".to_string(),
                container: if b.container != "UNKNOWN" {
                    b.container
                } else {
                    fp.container.unwrap_or_else(|| "UNKNOWN".to_string())
                },
                codec: audio_stream
                    .as_ref()
                    .map(|a| a.codec.clone())
                    .unwrap_or(b.codec),
                file_size: b.file_size,
                sha256: b.sha256,
                duration_seconds: fp.duration_seconds.or(b.duration_seconds),
                sample_rate: audio_stream
                    .as_ref()
                    .and_then(|a| a.sample_rate)
                    .or(b.sample_rate),
                channels: audio_stream
                    .as_ref()
                    .and_then(|a| a.channels)
                    .or(b.channels),
                channel_layout: audio_stream.as_ref().and_then(|a| a.channel_layout.clone()),
                bits_per_sample: audio_stream
                    .as_ref()
                    .and_then(|a| a.bits_per_sample)
                    .or(b.bits_per_sample),
                bitrate_kbps: audio_stream
                    .as_ref()
                    .and_then(|a| a.bitrate_kbps)
                    .or(fp.bitrate_kbps)
                    .or(b.bitrate_kbps),
            })
        }
        (Ok(b), None) => Ok(AudioInspectJsonOutput {
            input: b.input_path,
            media_type: "audio",
            probe_backend: "builtin".to_string(),
            container: b.container,
            codec: b.codec,
            file_size: b.file_size,
            sha256: b.sha256,
            duration_seconds: b.duration_seconds,
            sample_rate: b.sample_rate,
            channels: b.channels,
            channel_layout: None,
            bits_per_sample: b.bits_per_sample,
            bitrate_kbps: b.bitrate_kbps,
        }),
        (Err(_), Some(fp)) => {
            let sha256 = sha256_file(input)?;
            let audio_stream = fp.audio;
            Ok(AudioInspectJsonOutput {
                input: input.display().to_string(),
                media_type: "audio",
                probe_backend: "ffprobe".to_string(),
                container: fp.container.unwrap_or_else(|| "UNKNOWN".to_string()),
                codec: audio_stream
                    .as_ref()
                    .map(|a| a.codec.clone())
                    .unwrap_or_else(|| "Unknown".to_string()),
                file_size,
                sha256,
                duration_seconds: fp.duration_seconds,
                sample_rate: audio_stream.as_ref().and_then(|a| a.sample_rate),
                channels: audio_stream.as_ref().and_then(|a| a.channels),
                channel_layout: audio_stream.as_ref().and_then(|a| a.channel_layout.clone()),
                bits_per_sample: audio_stream.as_ref().and_then(|a| a.bits_per_sample),
                bitrate_kbps: audio_stream
                    .as_ref()
                    .and_then(|a| a.bitrate_kbps)
                    .or(fp.bitrate_kbps),
            })
        }
        (Err(err), None) => Err(anyhow::anyhow!(
            "failed to inspect audio {}: {err}. Install `ffmpeg`/`ffprobe` for broader container support.",
            input.display()
        )),
    }
}

pub(crate) fn inspect_video_dual_layer(input: &Path, deep: bool) -> Result<VideoInspectJsonOutput> {
    let meta = probe_video(input, deep).map_err(|err| anyhow::anyhow!("{err}"))?;
    Ok(VideoInspectJsonOutput {
        input: meta.input_path,
        media_type: "video",
        probe_backend: meta.probe_backend,
        container: meta.container,
        file_size: meta.file_size,
        sha256: meta.sha256,
        duration_seconds: meta.duration_seconds,
        bitrate_kbps: meta.bitrate_kbps,
        video: meta.video,
        audio: meta.audio,
    })
}

// ---------------------------------------------------------------------------
// Dual-Layer Audio Compression (`lumis audio`)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub(crate) struct AudioCompressJsonOutput {
    pub(crate) input: String,
    pub(crate) output: String,
    pub(crate) backend: String,
    pub(crate) format: String,
    pub(crate) original_size: u64,
    pub(crate) optimized_size: u64,
    pub(crate) savings_bytes: i64,
    pub(crate) savings_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sample_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) channels: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) duration_seconds: Option<f64>,
    pub(crate) skipped_because_larger: bool,
}

pub(crate) struct AudioCommandConfig {
    pub(crate) input: PathBuf,
    pub(crate) output: Option<PathBuf>,
    pub(crate) in_place: bool,
    pub(crate) format: Option<AudioFormatArg>,
    pub(crate) bitrate: Option<u32>,
    pub(crate) sample_rate: Option<u32>,
    pub(crate) channels: Option<u16>,
    pub(crate) effort: AudioEffortArg,
    pub(crate) speech: bool,
    pub(crate) normalize: bool,
    pub(crate) strip_metadata: bool,
    pub(crate) prefer_smaller_output: bool,
    pub(crate) backend: AudioBackendArg,
}

pub(crate) fn run_audio_compression(cfg: AudioCommandConfig) -> Result<AudioCompressJsonOutput> {
    validate_video_input(&cfg.input).map_err(|err| anyhow::anyhow!("{err}"))?;

    let target_format = cfg
        .format
        .or_else(|| {
            cfg.output
                .as_deref()
                .and_then(|p| p.extension())
                .and_then(|e| e.to_str())
                .and_then(AudioFormatArg::from_extension)
        })
        .unwrap_or(AudioFormatArg::Opus);

    let target_output = resolve_media_output_path(
        &cfg.input,
        cfg.output,
        cfg.in_place,
        target_format.extension(),
    )?;

    let builtin_format = match target_format {
        AudioFormatArg::Opus => Some(AudioFormat::Opus),
        AudioFormatArg::Flac => Some(AudioFormat::Flac),
        AudioFormatArg::Wav => Some(AudioFormat::Wav),
        AudioFormatArg::Mp3 | AudioFormatArg::Aac | AudioFormatArg::Ogg => None,
    };

    let use_builtin = match cfg.backend {
        AudioBackendArg::Builtin => {
            if builtin_format.is_none() {
                bail!(
                    "built-in pure-Rust audio engine supports Opus, FLAC, and WAV output (requested {}); use --backend auto or --backend ffmpeg",
                    target_format.label()
                );
            }
            true
        }
        AudioBackendArg::Ffmpeg => false,
        AudioBackendArg::Auto => builtin_format.is_some(),
    };

    if use_builtin {
        let options = AudioCompressionOptions {
            format: builtin_format,
            bitrate_kbps: cfg.bitrate,
            sample_rate: cfg.sample_rate,
            channels: cfg.channels,
            effort: match cfg.effort {
                AudioEffortArg::Fast => AudioEffort::Fast,
                AudioEffortArg::Balanced => AudioEffort::Balanced,
                AudioEffortArg::Best => AudioEffort::Best,
            },
            speech: cfg.speech,
            normalize: cfg.normalize,
            prefer_smaller_output: cfg.prefer_smaller_output,
            strip_metadata: cfg.strip_metadata,
        };

        let builtin_attempt = safety::write_output_atomically(&target_output, |staged| {
            compress_audio(&cfg.input, staged, &options).map_err(|err| anyhow::anyhow!("{err}"))
        });

        match builtin_attempt {
            Ok(result) => {
                return Ok(AudioCompressJsonOutput {
                    input: cfg.input.display().to_string(),
                    output: target_output.display().to_string(),
                    backend: "builtin".to_string(),
                    format: result.output_format.label().to_string(),
                    original_size: result.original_size,
                    optimized_size: result.optimized_size,
                    savings_bytes: result.savings_bytes,
                    savings_percent: result.savings_percent,
                    sample_rate: Some(result.sample_rate),
                    channels: Some(result.channels),
                    duration_seconds: Some(result.duration_seconds),
                    skipped_because_larger: result.skipped_because_larger,
                });
            }
            Err(err) if cfg.backend == AudioBackendArg::Builtin => {
                return Err(err).with_context(|| {
                    format!(
                        "built-in audio compression failed for {}",
                        cfg.input.display()
                    )
                });
            }
            Err(builtin_err) => {
                let toolchain = FfmpegToolchain::detect();
                if !toolchain.available {
                    return Err(builtin_err).with_context(|| {
                        format!(
                            "built-in audio compression failed for {} and no `ffmpeg` fallback was found",
                            cfg.input.display()
                        )
                    });
                }
            }
        }
    }

    let toolchain = FfmpegToolchain::detect();
    if !toolchain.available {
        return Err(anyhow::anyhow!(
            "{}",
            missing_ffmpeg_error(&format!("Encoding to {}", target_format.label()))
        ));
    }

    let ff_options = FfmpegAudioOptions {
        format: map_ffmpeg_audio_format(target_format),
        bitrate_kbps: cfg.bitrate,
        sample_rate: cfg.sample_rate,
        channels: cfg.channels,
        effort: match cfg.effort {
            AudioEffortArg::Fast => FfmpegAudioEffort::Fast,
            AudioEffortArg::Balanced => FfmpegAudioEffort::Balanced,
            AudioEffortArg::Best => FfmpegAudioEffort::Best,
        },
        speech: cfg.speech,
        normalize: cfg.normalize,
        strip_metadata: cfg.strip_metadata,
        prefer_smaller_output: cfg.prefer_smaller_output,
    };

    let ff_result = safety::write_output_atomically(&target_output, |staged| {
        transcode_audio_ffmpeg_to_path(&toolchain, &cfg.input, staged, &ff_options)
            .map_err(|err| anyhow::anyhow!("{err}"))
    })?;

    // Backfill sample_rate, channels, and duration_seconds so ffmpeg and builtin outputs are symmetric.
    let probed = probe_audio(&target_output).ok();
    let ffprobed = if probed
        .as_ref()
        .is_none_or(|p| p.duration_seconds.is_none() || p.sample_rate.is_none())
    {
        toolchain
            .ffprobe_binary()
            .as_deref()
            .and_then(|bin| inspect_with_ffprobe(bin, &target_output).ok())
    } else {
        None
    };

    let sample_rate = probed
        .as_ref()
        .and_then(|p| p.sample_rate)
        .or_else(|| {
            ffprobed
                .as_ref()
                .and_then(|fp| fp.audio.as_ref())
                .and_then(|a| a.sample_rate)
        })
        .or(cfg.sample_rate);
    let channels = probed
        .as_ref()
        .and_then(|p| p.channels)
        .or_else(|| {
            ffprobed
                .as_ref()
                .and_then(|fp| fp.audio.as_ref())
                .and_then(|a| a.channels)
        })
        .or(cfg.channels);
    let duration_seconds = probed
        .as_ref()
        .and_then(|p| p.duration_seconds)
        .or_else(|| ffprobed.as_ref().and_then(|fp| fp.duration_seconds));

    Ok(AudioCompressJsonOutput {
        input: cfg.input.display().to_string(),
        output: target_output.display().to_string(),
        backend: "ffmpeg".to_string(),
        format: target_format.label().to_string(),
        original_size: ff_result.original_size,
        optimized_size: ff_result.optimized_size,
        savings_bytes: ff_result.savings_bytes,
        savings_percent: ff_result.savings_percent,
        sample_rate,
        channels,
        duration_seconds,
        skipped_because_larger: ff_result.skipped_because_larger,
    })
}

// ---------------------------------------------------------------------------
// Video Compression (`lumis video`)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub(crate) struct VideoCompressJsonOutput {
    pub(crate) input: String,
    pub(crate) output: String,
    pub(crate) backend: String,
    pub(crate) format: String,
    pub(crate) encoder: String,
    pub(crate) hw_accelerated: bool,
    pub(crate) original_size: u64,
    pub(crate) optimized_size: u64,
    pub(crate) savings_bytes: i64,
    pub(crate) savings_percent: f64,
    pub(crate) skipped_because_larger: bool,
}

pub(crate) struct VideoCommandConfig {
    pub(crate) input: PathBuf,
    pub(crate) output: Option<PathBuf>,
    pub(crate) in_place: bool,
    pub(crate) format: Option<VideoFormatArg>,
    pub(crate) preset: VideoPresetArg,
    pub(crate) codec: VideoCodecArg,
    pub(crate) crf: Option<u8>,
    pub(crate) max_height: Option<u32>,
    pub(crate) fps: Option<f64>,
    pub(crate) audio_bitrate: Option<u32>,
    pub(crate) mute: bool,
    pub(crate) hw: HwAccelArg,
    pub(crate) strip_metadata: bool,
    pub(crate) prefer_smaller_output: bool,
}

pub(crate) fn run_video_compression(cfg: VideoCommandConfig) -> Result<VideoCompressJsonOutput> {
    validate_video_input(&cfg.input).map_err(|err| anyhow::anyhow!("{err}"))?;

    let target_format = cfg
        .format
        .or_else(|| {
            cfg.output
                .as_deref()
                .and_then(|p| p.extension())
                .and_then(|e| e.to_str())
                .and_then(VideoFormatArg::from_extension)
        })
        .unwrap_or(VideoFormatArg::Mp4);

    let target_output = resolve_media_output_path(
        &cfg.input,
        cfg.output,
        cfg.in_place,
        target_format.extension(),
    )?;

    let toolchain = FfmpegToolchain::detect();
    let options = VideoCompressionOptions {
        format: map_video_format(target_format),
        preset: match cfg.preset {
            VideoPresetArg::Web => VideoPreset::Web,
            VideoPresetArg::Balanced => VideoPreset::Balanced,
            VideoPresetArg::Small => VideoPreset::Small,
            VideoPresetArg::Archive => VideoPreset::Archive,
        },
        codec: match cfg.codec {
            VideoCodecArg::Auto => VideoCodec::Auto,
            VideoCodecArg::H264 => VideoCodec::H264,
            VideoCodecArg::Hevc => VideoCodec::Hevc,
            VideoCodecArg::Av1 => VideoCodec::Av1,
            VideoCodecArg::Vp9 => VideoCodec::Vp9,
        },
        crf: cfg.crf,
        max_height: cfg.max_height,
        fps: cfg.fps,
        audio_bitrate_kbps: cfg.audio_bitrate,
        mute: cfg.mute,
        hw: match cfg.hw {
            HwAccelArg::Auto => HwAccelMode::Auto,
            HwAccelArg::On => HwAccelMode::On,
            HwAccelArg::Off => HwAccelMode::Off,
        },
        strip_metadata: cfg.strip_metadata,
        prefer_smaller_output: cfg.prefer_smaller_output,
    };

    let result = safety::write_output_atomically(&target_output, |staged| {
        compress_video_to_path(&toolchain, &cfg.input, staged, &options)
            .map_err(|err| anyhow::anyhow!("{err}"))
    })?;

    Ok(VideoCompressJsonOutput {
        input: cfg.input.display().to_string(),
        output: target_output.display().to_string(),
        backend: "ffmpeg".to_string(),
        format: target_format.label().to_string(),
        encoder: result.encoder_used,
        hw_accelerated: result.hw_accelerated,
        original_size: result.original_size,
        optimized_size: result.optimized_size,
        savings_bytes: result.savings_bytes,
        savings_percent: result.savings_percent,
        skipped_because_larger: result.skipped_because_larger,
    })
}

pub(crate) fn resolve_media_output_path(
    input: &Path,
    output: Option<PathBuf>,
    in_place: bool,
    target_extension: &str,
) -> Result<PathBuf> {
    if in_place {
        let input_ext = input
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if !extensions_match_media_format(input_ext, target_extension) {
            bail!(
                "--in-place cannot convert {} to .{target_extension}; pass -o/--output or omit --in-place to write a sibling .{target_extension} file",
                input.display()
            );
        }
        return Ok(input.to_path_buf());
    }
    if let Some(path) = output {
        return Ok(path);
    }
    let derived = input.with_extension(target_extension);
    if derived != input {
        return Ok(derived);
    }
    bail!(
        "derived output path matches input {}; pass --in-place or -o/--output explicitly",
        input.display()
    )
}

fn extensions_match_media_format(input_ext: &str, target_ext: &str) -> bool {
    if input_ext.eq_ignore_ascii_case(target_ext) {
        return true;
    }
    matches!(
        (
            input_ext.to_ascii_lowercase().as_str(),
            target_ext.to_ascii_lowercase().as_str()
        ),
        ("wave", "wav") | ("aac", "m4a") | ("oga", "ogg") | ("m4v", "mp4")
    )
}

fn map_ffmpeg_audio_format(arg: AudioFormatArg) -> FfmpegAudioFormat {
    match arg {
        AudioFormatArg::Opus => FfmpegAudioFormat::Opus,
        AudioFormatArg::Flac => FfmpegAudioFormat::Flac,
        AudioFormatArg::Wav => FfmpegAudioFormat::Wav,
        AudioFormatArg::Mp3 => FfmpegAudioFormat::Mp3,
        AudioFormatArg::Aac => FfmpegAudioFormat::Aac,
        AudioFormatArg::Ogg => FfmpegAudioFormat::Ogg,
    }
}

fn map_video_format(arg: VideoFormatArg) -> VideoFormat {
    match arg {
        VideoFormatArg::Mp4 => VideoFormat::Mp4,
        VideoFormatArg::Webm => VideoFormat::Webm,
        VideoFormatArg::Mkv => VideoFormat::Mkv,
        VideoFormatArg::Mov => VideoFormat::Mov,
        VideoFormatArg::Gif => VideoFormat::Gif,
    }
}
