# lumis_image

Cross-platform Rust media optimization, SVG minification, perceptual fingerprinting, color palette extraction, and visual similarity engine with UniFFI bindings for Swift, Kotlin, and Python.

## Public API (`Optimizer`)

| Method | Purpose |
| --- | --- |
| `capabilities()` | Return engine version, supported formats, and safety limits (`EngineCapabilities`). |
| `analyze(input_path)` | Detect format, dimensions, alpha channel, and byte size. |
| `inspect(input_path, palette_colors?)` | Single-pass metadata, SHA-256, 64-bit dHash, dominant color, and optional perceptual palette inspection. |
| `sha256_file(input_path)` | Streaming SHA-256 hash for any regular file within size limits. |
| `compress(input_path, output_path, options)` | Decode, resize, strip/preserve metadata, encode, and atomically write optimized output. |
| `optimize_svg(input_path, output_path, precision, prefer_smaller_output)` | Minify SVG documents while preserving `<text>`, `<style>`, `<script>`, and `CDATA`. |
| `fingerprint(input_path)` | Compute SHA-256 for any asset plus perceptual dHash and dominant color for images. |
| `hamming_distance(hash_a, hash_b)` | Compute Hamming distance between two 64-bit hex dHash strings. |
| `extract_palette(input_path, max_colors)` | Extract perceptually distinct `#RRGGBB` swatches with coverage ratios. |
| `compare_similarity(a, b)` | Score visual similarity combining dHash distance, dominant color proximity, and aspect ratio. |

## Supported Formats

| Format | Codec | Capabilities |
| --- | --- | --- |
| PNG | `oxipng` / `image` | Lossless optimization, optional palette quantization + dithering (`lossy_png`, bypassed at `quality == 100`), transcoding |
| JPEG | `mozjpeg` | Huffman-optimized progressive encoding, 4:4:4 chroma at `quality >= 95` (`Balanced`/`Best`), EXIF/GPS selective stripping, ICC preservation |
| GIF | `image` | Static and animated GIF decode/encode with frame preservation, resizing, and loop-count preservation (`NETSCAPE2.0`/`ANIMEXTS1.0`) |
| WebP | `webp` | Lossy and lossless (`quality == 100`) encoding with effort-tiered method, sharp YUV, exact transparent RGB in lossless mode, EXIF, and ICC embedding |
| AVIF | `ravif` / `dav1d` | Lossy encoding with opaque RGB fast path, full alpha quality at `quality >= 95`, effort-tiered speed, EXIF, and ICC embedding |
| SVG | Built-in optimizer | Metadata/comment removal, color shortening, coordinate precision trimming |

## Safety & Portability Guarantees

- **Bounded resources**: Enforces maximum input size (`512 MiB`), image dimensions (`65,535×65,535`, WebP `16,383`), total pixels (`256M`), and decoded working set (`1 GiB`) before decoding.
- **Atomic output**: Writes through a same-directory staged temporary file and replaces the target atomically on Unix and via rollback-safe swap on Windows.
- **Structured errors**: All fallible calls return `LumisError` (`Io`, `InvalidInput`, `UnsupportedFormat`, `Compression`).
- **Ergonomic defaults**: `CompressionOptions::default()` provides production defaults (`quality: 82`, `effort: Balanced`, `prefer_smaller_output: true`, `strip_metadata: true`).

## Validation

```bash
cargo clippy -p lumis_image --all-targets -- -D warnings
cargo test -p lumis_image --locked
```
