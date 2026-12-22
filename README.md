# ColaMD

[![CI](https://github.com/TheQYQ/ColaMD/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/TheQYQ/ColaMD/actions/workflows/ci.yml)
[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)

ColaMD is a Typora-style, what-you-see-is-what-you-get Markdown editor for the
desktop, written entirely in Rust. No Chromium, no Electron, and no GPL
dependencies.

The GUI is built with [egui](https://github.com/emilk/egui) 0.29 + eframe
(`crates/app/src/bin/colamd/`).

## Features

- WYSIWYG Markdown editing with hidden inline markers and syntax-colored blocks
- Tabs, file-tree sidebar, document outline, command palette, find & replace,
  cross-file search, and version history
- Encoding detection (BOM/chardetng/UTF-8), atomic writes, and external-change
  protection with conflict handling
- Crash recovery for unsaved buffers, light/dark themes, and an English/Chinese UI

## Requirements

- Rust stable (2024 edition, requires Rust 1.98 or newer)
- A desktop session for running the GUI; Windows is the primary development
  platform and CI also builds and tests on Linux

## Build and run

```sh
cargo build --workspace
cargo run --bin colamd                # the editor
cargo run --bin colamd -- README.md    # open a file at startup
cargo run --bin colamd -- docs/        # open a folder as the workspace
```

## Windows installer

The app is packaged with Inno Setup (`packaging/windows/ColaMD.iss`).
`.github/workflows/release.yml` builds
`target/release/colamd.exe` and wraps it into `ColaMD-<version>-setup.exe`:
push a `v*` tag to publish it as a GitHub Release, or run the workflow
manually to download it as a build artifact.
The release also publishes `SHA256SUMS.txt` next to the installer.

## Quality gates

Every change must pass the same four gates locally and in CI
(`.github/workflows/ci.yml`):

| Gate | Command |
|---|---|
| Format | `cargo fmt --all -- --check` |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| Test | `cargo test --workspace` |
| Build | `cargo build --workspace` |

CI (`.github/workflows/ci.yml`) additionally runs `--locked` checks,
release-mode tests, rustdoc with warnings denied, MSRV 1.98, unused-dependency
and workflow linting, line coverage (≥ 75%), dependency audit / `cargo deny`,
and a Windows installer dry run. The aggregate `CI gate` check is required on
`main`; releases only publish after the same CI passes. Dependabot proposes
weekly dependency updates, and `.github/workflows/audit.yml` audits RustSec
advisories daily.

## Workspace

The repository root is a single Cargo workspace with six crates under
`crates/`:

| Crate | Role |
|---|---|
| `colamd-app` | Application shell: windows, menus, tabs, sidebar, shortcuts, i18n |
| `colamd-document` | Block-tree model, undo/redo, outline, version history |
| `colamd-markdown` | pulldown-cmark parsing/serialization, HTML export, GFM conformance |
| `colamd-fs` | Encoding detection, atomic writes, file watching, directory operations |
| `colamd-theme` | Design tokens and generated theme presets |
| `colamd-config` | Settings persistence |

Dependencies flow one way: `app` → everything; `markdown` → `document`;
`fs`/`config` stay close to `std` and `serde`.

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

- [docs/HANDOFF.md](docs/HANDOFF.md) - project status, known limitations, technical notes
- [docs/HANDOFF_PROMPT.md](docs/HANDOFF_PROMPT.md) - prompt for handing the project to a new agent
- [AGENTS.md](AGENTS.md) - repository conventions every contributor should follow
- [CONTRIBUTING.md](CONTRIBUTING.md) - development setup and pull-request process
- [CHANGELOG.md](CHANGELOG.md) - notable changes

## License

ColaMD's own code and original project assets are licensed under MITNC-1.0
(`LicenseRef-MITNC-1.0`) - see [LICENSE](LICENSE). This is not an OSI open-source
license because it excludes the parties defined in Section 2. Earlier releases
remain available under the MIT terms already granted for those releases.
Third-party dependencies remain under their original licenses, and the bundled
fonts are licensed under the SIL Open Font License; see `assets/fonts/`.
