#!/usr/bin/env bash
# Fetch a prebuilt PDFium (bblanchon/pdfium-binaries) into third_party/pdfium/<platform>/
# for local development. Maintainer-run only; CI/packaging should use the same pinned
# version and hash. Nothing here is executed by the build.
#
# Usage:
#   PDFIUM_SHA256=<hex> crates/sd-docs/scripts/fetch-pdfium.sh [platform]
#   platform: mac-arm64 | mac-x64 | linux-x64 | linux-arm64 | win-x64 | win-arm64
#             (default: detected from uname)
#
# Licence: PDFium is BSD-3-Clause / Apache-2.0 (check LICENSE in the archive; record it in
# THIRD_PARTY_NOTICES when bundling).
set -euo pipefail

# Must match the `pdfium_<N>` feature selected by pdfium-render (Cargo.toml uses
# `pdfium_latest` = pdfium_8125 for pdfium-render 0.9.5).
PDFIUM_VERSION="${PDFIUM_VERSION:-8125}"

# ---------------------------------------------------------------------------------------
# SHA-256 of pdfium-<platform>.tgz for PDFIUM_VERSION. PLACEHOLDER — the maintainer must
# fill this in (per platform) from a trusted source, e.g. after downloading once on a
# trusted machine and comparing with the release's published digests:
#   shasum -a 256 pdfium-mac-arm64.tgz
# The script refuses to install anything while the hash is a placeholder.
# ---------------------------------------------------------------------------------------
PDFIUM_SHA256="${PDFIUM_SHA256:-REPLACE_WITH_SHA256_OF_ARCHIVE}"

detect_platform() {
  local os arch
  os="$(uname -s)"; arch="$(uname -m)"
  case "$os/$arch" in
    Darwin/arm64)               echo mac-arm64 ;;
    Darwin/x86_64)              echo mac-x64 ;;
    Linux/x86_64)               echo linux-x64 ;;
    Linux/aarch64|Linux/arm64)  echo linux-arm64 ;;
    MINGW*/x86_64|MSYS*/x86_64|CYGWIN*/x86_64) echo win-x64 ;;
    *) echo "unsupported platform: $os/$arch" >&2; exit 1 ;;
  esac
}

PLATFORM="${1:-$(detect_platform)}"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
DEST="$REPO_ROOT/third_party/pdfium/$PLATFORM"
URL="https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F${PDFIUM_VERSION}/pdfium-${PLATFORM}.tgz"

if [[ ! "$PDFIUM_SHA256" =~ ^[0-9a-fA-F]{64}$ ]]; then
  echo "error: PDFIUM_SHA256 is not set to a real SHA-256 (got '$PDFIUM_SHA256')." >&2
  echo "       Set it in this script or pass PDFIUM_SHA256=<hex> for $PLATFORM / chromium/$PDFIUM_VERSION." >&2
  exit 2
fi

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{print $1}'
  else shasum -a 256 "$1" | awk '{print $1}'; fi
}

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Downloading $URL"
curl --fail --location --proto '=https' --tlsv1.2 --output "$TMP/pdfium.tgz" "$URL"

ACTUAL="$(sha256_of "$TMP/pdfium.tgz")"
if [[ "$(echo "$ACTUAL" | tr 'A-F' 'a-f')" != "$(echo "$PDFIUM_SHA256" | tr 'A-F' 'a-f')" ]]; then
  echo "error: SHA-256 mismatch: expected $PDFIUM_SHA256, got $ACTUAL" >&2
  exit 3
fi

mkdir -p "$TMP/x"
tar -xzf "$TMP/pdfium.tgz" -C "$TMP/x"
rm -rf "$DEST"
mkdir -p "$DEST"
cp -R "$TMP/x/." "$DEST/"
echo "$PDFIUM_VERSION" > "$DEST/VERSION.orpheus"
echo "Installed PDFium chromium/$PDFIUM_VERSION ($PLATFORM) into $DEST"
ls "$DEST/lib" "$DEST/bin" 2>/dev/null || true
