/// Maximum single audio/container file size accepted for in-process decoding (512 MiB).
pub const MAX_AUDIO_INPUT_BYTES: u64 = 512 * 1024 * 1024;

/// Maximum total decoded PCM samples across all channels (~180M samples ≈ 30 min stereo @ 48 kHz)
/// to protect memory during in-process transcoding.
pub const MAX_DECODED_SAMPLES: usize = 180_000_000;

/// Minimum supported sample rate (Hz).
pub const MIN_SAMPLE_RATE: u32 = 8_000;

/// Maximum supported sample rate (Hz).
pub const MAX_SAMPLE_RATE: u32 = 192_000;

/// Maximum supported channel count for in-process transcoding.
pub const MAX_CHANNELS: u16 = 8;

/// Opus bitrate bounds in kbps.
pub const MIN_OPUS_BITRATE_KBPS: u32 = 6;
pub const MAX_OPUS_BITRATE_KBPS: u32 = 510;
