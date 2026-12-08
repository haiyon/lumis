# Lumis Rust Workspace

This workspace contains the reusable media optimization engine and the command-line tooling that exercise the same implementation.

## Crates

- `image/`: still-image, GIF, SVG, and asset-fingerprinting engine published as `lumis_image`
- `cli/`: command-line frontend published as `lumis`

## Validation

Run from the Rust workspace root:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```

## Common Commands

```bash
cargo run -p lumis -- analyze path/to/image.png
cargo run -p lumis -- compress path/to/image.png --output out.webp --format webp --quality 82 --effort balanced --max-dimension 2560
cargo run -p lumis -- svg icon.svg --output icon.min.svg --precision 2
cargo run -p lumis -- fingerprint path/to/asset.png --json
cargo run -p lumis -- dedupe path/to/library --threshold 5
cargo run -p lumis -- ext validate ../extensions
```

## Responsibilities

- `lumis_image` owns image/GIF/SVG optimization, fingerprinting, and the UniFFI-exported API.
- `lumis` provides a scriptable surface for local verification, asset deduplication, extension validation, and CI smoke tests.
