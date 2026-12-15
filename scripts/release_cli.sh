#!/usr/bin/env bash
# Builds, packages, verifies, and optionally publishes official macOS `lumis` CLI release archives.
# Produced artifact names match Gloso's `CLIReleaseAssetMatcher`.

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LUMIS_MANIFEST="${ROOT_DIR}/Cargo.toml"
OUT_DIR="${ROOT_DIR}/dist/cli"
ARCH_MODE="all"
VERSION_OVERRIDE=""
RELEASE_TAG=""
RELEASE_REPO="${LUMIS_RELEASE_REPO:-haiyon/lumis}"
SIGN_IDENTITY="${DEVELOPER_ID_APPLICATION:-}"
SKIP_TESTS=0
UPLOAD_RELEASE=0
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage: scripts/release_cli.sh [options]

Options:
  --version <semver>       Override CLI version (default: read from Cargo.toml)
  --tag <tag>              GitHub release tag (default: v<version>)
  --repo <owner/repo>      GitHub release repository (default: $LUMIS_RELEASE_REPO or haiyon/lumis)
  --arch <mode>            arm64 | x86_64 | universal | all (default: all)
  --out-dir <path>         Output directory for release archives (default: dist/cli)
  --sign-identity <id>     Optional codesign identity (default: $DEVELOPER_ID_APPLICATION)
  --skip-tests             Skip cargo clippy & cargo test pre-flight
  --upload                 Upload packaged archives & checksums via `gh release`
  --dry-run                Print commands without executing them
  -h, --help               Show this help message
EOF
}

run_cmd() {
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    printf '[dry-run]'
    printf ' %q' "$@"
    printf '\n'
    return 0
  fi
  "$@"
}

file_size_bytes() {
  stat -f%z "$1"
}

verify_sha256_file() {
  local artifact="$1"
  local sha_file="$2"
  local expected actual
  expected="$(awk '{print $1}' "${sha_file}")"
  actual="$(shasum -a 256 "${artifact}" | awk '{print $1}')"
  if [[ -z "${expected}" || "${expected}" != "${actual}" ]]; then
    echo "Error: SHA-256 mismatch for $(basename "${artifact}")" >&2
    exit 1
  fi
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION_OVERRIDE="$2"; shift 2 ;;
    --tag) RELEASE_TAG="$2"; shift 2 ;;
    --repo) RELEASE_REPO="$2"; shift 2 ;;
    --arch) ARCH_MODE="$2"; shift 2 ;;
    --out-dir) OUT_DIR="$2"; shift 2 ;;
    --sign-identity) SIGN_IDENTITY="$2"; shift 2 ;;
    --skip-tests) SKIP_TESTS=1; shift ;;
    --upload) UPLOAD_RELEASE=1; shift ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Error: Unknown option: $1" >&2; usage; exit 1 ;;
  esac
done

case "${ARCH_MODE}" in
  arm64|x86_64|universal|all) ;;
  *) echo "Error: Unsupported --arch '${ARCH_MODE}' (expected arm64, x86_64, universal, or all)" >&2; exit 1 ;;
esac

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
export PATH="/opt/homebrew/bin:${HOME}/.cargo/bin:${PATH}"

read_cli_version() {
  local ver
  ver="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' "${ROOT_DIR}/cli/Cargo.toml")"
  if [[ -z "${ver}" ]]; then
    ver="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' "${ROOT_DIR}/Cargo.toml")"
  fi
  printf '%s' "${ver}"
}

CLI_VERSION="${VERSION_OVERRIDE:-$(read_cli_version)}"
if [[ -z "${CLI_VERSION}" ]]; then
  echo "Error: Failed to resolve lumis CLI version from Cargo.toml" >&2
  exit 1
fi
RELEASE_TAG="${RELEASE_TAG:-v${CLI_VERSION}}"

echo "==> Packaging lumis CLI v${CLI_VERSION} (arch=${ARCH_MODE}, tag=${RELEASE_TAG})"

if [[ "${SKIP_TESTS}" -eq 0 ]]; then
  echo "==> Running Rust clippy and unit tests"
  run_cmd cargo clippy --manifest-path "${LUMIS_MANIFEST}" --workspace --all-targets -- -D warnings
  run_cmd cargo test --manifest-path "${LUMIS_MANIFEST}" --workspace --locked
fi

build_target() {
  local target_triple="$1"
  echo "==> Building lumis for ${target_triple}"
  run_cmd cargo build --release --locked --manifest-path "${LUMIS_MANIFEST}" --package lumis --bin lumis --target "${target_triple}"
}

sign_binary_if_configured() {
  local bin_path="$1"
  if [[ -n "${SIGN_IDENTITY}" ]]; then
    echo "==> Codesigning $(basename "${bin_path}")"
    run_cmd codesign --force --options runtime --timestamp --sign "${SIGN_IDENTITY}" "${bin_path}"
    run_cmd codesign --verify --strict --verbose=2 "${bin_path}"
  fi
}

package_binary() {
  local bin_path="$1"
  local arch_label="$2"
  local archive_name="lumis-${CLI_VERSION}-darwin-${arch_label}.tar.gz"
  local archive_path="${OUT_DIR}/${archive_name}"
  local sha_path="${archive_path}.sha256"

  echo "==> Archiving ${archive_name}"
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    echo "[dry-run] tar -czf ${archive_path} -C <staging> lumis"
    echo "[dry-run] shasum -a 256 ${archive_path} > ${sha_path}"
    return 0
  fi

  local stage_dir
  stage_dir="$(mktemp -d)"
  trap 'rm -rf "${stage_dir}"' RETURN

  cp "${bin_path}" "${stage_dir}/lumis"
  chmod 0755 "${stage_dir}/lumis"
  sign_binary_if_configured "${stage_dir}/lumis"

  mkdir -p "${OUT_DIR}"
  tar -czf "${archive_path}" -C "${stage_dir}" lumis
  (cd "${OUT_DIR}" && shasum -a 256 "${archive_name}" > "${archive_name}.sha256")
  verify_sha256_file "${archive_path}" "${sha_path}"
  echo "    $(basename "${archive_path}") ($(file_size_bytes "${archive_path}") bytes)"
  PACKAGED_FILES+=("${archive_path}" "${sha_path}")
}

ARM64_BIN="${ROOT_DIR}/target/aarch64-apple-darwin/release/lumis"
X86_64_BIN="${ROOT_DIR}/target/x86_64-apple-darwin/release/lumis"
PACKAGED_FILES=()

case "${ARCH_MODE}" in
  arm64)
    build_target aarch64-apple-darwin
    package_binary "${ARM64_BIN}" arm64
    ;;
  x86_64)
    build_target x86_64-apple-darwin
    package_binary "${X86_64_BIN}" x86_64
    ;;
  universal|all)
    build_target aarch64-apple-darwin
    build_target x86_64-apple-darwin
    if [[ "${ARCH_MODE}" == "all" ]]; then
      package_binary "${ARM64_BIN}" arm64
      package_binary "${X86_64_BIN}" x86_64
    fi
    UNIVERSAL_STAGE="$(mktemp -d)"
    UNIVERSAL_BIN="${UNIVERSAL_STAGE}/lumis"
    echo "==> Creating universal Mach-O binary via lipo"
    run_cmd lipo -create "${ARM64_BIN}" "${X86_64_BIN}" -output "${UNIVERSAL_BIN}"
    package_binary "${UNIVERSAL_BIN}" universal
    rm -rf "${UNIVERSAL_STAGE}"
    ;;
esac

CHECKSUMS_FILE="${OUT_DIR}/lumis-${CLI_VERSION}-checksums.txt"
if [[ "${DRY_RUN}" -eq 0 ]]; then
  (cd "${OUT_DIR}" && shasum -a 256 lumis-"${CLI_VERSION}"-darwin-*.tar.gz > "$(basename "${CHECKSUMS_FILE}")")
  PACKAGED_FILES+=("${CHECKSUMS_FILE}")
  echo "==> Wrote combined checksums: ${CHECKSUMS_FILE}"
else
  echo "[dry-run] write combined checksums to ${CHECKSUMS_FILE}"
fi

if [[ "${UPLOAD_RELEASE}" -eq 1 ]]; then
  if ! command -v gh >/dev/null 2>&1; then
    echo "Error: GitHub CLI (gh) is required for --upload" >&2
    exit 1
  fi
  echo "==> Publishing ${RELEASE_TAG} to ${RELEASE_REPO}"
  if gh release view "${RELEASE_TAG}" --repo "${RELEASE_REPO}" >/dev/null 2>&1; then
    run_cmd gh release upload "${RELEASE_TAG}" --repo "${RELEASE_REPO}" --clobber "${PACKAGED_FILES[@]}"
  else
    run_cmd gh release create "${RELEASE_TAG}" --repo "${RELEASE_REPO}" \
      --title "lumis v${CLI_VERSION}" \
      --notes "Official macOS release archives for lumis CLI v${CLI_VERSION}." \
      "${PACKAGED_FILES[@]}"
  fi
fi

echo "==> Done: ${OUT_DIR}"
