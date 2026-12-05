# Building PaperFlow

## Requirements

| | |
|---|---|
| Rust | 1.88 or newer ([rustup](https://rustup.rs)) |
| Git, curl, tar | to fetch build inputs (all preinstalled on Windows 10+, macOS and most Linux distros) |
| Windows | MSVC build tools (installed by rustup's Visual Studio prompt) |
| Linux | a C compiler (`gcc` or `clang`). **No `-dev` packages are needed.** |
| macOS | Xcode command-line tools (`xcode-select --install`) |

## One command

```bash
./build.sh      # Linux / macOS → dist/PaperFlow-<os>-<arch>
build.bat       # Windows       → dist\PaperFlow.exe
```

## What the scripts do

1. **`scripts/fetch-deps.sh`** (or `.ps1`) downloads two pinned inputs that aren't stored in git:
   - `upstream/`: [google-research/paper-orchestra](https://github.com/google-research/paper-orchestra) at a fixed commit. `build.rs` embeds its LaTeX templates and example into the binary.
   - `third_party/pdfium_dl/`: a prebuilt PDFium for your platform from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries), at a fixed release. It's embedded too, and extracted to the data folder on first use.
2. **`cargo build --release --locked`**

To bump either pinned version, edit the constants at the top of both fetch scripts.

## Cross-compiling (macOS Intel on Apple silicon)

```bash
rustup target add x86_64-apple-darwin
./scripts/fetch-deps.sh --target x86_64-apple-darwin
cargo build --release --target x86_64-apple-darwin
```

## Platform notes

- **Linux:** the binary links only against glibc. X11/Wayland, OpenGL and fontconfig are loaded at runtime, so building needs none of their headers (`.cargo/config.toml` sets `RUST_FONTCONFIG_DLOPEN`). HTTPS uses rustls.
- **macOS:** HTTPS uses rustls. Release binaries aren't notarized. See the README for the one-time `xattr` command.
- **Windows:** HTTPS uses the system TLS stack (SChannel). `build.rs` adds the icon and version resource.

## Tests and checks

```bash
cargo fmt --all --check
cargo clippy --release --all-targets -- -D warnings
cargo test --release

# live updater test against GitHub (downloads the published binary into a temp folder)
cargo test --release -- --ignored live_update
```
