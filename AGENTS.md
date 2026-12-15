# Lumis Repository Rules

## Architecture & Scope

- `image/` (`lumis_image`): Core Rust engine for still-image (JPEG, PNG, WebP, AVIF), GIF, and SVG optimization, perceptual fingerprinting, and UniFFI Swift FFI bindings.
- `cli/` (`lumis`): Standalone CLI frontend exercising `lumis_image` for analysis, batch compression, SVG optimization, fingerprinting, deduplication, and extension validation.
- `scripts/`: Standalone build, local install, release packaging, and XCFramework/UniFFI generation scripts.

## Engineering Standards

- Keep `lumis_image` and `lumis` strictly decoupled from any downstream consumer repository (such as Gloso). Downstream integration happens via published `LumisImageFFI.xcframework` + `Dav1dFFI.xcframework` bindings or released `lumis` CLI archives.
- Keep `Cargo.lock` committed and run `cargo test --workspace --locked` after dependency or code changes.
- Preserve exact UniFFI cancellation handling (`CALL_CANCELLED` -> `throw CancellationError()`) and validate generated bindings via `scripts/validate_uniffi_bindings.sh` whenever public FFI signatures change.
- Use clear, formal production naming and declarative comments across Rust, shell, and workflow files.

## Verification Gates

Run before committing:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```

When modifying `image/` FFI exports, rebuild and verify Apple bindings:

```bash
./scripts/build_xcframework.sh --package-dir ../gloso/gloso/Lumis
```

## Git Commits

- Commit locally on `main` as `Shen <ihaiyon@gmail.com>`.
- Use concise imperative English commit messages without conventional-commit prefixes (`feat:`, `fix:`, `chore:`, etc.).
- Do not push unless explicitly instructed.
