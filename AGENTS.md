# Lumis Repository Rules

## Architecture & Scope

- `image/` (`lumis_image`): Platform-agnostic Rust media engine for JPEG, PNG, WebP, AVIF, GIF, and SVG optimization, probing, perceptual fingerprinting, palette extraction, and UniFFI FFI bindings (Swift, Kotlin, Python).
- `cli/` (`lumis`): Cross-platform CLI (`macOS`, `Linux`, `Windows`) built on `lumis_image` with modular source layout under `cli/src/`.
- `scripts/`: Standalone, product-agnostic installation, release packaging, and UniFFI/XCFramework build scripts.

## Engineering Standards

- Keep `lumis_image`, `lumis`, scripts, workflows, and documentation strictly product-agnostic and cross-platform. Never hardcode downstream application paths, names, or schemas.
- Use platform-safe filesystem operations across Unix and Windows (atomic temp-file writes, rollback-safe replacements, no Unix-only assumptions in shared Rust code).
- Keep `Cargo.lock` committed and validate with `cargo test --workspace --locked`.
- Preserve UniFFI cancellation semantics (`CALL_CANCELLED` -> `throw CancellationError()` in Swift bindings) and verify generated Apple bindings with `scripts/validate_uniffi_bindings.sh` when FFI exports change.
- Use clear, formal production naming and concise declarative documentation across Rust, shell, and workflow files.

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

## Git Commits

- Commit locally on `main` as `Shen <ihaiyon@gmail.com>`.
- Use concise imperative English commit messages without conventional-commit prefixes (`feat:`, `fix:`, `chore:`, etc.).
- Do not push unless explicitly instructed.
