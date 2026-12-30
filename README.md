# Lumis

Cross-platform Rust media processing engine and command-line tool.

## Quick Start

```bash
cargo run -p lumis -- info
cargo run -p lumis -- inspect photo.png --palette --colors 5
cargo run -p lumis -- inspect clip.mp4 --deep
cargo run -p lumis -- compress photo.png --format webp --quality 82
cargo run -p lumis -- audio voice.wav --format opus --speech
cargo run -p lumis -- video demo.mov --preset web --hw auto
cargo run -p lumis -- compare photo.png photo.webp --json
cargo run -p lumis -- batch ./assets/*.png --output-dir ./out --format avif --dry-run
cargo run -p lumis -- svg icon.svg --in-place --precision 2
cargo run -p lumis -- dedupe ./library --threshold 5 --json
```

See [cli/README.md](cli/README.md) for full CLI documentation, [image/README.md](image/README.md) for image engine capabilities and UniFFI bindings, [audio/README.md](audio/README.md) for the pure-Rust audio engine, and [video/README.md](video/README.md) for video container probing and FFmpeg orchestration.

## Local Installation

```bash
./scripts/install_cli.sh
```

Installs to `${PREFIX:-$HOME/.local}/bin/lumis`. Pass `--prefix <dir>` to customize the prefix, `--copy-to <dir>` to mirror the binary into additional directories, or `--debug` for a debug build.

## Release Packaging

```bash
./scripts/release_cli.sh --out-dir dist/cli
```

On macOS, `--arch all` packages `darwin-arm64`, `darwin-x86_64`, and `darwin-universal` archives. On Linux, `--arch host` packages the host architecture (`linux-x86_64` or `linux-arm64`). Pass `--upload-r2` to publish archives, checksums, and `latest.json` to Cloudflare R2, and `--upload` to publish to GitHub Releases as the fallback mirror (unchanged remote objects are skipped automatically; pass `--force-upload` to overwrite).

Multi-platform releases (macOS, Linux, Windows) are built and published via `.github/workflows/release.yml` (Cloudflare R2 primary, GitHub Releases fallback). Configure these repository Secrets / Variables to enable R2 publishing:

- Secrets: `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`
- Variables (or Secrets): `R2_BUCKET` (required), `R2_CLI_PREFIX` (optional, default `lumis`), `LUMIS_DOWNLOAD_BASE_URL` (optional public base URL for `latest.json`)

## Apple XCFramework Packaging

```bash
./scripts/build_xcframework.sh --package-dir /path/to/SwiftPackage
```

Defaults to `${LUMIS_SWIFT_PACKAGE_DIR:-dist/LumisImage}`, writing generated Swift bindings directly to `<package-dir>/Sources/` and XCFrameworks to `<package-dir>/Artifacts/`. Pass `--include-ios` for iOS device/simulator slices, or `--reuse-cache` to reuse Cargo and `dav1d` build caches.

## Validation

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```
