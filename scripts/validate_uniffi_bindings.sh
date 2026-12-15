#!/bin/bash
set -euo pipefail

usage() {
  echo "usage: $0 --swift <LumisImage.swift> --header <LumisImageFFI.h> --library <liblumis_image.dylib> --dav1d-library <libdav1d.a>" >&2
  exit 2
}

SWIFT_FILE=""
HEADER_FILE=""
LIBRARY_FILE=""
DAV1D_LIBRARY_FILE=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --swift)
      SWIFT_FILE="${2:-}"
      shift 2
      ;;
    --header)
      HEADER_FILE="${2:-}"
      shift 2
      ;;
    --library)
      LIBRARY_FILE="${2:-}"
      shift 2
      ;;
    --dav1d-library)
      DAV1D_LIBRARY_FILE="${2:-}"
      shift 2
      ;;
    *)
      usage
      ;;
  esac
done

[[ -n "$SWIFT_FILE" && -n "$HEADER_FILE" && -n "$LIBRARY_FILE" && -n "$DAV1D_LIBRARY_FILE" ]] || usage
[[ -f "$SWIFT_FILE" ]] || { echo "error: generated Swift bindings not found: $SWIFT_FILE" >&2; exit 1; }
[[ -f "$HEADER_FILE" ]] || { echo "error: generated FFI header not found: $HEADER_FILE" >&2; exit 1; }
[[ -f "$LIBRARY_FILE" ]] || { echo "error: Rust artifact not found: $LIBRARY_FILE" >&2; exit 1; }
[[ -f "$DAV1D_LIBRARY_FILE" ]] || { echo "error: dav1d artifact not found: $DAV1D_LIBRARY_FILE" >&2; exit 1; }

TEMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TEMP_DIR"' EXIT

python3 - "$SWIFT_FILE" "$TEMP_DIR/uniffi_contract_check.c" <<'PY'
from pathlib import Path
import re
import sys

swift = Path(sys.argv[1]).read_text()
if not re.search(r"case CALL_CANCELLED:\s*\n\s*throw CancellationError\(\)", swift):
    raise SystemExit("error: generated bindings do not map CALL_CANCELLED to CancellationError")
if re.search(r"case CALL_CANCELLED:\s*\n\s*fatalError", swift):
    raise SystemExit("error: generated bindings still fatalError for CALL_CANCELLED")
contract_match = re.search(r"let bindings_contract_version = (\d+)", swift)
checksums = re.findall(r"if \((uniffi_[A-Za-z0-9_]+)\(\) != (\d+)\)", swift)
if not contract_match or not checksums:
    raise SystemExit("error: unable to extract UniFFI contract checks from generated Swift bindings")

checks = [
    f"    if (ffi_lumis_image_uniffi_contract_version() != {contract_match.group(1)}) {{ return 1; }}",
]
checks.extend(f"    if ({name}() != {value}) {{ return {index}; }}" for index, (name, value) in enumerate(checksums, start=2))
Path(sys.argv[2]).write_text("\n".join([
    '#include "LumisImageFFI.h"',
    "int main(void) {",
    *checks,
    "    return 0;",
    "}",
    "",
]))
PY

MACOS_SDK_PATH="$(xcrun --sdk macosx --show-sdk-path)"
env -u IPHONEOS_DEPLOYMENT_TARGET \
  MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}" \
  clang -Werror \
    -isysroot "$MACOS_SDK_PATH" \
    -mmacosx-version-min="${MACOSX_DEPLOYMENT_TARGET:-12.0}" \
    -I "$(dirname "$HEADER_FILE")" \
    "$TEMP_DIR/uniffi_contract_check.c" "$LIBRARY_FILE" "$DAV1D_LIBRARY_FILE" \
    -Wl,-rpath,"$(dirname "$LIBRARY_FILE")" \
    -o "$TEMP_DIR/uniffi_contract_check"

if ! "$TEMP_DIR/uniffi_contract_check"; then
  echo "error: generated UniFFI contract/checksums do not match Rust artifact" >&2
  exit 1
fi

echo "Validated UniFFI cancellation handling and Rust artifact contract/checksums."
