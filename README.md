# PaperFlow

**Turn a research idea and an experiment log into a full LaTeX paper.** PaperFlow is a native Windows desktop app for [google-research/paper-orchestra](https://github.com/google-research/paper-orchestra), the multi-agent pipeline that plans, researches, writes and reviews a paper for you.

It is **one `.exe`** (about 25 MB). You don't need to install Python, conda or a browser runtime, and it updates itself.

## Download

**[⬇ Download PaperFlow.exe](https://github.com/maharab549/paperflow/raw/main/dist/PaperFlow.exe)**. You can also get it from the [Releases page](https://github.com/maharab549/paperflow/releases).

Save it somewhere you own, such as Desktop, Documents or Downloads, and double-click it. Windows SmartScreen may warn about an unknown publisher. If it does, click **More info → Run anyway**.

### Automatic updates

PaperFlow checks this repository each time it starts. When a newer version is published, an **Update available** card appears in the sidebar. Click **Update now** and then **Restart now**, and you're on the new version. Your papers and settings are kept.

- Every download is checked against a SHA-256 hash before it replaces the app. If GitHub is slow or a download is interrupted, PaperFlow retries and falls back to the Release copy. If it still fails, your current version keeps working and you can click **Try again**.
- To turn off the startup check, go to **Settings → Updates**. You can still use **Check now** there.

## Getting started

1. **Settings** → paste a **Gemini API key** ([get one free](https://aistudio.google.com/apikey)) and click **Test connection**. An OpenAI key or Vertex AI also works. A **Semantic Scholar key** is optional but recommended.
2. Install **LaTeX** once: [MiKTeX](https://miktex.org/download). During setup, choose *Install missing packages on-the-fly: Yes*. PaperFlow finds it automatically.
3. **Compose** → write or import your idea and experiment log, drop in figures with captions, pick a CVPR / ICLR / custom template, then click **Compose paper** (Ctrl+Enter).
4. **Live run** shows each agent working (Outline → Literature → Figures → Writing → Refinement) along with token usage, estimated cost and timing.
5. **Library** keeps every paper. Open one to see the pages, figures, citations, the reviewer scores for each revision, the outline and the log. You can edit the LaTeX and recompile in the app, open the PDF, or export an Overleaf-ready zip.

Papers are saved to `Documents\PaperOrchestra\<date>_<title>\`. Settings live in `%APPDATA%\PaperOrchestra`. API keys there are encrypted with Windows DPAPI, so only your Windows account can read them.

## Features

- **Full pipeline in Rust.** Every agent is ported from the original: outline, literature discovery with Google Search grounding plus Semantic Scholar verification, section writing, and the review/refine loop with reviewer ensembles.
- **Native charts.** The model describes each plot (bar, grouped, stacked, line, scatter, area, radar, heatmap, multi-panel) and PaperFlow draws it with `plotters`. Diagrams use Gemini image generation.
- **Home dashboard**, **command palette** (Ctrl+K) and keyboard shortcuts (Ctrl+1–5, Ctrl+N, Ctrl+S, F5).
- **Review analytics:** score charts across revisions, plus strengths and weaknesses from each review.
- **LaTeX editor** with syntax colouring, Save & recompile, and readable compile errors.
- **Library** with page thumbnails, status filters, sorting, and **Reuse inputs** to start a variation of an earlier paper.
- **Design:** a calm cream interface with serif headlines and dark code panels, plus a warm dark mode.

## For maintainers

### Build

```bat
build_rust.bat
```

The build needs the [Rust toolchain](https://rustup.rs). The script fetches the upstream repo (for the LaTeX templates and example) and PDFium if they're missing, then writes `dist\PaperFlow.exe`.

### Publish an update

```bat
publish.bat 1.0.1 "What changed in this version"
```

The script does the following:

1. Sets the version in `rust/Cargo.toml`.
2. Builds `dist\PaperFlow.exe`.
3. Writes `latest.json`, which holds the version, a download link pinned to the tag, the SHA-256 hash and the notes.
4. Commits, tags `v1.0.1` and pushes.

After that, GitHub Actions attaches the exe to a Release. Every installed copy sees the update the next time it starts. GitHub's raw file cache can delay this by up to about 5 minutes.

Always publish with a **higher** version number. Installed copies only update when the version in `latest.json` is newer than their own.

### Layout

| Path | What |
|---|---|
| `rust/src/` | The app: `gui/` (egui UI), `agents/` (pipeline agents), `llm.rs`, `pdf.rs`, `runs.rs`, `update.rs` (self-updater) |
| `rust/prompts/` | Agent prompts |
| `dist/PaperFlow.exe` | The published build |
| `latest.json` | Update manifest that installed apps read |
| `app/` | Earlier Python/WebView edition (build with `build.bat`; its exe is too large to commit) |

## Credits

This is an unofficial front-end. The PaperOrchestra pipeline, prompts and LaTeX templates are © Google LLC and licensed under [Apache-2.0](https://github.com/google-research/paper-orchestra/blob/main/LICENSE).
