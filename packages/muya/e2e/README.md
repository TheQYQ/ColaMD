# `muya-e2e`

Playwright end-to-end test suite for `@muyajs/core`. Real-browser tests that exercise muya's contenteditable surface, floating UI plugins, KaTeX / Mermaid rendering, and public API — the things `happy-dom` unit tests can't cover.

## Layout

```
e2e/
├── host/              # Minimal SUT (system-under-test) page
│   ├── index.html     # #editor + toolbar buttons (#undo, #search, …)
│   ├── main.ts        # Registers all UI plugins, exposes window.muya
│   └── style.css
├── vite.config.ts     # Vite dev server, port 5174 (avoids examples 5173)
├── playwright.config.ts
├── types.d.ts         # Augments Window.muya?: Muya for evaluate callbacks
└── tests/
    ├── fixtures/      # Auto-wait-for-muya-init fixture
    ├── helpers/       # selectors / keyboard / api wrappers
    ├── a11y/          # axe-core scans
    ├── blocks/        # block types: frontmatter, html, reference links, footnotes, …
    ├── diagrams/      # mermaid / plantuml / vega-lite / flowchart / sequence
    ├── drag/          # table drag bar, paragraph reorder, image resize
    ├── edges/         # empty & tiny documents
    ├── editing/       # undo/redo, selection, search/replace, clipboard
    ├── export/        # MarkdownToHtml static export
    ├── i18n/          # locale switching
    ├── inline/        # IFT, emoji, links, shortcuts
    ├── options/       # autopair, focus mode, spellcheck, disable-html, code font
    ├── security/      # XSS / sanitization
    ├── smoke/         # P0 boot + public API
    ├── stability/     # listener leak, perf smoke, undo wedge
    ├── typing/        # block creation via typing/slash menu
    └── ui/            # slash menu, paragraph-front, image, footnote, code lang
```

71 spec files as of 2026-12-16. The host page is self-contained: it does not depend on `examples/`, so the two can move independently.

## Running locally

`packages/muya/e2e` is its own pnpm workspace (`muya-e2e`). The repository root has **no** `e2e` script — run the suite through the workspace filter:

```sh
pnpm install                              # one-time, picks up @playwright/test
pnpm --filter muya-e2e e2e               # full matrix — Chromium + Firefox + WebKit
pnpm --filter muya-e2e e2e:ui            # Playwright UI mode (recommended for debugging)
pnpm --filter muya-e2e e2e:headed        # headed Chrome with normal page UI
```

Targeted runs (Phase 2 added the cross-browser matrix):

```sh
pnpm --filter muya-e2e e2e:chromium   # Chromium only (system Chrome locally)
pnpm --filter muya-e2e e2e:firefox    # Firefox only (bundled binary)
pnpm --filter muya-e2e e2e:webkit     # WebKit only (bundled binary)
```

On CI, Playwright uses the bundled Chromium downloaded by the `playwright install --with-deps chromium` step in `.github/workflows/muya-e2e.yml` — **the CI matrix is Chromium only** (`muya-e2e.yml:41`); Firefox and WebKit are configured in `playwright.config.ts` and runnable locally, but not in the CI matrix. Locally, the Chromium project falls back to the OS-installed Chrome so you don't need the 170 MB Chromium-for-Testing download; Firefox and WebKit have no system equivalent, so you must download them once:

```sh
pnpm --filter muya-e2e exec playwright install firefox webkit
# or, to install all three at once:
pnpm --filter muya-e2e e2e:install
```

To force bundled Chromium locally:

```sh
PLAYWRIGHT_USE_BUNDLED_CHROMIUM=1 pnpm --filter muya-e2e e2e
```

Inspect failures:

```sh
pnpm --filter muya-e2e e2e:report   # HTML report from the latest run
```

## Current status (2026-12-16)

A local Chromium run (`pnpm --filter muya-e2e e2e:chromium`, system Chrome, Vite dev server) reports **242 passed / 5 failed**. A focused re-run of the five failures reproduced three of them and the other two passed on the second attempt, so the selection-sensitive specs (`inline/shortcuts.spec.ts`, `typing/math-and-diagrams.spec.ts`) are flaky rather than deterministically broken:

- `tests/stability/perf.spec.ts` — the "scroll is reachable" assertion is **consistently red**: after `window.scrollTo(0, document.body.scrollHeight)` the last mounted paragraph is still an early one. Since viewport virtualization now takes effect from the first paint, the tail of a 10k-paragraph document stays unmounted until the editor's own scroll container scrolls; the spec scrolls `window`, and the host page lets the window scroll (`e2e/host/style.css` sets `html, body { height: 100% }` with no `overflow` on `#editor`).
- `tests/inline/shortcuts.spec.ts`, `tests/typing/math-and-diagrams.spec.ts` — selection-dependent specs that fail intermittently on the same run.
- `tests/diagrams/mermaid.spec.ts`, `tests/drag/table-drag-bar.spec.ts` — failed on the first full run, passed on the focused re-run.

## Conventions

- **`page.keyboard.type` with `delay: 0` drops characters.** muya's content-change pipeline re-renders synchronously per keystroke; Playwright's default 0ms inter-key delay can outrun snabbdom patches. Use `slowType()` from `tests/helpers/keyboard.ts` (30ms per char) for any typing > 4 chars.
- **Float plugins hide via `opacity: 0`, not `display: none`.** `expect(...).toBeHidden()` won't work — assert on computed opacity or rely on a subsequent action to settle state.
- **`getMarkdown()` reads state asynchronously after the last keystroke.** Use `expect(domNode).toContainText(...)` as a sync barrier before reading markdown.
- **No `(window as any).muya`.** `types.d.ts` declares `Window.muya?: Muya`; the project bans `any` (`ts/no-explicit-any: 'error'`), so explicit casts will fail lint.
- **One global E2E sandbox per workspace.** The host pre-registers every UI plugin. Specs that want a clean slate call `window.muya!.setContent('')` in a `before*` or first step.

## Adding a new spec

1. Pick a folder by category (`tests/<category>/your-feature.spec.ts`).
2. `import { test, expect } from '../fixtures/muya'` — gives you a Page with `window.muya` already initialised.
3. Use selectors from `tests/helpers/selectors.ts` (or extend it). Don't hard-code `.mu-*` classes inside spec files.
4. Bias toward asserting via the public API (`getMarkdown` / `getState` / `getTOC`) over DOM regex matching — markdown serialization is deterministic where snabbdom output can shift.

## Roadmap

Phases 1–4 of the 4-phase plan have all landed; [BACKLOG.md](./BACKLOG.md) keeps the per-phase history plus the open Phase-5 idea bank. The suite is currently at **71 spec files**; the CI workflow (`.github/workflows/muya-e2e.yml`) runs the Chromium project only.
