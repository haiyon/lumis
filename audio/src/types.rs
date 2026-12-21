use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioFormat {
    Opus,
    Flac,
    Wav,
}

impl AudioFormat {
    pub fn label(self) -> &'static str {
        match self {
            AudioFormat::Opus => "Opus",
            AudioFormat::Flac => "FLAC",
            AudioFormat::Wav => "WAV",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            AudioFormat::Opus => "opus",
            AudioFormat::Flac => "flac",
            AudioFormat::Wav => "wav",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "opus" => Some(AudioFormat::Opus),
            "flac" => Some(AudioFormat::Flac),
            "wav" | "wave" => Some(AudioFormat::Wav),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioEffort {
    Fast,
    Balanced,
    Best,
}

#[derive(Clone, Debug)]
pub struct AudioCompressionOptions {
    /// Target output format (defaults to Opus when omitted).
    pub format: Option<AudioFormat>,
    /// Target bitrate in kbps for lossy codecs like Opus (default: 96 for audio, 32 for speech).
    pub bitrate_kbps: Option<u32>,
    /// Optional target sample rate in Hz (e.g., 48000, 44100, 24000, 16000).
    pub sample_rate: Option<u32>,
    /// Optional target channel count (1 for mono, 2 for stereo).
    pub channels: Option<u16>,
    /// Speed vs. compression ratio preset.
    pub effort: AudioEffort,
    /// Optimize Opus tuning for speech/voice (SILK/VoIP mode).
    pub speech: bool,
    /// Apply gentle peak normalization (-1.0 dBFS ceiling) before encoding.
    pub normalize: bool,
    /// Keep original bytes when same-format output is not smaller.
    pub prefer_smaller_output: bool,
    /// Strip non-essential metadata tags from output where applicable.
    pub strip_metadata: bool,
}

impl Default for AudioCompressionOptions {
    fn default() -> Self {
        Self {
            format: None,
            bitrate_kbps: None,
            sample_rate: None,
            channels: None,
            effort: AudioEffort::Balanced,
            speech: false,
            normalize: false,
            prefer_smaller_output: true,
            strip_metadata: true,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AudioMetadata {
    pub input_path: String,
    pub container: String,
    pub codec: String,
    pub file_size: u64,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bits_per_sample: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AudioCompressionResult {
    pub input_path: String,
    pub output_path: String,
    pub output_format: AudioFormat,
    pub original_size: u64,
    pub optimized_size: u64,
    pub savings_bytes: i64,
    pub savings_percent: f64,
    pub sample_rate: u32,
    pub channels: u16,
    pub duration_seconds: f64,
    pub skipped_because_larger: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct AudioCapabilities {
    pub version: String,
    pub encode_formats: Vec<String>,
    pub decode_formats: Vec<String>,
    pub max_input_bytes: u64,
}
