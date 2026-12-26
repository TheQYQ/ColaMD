# SodaMD

[简体中文](README.md) | **English**

SodaMD is a Typora-style, what-you-see-is-what-you-get Markdown editor for the
desktop, written entirely in Rust. The GUI is built with
[egui](https://github.com/emilk/egui) 0.29 + eframe
(`crates/app/src/bin/sodamd/`). It ships no Chromium or Electron and pulls in
no GPL dependencies.

## Features

- **WYSIWYG Markdown editing**: hidden inline markers, syntax-colored code
  blocks (copy button, clickable language chip), grid-based table editing with
  a table toolbar, clickable task-list checkboxes, GFM alerts (`> [!NOTE]` and
  similar), a YAML front matter card, inline
  image previews (local images from the menu, Ctrl+V, or drag-and-drop are
  stored in a sibling `<document>.assets/` folder), cleanup that moves
  unreferenced images into `<document>.assets/.sodamd-trash/` without deleting
  them, and typeset math for inline and display formulas with a TeX subset
  (including matrices, `cases`, `aligned`, and similar environments).
- **Focused writing**: source, focus, typewriter, and read-only modes; undo and
  redo, find and replace, and Enter continuation with hanging indents for
  lists, tasks, and blockquotes; an editor context menu, a floating format
  strip over the selection, a `/` quick-insert popup at the start of a line,
  and delimiters that wrap the selection as you type them.
- **Workspaces and navigation**: drag-to-reorder tabs, multiple windows, a file
  tree, a document outline that follows scrolling, command palette (75
  commands), folder search, version history, recent files, and drag-and-drop
  opening.
- **Export and printing**: GFM HTML export with local images inlined as data
  URIs; A4 PDF export with embedded Inter, Noto Sans SC, JetBrains Mono, and
  Noto Emoji (selectable, searchable text); on Windows, it can also print
  through the system PDF handler.
- **Dependable local editing**: BOM / chardetng / UTF-8 encoding detection with
  encoding-preserving writes, LF/CRLF switching, atomic saves, file watching
  with external-change detection, unsaved-changes prompts, optional autosave,
  and crash recovery.
- **Themes and language**: 65 generated CSS color presets plus Light and Dark
  base appearances; zoom the whole interface to 50%–200% with Ctrl+wheel or
  keyboard shortcuts; clickable status bar badges switch the line ending and
  reset the zoom; and the UI switches between English and Chinese with the
  choice remembered. Every font is embedded with the app (OFL).
- **Desktop window**: a borderless window with its own title bar buttons; on
  Windows it has native resize borders, Aero Snap, and the system drop shadow.
- **Windows installer**: packaged with Inno Setup, with an optional desktop
  shortcut and optional `.md` / `.markdown` file associations.

## Requirements

- Rust stable (2024 edition, requires Rust 1.98 or newer)
- A desktop session for running the GUI; Windows is the primary development
  platform, and CI builds and tests on both Ubuntu and Windows

## Build and run

```sh
cargo build --workspace
cargo run --bin sodamd                # empty editor
cargo run --bin sodamd -- README.md    # open a file at startup
cargo run --bin sodamd -- docs/        # open a folder as the workspace
```

## Windows installer

The app is packaged with [Inno Setup](https://jrsoftware.org/isinfo.php)
(`packaging/windows/SodaMD.iss`). After the full CI passes,
`.github/workflows/release.yml` builds `target/release/sodamd.exe` and produces
`SodaMD-<version>-setup.exe` together with `SHA256SUMS.txt`:

- Pushing a `v*` tag publishes a GitHub Release with the installer and its
  checksum. The tag version must equal the workspace version, and its commit
  must be in `origin/main` history.
- Manually running the workflow only uploads the build artifacts under the
  name `SodaMD-windows-installer`; it does not create a Release.

The installer script defaults to `{autopf}\SodaMD` (Inno Setup's standard
administrator installation). The desktop shortcut and Markdown file
associations are opt-in; associations are written to the current user's
registry (`HKCU`). The installer targets x64-compatible Windows, and its
wizard follows the system display language in English, Simplified Chinese, or
Traditional Chinese. On upgrade it removes the legacy ColaMD executable, its
shortcuts, and its file-association registry entries.

## Quality gates

Every change must pass the same four gates locally and in CI
(`.github/workflows/ci.yml`):

| Gate | Command |
|---|---|
| Format | `cargo fmt --all -- --check` |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| Test | `cargo test --workspace` |
| Build | `cargo build --workspace` |

CI additionally runs `--locked` release-mode tests, rustdoc with warnings
denied (`-D warnings`), the MSRV 1.98 check, unused-dependency checking with
cargo-machete, workflow linting with actionlint, line coverage (≥ 76%),
`cargo audit` / `cargo deny` dependency and license checks, and a Windows
installer dry run. The aggregate `CI gate` check is required on `main` and
requires the branch to be up to date; releases only publish after the same CI
passes. Dependabot opens weekly dependency-update pull requests, and
`.github/workflows/audit.yml` runs a RustSec audit every day.

GFM conformance is locked down by tests: block-tree round-trip is 672/672
(100%), and GFM HTML export passes 664/672 (98.81%) with an assertion floor
of 664. Neither baseline may decrease.

## Workspace

The repository root is a single Cargo workspace with six crates under
`crates/`:

| Crate | Role |
|---|---|
| `sodamd-app` | Application shell and egui editor: windows, menus, tabs, sidebar, shortcuts, theme wiring, Chinese/English UI, PDF export |
| `sodamd-document` | Block-tree model (used only by the GFM conformance corpus), outline, version history; undo/redo is handled by the editor's egui `TextEdit` |
| `sodamd-markdown` | pulldown-cmark parsing/serialization, HTML export, GFM conformance |
| `sodamd-fs` | Encoding detection, atomic writes, file watching, directory operations |
| `sodamd-theme` | Design-token `Tokens` and build.rs-generated theme presets |
| `sodamd-config` | Settings persistence |

Dependencies flow one way: `app` → everything; `markdown` → `document`;
`fs` and `config` stay as close as possible to `std` and `serde`.

## Project layout

```text
.
├── assets/        # embedded fonts (OFL licenses + checksums), icons, 65 themes
├── crates/        # the six Cargo workspace members
├── docs/          # handoff notes, docs index, design/implementation plans, benchmarks, samples
├── packaging/     # Inno Setup script for the Windows installer
├── scripts/       # performance-baseline corpus and measurement scripts
├── .github/       # CI, release and audit workflows, Dependabot, issue/PR templates
├── AGENTS.md      # working instructions for contributors and coding agents
├── CONTRIBUTING.md / SECURITY.md / CODE_OF_CONDUCT.md
├── CHANGELOG.md   # release history
├── deny.toml / .cargo/ # dependency audit and license policy
└── Cargo.toml     # workspace definition
```

## Documentation

- [docs/README.md](docs/README.md) — documentation index
- [docs/HANDOFF.md](docs/HANDOFF.md) — project status, recent changes, known limitations, technical notes
- [docs/HANDOFF_PROMPT.md](docs/HANDOFF_PROMPT.md) — handoff prompt for a new agent
- [docs/DOMAIN.md](docs/DOMAIN.md) — domain language, ownership boundaries, and core invariants (DDD-lite reference)
- [CI/CD strengthening design](docs/plans/2026-12-22-cicd-pipeline-design.md) / [implementation plan](docs/plans/2026-12-22-cicd-pipeline.md) — completed pipeline design and implementation record
- Performance baselines: [initial debug baseline](docs/benchmarks/2026-12-23-baseline.md) · [release root cause and clean close](docs/benchmarks/2026-12-23-release-profile.md) · [segmented viewport virtualization](docs/benchmarks/2026-12-24-viewport-virtualization.md) — startup time, working set, and close; see [scripts/bench/README.md](scripts/bench/README.md) for measurement scope
- [AGENTS.md](AGENTS.md) — repository conventions for humans and AI agents
- [CONTRIBUTING.md](CONTRIBUTING.md) — development setup and pull-request process
- [SECURITY.md](SECURITY.md) / [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) — security reporting and code of conduct
- [CHANGELOG.md](CHANGELOG.md) — notable changes
- [assets/fonts/README.md](assets/fonts/README.md) — embedded-font sources, licenses, and SHA-256 checksums

## License

This repository itself is licensed under MITNC-1.0. See [LICENSE](LICENSE).
