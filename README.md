# Lumis

Standalone Rust media optimization engine (`lumis_image`) and command-line tool (`lumis`), with UniFFI bindings and Apple XCFramework packaging.

## Workspace Layout

- `image/` (`lumis_image`): Still-image (JPEG, PNG, WebP, AVIF), GIF, and SVG optimization, perceptual fingerprinting, and UniFFI bindings export.
- `cli/` (`lumis`): Scriptable CLI for image analysis, batch compression, SVG minification, perceptual fingerprinting, asset deduplication, and extension validation.
- `scripts/`:
  - `install_cli.sh`: Build and install `lumis` into local user binary directories.
  - `release_cli.sh`: Build, package, verify, and optionally publish macOS CLI archives (`arm64`, `x86_64`, `universal`) with SHA-256 checksums.
  - `build_xcframework.sh`: Build `LumisImageFFI.xcframework` and `Dav1dFFI.xcframework` and publish validated Swift UniFFI bindings to a consumer Swift package (default: `../gloso/gloso/Lumis`, or `--package-dir <path>`).
  - `validate_uniffi_bindings.sh`: Verify generated UniFFI Swift contract version, checksums, and cancellation handling against the compiled Rust library.

## CLI Usage

```bash
cargo run -p lumis -- analyze path/to/image.png
cargo run -p lumis -- compress path/to/image.png --output out.webp --format webp --quality 82 --effort balanced --max-dimension 2560
cargo run -p lumis -- svg icon.svg --output icon.min.svg --precision 2
cargo run -p lumis -- fingerprint path/to/asset.png --json
cargo run -p lumis -- dedupe path/to/library --threshold 5
cargo run -p lumis -- ext validate path/to/extensions
```

## Local Installation

```bash
./scripts/install_cli.sh
```

Pass `--local-only` to install strictly to `~/.local/bin/lumis`, or `--debug` to install a debug build.

## Apple XCFramework & UniFFI Bindings

Build universal macOS `LumisImageFFI.xcframework` + `Dav1dFFI.xcframework` and update Swift bindings:

```bash
./scripts/build_xcframework.sh --package-dir ../gloso/gloso/Lumis
```

Pass `--include-ios` to include `aarch64-apple-ios` and `aarch64-apple-ios-sim` slices.

## Release Packaging

Package macOS CLI release archives locally:

```bash
./scripts/release_cli.sh --arch all
```

Publish a tagged GitHub Release to `haiyon/lumis`:

```bash
./scripts/release_cli.sh --arch all --upload
```

## Validation

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```
