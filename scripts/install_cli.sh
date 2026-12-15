#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOCAL_BIN_DIR="${HOME}/.local/bin"
DOT_GLOSO_BIN_DIR="${HOME}/.gloso/bin"
APP_SUPPORT_BIN_DIR="${HOME}/Library/Application Support/Gloso/bin"
BUILD_PROFILE="release"
LOCAL_ONLY=0

usage() {
  cat <<'EOF'
Usage: scripts/install_cli.sh [--debug] [--local-only]

Builds the `lumis` CLI binary and installs it into `~/.local/bin/lumis`
(and Gloso runtime staging paths unless `--local-only` is passed).

Options:
  --debug       Build and install the debug binary instead of release.
  --local-only  Install strictly into `~/.local/bin/lumis`.
  --help        Show this help text.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --debug)
      BUILD_PROFILE="debug"
      shift
      ;;
    --local-only)
      LOCAL_ONLY=1
      shift
      ;;
    --help|-h)
      usage
      exit 0
      ;;
    *)
      printf 'Unknown option: %s\n' "$1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
export PATH="/opt/homebrew/bin:${HOME}/.cargo/bin:${PATH}"

printf 'Building lumis CLI (%s)...\n' "$BUILD_PROFILE"
if [[ "$BUILD_PROFILE" == "release" ]]; then
  (cd "$ROOT_DIR" && cargo build --release -p lumis)
  SOURCE_BIN="$ROOT_DIR/target/release/lumis"
else
  (cd "$ROOT_DIR" && cargo build -p lumis)
  SOURCE_BIN="$ROOT_DIR/target/debug/lumis"
fi

if [[ ! -x "$SOURCE_BIN" ]]; then
  printf 'Expected compiled CLI binary at %s\n' "$SOURCE_BIN" >&2
  exit 1
fi

mkdir -p "$LOCAL_BIN_DIR"
install -m 0755 "$SOURCE_BIN" "$LOCAL_BIN_DIR/lumis"
"$LOCAL_BIN_DIR/lumis" --help >/dev/null

if [[ "$LOCAL_ONLY" -eq 0 ]]; then
  mkdir -p "$DOT_GLOSO_BIN_DIR" "$APP_SUPPORT_BIN_DIR"
  install -m 0755 "$SOURCE_BIN" "$DOT_GLOSO_BIN_DIR/lumis"
  install -m 0755 "$SOURCE_BIN" "$APP_SUPPORT_BIN_DIR/lumis"
  "$DOT_GLOSO_BIN_DIR/lumis" --help >/dev/null
fi

printf 'Installed lumis CLI:\n'
printf '  - %s\n' "$LOCAL_BIN_DIR/lumis"
if [[ "$LOCAL_ONLY" -eq 0 ]]; then
  printf '  - %s\n' "$DOT_GLOSO_BIN_DIR/lumis"
fi

case ":${PATH}:" in
  *":${LOCAL_BIN_DIR}:"*)
    ;;
  *)
    printf 'Tip: add ~/.local/bin to your shell PATH:\n'
    printf '  export PATH="$HOME/.local/bin:$PATH"\n'
    ;;
esac
