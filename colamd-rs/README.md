# ColaMD — Rust Rewrite

Complete rewrite of ColaMD in Rust: [iced](https://github.com/iced-rs/iced) + [cosmic-text](https://github.com/pop-os/cosmic-text). No Chromium, no Electron, no GPL dependencies.

## Build & Run

```sh
cd colamd-rs
cargo run --bin colamd
```

## Gates (matches CI)

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace
```

## Workspace

| Crate | Role |
|---|---|
| `app` | Binary: iced application, window, app shell |
| `editor` | Editing kernel: custom widget, selection, IME, display map |
| `document` | Block tree model, operations, undo/redo |
| `markdown` | pulldown-cmark parse, serialize |
| `fs` | Encoding detection, atomic writes, file watching |
| `theme` | Theme model + loader |
| `config` | Settings + keybindings |

## Phases

- **Phase 0** ✅ — Workspace scaffold, iced window, CI leg
- **Phase 1** — Text kernel: ropey buffer, cursor/selection, keyboard input (incl. IME), cosmic-text shaping, scrolling, undo/redo
- **Phase 2** — Markdown block model: pulldown-cmark parse → block tree, block rendering, serialization round-trip, CommonMark/GFM conformance corpus
- **Phase 3** — File ops: rfd dialogs, encoding detection, atomic writes, recent files, notify watching
- **Phase 4** — WYSIWYG polish: inline rendering (marker hiding), tables, images, syntax highlighting, auto-pair
- **Phase 5** — App shell: tabs, sidebar, settings, keybindings, themes, command palette
- **Phase 6+** — Version history, search, export, spellcheck, i18n (math/diagrams cut from MVP)
