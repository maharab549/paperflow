# Changelog

All notable changes to PaperFlow are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).

## [1.1.0] - 2026-12-06

### Added
- **Many more model providers.** Anthropic Claude, DeepSeek, OpenRouter, Ollama (ollama.com cloud or a local server), any OpenAI-compatible endpoint (LM Studio, vLLM, proxies), and Chinese providers: Alibaba Qwen (DashScope), Moonshot Kimi, Zhipu GLM, MiniMax, ByteDance Doubao, SiliconFlow, Tencent Hunyuan, Baidu ERNIE, StepFun, 01.AI Yi and Baichuan. Pick a model by name (`claude-opus-5-5`, `deepseek-chat`, `qwen3-max`) or as `provider:model` (`ollama:gpt-oss:120b`, `openrouter:openai/gpt-5`).
- Grouped model pickers that list configured providers first. **Test connection** works for every provider and loads its full model list into the pickers. The lists are kept between restarts.
- **Model presets:** *Best quality*, *Balanced* and *Budget*, built from the providers you have keys for.
- **Model-aware routing.** A table of context windows, output limits, image support and prices (plus what providers report) lets the app:
  - send image requests (figure critic, format review) to a model that can read images when the chosen one is text-only, using a new **Vision model** setting;
  - skip models whose context window is too small for a request, instead of failing at the API;
  - estimate cost per model instead of at one flat price.
- A **fallback chain** (several models, in order) instead of a single fallback. Two outage errors in a row move on to the next model immediately.
- A parallel-request limit per provider (automatic by default), so providers with low rate limits are not flooded.
- **JSON mode** for Gemini, Ollama and OpenAI-compatible providers that support it, so structured answers need fewer retries. Providers that reject it fall back automatically.
- Streaming for OpenAI-compatible providers and Ollama (Claude already streamed). The timeout now applies while waiting for the next token, so long answers no longer hit it.
- Warnings under model fields for unknown names, missing keys or models a provider doesn't list, with a one-click "did you mean" fix.
- Custom endpoints for each provider, with one-click mainland-China or international regions.
- **Advanced generation** settings: fallback models, a vision model, a literature discovery model, reasoning effort (Claude and OpenAI reasoning models), max output tokens, retries, request timeout and parallel requests.
- Literature discovery works without Gemini: it uses web search on Claude and OpenRouter, and the writer model elsewhere, with every citation still verified by Semantic Scholar.
- Diagrams with OpenAI `gpt-image-1` or DALL·E as well as Gemini. Image generation stops at once on a missing key instead of retrying.
- Before a run starts, the app checks that each chosen model's provider has a key.
- **Linux and macOS support.** Native builds for Linux (x86_64, ARM64) and macOS (Apple silicon, Intel), with platform-appropriate folders, fonts, LaTeX discovery and file handling.
- One-line installer for Linux and macOS (`scripts/install.sh`), which verifies checksums and adds an app-menu entry on Linux.
- Self-updates on every platform. `latest.json` now lists a build per platform.
- CI on Windows, Linux and macOS (format, Clippy, tests). Releases are built and published automatically, with `SHA256SUMS.txt`.
- Contributor docs: architecture, building and release guides, issue templates and a code of conduct.

### Changed
- Standard Rust layout: `Cargo.toml` moved to the repository root, and the binary is now named `paperflow`.
- Build inputs (upstream templates, PDFium) are pinned to exact versions for reproducible builds.
- The legacy Python edition moved to `legacy/`.

### Fixed
- The "New paper" button was unreadable in dark mode.
- Settings: the right-hand column overflowed its cards, and the *Test connection* buttons drew over the header when scrolled.

## [1.0.1] - 2026-12-06

### Changed
- Renamed the app to **PaperFlow**.

### Added
- More reliable updates: a fallback download source, automatic retries, and a **Try again** button.

## [1.0.0] - 2026-12-06

### Added
- First public release: a native Rust port of the PaperOrchestra pipeline with an egui desktop UI, a home dashboard, command palette, live insights, review analytics, LaTeX editor, usage stats, library, and in-app self-update.

[1.1.0]: https://github.com/maharab549/paperflow/compare/v1.0.1...v1.1.0
[1.0.1]: https://github.com/maharab549/paperflow/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/maharab549/paperflow/releases/tag/v1.0.0
