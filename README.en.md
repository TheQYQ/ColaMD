<p align="center">
  <img src="docs/assets/logo-small.png" alt="ColaMD" width="96" height="96">
</p>

<h1 align="center">ColaMD</h1>

<p align="center">
  <sub><a href="README.md">简体中文</a> · <strong>English</strong></sub>
</p>

<p align="center">
  <b>A WYSIWYG Markdown editor</b><br>
  <sub>Type prose, not markup · Windows / macOS / Linux · Its own engine, built in this repo</sub>
</p>

<p align="center">
  <a href="https://github.com/TheQYQ/ColaMD/releases/latest"><img src="https://img.shields.io/github/v/release/TheQYQ/ColaMD?label=release" alt="release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/TheQYQ/ColaMD" alt="license"></a>
  <a href="https://github.com/TheQYQ/ColaMD/actions"><img src="https://img.shields.io/github/actions/workflow/status/TheQYQ/ColaMD/lint.yml?branch=develop&label=CI" alt="ci"></a>
  <img src="https://img.shields.io/badge/Electron-42-47848F" alt="electron">
</p>

<br>

ColaMD treats Markdown as **a rendered result**, not as source you type into: there is no caret sitting on a `##` or a `**`, only on the words themselves. What Typora-class tools made normal — write and it is already typeset — is the default here rather than a mode you switch into.

What separates it from its peers is that **the engine is the project's own**. Parsing, typesetting, inline rendering, the undo stack and viewport virtualization are all implemented in this repository instead of wrapping a general rich-text editor and translating its output back to Markdown. Two consequences follow directly: round-trip conformance is measured rule by rule and published (**88.0%** of CommonMark, **86.6%** of GFM), and the cost of interacting with a large document is something the project controls — and can push down to the numbers below.

<br>

## How it is put together

```
        ┌──────────────────────────── Electron ────────────────────────────┐
        │                                                                    │
        │   main process (Node)           preload              renderer      │
        │  ┌────────────────────┐       ┌──────────┐      ┌──────────────┐  │
        │  │ files / windows /   │       │ 11 narrow│      │  Vue 3 +     │  │
        │  │ menus / prefs /    │◀─────▶│   APIs   │◀─────▶│  Pinia       │  │
        │  │ search / updates   │  IPC  │ bridged  │  IPC │  UI & state   │  │
        │  │ path sandbox       │       └──────────┘      └───────┬──────┘  │
        │  └────────────────────┘                                  │         │
        │                        ┌──────────────────────────────────▼───┐     │
        │                        │  @muyajs/core (in this repo)         │     │
        │                        │  parsing · inline rendering · undo   │     │
        │                        │  block tree · viewport virtualization│     │
        │                        └──────────────────────────────────────┘     │
        └────────────────────────────────────────────────────────────────────┘
```

Three boundaries shape everything:

- **Every system capability lives in the main process.** File access, atomic saves, menus, windows, the search subprocess, auto-update and the path sandbox all stay on the Node side; the renderer gets no Node at all.
- **The renderer is sandboxed.** `contextIsolation`, `sandbox` and `nodeIntegration: false` are all on. The only way across is a typed IPC contract — `packages/desktop/src/shared/types/ipc.ts` is the single source of truth.
- **Engine and UI share one repository.** `packages/muya` is both the published `@muyajs/core` package and a workspace dependency of the desktop app.

<br>

## Measured performance

These are not marketing numbers. They come from the repository's own benchmark harness on a **1MB document** (Windows 11 / Electron 42):

| Scenario                           |                Number | How it is measured                          |
| ---------------------------------- | --------------------: | ------------------------------------------- |
| Typing                             | **~15ms / keystroke** | 5 batches × 40 keys in WYSIWYG mode, median |
| Opening a large document           |              **2.3s** | launch → body visible                       |
| Scrolling                          |            **94 fps** | rAF interval over 30 consecutive frames     |
| Saving                             |             **141ms** | menu IPC → tab turns clean                  |
| Writing a version-history snapshot |              **27ms** | the 50th save (snapshots at their cap)      |
| Memory                             |             **713MB** | all processes combined, 1MB document open   |

The typing median still carries the cost of the first batch — materializing the visible blocks on first paint. Excluding it, the steady state is about **10ms per keystroke**.

The same harness measured **43ms per keystroke**, **73fps** of scrolling and **424ms** to write a version-history snapshot before this round of changes. Two changes produced the shift: caching a block's sibling index on the node instead of rescanning the whole list on every lookup (engine `edit+flush` 1.7ms → 0.1ms), and moving viewport virtualization from "first scroll" to "first frame" (live DOM nodes on a 1MB document: 73,519 → 7,901). The second one is the larger effect: the main process's native CPU per keystroke fell from 19.5ms to 6.25ms.

> Method, conclusions and raw data: [`packages/muya/docs/perf-baseline.md`](packages/muya/docs/perf-baseline.md). For why the engine was **not** rewritten in Rust: [`docs/PERF_PROFILE_RUST_REWRITE.md`](docs/PERF_PROFILE_RUST_REWRITE.md).

<br>

## Writing

- **WYSIWYG**: the caret lives on words, markup stays invisible, block and inline styles apply as you type.
- **Extensions**: KaTeX math, Mermaid / Flowchart / Vega / PlantUML diagrams, YAML front matter, emoji.
- **Three modes**: source mode, typewriter mode (`Ctrl+Shift+G`), focus mode (`Ctrl+Shift+J`).
- **Accessibility on demand**: no accessibility tree is built unless a screen reader is detected or the user turns it on in settings. With it on, the browser process's AX updates grow with the document.

## Finding and changing things

- **Three sidebar panels**: file tree, document outline, version history (up to 50 snapshots per document, previewable and restorable).
- **Command palette** `Ctrl+Shift+P`, **quick open** `Ctrl+P`.
- **Keyboard first**: dedicated shortcuts for block and inline styles; the mouse is optional.

## Export

8 menu entries producing 10 output formats:

| Format                    | Requires                                        |
| ------------------------- | ----------------------------------------------- |
| HTML (styled HTML)        | —                                               |
| PDF                       | —                                               |
| Word (`.docx`)            | — (converted in-process, no Word needed)        |
| Long image PNG / JPEG     | —                                               |
| EPUB / LaTeX / RTF / OPML | [Pandoc](https://pandoc.org/) installed locally |

## Looks

- **33 themes** (32 theme stylesheets plus the built-in `light`), with custom themes importable from disk; a separate switch follows the system's light/dark setting.
- **11 interface languages**: Simplified Chinese, Traditional Chinese, English, German, Spanish, French, Japanese, Korean, Dutch, Portuguese, Turkish.

<br>

## Download

Every installer is published on the [releases page](https://github.com/TheQYQ/ColaMD/releases/latest).

| Platform | Artifact                                      | Notes                                             |
| -------- | --------------------------------------------- | ------------------------------------------------- |
| Windows  | `colamd-win-(x64\|arm64)-<version>-setup.exe` | NSIS installer; a `.zip` of the same build exists |
| macOS    | `colamd-mac-(arm64\|x64)-<version>.dmg`       | Pick by architecture; no Universal build          |
| Linux    | `colamd-linux-<version>.<ext>`                | AppImage / deb / rpm / snap / tar.gz              |

<br>

## Build it yourself

```bash
git clone git@github.com:TheQYQ/ColaMD.git
cd ColaMD
pnpm install     # downloads Electron, patches and rebuilds native modules (Windows needs VS Build Tools), minifies locales
pnpm dev         # development mode
```

The repository is a pnpm workspace — two main packages, plus two that live inside the engine:

| Package                  | Contents                                                          |
| ------------------------ | ----------------------------------------------------------------- |
| `packages/desktop`       | The Electron app (main / preload / renderer) and all of its tests |
| `packages/muya`          | The `@muyajs/core` editing engine, with its own toolchain         |
| `packages/muya/e2e`      | The engine's Playwright real-browser suite                        |
| `packages/muya/examples` | The engine's Vite example app                                     |

Common commands:

```bash
pnpm check              # lint + typecheck
pnpm test:unit          # unit tests
pnpm test:e2e           # end to end (real windows)
pnpm build              # build verification
pnpm build:win          # package for Windows
pnpm -C packages/muya test:spec   # the engine's CommonMark / GFM conformance suite
pnpm --filter muya-e2e e2e:chromium  # the engine's browser suite
```

Current gate baseline: `pnpm lint` at 86 warnings / 0 errors, unit tests at 150 files / 1426 passing (1 skipped), end to end at 308 passing / 16 skipped / 0 failing, engine unit tests at 225 files / 1516 passing, engine conformance at 5 files / 1359 passing.

<br>

## Where to start reading the code

| Document                                                             | Contents                                                                             |
| -------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| [Codebase orientation](docs/CODEBASE_ORIENTATION.md)                 | Architecture, main flows, interfaces, data model, configuration                      |
| [Project guide](docs/PROJECT_GUIDE.md)                               | Module map, feature→code index, measured baselines                                   |
| [AGENTS.md](AGENTS.md)                                               | Environment pitfalls, gate baseline, code conventions, workflow                      |
| [Engine guide](packages/muya/ENGINE_GUIDE.md)                        | Block tree, state model, plugin system, typography contract                          |
| [Performance baseline](packages/muya/docs/perf-baseline.md)          | Before/after data and method for every optimization round                            |
| [Profiling and the Rust question](docs/PERF_PROFILE_RUST_REWRITE.md) | Attribution of the per-keystroke main-process cost and scoring of 12 Rust candidates |
| [Contributing](.github/CONTRIBUTING.md)                              | Branching, commit and review conventions                                             |

<br>

## Credits and license

This project is a fork of [MarkText](https://github.com/marktext/marktext); its copyright notice is preserved in [LICENSE](LICENSE) as the MIT license requires.

**MIT** · Copyright (c) 2019-present The ColaMD Authors
