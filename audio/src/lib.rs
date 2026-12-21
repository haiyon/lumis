mod decode;
mod encoders;
mod error;
mod limits;
mod pipeline;
mod probe;
mod resample;
mod sniff;
mod types;

#[cfg(test)]
mod tests;

pub use error::AudioError;
pub use limits::{
    MAX_AUDIO_INPUT_BYTES, MAX_CHANNELS, MAX_DECODED_SAMPLES, MAX_OPUS_BITRATE_KBPS,
    MAX_SAMPLE_RATE, MIN_OPUS_BITRATE_KBPS, MIN_SAMPLE_RATE,
};
pub use pipeline::compress_audio;
pub use probe::{is_audio_extension, probe_audio, sha256_file};
pub use sniff::{is_likely_audio_file, sniff_audio_bytes, sniff_audio_container, AudioSignature};
pub use types::{
    AudioCapabilities, AudioCompressionOptions, AudioCompressionResult, AudioEffort, AudioFormat,
    AudioMetadata,
};

pub fn capabilities() -> AudioCapabilities {
    AudioCapabilities {
        version: env!("CARGO_PKG_VERSION").to_string(),
        encode_formats: vec!["Opus".to_string(), "FLAC".to_string(), "WAV".to_string()],
        decode_formats: vec![
            "WAV".to_string(),
            "FLAC".to_string(),
            "Opus".to_string(),
            "MP3".to_string(),
            "AAC".to_string(),
            "M4A".to_string(),
            "OGG/Vorbis".to_string(),
            "ALAC".to_string(),
            "AIFF".to_string(),
            "CAF".to_string(),
        ],
        max_input_bytes: MAX_AUDIO_INPUT_BYTES,
    }
}
