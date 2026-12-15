# Lumis

Cross-platform Rust media processing engine (`lumis_image`) and command-line tool (`lumis`), with UniFFI bindings for Swift, Kotlin, and Python.

## Workspace Layout

- `image/` (`lumis_image`): Core engine for JPEG, PNG, WebP, AVIF, GIF, and SVG optimization, format probing, perceptual fingerprinting, dominant palette extraction, and UniFFI bindings.
- `cli/` (`lumis`): Cross-platform CLI for inspection, single and batch compression, SVG optimization, perceptual similarity search, and duplicate detection.
- `scripts/`:
  - `install_cli.sh`: Build and install `lumis` on macOS and Linux.
  - `release_cli.sh`: Build, archive, verify, and optionally publish CLI release artifacts with SHA-256 checksums.
  - `build_xcframework.sh`: Build Apple `LumisImageFFI.xcframework` and `Dav1dFFI.xcframework` with validated Swift UniFFI bindings.
  - `validate_uniffi_bindings.sh`: Verify generated Swift UniFFI contract version, checksums, and cancellation handling.

## Quick Start

```bash
cargo run -p lumis -- info
cargo run -p lumis -- inspect photo.png --palette 5
cargo run -p lumis -- compress photo.png --format webp --quality 82
cargo run -p lumis -- compare photo.png photo.webp --json
cargo run -p lumis -- batch ./assets/*.png --output-dir ./out --format avif --dry-run
cargo run -p lumis -- svg icon.svg --in-place --precision 2
cargo run -p lumis -- dedupe ./library --threshold 5 --json
```

See `cli/README.md` for full command documentation and `image/README.md` for engine capabilities and multi-language UniFFI binding generation.

## Local Installation

```bash
./scripts/install_cli.sh
```

Installs to `${PREFIX:-$HOME/.local}/bin/lumis`. Pass `--prefix <dir>` to customize the prefix, `--copy-to <dir>` to mirror the binary into additional directories, or `--debug` for a debug build.

## Release Packaging

```bash
./scripts/release_cli.sh --out-dir dist/cli
```

On macOS, `--arch all` packages `darwin-arm64`, `darwin-x86_64`, and `darwin-universal` archives. On Linux, `--arch host` packages the host architecture (`linux-x86_64` or `linux-arm64`). Pass `--upload-r2` to publish archives, checksums, and `latest.json` to Cloudflare R2 (`https://dl.gloso.app/lumis/`), and `--upload` to publish to GitHub Releases as the fallback mirror.

Multi-platform releases (macOS, Linux, and Windows) are built and published via `.github/workflows/release.yml`, which uploads versioned artifacts and `latest.json` to Cloudflare R2 (primary) and mirrors releases to GitHub Releases (fallback). Configure the following GitHub repository Secrets / Variables to enable R2 publishing:

- Secrets: `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`
- Variables (or Secrets): `R2_BUCKET` (required), `R2_CLI_PREFIX` (optional, default `lumis`), `LUMIS_DOWNLOAD_BASE_URL` (optional, default `https://dl.gloso.app/lumis/`)

## Apple XCFramework Packaging

```bash
./scripts/build_xcframework.sh --package-dir /path/to/SwiftPackage
```

Defaults to `${LUMIS_SWIFT_PACKAGE_DIR:-dist/LumisImage}`. Pass `--include-ios` to include iOS device and simulator slices.

## Validation

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```
