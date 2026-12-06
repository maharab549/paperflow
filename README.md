<div align="center">

<img src="docs/images/logo.png" width="96" alt="PaperFlow logo">

# PaperFlow

**Turn a research idea and an experiment log into a complete, cited LaTeX paper.**

A fast, native desktop app for [google-research/paper-orchestra](https://github.com/google-research/paper-orchestra), the multi-agent pipeline that outlines, researches, illustrates, writes and peer-reviews a paper for you.

[![CI](https://github.com/maharab549/paperflow/actions/workflows/ci.yml/badge.svg)](https://github.com/maharab549/paperflow/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/maharab549/paperflow?color=cc785c&label=release)](https://github.com/maharab549/paperflow/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/maharab549/paperflow/total?color=5db8a6)](https://github.com/maharab549/paperflow/releases)
[![License](https://img.shields.io/github/license/maharab549/paperflow?color=6c6a64)](LICENSE)
![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-3d3d3a)
![Rust](https://img.shields.io/badge/built%20with-Rust-a9583e)

[**Download**](#download) · [Quick start](#quick-start) · [Features](#features) · [Build from source](#build-from-source) · [Contributing](.github/CONTRIBUTING.md)

<img src="docs/images/home.png" alt="PaperFlow home screen" width="100%">

</div>

## Why PaperFlow?

PaperOrchestra is a powerful research pipeline, but it's a Python command-line tool with many moving parts. PaperFlow wraps it in an app you can simply download and run:

- **One file, nothing to install.** A single ~25 MB binary. You don't need Python, conda, Node or a browser runtime.
- **Everything visible.** Watch every agent work live, along with token usage, estimated cost and the time each stage takes.
- **Your papers, organized.** A library of every run, with page previews, figures, citations, reviewer scores and an in-app LaTeX editor.
- **Always current.** The app updates itself from this repository with one click, and every download is verified by SHA-256.
- **Private by design.** API keys never leave your machine, and on Windows they're encrypted with DPAPI.

## Download

| Platform | Download | Notes |
|---|---|---|
| **Windows 10 / 11** (x64) | [**PaperFlow.exe**](https://github.com/maharab549/paperflow/releases/latest/download/PaperFlow.exe) | Double-click to run. |
| **Linux** (x86_64) | [PaperFlow-linux-x86_64](https://github.com/maharab549/paperflow/releases/latest/download/PaperFlow-linux-x86_64) | glibc 2.35+ (Ubuntu 22.04, Debian 12, Fedora 36 or newer) |
| **Linux** (ARM64) | [PaperFlow-linux-aarch64](https://github.com/maharab549/paperflow/releases/latest/download/PaperFlow-linux-aarch64) | Raspberry Pi 5, ARM laptops and servers |
| **macOS** (Apple silicon) | [PaperFlow-macos-aarch64](https://github.com/maharab549/paperflow/releases/latest/download/PaperFlow-macos-aarch64) | M1 or newer |
| **macOS** (Intel) | [PaperFlow-macos-x86_64](https://github.com/maharab549/paperflow/releases/latest/download/PaperFlow-macos-x86_64) | |

All files and their SHA-256 checksums are on the [Releases page](https://github.com/maharab549/paperflow/releases/latest).

<details>
<summary><b>Linux / macOS: one-line install</b></summary>

```bash
curl -fsSL https://raw.githubusercontent.com/maharab549/paperflow/main/scripts/install.sh | bash
```

The script detects your OS and CPU, verifies the checksum, and installs to `~/.local/bin/paperflow`. On Linux it also adds an app-menu entry. Nothing needs `sudo`.

To install manually instead, run `chmod +x PaperFlow-*` and start the file. On macOS, the first time you run a downloaded copy, clear the quarantine flag with `xattr -d com.apple.quarantine PaperFlow-macos-*`, because the binary isn't notarized.
</details>

<details>
<summary><b>Windows: "Windows protected your PC"?</b></summary>

SmartScreen warns about apps that aren't code-signed. Click **More info → Run anyway**. Keep `PaperFlow.exe` in a folder you own (Desktop, Documents or Downloads) so it can update itself.
</details>

## Quick start

1. **Add a model key.** Open **Settings**, paste a [Gemini API key](https://aistudio.google.com/apikey) (free tier available) and click **Test connection**. Anthropic Claude, OpenAI, DeepSeek, OpenRouter, Ollama, Vertex AI, any OpenAI-compatible endpoint and Chinese providers (Qwen, Kimi, GLM, MiniMax, Doubao, SiliconFlow, Hunyuan, ERNIE, StepFun, Yi, Baichuan) work too. A [Semantic Scholar key](https://www.semanticscholar.org/product/api#api-key-form) is optional but avoids rate limits.
2. **Install LaTeX** once, to compile the PDF:
   - Windows: [MiKTeX](https://miktex.org/download) (enable *install missing packages on the fly*)
   - macOS: [MacTeX](https://www.tug.org/mactex/), or `brew install --cask mactex-no-gui`
   - Linux: `sudo apt install texlive-latex-extra texlive-bibtex-extra texlive-fonts-recommended`
3. **Compose.** Describe your idea and paste your experiment log (Markdown is fine). Drop in figures with captions, pick a template (CVPR, ICLR or your own) and press **Ctrl+Enter**.
4. **Watch it write.** A full run takes about 30–60 minutes. When it finishes, open the PDF, tweak the LaTeX and recompile, or export an Overleaf-ready zip.

> **Tip:** Not sure what to write? Click **Try the example** on the Home screen to load a complete sample project.

## How it works

```mermaid
flowchart LR
    A[Idea + experiment log<br/>+ figures] --> B[Outline agent]
    B --> C[Literature agent<br/>Google Search + Semantic Scholar]
    B --> D[Figure agent<br/>native charts + AI diagrams]
    C --> E[Section writer]
    D --> E
    E --> F[LaTeX → PDF]
    F --> G{Reviewer ensemble}
    G -- score improves --> E
    G -- done --> H[Final paper]
```

Every agent is a faithful port of the original PaperOrchestra prompts and logic. Three simulated reviewers and a meta-reviewer score each revision, and a change is kept only if the score improves.

## Features

<table>
<tr>
<td width="50%"><img src="docs/images/review.png" alt="Review analytics"><br><b>Review analytics.</b> Score trend across revisions, sub-scores, and every reviewer's strengths and weaknesses.</td>
<td width="50%"><img src="docs/images/latex.png" alt="LaTeX editor"><br><b>LaTeX editor.</b> Syntax highlighting, Save & recompile, and readable compile errors, all without leaving the app.</td>
</tr>
<tr>
<td><img src="docs/images/library.png" alt="Library"><br><b>Library.</b> Every run with page thumbnails, status filters, sorting, and one-click <i>Reuse inputs</i>.</td>
<td><img src="docs/images/stats.png" alt="Usage stats"><br><b>Usage & cost.</b> Tokens per model and time per agent, with a cost estimate at your own prices.</td>
</tr>
<tr>
<td><img src="docs/images/compose.png" alt="Compose"><br><b>Compose.</b> Import Markdown, drag in figures, pick templates and models. A readiness checklist shows what's missing.</td>
<td><img src="docs/images/review-dark.png" alt="Dark mode"><br><b>Cream & dark themes.</b> A calm editorial design with serif headlines, plus a warm dark mode.</td>
</tr>
</table>

**Also:**
- Command palette (**Ctrl/⌘+K**) and keyboard shortcuts for every screen.
- Native charts: the model describes each plot (bar, line, scatter, radar, heatmap, multi-panel and more) and PaperFlow renders it in Rust, so no Python plotting stack is needed.
- Live progress in the window title, with a notification sound when a run finishes.
- 18 model providers, with connection tests that load each provider's model list into the model pickers.
- Presets (*Best quality*, *Balanced*, *Budget*), a fallback chain, a vision model for text-only writers, reasoning effort, token, retry, timeout and concurrency controls, and custom endpoints (China regions, proxies, local servers).
- Model-aware routing: requests that need images or a large context go to a model that can take them, and cost is estimated per model.
- Overleaf-ready LaTeX export.

## Automatic updates

PaperFlow checks this repository when it starts. When a new version is out, an **Update available** card appears. Click **Update now** and then **Restart now**, and your papers and settings are kept.

Updates are built to fail safe:
- Every download is verified against the SHA-256 hash published in [`latest.json`](latest.json).
- If a download fails, PaperFlow retries and then falls back to a second source (the Release assets).
- If anything goes wrong, your current version keeps working and you can click **Try again**.

You can turn off the startup check in **Settings → Updates**.

## Where your data lives

| | Windows | Linux | macOS |
|---|---|---|---|
| Papers | `Documents\PaperOrchestra` | `~/Documents/PaperFlow` | `~/Documents/PaperFlow` |
| Settings | `%APPDATA%\PaperOrchestra` | `~/.config/paperflow` | `~/Library/Application Support/PaperFlow` |
| API keys | DPAPI-encrypted | file readable only by you (`0600`) | file readable only by you (`0600`) |

API keys are only ever sent to the model provider you configured.

## Build from source

You need [Rust](https://rustup.rs) 1.88 or newer and Git.

```bash
git clone https://github.com/maharab549/paperflow
cd paperflow
./build.sh          # Linux / macOS  →  dist/PaperFlow-<os>-<arch>
build.bat           # Windows        →  dist\PaperFlow.exe
```

The scripts fetch two pinned build inputs: the upstream LaTeX templates and a prebuilt PDFium. Then they run `cargo build --release`. On Linux no `-dev` packages are needed. See [docs/BUILDING.md](docs/BUILDING.md) for details, and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for a tour of the code.

## Project layout

```text
src/
  main.rs          entry point (GUI, or the pipeline child process with --pipeline)
  gui/             egui interface: views, design system, command palette, updater UI
  agents/          outline, literature, plotting (native charts), writing, refinement
  llm.rs           Gemini / Vertex, Claude, Ollama and OpenAI-compatible clients with retries, fallback and usage tracking
  providers.rs     Provider registry, model-name routing and presets
  models.rs        Model capabilities (context, vision, price) and the model-list cache
  pdf.rs           PDFium rendering and LaTeX compilation
  runs.rs          run management, live log protocol, library
  platform.rs      everything OS-specific (folders, secrets, processes, fonts, LaTeX)
  update.rs        self-updater
prompts/           agent prompts (ported from PaperOrchestra)
scripts/           fetch-deps, install, publish
docs/              architecture, building, releasing
legacy/            earlier Python/WebView edition (unmaintained)
```

## Contributing

Bug reports, ideas and pull requests are welcome. Please read the [contributing guide](.github/CONTRIBUTING.md) and the [code of conduct](.github/CODE_OF_CONDUCT.md). To report a security issue, follow [SECURITY.md](.github/SECURITY.md).

## Acknowledgements

PaperFlow is an independent, unofficial front-end. The research pipeline, prompts and LaTeX templates come from [PaperOrchestra](https://github.com/google-research/paper-orchestra) by Google Research (Apache-2.0). PDF rendering uses [PDFium](https://pdfium.googlesource.com/pdfium/) via [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries). The UI is built with [egui](https://github.com/emilk/egui).

## License

[Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for third-party attributions.

Papers you generate are yours. Please check your venue's policy on AI-assisted writing, and always verify citations and results before you submit.
