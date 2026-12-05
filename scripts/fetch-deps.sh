#!/usr/bin/env bash
# Fetches the build inputs that are not stored in this repo:
#   upstream/              google-research/paper-orchestra (LaTeX templates + example), pinned commit
#   third_party/pdfium_dl/ prebuilt PDFium for this OS/arch (bblanchon/pdfium-binaries), pinned release
# Usage: ./scripts/fetch-deps.sh [--target <rust-target-triple>]
set -euo pipefail
cd "$(dirname "$0")/.."

UPSTREAM_COMMIT="290527df7be696e772d2adff1ee257cfe2224bc5"
PDFIUM_RELEASE="chromium%2F8193"

target="${2:-}"
if [[ "${1:-}" != "--target" ]]; then target=""; fi
if [[ -z "$target" ]]; then
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64)            target="x86_64-unknown-linux-gnu" ;;
    Linux-aarch64)           target="aarch64-unknown-linux-gnu" ;;
    Darwin-arm64)            target="aarch64-apple-darwin" ;;
    Darwin-x86_64)           target="x86_64-apple-darwin" ;;
    *) echo "Unsupported platform $(uname -s)-$(uname -m). Pass --target." >&2; exit 1 ;;
  esac
fi
case "$target" in
  x86_64-unknown-linux-gnu)  pdfium="pdfium-linux-x64" ;;
  aarch64-unknown-linux-gnu) pdfium="pdfium-linux-arm64" ;;
  aarch64-apple-darwin)      pdfium="pdfium-mac-arm64" ;;
  x86_64-apple-darwin)       pdfium="pdfium-mac-x64" ;;
  *) echo "No PDFium mapping for $target" >&2; exit 1 ;;
esac

if [[ ! -d upstream/templates ]]; then
  echo "==> Fetching upstream paper-orchestra @ ${UPSTREAM_COMMIT:0:8}"
  rm -rf upstream
  git init -q upstream
  git -C upstream remote add origin https://github.com/google-research/paper-orchestra
  git -C upstream fetch -q --depth 1 origin "$UPSTREAM_COMMIT"
  git -C upstream checkout -q FETCH_HEAD
fi

stamp="third_party/pdfium_dl/.fetched-$pdfium"
if [[ ! -f "$stamp" ]]; then
  echo "==> Fetching PDFium ($pdfium)"
  rm -rf third_party/pdfium_dl
  mkdir -p third_party/pdfium_dl
  curl -fsSL -o third_party/pdfium_dl/pdfium.tgz \
    "https://github.com/bblanchon/pdfium-binaries/releases/download/${PDFIUM_RELEASE}/${pdfium}.tgz"
  tar -xzf third_party/pdfium_dl/pdfium.tgz -C third_party/pdfium_dl
  rm third_party/pdfium_dl/pdfium.tgz
  touch "$stamp"
fi
echo "==> Dependencies ready for $target"
