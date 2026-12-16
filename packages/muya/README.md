<p align="center"><img src="./docs/logo.jpg" alt="muya" height="150"></p>

<p align="center"><b>Muya</b> — a standalone Markdown editor for the web, extracted from <a href="https://github.com/TheQYQ/ColaMD">ColaMD</a>.</p>

> Status: Muya is still under active development. APIs may change between minor versions and it is not yet recommended for production use.

## Features

- **CommonMark + GFM** blocks: paragraphs, ATX/Setext headings, bullet/ordered/task lists, code fences, tables, block quotes, horizontal rules, raw HTML, images. Parser baseline tracked against CommonMark 0.31 and GFM 0.29-gfm — currently **CommonMark 88.0% / GFM 86.6%** (see `packages/muya/test/spec/conformance.md`).
- **Inline formats** with a floating toolbar, plus optional super/subscript, footnotes, front matter, and inline math.
- **Footnotes** end-to-end: `[^id]` references and `[^id]: …` definitions render with an interactive footnote tool and backref anchors on export.
- **Reference links and images**: `[text][ref]` / `![alt][ref]` resolve from `[ref]: url "title"` definitions on both render and round-trip.
- **Code block line numbers** — opt in with `codeBlockLineNumbers: true` to render gutters alongside fenced/indented code (and previewable blocks).
- **Diagrams & rich content**: [KaTeX](https://katex.org/) math, [Mermaid](https://mermaid.js.org/), [Vega/Vega-Lite](https://vega.github.io/), [PlantUML](https://plantuml.com/), and [Prism](https://prismjs.com/) syntax highlighting in code blocks.
- **Markdown ↔ HTML** round-trip via [`marked`](https://github.com/markedjs/marked) (read path) and [`turndown`](https://github.com/mixmark-io/turndown) + `joplin-turndown-plugin-gfm` (write path). `MarkdownToHtml` is exposed as a standalone utility; output passes through [DOMPurify](https://github.com/cure53/DOMPurify) (`sanitizeHyperlink` + `isValidAttribute`) for XSS-safe rendering.
- **Search and replace** with regex support, plus undo/redo history.
- **Viewport virtualization** — with the `virtualize` option (on by default) only the blocks near the visible band stay in the DOM; the rest become exact-height placeholders and are materialized on scroll. The block tree itself stays complete, so paths, undo and `queryBlock` keep their semantics. The sweep is effective **from the first paint**: it is re-scheduled in the next animation frame after a (re-)mount, because a sweep asked for before the container has a layout measures every height as 0 and detaches nothing.
- **O(1) keystroke path** — a block's position among its siblings (`LinkedList.offset`, needed by every block's `path` getter) is cached on the node and invalidated by the owning list's revision, so typing no longer re-materializes the whole sibling list per keystroke. Measured on a 1 MB document (14,392 top-level blocks): the engine's `edit+flush` hot path went from 1.7 ms to 0.1 ms per keystroke (−94%).
- **i18n** out of the box: 10 locales ship with the package — English, Simplified and Traditional Chinese, Japanese, Korean, Spanish, French, German, Portuguese, Turkish.
- **JSON state model** built on [`ot-json1`](https://github.com/ottypes/json1) / [`ot-text-unicode`](https://github.com/ottypes/text-unicode) — wire it up to your own transport for collaborative editing.
- **TypeScript first** — types ship in the package, no extra `@types/*` install needed.

## Installation

```sh
npm install @muyajs/core
# or
pnpm add @muyajs/core
```

The package ships ESM (`lib/es`), CJS (`lib/cjs`), UMD (`lib/umd`), the full TypeScript declarations (`lib/types`), and the editor stylesheet (`lib/style.css`). Importing it does not require a bundler: the module graph loads cleanly under plain Node ≥ 20.19 (verified for both `require` and `import`). That said:

- **Interactive editing needs a browser** (a real `window`/`document`), typically through a bundler (Vite, webpack, esbuild, …).
- **`renderToStaticHTML` in Node needs a DOM at call time**: sanitization goes through DOMPurify, whose default instance has no `sanitize` without a `window`. Rendering in Node therefore requires a jsdom-backed DOM injection, which is not wired up yet — until then, render server-side inside a DOM-provided environment.

## Quick start

```ts
import {
    CodeBlockLanguageSelector,
    EmojiSelector,
    FootnoteTool,
    ImageEditTool,
    ImageResizeBar,
    ImageToolBar,
    InlineFormatToolbar,
    LinkTools,
    Muya,
    ParagraphFrontButton,
    ParagraphFrontMenu,
    ParagraphQuickInsertMenu,
    PreviewToolBar,
    TableColumnToolbar,
    TableDragBar,
    TableRowColumMenu,
    zhCN,
} from '@muyajs/core';

import '@muyajs/core/lib/style.css';

// 1. Register the UI plugins you need (once, globally on the class).
Muya.use(EmojiSelector);
Muya.use(FootnoteTool);
Muya.use(InlineFormatToolbar);
Muya.use(ImageToolBar);
Muya.use(ImageResizeBar);
Muya.use(ImageEditTool, {
    imagePathPicker: async () => '/path/to/image.png',
    imageAction: async () => 'https://example.com/uploaded.png',
});
Muya.use(CodeBlockLanguageSelector);
Muya.use(LinkTools, {
    jumpClick: (linkInfo) => {
        const href = linkInfo?.href;
        if (href && /^https?:\/\//.test(href))
            window.open(href, '_blank', 'noopener,noreferrer');
    },
});
Muya.use(ParagraphFrontButton);
Muya.use(ParagraphFrontMenu);
Muya.use(ParagraphQuickInsertMenu);
Muya.use(TableColumnToolbar);
Muya.use(TableDragBar);
Muya.use(TableRowColumMenu);
Muya.use(PreviewToolBar);

// 2. Create the editor against an existing DOM node.
const container = document.querySelector('#editor') as HTMLElement;
const muya = new Muya(container, {
    markdown: '# Hello, Muya',
    footnote: true,
    codeBlockLineNumbers: true,
});

// 3. Optional: switch the UI language before init.
muya.locale(zhCN);

// 4. Boot. Nothing renders until init() runs.
muya.init();
```

A complete example, including a Vite project setup, lives under [`examples/`](./examples).

## API at a glance

The `Muya` instance returned from `new Muya(el, options)` exposes:

| Method                                                 | Purpose                                                                                                                                                                                             |
| ------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `init()`                                               | Mount the editor and instantiate registered UI plugins.                                                                                                                                             |
| `locale(localeObject)`                                 | Switch the UI locale. Use one of the bundled exports (`en`, `zhCN`, `zhTW`, `ja`, `ko`, `es`, `fr`, `de`, `pt`, `tr`) or supply your own.                                                           |
| `getMarkdown()`                                        | Serialize the current document to Markdown.                                                                                                                                                         |
| `getMarkdownLive()`                                    | Same string as `getMarkdown()`, but serialized from the live tree without the defensive deep clone. Only read the result inside the current synchronous stack — do not retain it.                   |
| `getState()`                                           | Return the underlying JSON state (the source of truth).                                                                                                                                             |
| `flush()`                                              | Apply the edits queued in the engine's animation frame right now, instead of on the next frame. Call it before swapping the document out (e.g. a tab switch) so a same-frame keystroke is not lost. |
| `setContent(content, autoFocus?)`                      | Replace the document with Markdown (`string`) or `TState[]`.                                                                                                                                        |
| `undo()` / `redo()`                                    | Step through the history stack.                                                                                                                                                                     |
| `search(value, opts?)`                                 | Run a search; `opts` includes `{ isRegexp, isCaseSensitive, isWholeWord, selectHighlight }`.                                                                                                        |
| `find('previous' \| 'next')`                           | Move the active match.                                                                                                                                                                              |
| `replace(value, { isSingle, isRegexp })`               | Replace the active match or all matches.                                                                                                                                                            |
| `selectAll()`                                          | Select the entire document.                                                                                                                                                                         |
| `getTOC()`                                             | Snapshot the current heading outline as `Array<{ level, text, slug }>`.                                                                                                                             |
| `on(event, fn)` / `off(event, fn)` / `once(event, fn)` | Subscribe to editor events.                                                                                                                                                                         |
| `destroy()`                                            | Tear down the editor and free DOM listeners.                                                                                                                                                        |

Standalone utilities exported from the package root:

| Export                                       | Purpose                                                                                                               |
| -------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| `MarkdownToHtml`                             | Server-safe Markdown → HTML class (`new MarkdownToHtml(md).generate()`).                                              |
| `renderToStaticHTML(stateOrMarkdown, opts?)` | One-shot static HTML renderer; pass `{ sanitize: false }` only for trusted input (parser conformance tests use this). |

Useful events emitted on the editor:

| Event              | Payload                                                                                                                                                          |
| ------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `json-change`      | OT operations describing the latest document mutation. The full state can be read back via `muya.getState()` or serialized to Markdown via `muya.getMarkdown()`. |
| `selection-change` | New selection (`{ anchor, focus, path }`).                                                                                                                       |
| `focus` / `blur`   | Fired when the contenteditable surface gains or loses focus.                                                                                                     |

The full set of constructor options (font size, list defaults, math/footnote toggles, front matter delimiters, Mermaid/Vega themes, etc.) is described by `IMuyaOptions` in [`packages/muya/src/types.ts`](./src/types.ts); defaults live in `MUYA_DEFAULT_OPTIONS` in [`packages/muya/src/config/index.ts`](./src/config/index.ts). Two options are worth calling out:

- **`virtualize`** (default `true`) — window the DOM to the visible band; see the feature list above. Set it to `false` to keep every block mounted.
- **`plugins`** — per-instance UI plugins, as `[{ plugin, options }]`. They are merged with the globally registered ones (`Muya.use()`) during `init()`; when a per-instance entry shares a name with a global one, the per-instance entry wins, so one editor instance can override a plugin without affecting the others.

## Bundled UI plugins

Plugins are floating tools/menus that you opt into with `Muya.use(Plugin, options?)`. All 17 of them live under `packages/muya/src/ui/` and are exported from the package root:

| Plugin                                                    | What it does                                                                                                                                                                                                                                       |
| --------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `InlineFormatToolbar`                                     | Bold / italic / link / etc. toolbar that follows the selection.                                                                                                                                                                                    |
| `EmojiSelector`                                           | `:` trigger emoji picker.                                                                                                                                                                                                                          |
| `CodeBlockLanguageSelector`                               | Language picker inside fenced code blocks.                                                                                                                                                                                                         |
| `ImageToolBar`, `ImageResizeBar`, `ImageEditTool`         | Image-related affordances; `ImageEditTool` accepts `imagePathPicker` and `imageAction` callbacks for upload flows.                                                                                                                                 |
| `ImagePathPicker`                                         | Floating autocomplete dropdown that suggests local image paths while the `src` of an image is edited in `ImageEditTool`. The suggestion list comes from the host's `imagePathAutoComplete` option; muya only renders it and reports the selection. |
| `LinkTools`                                               | Hover toolbar over native `<a>`, markdown links, and reference links. Takes a `jumpClick` callback to control jump-out behavior.                                                                                                                   |
| `FootnoteTool`                                            | Floating popover for editing footnote definitions; requires the `footnote: true` editor option.                                                                                                                                                    |
| `ParagraphFrontButton`, `ParagraphFrontMenu`              | The handle and menu that appear to the left of the active block.                                                                                                                                                                                   |
| `ParagraphQuickInsertMenu`                                | The `/` slash-command menu for inserting blocks.                                                                                                                                                                                                   |
| `TableColumnToolbar`, `TableDragBar`, `TableRowColumMenu` | Table editing affordances.                                                                                                                                                                                                                         |
| `TableChessboard`                                         | The row/column picker grid used to insert a table with a chosen size.                                                                                                                                                                              |
| `PreviewToolBar`                                          | Tools shown over previewable blocks (math, Mermaid, etc.).                                                                                                                                                                                         |

`examples/src/main.ts` is the canonical reference for which plugins to register for a fully-featured editor.

## Architecture

```
Muya
├── EventCenter        custom pub/sub for editor-internal + user events
├── Editor             owns runtime modules and routes DOM events
│   ├── JSONState      ot-json1 document, source of truth
│   ├── InlineRenderer custom lexer + snabbdom virtual DOM
│   ├── Selection      live selection bridged to the JSON path
│   ├── Search         regex search + highlight overlay
│   ├── Clipboard      paste/copy bridging via turndown / marked
│   ├── History        OT-aware undo/redo stack
│   └── ScrollPage     root block of the tree
├── Ui                 registry of floating tools/menus (toolbars, pickers)
└── I18n               locale dispatcher
```

The block tree under `ScrollPage` is built from `TreeNode → Parent → (Content | Format)`. Each concrete block lives in `packages/muya/src/block/{commonMark,gfm,extra,content}/` and is registered in `src/block/index.ts::registerBlocks()`. Markdown serialization is handled in `src/state/{markdownToState,stateToMarkdown,markdownToHtml,htmlToMarkdown}.ts`.

Inline edits are encoded as `ot-text-unicode` operations nested inside `ot-json1` operations, so the entire document, including inline runs, is OT-ready — connect your own transport and you have collaborative editing.

For a deeper, file-level walkthrough see [`ENGINE_GUIDE.md`](./ENGINE_GUIDE.md).

## Project structure

`@muyajs/core` lives in the `packages/muya/` directory of the [ColaMD](https://github.com/TheQYQ/ColaMD) pnpm monorepo (the desktop app is `packages/desktop/`, the editor engine is `packages/muya/`). Inside the package:

```
packages/muya/
├── src/               @muyajs/core TypeScript source (public entry: src/index.ts)
├── test/spec/         CommonMark / GFM conformance suites + the locked baseline
├── e2e/               muya-e2e — Playwright real-browser suite (its own workspace)
├── examples/          muya-examples — Vite vanilla-TS demo, consumes the engine via workspace:*
├── docs/              logo, roadmap, JSON state reference, perf notes
├── ENGINE_GUIDE.md    agent-oriented architecture and conventions guide
└── CHANGELOG.md       release notes for the published package
```

Engines: Node **≥20.19.0** (the `engines` pin in `package.json`), pnpm ≥10 (the repo pins `pnpm@10.33.4`). Build target is `chrome70`. The package has no commit hooks, commit linting or release tooling of its own — see [`ENGINE_GUIDE.md`](./ENGINE_GUIDE.md) for what the monorepo does and does not wire up here.

## Development

```sh
pnpm install
pnpm -C packages/muya/examples dev:demo   # boots the examples Vite dev server
```

Useful local commands (run them from the repo root; they are package scripts of `packages/muya/package.json`):

| Command                                                         | What it runs                                                                                               |
| --------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `pnpm -C packages/muya build`                                   | `tsc && vite build` — emits `lib/{es,umd,cjs,types}`.                                                      |
| `pnpm -C packages/muya test` / `pnpm -C packages/muya coverage` | Vitest unit tests (co-located under `src/**/__tests__/`).                                                  |
| `pnpm -C packages/muya test:spec`                               | CommonMark 0.31 + GFM 0.29-gfm conformance suites (`test:spec:commonmark` / `test:spec:gfm` scope to one). |
| `pnpm -C packages/muya test:perf`                               | The keystroke / render microbenchmarks — measurement, not a regression gate.                               |
| `pnpm -C packages/muya lint` / `pnpm -C packages/muya lint:fix` | ESLint (antfu config) over `src` and `test`.                                                               |
| `pnpm -C packages/muya lint:types`                              | `tsc --noEmit`.                                                                                            |
| `pnpm -C packages/muya lint:css`                                | Stylelint over `src/**/*.css`.                                                                             |
| `pnpm -C packages/muya check-circular`                          | `madge --circular` against the public entry — CI enforces this.                                            |
| `pnpm -C packages/muya/e2e e2e`                                 | Playwright end-to-end suite (Chromium / Firefox / WebKit).                                                 |

The package keeps its own toolchain: the root ESLint ignores `packages/muya/**`, so lint it with `pnpm -C packages/muya lint`. The monorepo root also runs lint-staged on commit, but its globs only cover `packages/desktop/**` — nothing in this package is auto-formatted for you.

## Build

```sh
pnpm -C packages/muya build
```

Vite produces three formats (`lib/es/index.js`, `lib/umd/index.js`, `lib/cjs/index.js`) and `vite-plugin-dts` emits declarations to `lib/types/`. The `publishConfig.exports` map in `packages/muya/package.json` is what npm consumers see after publish; the dev-time `exports` map points at `src/index.ts` so workspace consumers like `examples/` can import the TypeScript source directly.

## Publishing

`@muyajs/core` is **not published from this repository** — the monorepo publishes the ColaMD desktop app, and the engine package has no release workflow of its own (see [`ENGINE_GUIDE.md`](./ENGINE_GUIDE.md)). If you publish it yourself, the layout is:

```sh
# 1. Quality gates (also runs in CI)
pnpm -C packages/muya lint
pnpm -C packages/muya lint:types
pnpm -C packages/muya test
pnpm -C packages/muya check-circular

# 2. Clean rebuild (lib/ is gitignored; never publish a stale build)
rm -rf packages/muya/lib
pnpm -C packages/muya build

# 3. Publish (pnpm, not npm — see the note below)
pnpm --filter @muyajs/core publish --tag latest --access public --no-git-checks
```

`pnpm publish` will prompt for an npm 2FA one-time password by opening a browser auth flow. If publishing breaks mid-flight (network/OTP/timeout) after the version was already bumped, retry just the upload.

**Publish with pnpm, never npm.** The workspace `exports` point at `./src/index.ts` (source, for the monorepo) and `publishConfig` rewrites them to `lib/` — pnpm applies that substitution; npm does **not**, so an npm-published tarball would declare `exports` pointing at files that `files: ["lib"]` never ships, and every import would fail.

## Recent updates

**v0.2.0** — the current engine version (`packages/muya/package.json`). Two batches landed in it.

_The colamd-muya backport batch_ — 22 PRs (#208–#230) ported the upstream colamd muya tree onto `@muyajs/core` end-to-end:

- New surface: footnote block + tool, reference links/images, `LinkTools`, `getTOC()` public API, `focus` / `blur` events, code block line numbers, image small-image + inline resize-bar suppression.
- Parser conformance: CommonMark 0.31 and GFM 0.29-gfm fixture runners (`pnpm -C packages/muya test:spec`) with a locked baseline (CommonMark 88.0% / GFM 86.6%, 2026-09-26) and a regression gate via `expected-failures.json`.
- Hardening: XSS protections (hyperlink + Mermaid + code-block + langInput input via DOMPurify), normalizeTable crash fix, loadImageAsync failure cache, `stateToMarkdown` serialization baseline, clipboard/paste/copy corrections, editor cursor / IME / autopair / table navigation fixes, EventCenter listener-leak + once-iteration fix.

_The performance batch_ — the keystroke path and the render path:

- **O(1) sibling index.** `LinkedList.offset(node)` caches the position on the node, keyed by the owning list's id and revision; `insertBefore` / `remove` bump that revision, so a structural change invalidates the cached indexes while a pure text edit does not. `find` / `map` / `forEach` / `forEachAt` / `reduce` no longer materialize the sibling list (the old `map` was quadratic), and `visibleLength` reuses one module-level `Intl.Segmenter` and counts the segments in place. Measured on a 1 MB document (14,392 top-level blocks): the engine's `edit+flush` hot path 1.7 ms → 0.1 ms per keystroke (−94%).
- **Virtualization from the first paint.** `ScrollPage._scheduleSweepAfterLayout()` re-runs the sweep in the next animation frame after a (re-)mount, when the container finally has a layout — before that frame is painted. The caret's block is pinned (`virtualizer.pin()`) so the sweep cannot take the visible caret with it. Measured on a 1 MB document opened without scrolling: live DOM nodes 73,519 → 7,901, keystroke wall clock 51.0 ms → 12.3 ms.
- Tests: 225 unit-test files / 1,516 tests, plus the CommonMark / GFM conformance suites (1,359 examples).

See [`CHANGELOG.md`](./CHANGELOG.md) for the full per-PR list.

## Roadmap

See [`docs/ROADMAP.md`](./docs/ROADMAP.md) for the long-running roadmap (TypeScript migration, browser-compatibility goals, docs site, CI/CD, tests). Short-term release notes live in [`CHANGELOG.md`](./CHANGELOG.md).

## FAQ

**What is the relationship between ColaMD and Muya?**

Muya is derived from ColaMD. The team's goal is for Muya to live outside the desktop app so it can power web editors as well; the Electron-specific assumptions have been progressively peeled away.

**Does the Muya version track ColaMD's version?**

No, the two version numbers are independent.

## Built with Muya

- [ColaMD](https://github.com/TheQYQ/ColaMD) — next-generation Markdown editor for macOS, Windows, and Linux.
- [MindBox](https://www.mindbox.cc/) — note-taking app with first-class Markdown support.

## License

MIT © [Jocs](https://github.com/Jocs) — the full text lives in the [repository root](https://github.com/TheQYQ/ColaMD/blob/develop/LICENSE).
