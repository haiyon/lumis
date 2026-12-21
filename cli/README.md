# lumis CLI

Cross-platform command-line interface over `lumis_image` and `lumis_audio` (with optional `ffmpeg`/`ffprobe` acceleration) for image, audio, and video optimization, single-pass inspection, SVG minification, perceptual fingerprinting, color palette extraction, similarity search, and duplicate scanning.

## Commands

| Command | Usage |
| --- | --- |
| `info` | `lumis info [--json]` — print version, OS/arch, image/audio built-in capabilities, detected `ffmpeg`/`ffprobe` toolchain & hardware encoders, worker bounds, and safety limits |
| `inspect` | `lumis inspect <INPUT> [--palette] [--colors 6] [--deep] [--json]` — single-pass inspection for images (metadata, SHA-256, dHash, dominant color, optional palette), audio, and video (built-in fast-path with automatic or `--deep` `ffprobe` enrichment) |
| `analyze` | `lumis analyze <INPUT> [--json]` — inspect image format, dimensions, alpha, and byte size |
| `compress` | `lumis compress <INPUT> [-o OUTPUT \| --in-place] [--format webp] [--quality 82] [--effort balanced] [--max-dimension 2560] [--lossy-png] [--metrics] [--json]` |
| `audio` | `lumis audio <INPUT> [-o OUTPUT \| --in-place] [--format opus\|flac\|wav\|mp3\|aac\|ogg] [--bitrate 96] [--sample-rate 48000] [--channels 1\|2] [--effort balanced] [--speech] [--normalize] [--backend auto\|builtin\|ffmpeg] [--json]` |
| `video` | `lumis video <INPUT> [-o OUTPUT \| --in-place] [--format mp4\|webm\|mkv\|mov\|gif] [--preset web\|balanced\|small\|archive] [--codec auto\|h264\|hevc\|av1\|vp9] [--crf N] [--max-height 1080] [--fps 30] [--mute] [--hw auto\|on\|off] [--json]` |
| `compare` | `lumis compare <LEFT> <RIGHT> [--json]` — compare exact SHA-256 match, visual similarity score (dHash, dominant color, aspect ratio), dimensions, and byte delta |
| `batch` | `lumis batch [INPUTS... \| --pattern GLOB \| --input-dir DIR] (-o <OUT_DIR> \| --in-place) [--dry-run] [--workers N] [--json]` (supports raster formats plus `.svg`) |
| `svg` | `lumis svg <INPUT> [-o OUTPUT \| --in-place] [--precision 2] [--json]` |
| `fingerprint` | `lumis fingerprint <INPUT> [--json]` — streaming SHA-256 plus dHash and dominant color for images |
| `palette` | `lumis palette <INPUT> [--colors 6] [--json]` — extract perceptual `#RRGGBB` swatches with coverage |
| `similar` | `lumis similar <TARGET> <DIR> [--limit 12] [--min-score 0.35] [--workers N] [--json]` |
| `dedupe` | `lumis dedupe <DIR> [--threshold 5] [--exact-only] [--workers N] [--json]` |

## Dual-Layer Audio & Video Architecture

- **Layer 1 (Built-in Pure Rust — zero external dependencies)**: Powers fast in-process probing for audio and MP4/MOV/MKV headers, plus pure-Rust audio compression to **Opus**, **FLAC**, and **WAV** (with high-quality resampling, channel downmix, `--speech` VoIP mode, and peak normalization). Works out of the box everywhere without `ffmpeg`.
- **Layer 2 (Optional `ffmpeg` / `ffprobe` Discovery)**: Automatically detects host `ffmpeg`/`ffprobe` and available hardware video encoders (`VideoToolbox`, `NVENC`, `QSV`, `AMF`, `VAAPI`). Powers `lumis video` (with automatic hardware-to-software fallback and palette-optimized Video-to-GIF), MP3/AAC/OGG audio encoding, and `lumis inspect --deep` stream enrichment.

## Output Ergonomics

- **Flexible output resolution**: `compress`, `audio`, and `video` accept `-o/--output <PATH>`, `--in-place` (`-i`) for atomic in-place replacement, or automatic sibling output derivation when `--format` changes the extension (for example, `lumis compress photo.png --format webp` writes `photo.webp`, `lumis audio voice.wav --format opus` writes `voice.opus`). `batch` also supports `--in-place` (preserving each file's source format, including `.svg`).
- **Metadata & quality controls**: `compress` and `batch` strip non-display metadata by default (`--no-strip-metadata`, `--strip-exif`, `--strip-gps`, `--preserve-icc`), keep original bytes when same-format output is not smaller (`--no-prefer-smaller-output`), and compute SSIM/PSNR when `--metrics` is passed. `audio` and `video` similarly strip container metadata and protect against same-format size regressions by default.
- **Dry-run previews**: `batch --dry-run` lists matched files and planned output stems without creating directories or writing files.
- **Machine-readable output**: Every command supports `--json` with deterministic structured output.

## Concurrency & Safety

- Parallel commands (`batch`, `dedupe`, `similar`) default to `clamp(cpus / 2, 1, 8)` workers and cap explicit `--workers` at `32`.
- Directory traversal skips hidden dot-entries, symlinks, non-regular files, and files exceeding `512 MiB`.
- All outputs are staged in sibling temporary files and finalized atomically on Unix and via rollback-safe replacement on Windows.
