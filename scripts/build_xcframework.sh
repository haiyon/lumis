#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
CORE_MANIFEST="$PROJECT_ROOT/image/Cargo.toml"
TARGET_DIR="$PROJECT_ROOT/target"

PACKAGE_DIR="${LUMIS_SWIFT_PACKAGE_DIR:-$PROJECT_ROOT/dist/LumisImage}"

RUST_TARGETS=(
  "aarch64-apple-darwin"
  "x86_64-apple-darwin"
)
INCLUDE_IOS=0
SANITIZE_ONLY=0
REUSE_CACHE=0
DAV1D_INSTALL_ROOT=""
IPHONEOS_DEPLOYMENT_TARGET="16.0"
MIN_IOS_FLAG="-miphoneos-version-min=${IPHONEOS_DEPLOYMENT_TARGET}"
MIN_IOS_SIM_FLAG="-mios-simulator-version-min=${IPHONEOS_DEPLOYMENT_TARGET}"
DAV1D_REPO="https://code.videolan.org/videolan/dav1d.git"
DAV1D_VERSION="1.5.5"
# Annotated tag 1.5.5 resolves to this immutable release commit.
DAV1D_COMMIT="6c7bee685677fd997a431302be4fea8ea4017606"
DAV1D_CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/lumis/dav1d.git"
DAV1D_CACHE_BRANCH="lumis-pinned-${DAV1D_VERSION}"

usage() {
  cat <<'EOF'
Usage: scripts/build_xcframework.sh [options]

Builds LumisImageFFI.xcframework and Dav1dFFI.xcframework and publishes validated
Swift UniFFI bindings into the target Swift package directory.

Options:
  --package-dir <path>           Destination Swift package directory
                                 (default: $LUMIS_SWIFT_PACKAGE_DIR or dist/LumisImage)
  --include-ios                  Include aarch64-apple-ios and aarch64-apple-ios-sim slices
  --dav1d-install-root <path>    Preserve per-target static dav1d installs under <path>
  --reuse-cache                  Reuse existing Cargo target artifacts and matching dav1d installs
  --sanitize-generated-bindings  Sanitize existing generated bindings in --package-dir and exit
  -h, --help                     Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --package-dir)
      PACKAGE_DIR="${2:-}"
      shift 2
      ;;
    --include-ios)
      INCLUDE_IOS=1
      RUST_TARGETS+=("aarch64-apple-ios" "aarch64-apple-ios-sim")
      shift
      ;;
    --dav1d-install-root)
      DAV1D_INSTALL_ROOT="${2:-}"
      shift 2
      ;;
    --reuse-cache)
      REUSE_CACHE=1
      shift
      ;;
    --sanitize-generated-bindings)
      SANITIZE_ONLY=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown option $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

GENERATED_SWIFT_DIR="$PACKAGE_DIR/Sources/LumisImage"
FFI_INCLUDE_DIR="$PACKAGE_DIR/Sources/LumisImageFFI/include"
ARTIFACTS_DIR="$PACKAGE_DIR/Artifacts"
XCFRAMEWORK_PATH="$ARTIFACTS_DIR/LumisImageFFI.xcframework"
DAV1D_XCFRAMEWORK_PATH="$ARTIFACTS_DIR/Dav1dFFI.xcframework"

export MACOSX_DEPLOYMENT_TARGET=12.0
MIN_MACOS_FLAG="-mmacosx-version-min=${MACOSX_DEPLOYMENT_TARGET}"
export PATH="/opt/homebrew/bin:${HOME}/.cargo/bin:${PATH}"
export PKG_CONFIG_ALLOW_CROSS=1
export SYSTEM_DEPS_DAV1D_BUILD_INTERNAL=never

TEMP_GEN="$(mktemp -d)"
TEMP_HEADERS="$(mktemp -d)"
TEMP_DAV1D_HEADERS="$(mktemp -d)"
TEMP_LIB="$(mktemp -d)"
TEMP_DAV1D_LIB="$(mktemp -d)"
TEMP_DAV1D_SOURCE="$(mktemp -d)"
if [[ -n "$DAV1D_INSTALL_ROOT" ]]; then
  mkdir -p "$DAV1D_INSTALL_ROOT"
  DAV1D_WORK_ROOT="$(cd "$DAV1D_INSTALL_ROOT" && pwd)"
  TEMP_DAV1D_ROOT=""
else
  TEMP_DAV1D_ROOT="$(mktemp -d)"
  DAV1D_WORK_ROOT="$TEMP_DAV1D_ROOT"
fi
ACTIVE_PUBLISH_TX=""
PUBLISH_TX_PAIRS=""

rollback_active_publish_tx() {
  if [[ -n "${PUBLISH_TX_PAIRS:-}" ]]; then
    local lines=()
    while IFS= read -r entry; do
      [[ -n "$entry" ]] && lines+=("$entry")
    done <<< "$PUBLISH_TX_PAIRS"
    local idx=$(( ${#lines[@]} - 1 ))
    while [[ $idx -ge 0 ]]; do
      local src dst bak
      IFS='|' read -r src dst bak <<< "${lines[$idx]}"
      if [[ -e "$bak" ]]; then
        rm -rf "$dst"
        mv "$bak" "$dst" || true
      elif [[ ! -e "$src" && -e "$dst" ]]; then
        rm -rf "$dst"
      fi
      idx=$(( idx - 1 ))
    done
    PUBLISH_TX_PAIRS=""
  fi
  if [[ -n "${ACTIVE_PUBLISH_TX:-}" && -d "$ACTIVE_PUBLISH_TX" ]]; then
    rm -rf "$ACTIVE_PUBLISH_TX" || true
  fi
  ACTIVE_PUBLISH_TX=""
}

cleanup_on_exit() {
  local exit_status=$?
  trap - EXIT INT TERM
  if [[ -n "${ACTIVE_PUBLISH_TX:-}" || -n "${PUBLISH_TX_PAIRS:-}" ]]; then
    rollback_active_publish_tx || true
  fi
  rm -rf "$TEMP_GEN" "$TEMP_HEADERS" "$TEMP_DAV1D_HEADERS" "$TEMP_LIB" "$TEMP_DAV1D_LIB" "$TEMP_DAV1D_SOURCE"
  if [[ -n "${TEMP_DAV1D_ROOT:-}" ]]; then
    rm -rf "$TEMP_DAV1D_ROOT"
  fi
  exit "$exit_status"
}

trap cleanup_on_exit EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

mkdir -p "$GENERATED_SWIFT_DIR" "$FFI_INCLUDE_DIR" "$ARTIFACTS_DIR"

clang_target_for_rust_target() {
  case "$1" in
    aarch64-apple-darwin)
      echo "arm64-apple-macos${MACOSX_DEPLOYMENT_TARGET}"
      ;;
    x86_64-apple-darwin)
      echo "x86_64-apple-macos${MACOSX_DEPLOYMENT_TARGET}"
      ;;
    aarch64-apple-ios)
      echo "arm64-apple-ios${IPHONEOS_DEPLOYMENT_TARGET}"
      ;;
    aarch64-apple-ios-sim)
      echo "arm64-apple-ios${IPHONEOS_DEPLOYMENT_TARGET}-simulator"
      ;;
    *)
      echo "error: unsupported Rust target $1" >&2
      exit 1
      ;;
  esac
}

min_version_flag_for_rust_target() {
  case "$1" in
    aarch64-apple-darwin|x86_64-apple-darwin)
      echo "${MIN_MACOS_FLAG}"
      ;;
    aarch64-apple-ios)
      echo "${MIN_IOS_FLAG}"
      ;;
    aarch64-apple-ios-sim)
      echo "${MIN_IOS_SIM_FLAG}"
      ;;
  esac
}

sdk_path_for_rust_target() {
  case "$1" in
    aarch64-apple-darwin|x86_64-apple-darwin)
      xcrun --sdk macosx --show-sdk-path
      ;;
    aarch64-apple-ios)
      xcrun --sdk iphoneos --show-sdk-path
      ;;
    aarch64-apple-ios-sim)
      xcrun --sdk iphonesimulator --show-sdk-path
      ;;
  esac
}

dav1d_install_dir_for_target() {
  echo "$DAV1D_WORK_ROOT/$1/release"
}

dav1d_pkgconfig_dir_for_target() {
  echo "$(dav1d_install_dir_for_target "$1")/lib/pkgconfig"
}

write_dav1d_cross_file() {
  local rust_target="$1"
  local output_path="$2"
  local clang_target min_flag sdk_path cpu_family cpu
  clang_target="$(clang_target_for_rust_target "$rust_target")"
  min_flag="$(min_version_flag_for_rust_target "$rust_target")"
  sdk_path="$(sdk_path_for_rust_target "$rust_target")"

  case "$rust_target" in
    x86_64-apple-darwin)
      cpu_family="x86_64"
      cpu="x86_64"
      ;;
    aarch64-apple-darwin|aarch64-apple-ios|aarch64-apple-ios-sim)
      cpu_family="aarch64"
      cpu="aarch64"
      ;;
    *)
      echo "error: unsupported cross target $rust_target" >&2
      exit 1
      ;;
  esac

  cat >"$output_path" <<EOF
[binaries]
c = ['clang', '-target', '${clang_target}', '-isysroot', '${sdk_path}']
cpp = ['clang++', '-target', '${clang_target}', '-isysroot', '${sdk_path}']
objc = ['clang', '-target', '${clang_target}', '-isysroot', '${sdk_path}']
ar = 'ar'
strip = 'strip'
pkg-config = 'pkg-config'
nasm = 'nasm'

[built-in options]
c_args = ['${min_flag}']
cpp_args = ['${min_flag}']
c_link_args = ['${min_flag}']
cpp_link_args = ['${min_flag}']

[host_machine]
system = 'darwin'
cpu_family = '${cpu_family}'
cpu = '${cpu}'
endian = 'little'
EOF
}

run_with_target_env() {
  local rust_target="$1"
  shift
  local clang_target
  local min_flag
  local sdk_path
  local dav1d_pkgconfig_dir
  local deployment_env=()
  clang_target="$(clang_target_for_rust_target "$rust_target")"
  min_flag="$(min_version_flag_for_rust_target "$rust_target")"
  sdk_path="$(sdk_path_for_rust_target "$rust_target")"
  dav1d_pkgconfig_dir="$(dav1d_pkgconfig_dir_for_target "$rust_target")"

  case "$rust_target" in
    aarch64-apple-ios|aarch64-apple-ios-sim)
      deployment_env=(
        "MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET}"
        "IPHONEOS_DEPLOYMENT_TARGET=${IPHONEOS_DEPLOYMENT_TARGET}"
      )
      ;;
    *)
      deployment_env=(
        "-u" "IPHONEOS_DEPLOYMENT_TARGET"
        "MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET}"
      )
      ;;
  esac

  env \
    "${deployment_env[@]}" \
    CC="clang -target ${clang_target} -isysroot ${sdk_path}" \
    CXX="clang++ -target ${clang_target} -isysroot ${sdk_path}" \
    CPPFLAGS="${min_flag}" \
    CFLAGS="-target ${clang_target} -isysroot ${sdk_path} ${min_flag}" \
    CXXFLAGS="-target ${clang_target} -isysroot ${sdk_path} ${min_flag}" \
    LDFLAGS="-target ${clang_target} -isysroot ${sdk_path} ${min_flag}" \
    PKG_CONFIG_PATH="${dav1d_pkgconfig_dir}" \
    "$@"
}

prepare_dav1d_source() {
  mkdir -p "$(dirname "$DAV1D_CACHE_DIR")"
  if [[ ! -d "$DAV1D_CACHE_DIR" ]]; then
    echo "Creating dav1d source cache at $DAV1D_CACHE_DIR..."
    git init --bare "$DAV1D_CACHE_DIR"
    git -C "$DAV1D_CACHE_DIR" remote add origin "$DAV1D_REPO"
  fi

  if [[ ! -f "$DAV1D_CACHE_DIR/HEAD" ]]; then
    echo "error: dav1d cache is not a Git repository: $DAV1D_CACHE_DIR" >&2
    exit 1
  fi

  if ! git -C "$DAV1D_CACHE_DIR" cat-file -e "${DAV1D_COMMIT}^{commit}" 2>/dev/null; then
    echo "Fetching pinned dav1d ${DAV1D_VERSION} commit ${DAV1D_COMMIT}..."
    git -C "$DAV1D_CACHE_DIR" fetch --depth 1 origin "$DAV1D_COMMIT"
    if [[ "$(git -C "$DAV1D_CACHE_DIR" rev-parse FETCH_HEAD)" != "$DAV1D_COMMIT" ]]; then
      echo "error: fetched dav1d commit does not match the pinned release commit" >&2
      exit 1
    fi
  else
    echo "Using cached pinned dav1d ${DAV1D_VERSION} commit ${DAV1D_COMMIT}."
  fi

  git -C "$DAV1D_CACHE_DIR" update-ref "refs/heads/${DAV1D_CACHE_BRANCH}" "$DAV1D_COMMIT"
  git clone \
    --no-checkout \
    --single-branch \
    --branch "$DAV1D_CACHE_BRANCH" \
    "$DAV1D_CACHE_DIR" \
    "$TEMP_DAV1D_SOURCE"
  git -C "$TEMP_DAV1D_SOURCE" checkout --detach "$DAV1D_COMMIT"
  if [[ "$(git -C "$TEMP_DAV1D_SOURCE" rev-parse HEAD)" != "$DAV1D_COMMIT" ]]; then
    echo "error: checked out dav1d commit does not match the pinned release commit" >&2
    exit 1
  fi
  echo "dav1d provenance: version=${DAV1D_VERSION} commit=$(git -C "$TEMP_DAV1D_SOURCE" rev-parse HEAD)"
}

build_dav1d_target() {
  local rust_target="$1"
  local host_target clang_target min_flag sdk_path
  local target_root build_dir install_dir cross_file
  local dav1d_asm_option="-Denable_asm=true"
  host_target="$(rust_target_for_host)"
  clang_target="$(clang_target_for_rust_target "$rust_target")"
  min_flag="$(min_version_flag_for_rust_target "$rust_target")"
  sdk_path="$(sdk_path_for_rust_target "$rust_target")"
  target_root="$DAV1D_WORK_ROOT/$rust_target"
  build_dir="$target_root/build"
  install_dir="$target_root/release"

  if [[ "$REUSE_CACHE" -eq 1 \
    && -f "$install_dir/lib/libdav1d.a" \
    && -f "$install_dir/lib/pkgconfig/dav1d.pc" \
    && -f "$install_dir/.dav1d-commit" \
    && "$(cat "$install_dir/.dav1d-commit")" == "$DAV1D_COMMIT" ]]; then
    echo "Reusing cached dav1d ${DAV1D_VERSION} for ${rust_target}."
    return 0
  fi

  rm -rf "$target_root"
  mkdir -p "$target_root"

  echo "Building dav1d for ${rust_target}..."
  if [[ "$rust_target" != "$host_target" ]]; then
    if [[ "$rust_target" == "x86_64-apple-darwin" ]]; then
      dav1d_asm_option="-Denable_asm=false"
    fi
    cross_file="$target_root/meson-cross.ini"
    write_dav1d_cross_file "$rust_target" "$cross_file"

    meson setup \
      --cross-file "$cross_file" \
      --buildtype release \
      "$dav1d_asm_option" \
      -Ddefault_library=static \
      -Denable_tools=false \
      -Denable_examples=false \
      -Denable_tests=false \
      --prefix "$install_dir" \
      "$build_dir" \
      "$TEMP_DAV1D_SOURCE"
  else
    env \
      CC="clang -target ${clang_target} -isysroot ${sdk_path}" \
      CXX="clang++ -target ${clang_target} -isysroot ${sdk_path}" \
      CPPFLAGS="${min_flag}" \
      CFLAGS="-target ${clang_target} -isysroot ${sdk_path} ${min_flag}" \
      CXXFLAGS="-target ${clang_target} -isysroot ${sdk_path} ${min_flag}" \
      LDFLAGS="-target ${clang_target} -isysroot ${sdk_path} ${min_flag}" \
      meson setup \
        --buildtype release \
        "$dav1d_asm_option" \
        -Ddefault_library=static \
        -Denable_tools=false \
        -Denable_examples=false \
        -Denable_tests=false \
        --prefix "$install_dir" \
        "$build_dir" \
        "$TEMP_DAV1D_SOURCE"
  fi

  ninja -C "$build_dir"
  meson install -C "$build_dir"

  if [[ ! -f "$install_dir/lib/libdav1d.a" ]]; then
    echo "error: failed to install libdav1d.a for ${rust_target}" >&2
    exit 1
  fi
  printf '%s\n' "$DAV1D_COMMIT" > "$install_dir/.dav1d-commit"
}

build_rust_target() {
  local rust_target="$1"
  echo "Building lumis_image for ${rust_target}..."
  run_with_target_env "$rust_target" \
    cargo build --locked --manifest-path "$CORE_MANIFEST" --release --target "$rust_target" --lib
}

generate_swift_bindings() {
  local host_target
  host_target="$(rust_target_for_host)"
  echo "Generating Swift bindings on ${host_target}..."
  (
    cd "$PROJECT_ROOT/image"
    run_with_target_env "$host_target" \
      cargo run --locked --manifest-path "$CORE_MANIFEST" \
        --target "$host_target" \
        --features cli \
        --bin uniffi-bindgen generate \
        --library "$TARGET_DIR/${host_target}/release/liblumis_image.dylib" \
        --language swift \
        --out-dir "$TEMP_GEN"
  )
}

sanitize_generated_uniffi_output() {
  local path="$1"

  python3 - "$path" <<'PY'
from pathlib import Path
import re
import sys

path = Path(sys.argv[1])
lines = path.read_text().splitlines(True)

if len(lines) >= 2 and lines[0].startswith("// This file was autogenerated") and lines[1].startswith("//"):
    lines[0:2] = ["// This file is generated by UniFFI. Do not edit directly.\n"]

for index, line in enumerate(lines):
    if line.startswith("// Depending on the consumer's build setup"):
        end = index
        while end < len(lines) and lines[end].startswith("//"):
            end += 1
        lines[index:end] = [
            "// Depending on the consumer's build setup, the low-level FFI code\n",
            "// may be provided by a separate module or compiled into this module.\n",
        ]
        break

for index, line in enumerate(lines):
    if line.startswith("// Helper classes/extensions that don't change."):
        end = index
        while end < len(lines) and lines[end].startswith("//"):
            end += 1
        lines[index:end] = ["// Shared helper types and extensions.\n"]
        break

contents = "".join(lines)
contents, import_count = re.subn(
    r"(?:#if canImport\(LumisImageFFI\)\n)*import LumisImageFFI\n#endif",
    "#if canImport(LumisImageFFI)\nimport LumisImageFFI\n#endif",
    contents,
    count=1,
)
if path.suffix == ".swift" and import_count != 1:
    raise SystemExit(f"error: UniFFI FFI import block not found in {path}")
lines = contents.splitlines(True)

for index in range(len(lines) - 1):
    if lines[index].strip() == "case CALL_CANCELLED:" and "fatalError(\"Cancellation not supported yet\")" in lines[index + 1]:
        indentation = lines[index + 1][:len(lines[index + 1]) - len(lines[index + 1].lstrip())]
        lines[index + 1] = f"{indentation}throw CancellationError()\n"
        break
else:
    if path.suffix == ".swift" and not any(
        lines[index].strip() == "case CALL_CANCELLED:"
        and "throw CancellationError()" in lines[index + 1]
        for index in range(len(lines) - 1)
    ):
        raise SystemExit(f"error: UniFFI cancellation branch not found in {path}")

text = "".join(line.rstrip() + "\n" for line in lines).rstrip("\n") + "\n"
path.write_text(text)
PY
}

validate_generated_bindings() {
  "$SCRIPT_DIR/validate_uniffi_bindings.sh" \
    --swift "$TEMP_GEN/LumisImage.swift" \
    --header "$TEMP_GEN/LumisImageFFI.h" \
    --library "$TARGET_DIR/$(rust_target_for_host)/release/liblumis_image.dylib" \
    --dav1d-library "$(dav1d_install_dir_for_target "$(rust_target_for_host)")/lib/libdav1d.a"
}

rust_target_for_host() {
  case "$(uname -m)" in
    arm64) echo "aarch64-apple-darwin" ;;
    x86_64) echo "x86_64-apple-darwin" ;;
    *)
      echo "error: unsupported host architecture $(uname -m)" >&2
      exit 1
      ;;
  esac
}

if [[ "$SANITIZE_ONLY" -eq 1 ]]; then
  sanitize_generated_uniffi_output "$GENERATED_SWIFT_DIR/LumisImage.swift"
  sanitize_generated_uniffi_output "$GENERATED_SWIFT_DIR/LumisImageFFI.h"
  exit 0
fi

if [[ "$REUSE_CACHE" -eq 0 ]]; then
  echo "Cleaning stale target artifacts..."
  for rust_target in "${RUST_TARGETS[@]}"; do
    cargo clean --manifest-path "$CORE_MANIFEST" --target "$rust_target"
  done
fi

NEED_DAV1D_SOURCE=0
for rust_target in "${RUST_TARGETS[@]}"; do
  install_dir="$(dav1d_install_dir_for_target "$rust_target")"
  if [[ "$REUSE_CACHE" -eq 0 \
    || ! -f "$install_dir/lib/libdav1d.a" \
    || ! -f "$install_dir/lib/pkgconfig/dav1d.pc" \
    || ! -f "$install_dir/.dav1d-commit" \
    || "$(cat "$install_dir/.dav1d-commit")" != "$DAV1D_COMMIT" ]]; then
    NEED_DAV1D_SOURCE=1
    break
  fi
done

if [[ "$NEED_DAV1D_SOURCE" -eq 1 ]]; then
  prepare_dav1d_source
fi

for rust_target in "${RUST_TARGETS[@]}"; do
  build_dav1d_target "$rust_target"
done

for rust_target in "${RUST_TARGETS[@]}"; do
  build_rust_target "$rust_target"
done

generate_swift_bindings

sanitize_generated_uniffi_output "$TEMP_GEN/LumisImage.swift"
sanitize_generated_uniffi_output "$TEMP_GEN/LumisImageFFI.h"
validate_generated_bindings

cp "$TEMP_GEN/LumisImageFFI.h" "$TEMP_HEADERS/LumisImageFFI.h"
cp "$TEMP_GEN/LumisImageFFI.modulemap" "$TEMP_HEADERS/module.modulemap"

STAGED_XCFRAMEWORK="$TEMP_GEN/LumisImageFFI.xcframework"
STAGED_DAV1D_XCFRAMEWORK="$TEMP_DAV1D_LIB/Dav1dFFI.xcframework"

echo "Creating XCFramework..."
UNIVERSAL_LUMIS_IMAGE_LIB="$TEMP_LIB/liblumis_image.a"
lipo -create \
  "$TARGET_DIR/aarch64-apple-darwin/release/liblumis_image.a" \
  "$TARGET_DIR/x86_64-apple-darwin/release/liblumis_image.a" \
  -output "$UNIVERSAL_LUMIS_IMAGE_LIB"

if [[ "$INCLUDE_IOS" -eq 1 ]]; then
  xcodebuild -create-xcframework \
    -library "$UNIVERSAL_LUMIS_IMAGE_LIB" -headers "$TEMP_HEADERS" \
    -library "$TARGET_DIR/aarch64-apple-ios/release/liblumis_image.a" -headers "$TEMP_HEADERS" \
    -library "$TARGET_DIR/aarch64-apple-ios-sim/release/liblumis_image.a" -headers "$TEMP_HEADERS" \
    -output "$STAGED_XCFRAMEWORK"
else
  xcodebuild -create-xcframework \
    -library "$UNIVERSAL_LUMIS_IMAGE_LIB" -headers "$TEMP_HEADERS" \
    -output "$STAGED_XCFRAMEWORK"
fi

echo "Packaging dav1d dependency..."
mkdir -p "$TEMP_DAV1D_HEADERS"

UNIVERSAL_DAV1D_LIB="$TEMP_DAV1D_LIB/libdav1d.a"
lipo -create \
  "$(dav1d_install_dir_for_target "aarch64-apple-darwin")/lib/libdav1d.a" \
  "$(dav1d_install_dir_for_target "x86_64-apple-darwin")/lib/libdav1d.a" \
  -output "$UNIVERSAL_DAV1D_LIB"

if [[ "$INCLUDE_IOS" -eq 1 ]]; then
  xcodebuild -create-xcframework \
    -library "$UNIVERSAL_DAV1D_LIB" -headers "$TEMP_DAV1D_HEADERS" \
    -library "$(dav1d_install_dir_for_target "aarch64-apple-ios")/lib/libdav1d.a" -headers "$TEMP_DAV1D_HEADERS" \
    -library "$(dav1d_install_dir_for_target "aarch64-apple-ios-sim")/lib/libdav1d.a" -headers "$TEMP_DAV1D_HEADERS" \
    -output "$STAGED_DAV1D_XCFRAMEWORK"
else
  xcodebuild -create-xcframework \
    -library "$UNIVERSAL_DAV1D_LIB" -headers "$TEMP_DAV1D_HEADERS" \
    -output "$STAGED_DAV1D_XCFRAMEWORK"
fi

publish_generation_transactionally() {
  ACTIVE_PUBLISH_TX="$(mktemp -d "${PACKAGE_DIR}/.publish-tx.XXXXXX")"
  PUBLISH_TX_PAIRS=""
  local stage="$ACTIVE_PUBLISH_TX/stage"
  local backup="$ACTIVE_PUBLISH_TX/backup"
  mkdir -p "$stage" "$backup"

  install -m 0644 "$TEMP_GEN/LumisImage.swift" "$stage/LumisImage.swift"
  install -m 0644 "$TEMP_GEN/LumisImageFFI.h" "$stage/LumisImageFFI.h"
  install -m 0644 "$TEMP_GEN/LumisImageFFI.h" "$stage/ffi_LumisImageFFI.h"
  install -m 0644 "$TEMP_GEN/LumisImageFFI.modulemap" "$stage/LumisImageFFI.modulemap"
  install -m 0644 "$TEMP_GEN/LumisImageFFI.modulemap" "$stage/module.modulemap"
  cp -R "$STAGED_XCFRAMEWORK" "$stage/LumisImageFFI.xcframework"
  cp -R "$STAGED_DAV1D_XCFRAMEWORK" "$stage/Dav1dFFI.xcframework"

  local pairs=(
    "$stage/LumisImage.swift|$GENERATED_SWIFT_DIR/LumisImage.swift|$backup/0"
    "$stage/LumisImageFFI.h|$GENERATED_SWIFT_DIR/LumisImageFFI.h|$backup/1"
    "$stage/ffi_LumisImageFFI.h|$FFI_INCLUDE_DIR/LumisImageFFI.h|$backup/2"
    "$stage/LumisImageFFI.modulemap|$GENERATED_SWIFT_DIR/LumisImageFFI.modulemap|$backup/3"
    "$stage/module.modulemap|$FFI_INCLUDE_DIR/module.modulemap|$backup/4"
    "$stage/LumisImageFFI.xcframework|$XCFRAMEWORK_PATH|$backup/5"
    "$stage/Dav1dFFI.xcframework|$DAV1D_XCFRAMEWORK_PATH|$backup/6"
  )

  local pair src dst bak
  for pair in "${pairs[@]}"; do
    PUBLISH_TX_PAIRS="${PUBLISH_TX_PAIRS}${pair}"$'\n'
  done

  for pair in "${pairs[@]}"; do
    IFS='|' read -r src dst bak <<< "$pair"
    if [[ -e "$dst" ]]; then
      mv "$dst" "$bak"
    fi
    mv "$src" "$dst"
  done

  local finished_tx="$ACTIVE_PUBLISH_TX"
  PUBLISH_TX_PAIRS=""
  ACTIVE_PUBLISH_TX=""
  rm -rf "$finished_tx"
}

echo "Publishing validated bindings and XCFrameworks..."
publish_generation_transactionally

echo "Success! LumisImage package updated at $PACKAGE_DIR."
