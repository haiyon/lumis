#!/usr/bin/env bash
# Builds, packages, verifies, and optionally publishes `lumis` CLI release archives.

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LUMIS_MANIFEST="${ROOT_DIR}/Cargo.toml"
OUT_DIR="${ROOT_DIR}/dist/cli"
HOST_OS="$(uname -s)"
HOST_ARCH="$(uname -m)"
ARCH_MODE=""
TARGET_TRIPLE=""
VERSION_OVERRIDE=""
RELEASE_TAG=""
RELEASE_REPO="${LUMIS_RELEASE_REPO:-haiyon/lumis}"
DOWNLOAD_BASE_URL="${LUMIS_DOWNLOAD_BASE_URL:-}"
R2_BUCKET="${LUMIS_R2_BUCKET:-${R2_BUCKET:-}}"
R2_PREFIX="${LUMIS_R2_PREFIX:-${R2_CLI_PREFIX:-lumis}}"
R2_ENDPOINT="${LUMIS_R2_ENDPOINT:-}"
R2_ACCOUNT_ID="${R2_ACCOUNT_ID:-${CLOUDFLARE_ACCOUNT_ID:-}}"
SIGN_IDENTITY="${DEVELOPER_ID_APPLICATION:-}"
SKIP_TESTS=0
UPLOAD_R2=0
UPLOAD_RELEASE=0
FORCE_UPLOAD="${LUMIS_FORCE_UPLOAD:-0}"
DRY_RUN=0

R2_UPLOADED_COUNT=0
R2_SKIPPED_COUNT=0
GH_UPLOADED_COUNT=0
GH_SKIPPED_COUNT=0

usage() {
  cat <<'EOF'
Usage: scripts/release_cli.sh [options]

Options:
  --version <semver>       Override CLI version (default: read from Cargo.toml)
  --tag <tag>              Release tag (default: v<version>)
  --base-url <url>         Optional public download base URL for latest.json (default: $LUMIS_DOWNLOAD_BASE_URL)
  --r2-bucket <name>       Cloudflare R2 bucket name (default: $LUMIS_R2_BUCKET or $R2_BUCKET)
  --r2-prefix <prefix>     Cloudflare R2 key prefix (default: lumis)
  --repo <owner/repo>      GitHub fallback release repository (default: $LUMIS_RELEASE_REPO or haiyon/lumis)
  --arch <mode>            macOS: arm64 | x86_64 | universal | all (default: all)
                           Linux: host | x86_64 | arm64 (default: host)
  --target <triple>        Explicit Rust target triple (overrides --arch)
  --out-dir <path>         Output directory for release archives (default: dist/cli)
  --sign-identity <id>     Optional macOS codesign identity (default: $DEVELOPER_ID_APPLICATION)
  --skip-tests             Skip cargo clippy & cargo test pre-flight
  --upload-r2              Upload packaged archives, checksums & latest.json to Cloudflare R2 (primary)
  --upload                 Upload packaged archives & checksums via `gh release` (GitHub fallback)
  --force-upload           Bypass remote unchanged checks and upload all objects (env: LUMIS_FORCE_UPLOAD=1)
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

compute_sha256() {
  local target_file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "${target_file}" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "${target_file}" | awk '{print $1}'
  else
    echo "Error: Neither sha256sum nor shasum is available" >&2
    exit 1
  fi
}

compute_md5() {
  local target_file="$1"
  if command -v md5 >/dev/null 2>&1; then
    md5 -q "${target_file}"
  elif command -v md5sum >/dev/null 2>&1; then
    md5sum "${target_file}" | awk '{print $1}'
  else
    echo ""
  fi
}

write_sha256_file() {
  local dir="$1"
  local filename="$2"
  local output_name="$3"
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "${dir}" && sha256sum "${filename}" > "${output_name}")
  else
    (cd "${dir}" && shasum -a 256 "${filename}" > "${output_name}")
  fi
}

file_size_bytes() {
  if [[ "${HOST_OS}" == "Darwin" ]]; then
    stat -f%z "$1"
  else
    stat -c%s "$1"
  fi
}

verify_sha256_file() {
  local artifact="$1"
  local sha_file="$2"
  local expected actual
  expected="$(awk '{print $1}' "${sha_file}")"
  actual="$(compute_sha256 "${artifact}")"
  if [[ -z "${expected}" || "${expected}" != "${actual}" ]]; then
    echo "Error: SHA-256 mismatch for $(basename "${artifact}")" >&2
    exit 1
  fi
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION_OVERRIDE="$2"; shift 2 ;;
    --tag) RELEASE_TAG="$2"; shift 2 ;;
    --base-url) DOWNLOAD_BASE_URL="$2"; shift 2 ;;
    --r2-bucket) R2_BUCKET="$2"; shift 2 ;;
    --r2-prefix) R2_PREFIX="$2"; shift 2 ;;
    --repo) RELEASE_REPO="$2"; shift 2 ;;
    --arch) ARCH_MODE="$2"; shift 2 ;;
    --target) TARGET_TRIPLE="$2"; shift 2 ;;
    --out-dir) OUT_DIR="$2"; shift 2 ;;
    --sign-identity) SIGN_IDENTITY="$2"; shift 2 ;;
    --skip-tests) SKIP_TESTS=1; shift ;;
    --upload-r2) UPLOAD_R2=1; shift ;;
    --upload) UPLOAD_RELEASE=1; shift ;;
    --force-upload) FORCE_UPLOAD=1; shift ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Error: Unknown option: $1" >&2; usage; exit 1 ;;
  esac
done

DOWNLOAD_BASE_URL="${DOWNLOAD_BASE_URL%/}"
R2_PREFIX="${R2_PREFIX#/}"
R2_PREFIX="${R2_PREFIX%/}"

if [[ "${HOST_OS}" == "Darwin" ]]; then
  export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
  export PATH="/opt/homebrew/bin:${HOME}/.cargo/bin:${PATH}"
  ARCH_MODE="${ARCH_MODE:-all}"
else
  export PATH="${HOME}/.cargo/bin:${PATH}"
  ARCH_MODE="${ARCH_MODE:-host}"
fi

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

echo "==> Packaging lumis CLI v${CLI_VERSION} (os=${HOST_OS}, arch=${ARCH_MODE}, tag=${RELEASE_TAG})"

if [[ "${SKIP_TESTS}" -eq 0 ]]; then
  echo "==> Running Rust clippy and unit tests"
  run_cmd cargo clippy --manifest-path "${LUMIS_MANIFEST}" --workspace --all-targets -- -D warnings
  run_cmd cargo test --manifest-path "${LUMIS_MANIFEST}" --workspace --locked
fi

build_target() {
  local triple="$1"
  echo "==> Building lumis for ${triple}"
  run_cmd cargo build --release --locked --manifest-path "${LUMIS_MANIFEST}" --package lumis --bin lumis --target "${triple}"
}

sign_binary_if_configured() {
  local bin_path="$1"
  if [[ "${HOST_OS}" == "Darwin" && -n "${SIGN_IDENTITY}" ]]; then
    echo "==> Codesigning $(basename "${bin_path}")"
    run_cmd codesign --force --options runtime --timestamp --sign "${SIGN_IDENTITY}" "${bin_path}"
    run_cmd codesign --verify --strict --verbose=2 "${bin_path}"
  fi
}

package_tarball() {
  local bin_path="$1"
  local platform_label="$2"
  local arch_label="$3"
  local archive_name="lumis-${CLI_VERSION}-${platform_label}-${arch_label}.tar.gz"
  local archive_path="${OUT_DIR}/${archive_name}"
  local sha_path="${archive_path}.sha256"

  echo "==> Archiving ${archive_name}"
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    echo "[dry-run] tar -czf ${archive_path} -C <staging> lumis"
    echo "[dry-run] sha256 ${archive_path} > ${sha_path}"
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
  write_sha256_file "${OUT_DIR}" "${archive_name}" "${archive_name}.sha256"
  verify_sha256_file "${archive_path}" "${sha_path}"
  echo "    $(basename "${archive_path}") ($(file_size_bytes "${archive_path}") bytes)"
  PACKAGED_FILES+=("${archive_path}" "${sha_path}")
  ARCHIVE_NAMES+=("${archive_name}")
}

PACKAGED_FILES=()
ARCHIVE_NAMES=()

if [[ -n "${TARGET_TRIPLE}" ]]; then
  build_target "${TARGET_TRIPLE}"
  case "${TARGET_TRIPLE}" in
    aarch64-apple-darwin)
      package_tarball "${ROOT_DIR}/target/${TARGET_TRIPLE}/release/lumis" darwin arm64
      ;;
    x86_64-apple-darwin)
      package_tarball "${ROOT_DIR}/target/${TARGET_TRIPLE}/release/lumis" darwin x86_64
      ;;
    x86_64-unknown-linux-gnu|x86_64-unknown-linux-musl)
      package_tarball "${ROOT_DIR}/target/${TARGET_TRIPLE}/release/lumis" linux x86_64
      ;;
    aarch64-unknown-linux-gnu|aarch64-unknown-linux-musl)
      package_tarball "${ROOT_DIR}/target/${TARGET_TRIPLE}/release/lumis" linux arm64
      ;;
    *)
      package_tarball "${ROOT_DIR}/target/${TARGET_TRIPLE}/release/lumis" custom "${TARGET_TRIPLE}"
      ;;
  esac
elif [[ "${HOST_OS}" == "Darwin" ]]; then
  case "${ARCH_MODE}" in
    arm64|x86_64|universal|all) ;;
    *) echo "Error: Unsupported macOS --arch '${ARCH_MODE}' (expected arm64, x86_64, universal, or all)" >&2; exit 1 ;;
  esac

  ARM64_BIN="${ROOT_DIR}/target/aarch64-apple-darwin/release/lumis"
  X86_64_BIN="${ROOT_DIR}/target/x86_64-apple-darwin/release/lumis"

  case "${ARCH_MODE}" in
    arm64)
      build_target aarch64-apple-darwin
      package_tarball "${ARM64_BIN}" darwin arm64
      ;;
    x86_64)
      build_target x86_64-apple-darwin
      package_tarball "${X86_64_BIN}" darwin x86_64
      ;;
    universal|all)
      build_target aarch64-apple-darwin
      build_target x86_64-apple-darwin
      if [[ "${ARCH_MODE}" == "all" ]]; then
        package_tarball "${ARM64_BIN}" darwin arm64
        package_tarball "${X86_64_BIN}" darwin x86_64
      fi
      UNIVERSAL_STAGE="$(mktemp -d)"
      UNIVERSAL_BIN="${UNIVERSAL_STAGE}/lumis"
      echo "==> Creating universal Mach-O binary via lipo"
      run_cmd lipo -create "${ARM64_BIN}" "${X86_64_BIN}" -output "${UNIVERSAL_BIN}"
      package_tarball "${UNIVERSAL_BIN}" darwin universal
      rm -rf "${UNIVERSAL_STAGE}"
      ;;
  esac
elif [[ "${HOST_OS}" == "Linux" ]]; then
  if [[ "${ARCH_MODE}" == "host" ]]; then
    case "${HOST_ARCH}" in
      x86_64|amd64) ARCH_MODE="x86_64" ;;
      aarch64|arm64) ARCH_MODE="arm64" ;;
      *) echo "Error: Unsupported Linux host architecture '${HOST_ARCH}'" >&2; exit 1 ;;
    esac
  fi

  case "${ARCH_MODE}" in
    x86_64)
      build_target x86_64-unknown-linux-gnu
      package_tarball "${ROOT_DIR}/target/x86_64-unknown-linux-gnu/release/lumis" linux x86_64
      ;;
    arm64)
      build_target aarch64-unknown-linux-gnu
      package_tarball "${ROOT_DIR}/target/aarch64-unknown-linux-gnu/release/lumis" linux arm64
      ;;
    *)
      echo "Error: Unsupported Linux --arch '${ARCH_MODE}' (expected host, x86_64, or arm64)" >&2
      exit 1
      ;;
  esac
else
  echo "Error: Unsupported host OS '${HOST_OS}'. Pass --target or use GitHub Actions release workflow." >&2
  exit 1
fi

CHECKSUMS_FILE="${OUT_DIR}/lumis-${CLI_VERSION}-checksums.txt"
MANIFEST_FILE="${OUT_DIR}/latest.json"
if [[ "${DRY_RUN}" -eq 0 ]]; then
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "${OUT_DIR}" && sha256sum "${ARCHIVE_NAMES[@]}" > "$(basename "${CHECKSUMS_FILE}")")
  else
    (cd "${OUT_DIR}" && shasum -a 256 "${ARCHIVE_NAMES[@]}" > "$(basename "${CHECKSUMS_FILE}")")
  fi
  PACKAGED_FILES+=("${CHECKSUMS_FILE}")
  echo "==> Wrote combined checksums: ${CHECKSUMS_FILE}"

  python3 - "${MANIFEST_FILE}" "${RELEASE_TAG}" "${CLI_VERSION}" "${DOWNLOAD_BASE_URL}" "${PACKAGED_FILES[@]}" <<'PY'
import datetime
import hashlib
import json
import os
import sys

manifest_path, tag_name, version, base_url = sys.argv[1:5]
files = sys.argv[5:]
base_url = base_url.rstrip("/")

assets = []
for path in files:
    name = os.path.basename(path)
    with open(path, "rb") as fh:
        digest = hashlib.sha256(fh.read()).hexdigest()
    assets.append({
        "name": name,
        "browser_download_url": f"{base_url}/{name}" if base_url else name,
        "size": os.path.getsize(path),
        "sha256": digest,
    })

payload = {
    "tag_name": tag_name,
    "version": version,
    "published_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "assets": assets,
}

with open(manifest_path, "w", encoding="utf-8") as fh:
    json.dump(payload, fh, indent=2)
    fh.write("\n")
PY
  echo "==> Wrote R2 release manifest: ${MANIFEST_FILE}"
else
  echo "[dry-run] write combined checksums to ${CHECKSUMS_FILE}"
  echo "[dry-run] write release manifest to ${MANIFEST_FILE}"
fi

resolve_r2_endpoint() {
  local endpoint="${R2_ENDPOINT}"
  if [[ -z "${endpoint}" && -n "${R2_ACCOUNT_ID}" ]]; then
    endpoint="https://${R2_ACCOUNT_ID}.r2.cloudflarestorage.com"
  fi
  printf '%s
' "${endpoint%/}"
}

r2_aws() {
  local endpoint
  endpoint="$(resolve_r2_endpoint)"
  env \
    AWS_DEFAULT_REGION="${AWS_DEFAULT_REGION:-auto}" \
    AWS_REQUEST_CHECKSUM_CALCULATION="${AWS_REQUEST_CHECKSUM_CALCULATION:-when_required}" \
    AWS_RESPONSE_CHECKSUM_VALIDATION="${AWS_RESPONSE_CHECKSUM_VALIDATION:-when_required}" \
    aws "$@" --endpoint-url "${endpoint}"
}

R2_VERIFY_REASON=""
r2_object_matches() {
  local src_file="$1"
  local key="$2"
  local file_name="$3"
  local expected_ct="$4"
  local expected_cc="$5"
  R2_VERIFY_REASON=""

  if [[ "${FORCE_UPLOAD}" -eq 1 || "${DRY_RUN}" -eq 1 ]]; then
    return 1
  fi

  local endpoint local_size local_md5
  endpoint="$(resolve_r2_endpoint)"
  local_size="$(file_size_bytes "${src_file}")"
  local_md5="$(compute_md5 "${src_file}" | tr '[:upper:]' '[:lower:]')"

  if [[ -n "${endpoint}" && -n "${R2_BUCKET}" ]] && command -v aws >/dev/null 2>&1; then
    local head_json verdict
    if ! head_json="$(r2_aws s3api head-object --bucket "${R2_BUCKET}" --key "${key}" --output json 2>/dev/null)"; then
      R2_VERIFY_REASON="new"
      return 1
    fi
    verdict="$(python3 - "${head_json}" "${local_size}" "${local_md5}" "${expected_cc}" "${expected_ct}" <<'PY'
import json, sys

def norm(v):
    return " ".join((v or "").strip().lower().split())

data = json.loads(sys.argv[1])
local_size = int(sys.argv[2])
local_md5 = sys.argv[3].strip().lower()
exp_cc, exp_ct = norm(sys.argv[4]), norm(sys.argv[5])

remote_size = int(data.get("ContentLength", -1))
etag = str(data.get("ETag", "")).strip().strip('"').lower()
remote_cc, remote_ct = norm(data.get("CacheControl", "")), norm(data.get("ContentType", ""))

if remote_size != local_size or not local_md5 or "-" in etag or etag != local_md5:
    print("content changed")
elif remote_cc != exp_cc or remote_ct != exp_ct:
    print("metadata changed")
else:
    print("match")
PY
)"
    if [[ "${verdict}" == "match" ]]; then
      R2_VERIFY_REASON="unchanged"
      return 0
    fi
    R2_VERIFY_REASON="${verdict:-changed}"
    return 1
  fi

  if [[ -n "${DOWNLOAD_BASE_URL}" && "${local_size}" -le 5242880 ]] && command -v curl >/dev/null 2>&1; then
    local tmp_body
    tmp_body="$(mktemp)"
    if curl -fsSL --max-time 15 -o "${tmp_body}" "${DOWNLOAD_BASE_URL}/${file_name}" 2>/dev/null; then
      local local_sha remote_sha
      local_sha="$(compute_sha256 "${src_file}")"
      remote_sha="$(compute_sha256 "${tmp_body}")"
      rm -f "${tmp_body}"
      if [[ "${local_sha}" == "${remote_sha}" ]]; then
        R2_VERIFY_REASON="unchanged"
        return 0
      fi
      R2_VERIFY_REASON="content changed"
      return 1
    fi
    rm -f "${tmp_body}"
    R2_VERIFY_REASON="new"
    return 1
  fi

  return 1
}

upload_r2_object() {
  local src_file="$1"
  local key="$2"
  local content_type="$3"
  local cache_control="$4"
  local file_name
  file_name="$(basename "${src_file}")"

  if [[ -z "${R2_BUCKET}" ]]; then
    echo "Error: Cloudflare R2 bucket not configured. Pass --r2-bucket or set LUMIS_R2_BUCKET / R2_BUCKET." >&2
    exit 1
  fi

  if r2_object_matches "${src_file}" "${key}" "${file_name}" "${content_type}" "${cache_control}"; then
    echo "    [skip]   ${file_name} (${R2_VERIFY_REASON})"
    R2_SKIPPED_COUNT=$((R2_SKIPPED_COUNT + 1))
    return 0
  fi

  local reason_suffix=""
  [[ -n "${R2_VERIFY_REASON}" ]] && reason_suffix=" (${R2_VERIFY_REASON})"
  [[ "${FORCE_UPLOAD}" -eq 1 ]] && reason_suffix=" (forced)"
  echo "    [upload] ${file_name}${reason_suffix}"

  local object_ref="${R2_BUCKET}/${key}"
  if command -v wrangler >/dev/null 2>&1; then
    run_cmd wrangler r2 object put "${object_ref}" \
      --remote \
      --file "${src_file}" \
      --content-type "${content_type}" \
      --cache-control "${cache_control}"
  elif command -v aws >/dev/null 2>&1; then
    local endpoint
    endpoint="$(resolve_r2_endpoint)"
    if [[ -z "${endpoint}" ]]; then
      echo "Error: Set LUMIS_R2_ENDPOINT (or R2_ACCOUNT_ID / CLOUDFLARE_ACCOUNT_ID) when uploading to R2 via aws cli." >&2
      exit 1
    fi
    run_cmd r2_aws s3 cp "${src_file}" "s3://${object_ref}" \
      --content-type "${content_type}" \
      --cache-control "${cache_control}"
  elif [[ "${DRY_RUN}" -eq 1 ]]; then
    run_cmd wrangler r2 object put "${object_ref}" \
      --remote \
      --file "${src_file}" \
      --content-type "${content_type}" \
      --cache-control "${cache_control}"
  else
    echo "Error: No Cloudflare R2 upload tool found (install wrangler or aws cli)." >&2
    exit 1
  fi
  R2_UPLOADED_COUNT=$((R2_UPLOADED_COUNT + 1))
}

if [[ "${UPLOAD_R2}" -eq 1 ]]; then
  echo "==> Publishing ${RELEASE_TAG} to Cloudflare R2 (${R2_BUCKET}/${R2_PREFIX})"
  for file_path in "${PACKAGED_FILES[@]}"; do
    file_name="$(basename "${file_path}")"
    key="${R2_PREFIX:+${R2_PREFIX}/}${file_name}"
    case "${file_name}" in
      *.tar.gz) content_type="application/gzip" ;;
      *.sha256|*.txt) content_type="text/plain; charset=utf-8" ;;
      *) content_type="application/octet-stream" ;;
    esac
    upload_r2_object "${file_path}" "${key}" "${content_type}" "public, max-age=31536000, immutable"
  done
  manifest_key="${R2_PREFIX:+${R2_PREFIX}/}latest.json"
  upload_r2_object "${MANIFEST_FILE}" "${manifest_key}" "application/json; charset=utf-8" "public, max-age=300"
fi

if [[ "${UPLOAD_RELEASE}" -eq 1 ]]; then
  if [[ "${DRY_RUN}" -eq 0 ]] && ! command -v gh >/dev/null 2>&1; then
    echo "Error: GitHub CLI (gh) is required for --upload" >&2
    exit 1
  fi
  echo "==> Publishing ${RELEASE_TAG} to GitHub fallback (${RELEASE_REPO})"
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    run_cmd gh release create "${RELEASE_TAG}" --repo "${RELEASE_REPO}" \
      --title "${RELEASE_TAG}" \
      --notes "Release ${RELEASE_TAG}." \
      "${PACKAGED_FILES[@]}"
  elif existing_assets_json="$(gh release view "${RELEASE_TAG}" --repo "${RELEASE_REPO}" --json assets 2>/dev/null)"; then
    pending_files=()
    if [[ "${FORCE_UPLOAD}" -eq 1 ]]; then
      pending_files=("${PACKAGED_FILES[@]}")
    else
      for candidate in "${PACKAGED_FILES[@]}"; do
        name="$(basename "${candidate}")"
        size="$(file_size_bytes "${candidate}")"
        sha="$(compute_sha256 "${candidate}")"
        status="$(python3 - "${existing_assets_json}" "${name}" "${size}" "${sha}" <<'PY'
import json, sys
assets = json.loads(sys.argv[1]).get("assets", [])
name, size, sha = sys.argv[2], int(sys.argv[3]), sys.argv[4].lower()
for asset in assets:
    if asset.get("name") != name:
        continue
    rsize = int(asset.get("size", -1))
    rdigest = str(asset.get("digest") or "").strip().lower()
    if rdigest:
        print("match" if (rsize == size and rdigest == f"sha256:{sha}") else "changed")
    else:
        print("match" if rsize == size else "changed")
    sys.exit(0)
print("new")
PY
)"
        if [[ "${status}" == "match" ]]; then
          echo "    [skip]   ${name} (unchanged on GitHub)"
          GH_SKIPPED_COUNT=$((GH_SKIPPED_COUNT + 1))
        else
          echo "    [upload] ${name} (${status})"
          pending_files+=("${candidate}")
        fi
      done
    fi
    if [[ "${#pending_files[@]}" -eq 0 ]]; then
      echo "    All GitHub release assets are already up to date."
    else
      run_cmd gh release upload "${RELEASE_TAG}" --repo "${RELEASE_REPO}" --clobber "${pending_files[@]}"
      GH_UPLOADED_COUNT=$((GH_UPLOADED_COUNT + ${#pending_files[@]}))
    fi
  else
    RELEASE_NOTES="Release ${RELEASE_TAG}."
    run_cmd gh release create "${RELEASE_TAG}" --repo "${RELEASE_REPO}" \
      --title "${RELEASE_TAG}" \
      --notes "${RELEASE_NOTES}" \
      "${PACKAGED_FILES[@]}"
    GH_UPLOADED_COUNT=$((GH_UPLOADED_COUNT + ${#PACKAGED_FILES[@]}))
  fi
fi

SUMMARY_PARTS=()
if [[ "${UPLOAD_R2}" -eq 1 ]]; then
  SUMMARY_PARTS+=("R2: ${R2_UPLOADED_COUNT} uploaded, ${R2_SKIPPED_COUNT} skipped")
fi
if [[ "${UPLOAD_RELEASE}" -eq 1 ]]; then
  SUMMARY_PARTS+=("GitHub: ${GH_UPLOADED_COUNT} uploaded, ${GH_SKIPPED_COUNT} skipped")
fi
if [[ "${#SUMMARY_PARTS[@]}" -gt 0 && "${DRY_RUN}" -eq 0 ]]; then
  SUMMARY_TEXT="$(IFS=' | '; printf '%s' "${SUMMARY_PARTS[*]}")"
  echo "==> Done: ${OUT_DIR} (${SUMMARY_TEXT})"
else
  echo "==> Done: ${OUT_DIR}"
fi
