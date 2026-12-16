# Contributing to the Muya engine

`@muyajs/core` is the editing engine that ships inside [ColaMD](https://github.com/TheQYQ/ColaMD). It is **not** a standalone repository — it is one package of the ColaMD pnpm workspace, so the monorepo's rules (branches, commits, CI, releases) apply to it too.

This document covers only what is specific to the engine package. For everything else, read the [root contributing guide](../../.github/CONTRIBUTING.md).

## Where the source lives

```
packages/muya/
├── src/              engine source (blocks, state, inline renderer, history, plugins)
├── test/spec/        CommonMark / GFM conformance fixtures
├── e2e/              Playwright real-browser suite (its own package: muya-e2e)
├── examples/         Vite demo app that consumes the engine directly
├── docs/             ROADMAP and implementation notes
├── ENGINE_GUIDE.md   architecture deep-dive — read this before a large change
└── eslint.config.mjs package-local lint config (antfu base)
```

The engine's runtime shape is `Muya → Editor → JSONState`: a document is a tree of blocks, each block owns its state, and the tree round-trips to Markdown through `markdownToState.ts` / `state/`. `ENGINE_GUIDE.md` is the canonical map.

## Prerequisites

- Node.js `>=20.19.0` (the monorepo pins the exact toolchain in `package.json` → `packageManager` / `engines`)
- pnpm `>=10`
- A Chromium-based browser for the E2E suite

The root `pnpm install` is enough — it wires the whole workspace, including this package.

## Commands

Run from the repo root with `pnpm -C packages/muya <script>`, or from inside `packages/muya` directly.

| Command | What it does |
| --- | --- |
| `pnpm -C packages/muya test` | Vitest unit tests. |
| `pnpm -C packages/muya test:watch` | Unit tests in watch mode. |
| `pnpm -C packages/muya test:spec` | CommonMark + GFM conformance fixtures. |
| `pnpm -C packages/muya test:perf` | Engine micro-benchmarks (p50/p95 per operation). |
| `pnpm -C packages/muya coverage` | Vitest with Istanbul coverage. |
| `pnpm -C packages/muya lint` / `lint:fix` | ESLint over `src` and `test`. |
| `pnpm -C packages/muya lint:types` | `tsc --noEmit`. |
| `pnpm -C packages/muya lint:css` | Stylelint over `src/**/*.css`. |
| `pnpm -C packages/muya check-circular` | Madge circular-dependency check — CI enforces it. |
| `pnpm -C packages/muya build` | `tsc && vite build`; emits `lib/` and `lib/types`. |

Scoped runs:

```sh
# One Vitest file.
pnpm -C packages/muya exec vitest run src/block/base/__tests__/linkedlist.spec.ts

# One conformance suite.
pnpm -C packages/muya test:spec:commonmark
pnpm -C packages/muya test:spec:gfm
```

The E2E suite is a **separate workspace package** with its own scripts — see `e2e/README.md`:

```sh
pnpm --filter muya-e2e e2e:chromium
pnpm --filter muya-e2e e2e:ui
```

## Coding conventions

ESLint and Stylelint enforce most of these — `lint:fix` is the source of truth — but a few are worth knowing up front:

- **TypeScript first.** All new source goes in `.ts`. Public types belong in `src/types.ts`.
- **4-space indent, semicolons required.** This package uses its own antfu-based config; the monorepo root's 2-space / no-semicolon style does **not** apply here, and the root ESLint explicitly ignores `packages/muya/**`.
- **Interface names start with `I`** followed by an uppercase letter or digit (e.g. `IMuyaOptions`, `IPlugin`).
- **Private class members are prefixed with `_`** (e.g. `_uiPlugins`, `_activeContentBlock`).
- **Complexity caps.** `complexity ≤ 20` and `max-lines-per-function ≤ 200` are warnings for non-test TypeScript. Refactor rather than disable.
- **No circular imports.** `check-circular` runs in CI; adding a cycle into `src/index.ts` fails the build.
- **Block registration.** New block types must be registered in `src/block/index.ts` → `registerBlocks()`. `ScrollPage.loadBlock(name)` returns `undefined` and warns otherwise.
- **No new code paths producing `ILinkReferenceDefinitionState`.** Reference link/image definitions round-trip through paragraph state — see `src/state/markdownToState.ts` and `ENGINE_GUIDE.md`.
- **Avoid backwards-compat shims** (renaming unused vars to `_var`, leaving "removed" comments, re-exporting deleted types). Delete unused code outright.

CSS lives next to its consumer (`*.css` co-located with the `.ts`) and is linted with Stylelint.

## Performance work has its own baseline

The engine has a measured baseline in `docs/perf-baseline.md`, and the numbers in it are **dated records, not targets**. Two rules follow from that:

- If you change a hot path, re-measure with the same script and the same parameters before and after, and report the median of several samples — a single sample has already produced one false regression in this repo's history.
- If you claim a speedup, cite the round and the numbers in `docs/perf-baseline.md`. Numbers that are not in that file are not evidence.

The `docs/PERF_PROFILE_RUST_REWRITE.md` file at the repository root records why the engine was **not** rewritten in Rust, including the measurements that decided it. Read it before proposing a rewrite of any hot path.

## Commits and pull requests

The monorepo's rules apply — see the [root contributing guide](../../.github/CONTRIBUTING.md#pull-request-guidelines). In short:

- One batch, one branch, one PR. The target branch is **`develop`**.
- The commit message is an English imperative subject with an evidence-bearing body.
- **Before opening a PR**, run the gates that cover what you touched:

  ```sh
  pnpm -C packages/muya lint
  pnpm -C packages/muya lint:types
  pnpm -C packages/muya test
  pnpm -C packages/muya check-circular
  ```

  Add `pnpm -C packages/muya test:spec` if your change touches Markdown parsing or HTML output, and the E2E suite if it touches selection, IME, clipboard, or floating-UI positioning.

- The conformance baseline is locked in `test/spec/expected-failures.json`. A fixture that starts passing must be removed from that list **in the same PR**.
- Never bypass the commit hook with `--no-verify`.

## Testing

- **Unit tests** live next to their source in `src/**/__tests__/` or as `*.test.ts` / `*.spec.ts`, and run under Vitest. DOM-dependent tests opt into happy-dom with a `// @vitest-environment happy-dom` directive at the top of the file.
- **Conformance fixtures.** `test:spec` runs the CommonMark and GFM fixture suites against `renderToStaticHTML(..., { sanitize: false })`. The current baseline is CommonMark **88.0%** / GFM **86.6%** — see `test/spec/conformance.md` for the per-fixture status.
- **E2E tests.** Playwright in `e2e/`, real browser and real contenteditable. Use this for anything that depends on selection, IME, clipboard, or floating-UI positioning. `e2e/README.md` documents the helper API; `e2e/BACKLOG.md` records what is still uncovered.

## Where to ask questions

- **Usage or bug reports** → open an issue on [TheQYQ/ColaMD](https://github.com/TheQYQ/ColaMD/issues).
- **Architecture deep-dives** → `ENGINE_GUIDE.md`.
- **Project-wide conventions** → the root `AGENTS.md` and `docs/PROJECT_GUIDE.md`.
