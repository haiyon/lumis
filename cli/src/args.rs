use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use lumis_image::{CompressionEffort, CompressionOptions, ImageFormat};

use crate::output::format_extension;

#[derive(Parser, Debug)]
#[command(
    name = "lumis",
    version,
    about = "Cross-platform media optimization, inspection, and asset analysis CLI"
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Args, Debug, Clone)]
pub(crate) struct CompressionArgs {
    /// Target encoder quality (1..=100).
    #[arg(short, long, default_value_t = 82)]
    pub(crate) quality: u8,
    /// Target output format (inferred from output extension or input format when omitted).
    #[arg(long)]
    pub(crate) format: Option<FormatArg>,
    /// Keep original bytes when same-format output is not smaller.
    #[arg(
        long,
        action = clap::ArgAction::Set,
        default_value_t = true,
        num_args = 0..=1,
        default_missing_value = "true",
        overrides_with = "no_prefer_smaller_output"
    )]
    pub(crate) prefer_smaller_output: bool,
    /// Always keep re-encoded output even when it is larger than the input.
    #[arg(long = "no-prefer-smaller-output", action = clap::ArgAction::SetTrue)]
    pub(crate) no_prefer_smaller_output: bool,
    /// Optional long-edge resize limit in pixels.
    #[arg(long)]
    pub(crate) max_dimension: Option<u32>,
    /// Speed vs. compression ratio preset.
    #[arg(long, value_enum, default_value_t = EffortArg::Balanced)]
    pub(crate) effort: EffortArg,
    /// Strip non-display metadata where supported.
    #[arg(
        long,
        action = clap::ArgAction::Set,
        default_value_t = true,
        num_args = 0..=1,
        default_missing_value = "true",
        overrides_with = "no_strip_metadata"
    )]
    pub(crate) strip_metadata: bool,
    /// Preserve image metadata unless selectively stripped by --strip-exif or --strip-gps.
    #[arg(long = "no-strip-metadata", action = clap::ArgAction::SetTrue)]
    pub(crate) no_strip_metadata: bool,
    /// Remove EXIF metadata independently of --strip-metadata.
    #[arg(long, default_value_t = false)]
    pub(crate) strip_exif: bool,
    /// Remove GPS EXIF tags while retaining other EXIF fields when possible.
    #[arg(long, default_value_t = false)]
    pub(crate) strip_gps: bool,
    /// Preserve the source ICC color profile when supported.
    #[arg(long, default_value_t = false)]
    pub(crate) preserve_icc: bool,
    /// Enable lossy palette quantization and dithering for PNG output.
    #[arg(long, default_value_t = false)]
    pub(crate) lossy_png: bool,
    /// Compute and include SSIM and PSNR quality metrics.
    #[arg(long, default_value_t = false)]
    pub(crate) metrics: bool,
}

impl CompressionArgs {
    pub(crate) fn to_options(&self) -> CompressionOptions {
        CompressionOptions {
            quality: self.quality,
            format: self.format.map(ImageFormat::from),
            prefer_smaller_output: self.prefer_smaller_output && !self.no_prefer_smaller_output,
            max_dimension: self.max_dimension,
            effort: self.effort.into(),
            strip_metadata: self.strip_metadata && !self.no_strip_metadata,
            strip_exif: self.strip_exif,
            strip_gps: self.strip_gps,
            preserve_icc: self.preserve_icc,
            compute_metrics: self.metrics,
            lossy_png: self.lossy_png,
        }
    }
}

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// Print runtime platform, engine capabilities, supported formats, and safety limits.
    Info {
        /// Emit capabilities as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Inspect an image, audio, or video file in a single pass.
    Inspect {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Also extract a multi-color perceptual palette (for images).
        #[arg(long, default_value_t = false)]
        palette: bool,
        /// Maximum palette colors when --palette is enabled (1..=16, default 6).
        #[arg(short, long, default_value_t = 6)]
        colors: u32,
        /// Force deep container/stream inspection via `ffprobe` for audio and video files.
        #[arg(long, default_value_t = false)]
        deep: bool,
        /// Emit inspection result as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Inspect a supported image file and print its metadata.
    Analyze {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Emit metadata as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Compress a supported image (.png, .jpeg, .gif, .webp, .avif).
    Compress {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Destination file path (optional when --in-place or --format is provided).
        #[arg(short, long, value_name = "OUTPUT", conflicts_with = "in_place")]
        output: Option<PathBuf>,
        /// Replace the input file atomically in place.
        #[arg(short = 'i', long, default_value_t = false)]
        in_place: bool,
        #[command(flatten)]
        compression: CompressionArgs,
        /// Emit compression result as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Batch compress images and SVGs from positional paths, a glob pattern, or an input directory.
    Batch {
        /// Direct file paths to compress (alternative to --pattern or --input-dir).
        #[arg(value_name = "INPUTS", conflicts_with_all = ["pattern", "input_dir"])]
        inputs: Vec<PathBuf>,
        /// Glob pattern for input files (for example: "photos/**/*.{png,jpg,avif,gif,svg}").
        #[arg(long, conflicts_with = "input_dir")]
        pattern: Option<String>,
        /// Input directory to scan recursively for supported images and SVGs.
        #[arg(long, value_name = "DIR", conflicts_with = "pattern")]
        input_dir: Option<PathBuf>,
        /// Destination directory for compressed files (required unless --in-place is set).
        #[arg(short, long, value_name = "DIR", conflicts_with = "in_place")]
        output_dir: Option<PathBuf>,
        /// Replace each matched file atomically in place (cannot be combined with --format).
        #[arg(
            short = 'i',
            long,
            default_value_t = false,
            conflicts_with = "output_dir"
        )]
        in_place: bool,
        #[command(flatten)]
        compression: CompressionArgs,
        /// Number of parallel workers (bounded automatically by available CPUs).
        #[arg(short, long)]
        workers: Option<usize>,
        /// Preview matched files without writing outputs.
        #[arg(long, default_value_t = false)]
        dry_run: bool,
        /// Emit batch report as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Compare two images directly using SHA-256, perceptual dHash, dominant color, and aspect ratio.
    Compare {
        #[arg(value_name = "LEFT")]
        left: PathBuf,
        #[arg(value_name = "RIGHT")]
        right: PathBuf,
        /// Emit comparison result as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Optimize an SVG file by stripping metadata/comments and trimming numeric precision.
    Svg {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Destination file path (optional when --in-place is set).
        #[arg(short, long, value_name = "OUTPUT", conflicts_with = "in_place")]
        output: Option<PathBuf>,
        /// Replace the input SVG file atomically in place.
        #[arg(short = 'i', long, default_value_t = false)]
        in_place: bool,
        /// Decimal digits to preserve for numeric coordinates (0..=6, default 2).
        #[arg(short, long)]
        precision: Option<u8>,
        /// Keep original when optimized output is not smaller.
        #[arg(
            long,
            action = clap::ArgAction::Set,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            overrides_with = "no_prefer_smaller_output"
        )]
        prefer_smaller_output: bool,
        /// Always write the optimized SVG even if it is not smaller than the input.
        #[arg(long = "no-prefer-smaller-output", action = clap::ArgAction::SetTrue)]
        no_prefer_smaller_output: bool,
        /// Emit optimization result as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Compute SHA-256, 64-bit perceptual dHash, and dominant color fingerprint for any asset.
    Fingerprint {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Emit fingerprint as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Extract a perceptual multi-color palette (#RRGGBB swatches with coverage) from an image.
    Palette {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Maximum number of distinct palette colors to extract (1..=16, default 6).
        #[arg(short, long, default_value_t = 6)]
        colors: u32,
        /// Emit palette as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Find visually similar images in a directory using dHash, dominant color, and aspect ratio.
    Similar {
        #[arg(value_name = "TARGET")]
        target: PathBuf,
        #[arg(value_name = "DIR")]
        dir: PathBuf,
        /// Maximum number of matches to return.
        #[arg(short, long, default_value_t = 12)]
        limit: usize,
        /// Minimum similarity score (0.0..=1.0).
        #[arg(long, default_value_t = 0.35)]
        min_score: f64,
        /// Number of parallel workers.
        #[arg(short, long)]
        workers: Option<usize>,
        /// Emit similarity results as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Scan a directory in parallel for exact (SHA-256) and visually similar (dHash) duplicates.
    Dedupe {
        #[arg(value_name = "DIR")]
        dir: PathBuf,
        /// Maximum Hamming distance (0..=64) to treat two images as visually similar.
        #[arg(short, long, default_value_t = 5)]
        threshold: u32,
        /// Only detect byte-identical SHA-256 duplicates and skip perceptual dHash comparison.
        #[arg(long, default_value_t = false)]
        exact_only: bool,
        /// Number of parallel workers.
        #[arg(short, long)]
        workers: Option<usize>,
        /// Emit duplicate scan report as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Compress or convert an audio file (pure-Rust built-in engine for Opus/FLAC/WAV, optional FFmpeg for MP3/AAC/OGG).
    Audio {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Destination file path (optional when --in-place or a different --format is provided).
        #[arg(short, long, value_name = "OUTPUT", conflicts_with = "in_place")]
        output: Option<PathBuf>,
        /// Replace the input file atomically in place.
        #[arg(short = 'i', long, default_value_t = false)]
        in_place: bool,
        /// Target audio format (inferred from output extension or defaults to opus).
        #[arg(long, value_enum)]
        format: Option<AudioFormatArg>,
        /// Target bitrate in kbps for lossy codecs (default: 96 for Opus audio, 32 for --speech).
        #[arg(short, long)]
        bitrate: Option<u32>,
        /// Target sample rate in Hz (for example: 48000, 44100, 24000, 16000).
        #[arg(long)]
        sample_rate: Option<u32>,
        /// Target channel count (1 for mono, 2 for stereo).
        #[arg(long)]
        channels: Option<u16>,
        /// Speed vs. compression ratio preset.
        #[arg(long, value_enum, default_value_t = AudioEffortArg::Balanced)]
        effort: AudioEffortArg,
        /// Optimize for voice/speech (Opus VoIP mode, mono downmix by default).
        #[arg(long, default_value_t = false)]
        speech: bool,
        /// Apply loudness/peak normalization before encoding.
        #[arg(long, default_value_t = false)]
        normalize: bool,
        /// Strip non-essential metadata tags where supported.
        #[arg(
            long,
            action = clap::ArgAction::Set,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            overrides_with = "no_strip_metadata"
        )]
        strip_metadata: bool,
        /// Preserve audio metadata tags where supported.
        #[arg(long = "no-strip-metadata", action = clap::ArgAction::SetTrue)]
        no_strip_metadata: bool,
        /// Keep original bytes when same-format output is not smaller.
        #[arg(
            long,
            action = clap::ArgAction::Set,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            overrides_with = "no_prefer_smaller_output"
        )]
        prefer_smaller_output: bool,
        /// Always keep re-encoded output even when it is larger than the input.
        #[arg(long = "no-prefer-smaller-output", action = clap::ArgAction::SetTrue)]
        no_prefer_smaller_output: bool,
        /// Execution backend: auto (built-in when supported, ffmpeg fallback), builtin, or ffmpeg.
        #[arg(long, value_enum, default_value_t = AudioBackendArg::Auto)]
        backend: AudioBackendArg,
        /// Emit compression result as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Compress or convert a video file (requires `ffmpeg`; supports hardware acceleration and Video-to-GIF).
    Video {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Destination file path (optional when --in-place or a different --format is provided).
        #[arg(short, long, value_name = "OUTPUT", conflicts_with = "in_place")]
        output: Option<PathBuf>,
        /// Replace the input file atomically in place.
        #[arg(short = 'i', long, default_value_t = false)]
        in_place: bool,
        /// Target container/format (inferred from output extension or defaults to mp4).
        #[arg(long, value_enum)]
        format: Option<VideoFormatArg>,
        /// Ergonomic compression preset balancing size, speed, and quality.
        #[arg(long, value_enum, default_value_t = VideoPresetArg::Balanced)]
        preset: VideoPresetArg,
        /// Video codec selection (auto selects based on format and preset).
        #[arg(long, value_enum, default_value_t = VideoCodecArg::Auto)]
        codec: VideoCodecArg,
        /// Constant Rate Factor override (lower = higher quality, typically 18..=32).
        #[arg(long)]
        crf: Option<u8>,
        /// Maximum output height in pixels while preserving aspect ratio (never upscales).
        #[arg(long)]
        max_height: Option<u32>,
        /// Target frame rate cap (for example: 30, 24, or 15 for GIF).
        #[arg(long)]
        fps: Option<f64>,
        /// Target audio track bitrate in kbps (default depends on preset).
        #[arg(long)]
        audio_bitrate: Option<u32>,
        /// Strip audio tracks from the output video.
        #[arg(long, default_value_t = false)]
        mute: bool,
        /// Hardware acceleration mode: auto (use if available with software fallback), on, or off.
        #[arg(long, value_enum, default_value_t = HwAccelArg::Auto)]
        hw: HwAccelArg,
        /// Strip non-essential container metadata tags.
        #[arg(
            long,
            action = clap::ArgAction::Set,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            overrides_with = "no_strip_metadata"
        )]
        strip_metadata: bool,
        /// Preserve container metadata tags.
        #[arg(long = "no-strip-metadata", action = clap::ArgAction::SetTrue)]
        no_strip_metadata: bool,
        /// Keep original bytes when same-format output is not smaller.
        #[arg(
            long,
            action = clap::ArgAction::Set,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            overrides_with = "no_prefer_smaller_output"
        )]
        prefer_smaller_output: bool,
        /// Always keep re-encoded output even when it is larger than the input.
        #[arg(long = "no-prefer-smaller-output", action = clap::ArgAction::SetTrue)]
        no_prefer_smaller_output: bool,
        /// Emit compression result as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
}

#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub(crate) enum FormatArg {
    Png,
    Jpeg,
    Gif,
    Webp,
    Avif,
}

#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub(crate) enum EffortArg {
    Fast,
    Balanced,
    Best,
}

#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub(crate) enum AudioFormatArg {
    Opus,
    Flac,
    Wav,
    Mp3,
    Aac,
    Ogg,
}

impl AudioFormatArg {
    pub(crate) fn label(self) -> &'static str {
        match self {
            AudioFormatArg::Opus => "Opus",
            AudioFormatArg::Flac => "FLAC",
            AudioFormatArg::Wav => "WAV",
            AudioFormatArg::Mp3 => "MP3",
            AudioFormatArg::Aac => "AAC",
            AudioFormatArg::Ogg => "OGG",
        }
    }

    pub(crate) fn extension(self) -> &'static str {
        match self {
            AudioFormatArg::Opus => "opus",
            AudioFormatArg::Flac => "flac",
            AudioFormatArg::Wav => "wav",
            AudioFormatArg::Mp3 => "mp3",
            AudioFormatArg::Aac => "m4a",
            AudioFormatArg::Ogg => "ogg",
        }
    }

    pub(crate) fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "opus" => Some(AudioFormatArg::Opus),
            "flac" => Some(AudioFormatArg::Flac),
            "wav" | "wave" => Some(AudioFormatArg::Wav),
            "mp3" => Some(AudioFormatArg::Mp3),
            "aac" | "m4a" => Some(AudioFormatArg::Aac),
            "ogg" | "oga" => Some(AudioFormatArg::Ogg),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub(crate) enum AudioEffortArg {
    Fast,
    Balanced,
    Best,
}

#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub(crate) enum AudioBackendArg {
    Auto,
    Builtin,
    Ffmpeg,
}

#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub(crate) enum VideoFormatArg {
    Mp4,
    Webm,
    Mkv,
    Mov,
    Gif,
}

impl VideoFormatArg {
    pub(crate) fn label(self) -> &'static str {
        match self {
            VideoFormatArg::Mp4 => "MP4",
            VideoFormatArg::Webm => "WebM",
            VideoFormatArg::Mkv => "MKV",
            VideoFormatArg::Mov => "MOV",
            VideoFormatArg::Gif => "GIF",
        }
    }

    pub(crate) fn extension(self) -> &'static str {
        match self {
            VideoFormatArg::Mp4 => "mp4",
            VideoFormatArg::Webm => "webm",
            VideoFormatArg::Mkv => "mkv",
            VideoFormatArg::Mov => "mov",
            VideoFormatArg::Gif => "gif",
        }
    }

    pub(crate) fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "mp4" | "m4v" => Some(VideoFormatArg::Mp4),
            "webm" => Some(VideoFormatArg::Webm),
            "mkv" => Some(VideoFormatArg::Mkv),
            "mov" => Some(VideoFormatArg::Mov),
            "gif" => Some(VideoFormatArg::Gif),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub(crate) enum VideoPresetArg {
    Web,
    Balanced,
    Small,
    Archive,
}

#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub(crate) enum VideoCodecArg {
    Auto,
    H264,
    Hevc,
    Av1,
    Vp9,
}

#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub(crate) enum HwAccelArg {
    Auto,
    On,
    Off,
}

impl From<FormatArg> for ImageFormat {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::Png => ImageFormat::Png,
            FormatArg::Jpeg => ImageFormat::Jpeg,
            FormatArg::Gif => ImageFormat::Gif,
            FormatArg::Webp => ImageFormat::WebP,
            FormatArg::Avif => ImageFormat::Avif,
        }
    }
}

impl From<EffortArg> for CompressionEffort {
    fn from(value: EffortArg) -> Self {
        match value {
            EffortArg::Fast => CompressionEffort::Fast,
            EffortArg::Balanced => CompressionEffort::Balanced,
            EffortArg::Best => CompressionEffort::Best,
        }
    }
}

/// Resolves the output path for `compress` and `svg` commands.
pub(crate) fn resolve_single_output_path(
    input: &Path,
    output: Option<PathBuf>,
    in_place: bool,
    requested_format: Option<FormatArg>,
) -> Result<PathBuf> {
    if in_place {
        return Ok(input.to_path_buf());
    }
    if let Some(path) = output {
        return Ok(path);
    }
    if let Some(format) = requested_format {
        let derived = input.with_extension(format_extension(format.into()));
        if derived == input {
            bail!(
                "derived output path matches input {}; pass --in-place or -o/--output explicitly",
                input.display()
            );
        }
        return Ok(derived);
    }
    bail!("specify -o/--output <PATH> or --in-place (or pass --format to derive a sibling path)")
}
