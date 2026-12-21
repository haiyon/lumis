# lumis_audio

Pure-Rust, zero-external-dependency audio probing, decoding, resampling, and compression library for the Lumis workspace.

## Architecture

`lumis_audio` implements Layer 1 of Lumis's dual-layer media architecture:

- **Zero external runtime dependencies**: Pure Rust with permissive licenses (MPL-2.0 / BSD-3-Clause / Apache-2.0 / MIT) and no C/FFI linking.
- **Fast in-process probing & magic-byte sniffing**:
  - Identifies containers from leading magic bytes (`OggS`+`OpusHead`, `OggS`+`vorbis`, `fLaC`, `RIFF....WAVE`, `FORM....AIFF`, `caff`, `ID3`/MP3 sync, `M4A`) before falling back to file extensions.
  - Probes WAV, FLAC, MP3, AAC/M4A, Ogg Vorbis, Ogg Opus, ALAC, AIFF, and CAF (`symphonia` + `opus-pure`).
- **Pure-Rust audio compression**:
  - **Opus** (`opus-pure`): High-efficiency lossy compression with RFC 7845 gapless framing, `--speech` VoIP tuning, and configurable bitrate/effort.
  - **FLAC** (`flacenc`): Lossless compression with strict RFC 9639 `STREAMINFO` compliance.
  - **WAV** (`hound`): Uncompressed 16-bit PCM output.
- **Signal processing**: High-quality sinc resampling (`rubato`), mono/stereo channel remixing, and optional peak normalization (`-1 dBFS`).

## Usage

```rust
use lumis_audio::{compress_audio, probe_audio, AudioCompressionOptions, AudioFormat};

let info = probe_audio("voice.wav")?;
let options = AudioCompressionOptions {
    format: Some(AudioFormat::Opus),
    speech: true,
    bitrate_kbps: Some(32),
    ..Default::default()
};
let result = compress_audio("voice.wav", "voice.opus", &options)?;
```

## Safety Limits

- Maximum input size: `512 MiB`
- Maximum duration: `4 hours`
- Maximum decoded PCM samples: `500,000,000`
- Maximum channels: `8`
