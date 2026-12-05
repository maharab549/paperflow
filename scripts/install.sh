#!/usr/bin/env bash
# PaperFlow installer for Linux and macOS (no sudo needed).
#   curl -fsSL https://raw.githubusercontent.com/maharab549/paperflow/main/scripts/install.sh | bash
# Installs the latest release to ~/.local/bin/paperflow (override with PAPERFLOW_DIR),
# verifies its SHA-256, and on Linux adds an app-menu entry. Re-run to reinstall;
# day-to-day updates happen inside the app.
set -euo pipefail

REPO="maharab549/paperflow"
DIR="${PAPERFLOW_DIR:-$HOME/.local/bin}"
BASE="https://github.com/$REPO/releases/latest/download"

say() { printf '\033[1;38;5;173m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

case "$(uname -s)" in
  Linux)  os=linux ;;
  Darwin) os=macos ;;
  *) die "unsupported OS $(uname -s). Windows users: download PaperFlow.exe from https://github.com/$REPO/releases/latest" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64)  arch=x86_64 ;;
  arm64 | aarch64) arch=aarch64 ;;
  *) die "unsupported CPU $(uname -m)" ;;
esac
asset="PaperFlow-$os-$arch"

command -v curl >/dev/null || die "curl is required"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

say "Downloading $asset"
curl -fL --progress-bar -o "$tmp/$asset" "$BASE/$asset" || die "no $asset in the latest release yet"
curl -fsSL -o "$tmp/SHA256SUMS.txt" "$BASE/SHA256SUMS.txt" || die "could not download checksums"

say "Verifying checksum"
expected="$(grep " $asset\$" "$tmp/SHA256SUMS.txt" | cut -d' ' -f1)"
[ -n "$expected" ] || die "$asset is not listed in SHA256SUMS.txt"
if command -v sha256sum >/dev/null; then actual="$(sha256sum "$tmp/$asset" | cut -d' ' -f1)"
else actual="$(shasum -a 256 "$tmp/$asset" | cut -d' ' -f1)"; fi
[ "$expected" = "$actual" ] || die "checksum mismatch (expected $expected, got $actual)"

mkdir -p "$DIR"
install -m 755 "$tmp/$asset" "$DIR/paperflow"
[ "$os" = macos ] && xattr -d com.apple.quarantine "$DIR/paperflow" 2>/dev/null || true
say "Installed $DIR/paperflow"

if [ "$os" = linux ]; then
  apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
  icons="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps"
  mkdir -p "$apps" "$icons"
  curl -fsSL -o "$icons/paperflow.png" "https://raw.githubusercontent.com/$REPO/main/assets/icon.png" || true
  cat > "$apps/paperflow.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=PaperFlow
Comment=Turn a research idea and an experiment log into a LaTeX paper
Exec=$DIR/paperflow
Icon=paperflow
Terminal=false
Categories=Office;Science;Education;
StartupWMClass=paperflow
EOF
  command -v update-desktop-database >/dev/null && update-desktop-database "$apps" >/dev/null 2>&1 || true
  say "Added PaperFlow to your app menu"
fi

case ":$PATH:" in
  *":$DIR:"*) say "Run it with: paperflow" ;;
  *) say "Run it with: $DIR/paperflow   (add $DIR to your PATH to type just 'paperflow')" ;;
esac
