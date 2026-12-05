# Contributing to PaperFlow

Thanks for helping make PaperFlow better! Bug reports, feature ideas, docs fixes and code are all welcome.

## Ways to contribute

- **Report a bug.** Open an [issue](https://github.com/maharab549/paperflow/issues/new/choose) using the bug template. Include your OS, the app version (shown at the bottom of the sidebar) and, if possible, the run's **Log** tab.
- **Suggest a feature.** Use the feature request template and describe the problem before the solution.
- **Send a pull request.** For anything larger than a small fix, please open an issue first so we can agree on the approach.

## Development setup

```bash
git clone https://github.com/maharab549/paperflow
cd paperflow
./scripts/fetch-deps.sh        # Windows: scripts\fetch-deps.ps1
cargo run                      # debug build
cargo run --release            # what users get
```

See [docs/BUILDING.md](../docs/BUILDING.md) for platform notes and [docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md) for a tour of the code.

### Useful environment variables

| Variable | Effect |
|---|---|
| `PO_DEV_VIEW` | Open a screen directly: `home`, `library`, `compose`, `settings`, `palette=<query>`, `result=<run folder>[:<tab>]`. Uses a throwaway UI state file and skips the update check. |
| `PO_OUTPUT_ROOT` | Use a different papers folder for this session (not saved). |
| `PO_THEME` | `light` or `dark` for this session (not saved). |

## Before you open a pull request

CI runs these on Windows, Linux and macOS. Please run them locally first:

```bash
cargo fmt --all
cargo clippy --release --all-targets -- -D warnings
cargo test --release
```

Guidelines:

- **Keep platform code in `src/platform.rs`.** Everything else should compile unchanged on all three operating systems.
- **Follow the design system.** The UI follows a calm editorial style: cream canvas, serif headlines, hairline borders, and coral only for the primary action. Reuse the helpers in `src/gui/mod.rs` (`card`, `primary_button`, `ghost_button`, `pill`, and others) rather than styling widgets ad hoc.
- **Prompts.** `prompts/` mirrors upstream PaperOrchestra. If you change one, explain why in the PR, because changes affect paper quality.
- **No secrets in logs.** API keys are redacted from run logs. Keep it that way.
- **Commits.** Write small, focused commits with imperative messages ("Add …", "Fix …").
- **Changelog.** Add a line under an *Unreleased* heading in `CHANGELOG.md` for user-visible changes.

## Releases

Releases are cut by the maintainer with `publish.bat <version> "notes"`. See [docs/RELEASING.md](../docs/RELEASING.md).

## Code of conduct

This project follows the [Contributor Covenant](CODE_OF_CONDUCT.md). By participating, you agree to uphold it.
