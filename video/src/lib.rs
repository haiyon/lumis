mod error;
mod ffprobe;
mod limits;
mod probe;
mod sniff;
mod toolchain;
mod transcode;
mod types;

#[cfg(test)]
mod tests;

pub use error::VideoError;
pub use ffprobe::inspect_with_ffprobe;
pub use limits::{validate_video_input, MAX_VIDEO_INPUT_BYTES};
pub use probe::{probe_video, probe_video_builtin, sha256_file};
pub use sniff::{
    is_likely_video_file, is_video_extension, sniff_video_bytes, sniff_video_container,
    VideoSignature,
};
pub use toolchain::{missing_ffmpeg_error, FfmpegToolchain, ResolvedVideoCodec};
pub use transcode::{
    compress_video_to_path, resolve_video_codec, transcode_audio_ffmpeg_to_path,
    validate_ffmpeg_audio_options, validate_video_options,
};
pub use types::{
    AudioTrackInfo, FfmpegAudioEffort, FfmpegAudioFormat, FfmpegAudioOptions, FfmpegAudioResult,
    FfprobeMetadata, HwAccelMode, VideoCapabilities, VideoCodec, VideoCompressionOptions,
    VideoCompressionResult, VideoFormat, VideoMetadata, VideoPreset, VideoTrackInfo,
};

pub fn capabilities() -> VideoCapabilities {
    VideoCapabilities {
        version: env!("CARGO_PKG_VERSION").to_string(),
        builtin_probe_containers: vec![
            "MP4".to_string(),
            "MOV".to_string(),
            "MKV".to_string(),
            "WebM".to_string(),
        ],
        max_input_bytes: MAX_VIDEO_INPUT_BYTES,
        ffmpeg: FfmpegToolchain::detect(),
    }
}
