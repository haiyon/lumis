use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoFormat {
    Mp4,
    Webm,
    Mkv,
    Mov,
    Gif,
}

impl VideoFormat {
    pub fn label(self) -> &'static str {
        match self {
            VideoFormat::Mp4 => "MP4",
            VideoFormat::Webm => "WebM",
            VideoFormat::Mkv => "MKV",
            VideoFormat::Mov => "MOV",
            VideoFormat::Gif => "GIF",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            VideoFormat::Mp4 => "mp4",
            VideoFormat::Webm => "webm",
            VideoFormat::Mkv => "mkv",
            VideoFormat::Mov => "mov",
            VideoFormat::Gif => "gif",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "mp4" | "m4v" => Some(VideoFormat::Mp4),
            "webm" => Some(VideoFormat::Webm),
            "mkv" => Some(VideoFormat::Mkv),
            "mov" => Some(VideoFormat::Mov),
            "gif" => Some(VideoFormat::Gif),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoPreset {
    Web,
    Balanced,
    Small,
    Archive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    Auto,
    H264,
    Hevc,
    Av1,
    Vp9,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HwAccelMode {
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfmpegAudioFormat {
    Opus,
    Flac,
    Wav,
    Mp3,
    Aac,
    Ogg,
}

impl FfmpegAudioFormat {
    pub fn label(self) -> &'static str {
        match self {
            FfmpegAudioFormat::Opus => "Opus",
            FfmpegAudioFormat::Flac => "FLAC",
            FfmpegAudioFormat::Wav => "WAV",
            FfmpegAudioFormat::Mp3 => "MP3",
            FfmpegAudioFormat::Aac => "AAC",
            FfmpegAudioFormat::Ogg => "OGG",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            FfmpegAudioFormat::Opus => "opus",
            FfmpegAudioFormat::Flac => "flac",
            FfmpegAudioFormat::Wav => "wav",
            FfmpegAudioFormat::Mp3 => "mp3",
            FfmpegAudioFormat::Aac => "m4a",
            FfmpegAudioFormat::Ogg => "ogg",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfmpegAudioEffort {
    Fast,
    Balanced,
    Best,
}

#[derive(Clone, Debug)]
pub struct FfmpegAudioOptions {
    pub format: FfmpegAudioFormat,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
    pub effort: FfmpegAudioEffort,
    pub speech: bool,
    pub normalize: bool,
    pub strip_metadata: bool,
    pub prefer_smaller_output: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct FfmpegAudioResult {
    pub original_size: u64,
    pub optimized_size: u64,
    pub savings_bytes: i64,
    pub savings_percent: f64,
    pub skipped_because_larger: bool,
}

#[derive(Clone, Debug)]
pub struct VideoCompressionOptions {
    pub format: VideoFormat,
    pub preset: VideoPreset,
    pub codec: VideoCodec,
    pub crf: Option<u8>,
    pub max_height: Option<u32>,
    pub fps: Option<f64>,
    pub audio_bitrate_kbps: Option<u32>,
    pub mute: bool,
    pub hw: HwAccelMode,
    pub strip_metadata: bool,
    pub prefer_smaller_output: bool,
}

impl Default for VideoCompressionOptions {
    fn default() -> Self {
        Self {
            format: VideoFormat::Mp4,
            preset: VideoPreset::Balanced,
            codec: VideoCodec::Auto,
            crf: None,
            max_height: None,
            fps: None,
            audio_bitrate_kbps: None,
            mute: false,
            hw: HwAccelMode::Auto,
            strip_metadata: true,
            prefer_smaller_output: true,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct VideoCompressionResult {
    pub original_size: u64,
    pub optimized_size: u64,
    pub savings_bytes: i64,
    pub savings_percent: f64,
    pub encoder_used: String,
    pub hw_accelerated: bool,
    pub skipped_because_larger: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct VideoTrackInfo {
    pub codec: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pixel_format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AudioTrackInfo {
    pub codec: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_layout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bits_per_sample: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct VideoMetadata {
    pub input_path: String,
    pub probe_backend: String,
    pub container: String,
    pub file_size: u64,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoTrackInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioTrackInfo>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FfprobeMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoTrackInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioTrackInfo>,
}

#[derive(Clone, Debug, Serialize)]
pub struct VideoCapabilities {
    pub version: String,
    pub builtin_probe_containers: Vec<String>,
    pub max_input_bytes: u64,
    pub ffmpeg: crate::toolchain::FfmpegToolchain,
}
