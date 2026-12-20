# ColaMD

[![CI](https://github.com/TheQYQ/ColaMD/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/TheQYQ/ColaMD/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

ColaMD is a Typora-style, what-you-see-is-what-you-get Markdown editor for the
desktop, written entirely in Rust. No Chromium, no Electron, and no GPL
dependencies.

The GUI is migrating from [iced](https://github.com/iced-rs/iced) 0.14 to
[egui](https://github.com/emilk/egui) 0.29 + eframe: the new shell lives in
`crates/app/src/bin/colamd_egui/`, while the iced binary `colamd` stays the
default until the two reach feature parity.

## Features

- WYSIWYG Markdown editing with hidden inline markers and syntax-colored blocks
- Tabs, file-tree sidebar, document outline, command palette, find & replace,
  cross-file search, and version history
- Encoding detection (BOM/chardetng/UTF-8), atomic writes, and external-change
  protection with conflict handling
- Crash recovery for unsaved buffers, light/dark themes, and an English/Chinese UI

## Requirements

- Rust stable (2024 edition, requires Rust 1.85 or newer)
- A desktop session for running the GUI; Windows is the primary development
  platform and CI also builds and tests on Linux

## Build and run

```sh
cargo build --workspace
cargo run --bin colamd                 # iced shell (current default)
cargo run --bin colamd_egui            # egui shell (migration in progress)
cargo run --bin colamd -- README.md    # open a file at startup
cargo run --bin colamd -- docs/        # open a folder as the workspace
```

## Windows installer

The egui shell is packaged with Inno Setup (`packaging/windows/ColaMD.iss`).
`.github/workflows/release.yml` builds
`target/release/colamd_egui.exe` and wraps it into `ColaMD-<version>-setup.exe`:
push a `v*` tag to publish it as a GitHub Release, or run the workflow
manually to download it as a build artifact.

## Quality gates

Every change must pass the same four gates locally and in CI
(`.github/workflows/ci.yml`):

| Gate | Command |
|---|---|
| Format | `cargo fmt --all -- --check` |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| Test | `cargo test --workspace` |
| Build | `cargo build --workspace` |

## Workspace

The repository root is a single Cargo workspace with seven crates under
`crates/`:

| Crate | Role |
|---|---|
| `colamd-app` | Application shell: windows, menus, tabs, sidebar, shortcuts, i18n |
| `colamd-editor` | Editing kernel: custom widget, cursor/selection, IME, decorations |
| `colamd-document` | Block-tree model, undo/redo, outline, version history |
| `colamd-markdown` | pulldown-cmark parsing/serialization, HTML export, GFM conformance |
| `colamd-fs` | Encoding detection, atomic writes, file watching, directory operations |
| `colamd-theme` | Design tokens and generated theme presets |
| `colamd-config` | Settings persistence |

Dependencies flow one way: `app` → everything; `editor` → `document`;
`markdown` → `document`; `fs`/`config` stay close to `std` and `serde`.

## Project layout

```
.
├── assets/        # embedded fonts (OFL), icons, theme stylesheets
├── crates/        # Cargo workspace members
├── docs/          # handoff notes and sample documents
├── packaging/     # Inno Setup script for the Windows installer
├── .github/       # CI, issue forms and pull-request template
├── AGENTS.md      # working instructions for contributors and coding agents
└── Cargo.toml     # workspace definition
```

## Documentation

- [docs/HANDOFF.md](docs/HANDOFF.md) - project status, known issues, technical notes
- [docs/HANDOFF_PROMPT.md](docs/HANDOFF_PROMPT.md) - prompt for handing the project to a new agent
- [AGENTS.md](AGENTS.md) - repository conventions every contributor should follow
- [CONTRIBUTING.md](CONTRIBUTING.md) - development setup and pull-request process
- [CHANGELOG.md](CHANGELOG.md) - notable changes

## License

MIT - see [LICENSE](LICENSE). The bundled fonts are licensed under the SIL Open
Font License; see `assets/fonts/`.
