# Security policy

## Supported versions

Only the latest release receives fixes. PaperFlow updates itself, so make sure **Settings → Updates** is on, or click **Check now**.

## Reporting a vulnerability

Please **do not open a public issue** for security problems. Report them privately through [GitHub's private vulnerability reporting](https://github.com/maharab549/paperflow/security/advisories/new).

Please include:

- what an attacker could do, and under what conditions
- steps to reproduce, or a proof of concept
- the affected version and OS

You can expect an acknowledgement within a few days. Once a fix is released, you'll be credited in the advisory unless you prefer to stay anonymous.

## How PaperFlow handles sensitive data

- **API keys** are stored locally only: DPAPI-encrypted on Windows, and in a `0600` settings file on Linux and macOS. They are sent only to the provider you configured (Google, OpenAI, Semantic Scholar) and are redacted from run logs.
- **Updates** are downloaded over HTTPS from this repository and its Releases. Each file's SHA-256 hash is checked against `latest.json` before the running binary is replaced.
- **Your research content** (ideas, logs, figures) is sent to the configured model provider to generate the paper. Nothing is sent anywhere else, and PaperFlow has no telemetry.
