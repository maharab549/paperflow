# Architecture

PaperFlow is a single Rust binary that plays two roles:

```text
paperflow                       → desktop app (egui)
paperflow --pipeline <cfg.json> → headless pipeline worker, started by the app per run
```

Running each paper in a **child process** keeps the UI responsive, makes **Stop** reliable (the whole process tree is killed), and isolates crashes. It also means a single binary is all you ship.

## Process model

```mermaid
sequenceDiagram
    participant UI as App (GUI process)
    participant P as Pipeline (child process)
    participant M as Model APIs
    UI->>P: spawn `paperflow --pipeline run/gui_config.json`<br/>(API keys passed via environment)
    loop each agent
        P->>M: requests (model providers / Semantic Scholar)
        P-->>UI: stdout events
    end
    P-->>UI: exit code
    UI->>UI: write meta.json / usage.json, notify
```

The child reports progress over stdout with a tiny line protocol (`src/util.rs`):

| Line | Meaning |
|---|---|
| `\x1e<stage>\x1f<text>` | log line attributed to a stage |
| `@stage <name> <state>` | stage transition (`active`, `done`, `skipped`, …) |
| `@usage <model> <in> <out>` | token usage of one model call |

`src/runs.rs` parses this into a shared `RunState`, which the UI reads every frame.

## Source map

| Path | Responsibility |
|---|---|
| `src/main.rs` | Entry point; dispatches GUI vs `--pipeline`. |
| `src/pipeline.rs` | Orchestrates the agents for one run (port of upstream's CLI). |
| `src/agents/` | `literature.rs`, `plotting.rs` + `charts.rs` (native `plotters` renderer for model-described charts), `writing.rs`, `refinement.rs` (reviewer ensemble and accept/revert loop). |
| `src/prompts.rs`, `prompts/` | Prompt templates, ported from PaperOrchestra. |
| `src/providers.rs` | Provider registry (keys, endpoints, suggested models, concurrency defaults), routing from a model name to its provider, and presets. |
| `src/models.rs` | Model capabilities (context window, output limit, vision, price) from a built-in table and the provider-reported `models_cache.json`. |
| `src/llm.rs` | REST clients for Gemini / Vertex, Anthropic, native Ollama and OpenAI-compatible APIs (streaming, JSON mode), with upstream's retry semantics, per-provider concurrency limits, routing by vision and context size, a fallback chain and usage reporting. |
| `src/scholar.rs` | Semantic Scholar verification of citations. |
| `src/pdf.rs` | PDFium (embedded, extracted on first use) for text and page rendering; `pdflatex`/`bibtex` compilation. |
| `src/runs.rs` | Starting and stopping runs, the event reader, run metadata, the library, recompilation and thumbnails. |
| `src/settings.rs` | Settings persistence; secrets go through `platform`. |
| `src/platform.rs` | **All OS-specific code**: data folders, secret storage, process groups and killing, open-with-default-app, fonts, LaTeX discovery. |
| `src/update.rs` | Self-updater (manifest, download, verify, swap). |
| `src/gui/mod.rs` | App state, theme and design tokens, shared widgets, sidebar, toasts, modals. |
| `src/gui/views.rs` | Compose, Live, Library, Result and Settings screens. |
| `src/gui/extras.rs` | Home dashboard, command palette and shortcuts, insights, review/LaTeX/stats tabs. |
| `src/gui/updates.rs` | Update state machine and its UI. |
| `build.rs` | Embeds upstream LaTeX templates and the example; on Windows, sets the icon and version info. |

## Self-update

```mermaid
flowchart TD
    S[App start] --> C{Fetch latest.json<br/>repo main + latest Release}
    C -->|newer version with a build<br/>for this platform| A[Show Update available]
    C -->|same or older / offline| X[Do nothing]
    A -->|Update now| D[Download to name.new<br/>sources: manifest URL → Release asset]
    D --> V{SHA-256 and<br/>binary header OK?}
    V -->|no| R[Delete, show Try again]
    V -->|yes| W[Rename running binary → name.old<br/>rename name.new → name]
    W --> RS[Restart now: spawn new binary, close]
    RS --> CL[Next start: delete name.old]
```

`latest.json` keeps top-level `url`/`sha256`/`size` fields for the Windows build, so v1.0.x clients keep working. Other platforms are under `assets["<os>-<arch>"]`. Renaming a running binary is allowed on Windows, Linux and macOS, so no helper process is needed.

## Design system

The UI follows a calm, editorial design language:

- **Surfaces:** cream canvas `#faf9f5`, cream cards `#efe9de`, hairline borders, dark "code" panels.
- **Type:** a serif for display text (Georgia, or a platform equivalent), a humanist sans for UI, and a monospace for code and logs.
- **Accent:** coral `#cc785c`, used sparingly for the single primary action per screen.

Tokens live in `Pal` (`src/gui/mod.rs`). Reuse the helpers there instead of styling widgets directly.
