# Lumis Repository Rules

## Architecture & Scope

- `image/` (`lumis_image`): Platform-agnostic Rust image engine for JPEG, PNG, WebP, AVIF, GIF, and SVG optimization, probing, perceptual fingerprinting, palette extraction, and UniFFI FFI bindings (Swift, Kotlin, Python).
- `audio/` (`lumis_audio`): Pure-Rust, zero-external-dependency audio magic-byte sniffing, probing, decoding, resampling, and compression (Opus, FLAC, WAV).
- `video/` (`lumis_video`): Pure-Rust video container sniffing and probing (MP4/MOV/MKV/WebM) plus optional runtime `ffmpeg`/`ffprobe` discovery, hardware encoder orchestration, video compression, Video-to-GIF, and extended audio transcoding.
- `cli/` (`lumis`): Cross-platform CLI (`macOS`, `Linux`, `Windows`) built over `lumis_image`, `lumis_audio`, and `lumis_video`.
- `scripts/`: Standalone, product-agnostic installation, release packaging, and UniFFI/XCFramework build scripts.

## Engineering Standards

- Keep `lumis_image`, `lumis`, scripts, workflows, and documentation strictly product-agnostic and cross-platform. Never hardcode downstream application paths, names, or schemas.
- Use platform-safe filesystem operations across Unix and Windows (atomic temp-file writes, rollback-safe replacements, no Unix-only assumptions in shared Rust code).
- Keep `Cargo.lock` committed and validate with `cargo test --workspace --locked`.
- Preserve UniFFI cancellation semantics (`CALL_CANCELLED` -> `throw CancellationError()` in Swift bindings), publish generated Swift bindings directly into `<package-dir>/Sources/` (`LumisImage.swift`, `LumisImageFFI.h`, `LumisImageFFI.modulemap`) and XCFrameworks into `<package-dir>/Artifacts/` without duplicate `Sources/LumisImageFFI/include/` copies, and verify generated Apple bindings with `scripts/validate_uniffi_bindings.sh` when FFI exports change.
- Preserve consistent codec semantics across `lumis_image`: scale encoding speed/compression effort with `CompressionEffort`, treat `quality == 100` as lossless where supported (WebP `lossless`/`exact`, PNG bypassing `lossy_png` quantization), keep transparent RGB exact on lossless paths, use opaque RGB fast paths (`AVIF`), and preserve animated GIF loop counts (`NETSCAPE2.0`/`ANIMEXTS1.0`).
- Use clear, formal production naming and concise declarative documentation across Rust, shell, and workflow files.
- `scripts/release_cli.sh` verifies remote R2 and GitHub Release objects before uploading and skips unchanged artifacts/manifests to preserve ETags and speed up retries (`--force-upload` or `LUMIS_FORCE_UPLOAD=1` bypasses checks).

## Verification Gates

Run before committing:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```

When modifying shell scripts:

```bash
bash -n scripts/*.sh
```

## Git Commits & Releases

- Commit locally on `main` as `Shen <ihaiyon@gmail.com>`.
- Use concise imperative English commit messages without conventional-commit prefixes (`feat:`, `fix:`, `chore:`, etc.).
- Never `--amend` commits that have already been pushed to `origin`; always create a new commit on top.
- Before tagging `vX.Y.Z`, synchronize `[workspace.package] version` in root `Cargo.toml`, all workspace path-dependency versions (`lumis_image`, `lumis_audio`, `lumis_video`) in `cli/Cargo.toml`, and `Cargo.lock`, and keep GitHub Release titles in `vX.Y.Z` format with concise notes.
- Do not push unless explicitly instructed.
