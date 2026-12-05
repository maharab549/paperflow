# Releasing

Releases are cut from Windows by the maintainer with one command:

```bat
publish.bat 1.2.0 "Short description of what changed"
```

## What happens

1. **Checks:**
   - the version is valid and **higher** than the published one
   - the tag doesn't exist yet
   - your local copy isn't behind GitHub
2. Sets `version` in `Cargo.toml`, runs the tests, and builds `dist\PaperFlow.exe`. It also checks that the exe reports the new version.
3. Writes `latest.json` with the version, notes, and the Windows download, which is pinned to the tag so it never changes.
4. Commits, tags `v1.2.0`, and pushes both.
5. GitHub Actions ([`release.yml`](../.github/workflows/release.yml)):
   - builds Linux (x86_64, ARM64) and macOS (ARM64, Intel)
   - creates the GitHub Release with every binary, `SHA256SUMS.txt`, and a `latest.json` that lists a download for each platform

## When users get it

| Platform | Reads | Available after |
|---|---|---|
| Windows | `latest.json` on `main` (and the Release copy) | ~5 minutes (GitHub's raw-file cache) |
| Linux / macOS | the Release's `latest.json` | when the Release workflow finishes (~10 minutes) |

The workflow publishes whatever builds succeeded, so a Linux or macOS build failure never blocks Windows users. You can re-run a release for an existing tag from **Actions → Release → Run workflow**.

## Before releasing

- Update `CHANGELOG.md`.
- Make sure CI is green on `main`.

## Rules that keep updates working

- **Never** reuse or lower a version number.
- **Don't** rename `dist/PaperFlow.exe`, the release asset names, `latest.json`, or the repository without keeping the old paths working. Installed copies look for exactly these.
- Keep the top-level `url`/`sha256`/`size` fields in `latest.json`. v1.0.x clients only read those.
