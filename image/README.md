# lumis_image

`lumis_image` is the shared image optimization engine used by both the CLI and the macOS app.

## API

| Method | Description |
| --- | --- |
| `Optimizer::analyze(input_path)` | Inspect a supported image and return format, dimensions, alpha, and file size. |
| `Optimizer::compress(input_path, output_path, options)` | Decode, preprocess, encode, and write optimized output with atomic replacement. |

## Supported Formats

| Format | Codec | Role |
| --- | --- | --- |
| PNG | `oxipng` / `image` | Same-format optimization or transcoding target |
| JPEG | `mozjpeg` | Lossy encoding with progressive and optimize-scan controls |
| GIF | `image` | Static input-only decode |
| WebP | `webp` | Lossy encoding with quality control |
| AVIF | `ravif` | Lossy encoding with alpha-quality and speed mapping |

## Compression Options

| Field | Type | Description |
| --- | --- | --- |
| `quality` | `u8` | Codec quality target in the range `1...100` |
| `format` | `Option<ImageFormat>` | Explicit output format, or keep the source format when supported |
| `prefer_smaller_output` | `bool` | Preserve original bytes when same-format output becomes larger |
| `max_dimension` | `Option<u32>` | Long-edge resize limit using Lanczos3 |
| `effort` | `CompressionEffort` | Fast, balanced, or best codec tuning |
| `strip_metadata` | `bool` | Strip non-display metadata where supported |
| `strip_exif` | `bool` | Remove EXIF metadata when the format path can safely rewrite it |
| `strip_gps` | `bool` | Remove GPS EXIF tags while preserving other EXIF fields when possible |
| `preserve_icc` | `bool` | Preserve the source ICC profile when supported |

## Behavioral Guarantees

- Input validation happens before any output write begins.
- Output is written through a staged temporary file and atomically replaces the destination only after success.
- `prefer_smaller_output` preserves original bytes when resize did not alter dimensions and the same-format result is larger.
- Static GIF and WebP inputs are supported; animated GIF and WebP inputs are rejected.
- JPEG output flattens alpha to white.
- Errors are returned as structured `GlosoError` values for both CLI and UniFFI consumers.

## Development

Run from the Rust workspace root:

```bash
cargo test -p lumis_image
cargo clippy -p lumis_image --all-targets -- -D warnings
```
