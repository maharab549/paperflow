#!/usr/bin/env bash
# Builds dist/PaperFlow-<os>-<arch> (Linux / macOS). Needs the Rust toolchain: https://rustup.rs
set -euo pipefail
cd "$(dirname "$0")"

./scripts/fetch-deps.sh
cargo build --release --locked

os="$(uname -s | tr '[:upper:]' '[:lower:]')"; [[ "$os" == "darwin" ]] && os="macos"
arch="$(uname -m)"; [[ "$arch" == "arm64" ]] && arch="aarch64"
mkdir -p dist
out="dist/PaperFlow-$os-$arch"
cp target/release/paperflow "$out"
chmod +x "$out"
echo
echo "Built: $out"
echo "Run it with: $out"
