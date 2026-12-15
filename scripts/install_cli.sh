#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PREFIX_DIR="${PREFIX:-${HOME}/.local}"
BUILD_PROFILE="release"
COPY_DIRS=()

usage() {
  cat <<'EOF'
Usage: scripts/install_cli.sh [options]

Builds the `lumis` CLI binary and installs it into `<prefix>/bin/lumis`
(default: `${PREFIX:-$HOME/.local}/bin/lumis`).

Options:
  --prefix <dir>    Installation prefix directory (default: $PREFIX or ~/.local).
  --copy-to <dir>   Additional binary directory to copy `lumis` into (repeatable).
  --debug           Build and install the debug binary instead of release.
  -h, --help        Show this help text.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix)
      PREFIX_DIR="${2:-}"
      shift 2
      ;;
    --copy-to)
      COPY_DIRS+=("${2:-}")
      shift 2
      ;;
    --debug)
      BUILD_PROFILE="debug"
      shift
      ;;
    -h|--help)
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

if [[ -z "$PREFIX_DIR" ]]; then
  printf 'Error: --prefix requires a non-empty path\n' >&2
  exit 1
fi

if [[ "$(uname -s)" == "Darwin" ]]; then
  export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
  export PATH="/opt/homebrew/bin:${HOME}/.cargo/bin:${PATH}"
else
  export PATH="${HOME}/.cargo/bin:${PATH}"
fi

printf 'Building lumis CLI (%s)...\n' "$BUILD_PROFILE"
if [[ "$BUILD_PROFILE" == "release" ]]; then
  (cd "$ROOT_DIR" && cargo build --release --locked -p lumis)
  SOURCE_BIN="$ROOT_DIR/target/release/lumis"
else
  (cd "$ROOT_DIR" && cargo build --locked -p lumis)
  SOURCE_BIN="$ROOT_DIR/target/debug/lumis"
fi

if [[ ! -x "$SOURCE_BIN" ]]; then
  printf 'Expected compiled CLI binary at %s\n' "$SOURCE_BIN" >&2
  exit 1
fi

PRIMARY_BIN_DIR="${PREFIX_DIR%/}/bin"
mkdir -p "$PRIMARY_BIN_DIR"
install -m 0755 "$SOURCE_BIN" "$PRIMARY_BIN_DIR/lumis"
"$PRIMARY_BIN_DIR/lumis" --version >/dev/null

INSTALLED_PATHS=("$PRIMARY_BIN_DIR/lumis")
for extra_dir in "${COPY_DIRS[@]}"; do
  if [[ -z "$extra_dir" ]]; then
    continue
  fi
  mkdir -p "$extra_dir"
  install -m 0755 "$SOURCE_BIN" "${extra_dir%/}/lumis"
  "${extra_dir%/}/lumis" --version >/dev/null
  INSTALLED_PATHS+=("${extra_dir%/}/lumis")
done

printf 'Installed lumis CLI:\n'
for installed in "${INSTALLED_PATHS[@]}"; do
  printf '  - %s\n' "$installed"
done

case ":${PATH}:" in
  *":${PRIMARY_BIN_DIR}:"*)
    ;;
  *)
    printf 'Tip: add %s to your shell PATH:\n' "$PRIMARY_BIN_DIR"
    printf '  export PATH="%s:$PATH"\n' "$PRIMARY_BIN_DIR"
    ;;
esac
