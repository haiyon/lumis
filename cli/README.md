# lumis

`lumis` is the command-line frontend over `lumis_image` for scripted image optimization, SVG minification, asset fingerprinting, duplicate scanning, and extension scaffolding.

## Commands

### `analyze`

Inspect a supported image and print metadata.

```bash
cargo run -p lumis -- analyze input.png [--json]
```

Supported inputs include `png`, `jpeg`, `gif`, `webp`, and `avif`.

### `compress`

Compress a supported image to a target path.

```bash
cargo run -p lumis -- compress input.png -o output.avif --format avif --quality 80 --effort balanced --max-dimension 2560
```

| Flag                      | Description                                                                                                         |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `-o, --output`            | Target file path                                                                                                    |
| `--quality`               | Quality `1...100`                                                                                                   |
| `--format`                | `png`, `jpeg`, `gif`, `webp`, or `avif`                                                                             |
| `--effort`                | `fast`, `balanced`, or `best`                                                                                       |
| `--max-dimension`         | Optional long-edge resize limit                                                                                     |
| `--prefer-smaller-output` | Keep original bytes when same-format output is larger                                                               |
| `--strip-metadata`        | Strip metadata where supported                                                                                      |
| `--strip-exif`            | Remove EXIF metadata while keeping other metadata decisions independent                                             |
| `--strip-gps`             | Remove GPS tags while retaining other EXIF fields when possible                                                     |
| `--preserve-icc`          | Preserve the source ICC profile when supported                                                                      |
| `--lossy-png`             | Quantize PNG output to a palette and dither it (`quality >= 80` uses 256 colors; lower values scale down toward 16) |
| `--metrics`               | Compute and include SSIM and PSNR metrics (skipped by default for speed)                                            |
| `--json`                  | Emit a machine-readable JSON result                                                                                 |

When `--format` is omitted, `lumis` infers the target format from the output extension or preserves the input format, including static and animated GIF optimization.

### `batch`

Compress every supported file matched by a glob pattern or discovered under an input directory.

```bash
cargo run -p lumis -- batch --pattern 'input/**/*.{png,jpg,jpeg,gif}' --output-dir out --format webp --quality 76 --workers 4
cargo run -p lumis -- batch --input-dir photos --output-dir out --json
```

| Flag               | Description                                             |
| ------------------ | ------------------------------------------------------- |
| `--pattern`        | Glob pattern input source (supports brace expansion)    |
| `--input-dir`      | Recursively scan a directory for supported image inputs |
| `-o, --output-dir` | Output directory for generated files                    |
| `--json`           | Emit a machine-readable JSON report                     |
| `--workers`        | Override the Rayon worker count                         |
| `--lossy-png`      | Quantize PNG output to a palette and dither it          |
| `--metrics`        | Compute and include SSIM and PSNR metrics               |

### `svg`

Minify an SVG file by removing XML declarations, comments, editor metadata, shortening hex colors, and trimming numeric precision while preserving `<text>`, `<style>`, `<script>`, and `CDATA`.

```bash
cargo run -p lumis -- svg icon.svg -o icon.min.svg --precision 2 [--json]
```

### `fingerprint`

Compute streaming SHA-256 for any asset file, plus 64-bit perceptual dHash and dominant color (`#RRGGBB`) for supported raster images.

```bash
cargo run -p lumis -- fingerprint photo.png [--json]
```

### `palette`

Extract a perceptual multi-color palette (`#RRGGBB`, RGB, and coverage share) from a supported image.

```bash
cargo run -p lumis -- palette hero.png --colors 6 [--json]
```

### `similar`

Find visually similar images in a directory in parallel by combining perceptual dHash distance, dominant color proximity, and aspect ratio.

```bash
cargo run -p lumis -- similar target.png ./library --limit 12 --min-score 0.35 [--workers 4] [--json]
```

### `dedupe`

Scan a directory in parallel for exact SHA-256 duplicates and visually similar image pairs (dHash Hamming distance).

```bash
cargo run -p lumis -- dedupe ./assets --threshold 5 [--exact-only] [--workers 4] [--json]
```

### `ext`

Scaffold and validate standard `package.json`-based Gloso extensions (matching [`docs/schema.json`](../../docs/schema.json) / `https://res.uasse.com/gloso/schema.json`).

```bash
cargo run -p lumis -- ext init "My Translator" --capability translation
cargo run -p lumis -- ext validate extensions [--json]
```

## Concurrency, Safety & Release Packaging

- **Bounded Worker Pool**: Parallel commands (`batch`, `dedupe`, `similar`) default to `clamp(available_cpus / 2, 1, 8)` workers and clamp explicit `--workers` to `1...32` to avoid saturating user machines.
- **Input & Output Safety (`lumis/cli/safety.rs`)**: Rejects symlinks and non-regular files during traversal and single-file input validation, enforces a 512 MiB input size guard, and stages output files atomically via same-directory temporary files before rename.
- **Formal Release Packaging**: Run `bash scripts/release_cli.sh` to build `arm64`, `x86_64`, and universal macOS tarballs with `.sha256` checksums, optional codesigning, and GitHub Release upload matching `CLIReleaseResolver`.

## Validation

Run from the Rust workspace root:

```bash
cargo test --workspace --locked
```
