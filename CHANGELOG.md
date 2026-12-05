# Changelog

All notable changes to PaperFlow are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).

## [1.1.0] - 2026-12-06

### Added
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
