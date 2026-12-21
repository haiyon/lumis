# lumis_video

Cross-platform video container probing and optional `ffmpeg` / `ffprobe` orchestration library for the Lumis workspace.

## Architecture

`lumis_video` cleanly separates pure-Rust container inspection from optional external `ffmpeg` / `ffprobe` execution without linking any GPL/LGPL C libraries:

- **Pure-Rust Fast-Path Probing** (`probe_video_builtin`):
  - Magic-byte container sniffing (`MP4`, `MOV`, `MKV`, `WebM`, `AVI`, `FLV`, `MPEG-TS`) while excluding audio-only ISO BMFF brands (`M4A`, `M4B`) and image brands (`AVIF`, `HEIC`).
  - Parses MP4/MOV tracks via `mp4parse` (including HEVC `hvc1`/`hev1` detection) and MKV/WebM metadata via `symphonia`, supporting inputs up to `4 GiB`.
- **Optional `ffmpeg` / `ffprobe` Toolchain Discovery** (`FfmpegToolchain::detect`):
  - Detects host `ffmpeg`/`ffprobe` binaries, versions, and hardware encoders (`VideoToolbox`, `NVENC`, `QSV`, `AMF`, `VAAPI`).
  - Dual-layer `probe_video(path, deep)` enriches built-in results with `ffprobe` automatically when stream details are missing or `--deep` is requested.
- **Video Compression & Audio Fallback Transcoding**:
  - `compress_video_to_path`: ergonomic presets (`web`, `balanced`, `small`, `archive`), automatic hardware-to-software fallback (`HwAccelMode::Auto`), Linux VAAPI device & filter wiring (`format=nv12,hwupload`), and palette-optimized Video-to-GIF (`palettegen` + `paletteuse`).
  - `transcode_audio_ffmpeg_to_path`: extended audio encoding (`MP3`, `AAC`/`M4A`, `OGG`, or fallback for `Opus`/`FLAC`/`WAV`).

## Safety Limits

- Maximum input size: `4 GiB`
- Rejects symbolic links and non-regular files via `symlink_metadata`
- Truncates external process `stderr` diagnostics cleanly
