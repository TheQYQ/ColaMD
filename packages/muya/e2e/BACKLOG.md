# muya-e2e BACKLOG (4-phase Roadmap)

> **2026-12-16 复核**：本文件是历史相位的台账，下面的"落地快照"数字都是当时 PR 落地时的读数，不要当成现状。现状见下方「现状（2026-12-16）」一节；复核中发现与当前代码不符的条目已在原地标注。

## 现状（2026-12-16）

- **71 个 spec 文件**（`tests/**`），覆盖 a11y / blocks / diagrams / drag / edges / editing / export / i18n / inline / options / security / smoke / stability / typing / ui 十五个目录。
- **本机 Chromium 实测：242 通过 / 5 失败**（`pnpm --filter muya-e2e e2e:chromium`，系统 Chrome + Vite dev server，约 2.1 分钟）。对 5 个失败项做聚焦复跑：3 个复现、2 个通过。
  - `tests/stability/perf.spec.ts` 的 "scroll is reachable" 断言**稳定红**：视口虚拟化现在从首帧生效（`packages/muya/src/block/scrollPage/index.ts:186-205`），1 万段文档的尾部在编辑器的滚动容器真正滚动之前不挂载；该用例滚的是 `window`。
  - `tests/inline/shortcuts.spec.ts`、`tests/typing/math-and-diagrams.spec.ts` 依赖选区，间歇性失败。
  - `tests/diagrams/mermaid.spec.ts`、`tests/drag/table-drag-bar.spec.ts` 首轮失败、聚焦复跑通过。
- **CI 只跑 Chromium**：`.github/workflows/muya-e2e.yml:41` 的 matrix 是 `project: [chromium]`；Firefox / WebKit 在 `playwright.config.ts` 里配置好但不在 CI 矩阵内。
- 仓库根**没有** `e2e` 脚本，跑这套要用工作区过滤：`pnpm --filter muya-e2e e2e`（详见 [README.md](./README.md)）。

| Phase | Theme                                       | Tests              | CI delta | Status    |
| ----- | ------------------------------------------- | ------------------ | -------- | --------- |
| 1     | P0 smoke + key interaction skeleton (infra) | 28 (1 fixme)       | ~3-4 min | ✅ landed |
| 2     | Cross-browser matrix + drag/IME             | 180 (11 skipped)   | +4-6 min | ✅ landed |
| 3     | Render depth + remaining blocks + security  | +23 → 78 (1 fixme) | +2-3 min | ✅ landed |
| 4     | Stability / performance / a11y guardrails   | +28 → 106          | +3-5 min | ✅ landed |

Phase 1 baseline (PR landing snapshot):

- **54 passed, 1 skipped** (`tests/editing/clipboard.spec.ts` — `test.fixme` waiting for Phase 2 CDP clipboard wiring)
- **Local runtime ~8 s** (Chromium only, parallel workers)
- **CI target: ~3-4 min** (bundled Chromium install + tests + artifact upload)

Phase 2 landing snapshot:

- **169 passed, 11 skipped** across the Chromium + Firefox + WebKit
  matrix. The skipped count is the sum of engine-specific gaps:
  - WebKit IME (3 specs) — synthetic CompositionEvent unreliable
    under parallel matrix load
  - Firefox + WebKit `editing/search-replace.spec.ts` (#all) — toolbar
    driver fires synchronously and the engines swallow mid-flight
    selection changes
  - Firefox + WebKit `inline/format-toolbar.spec.ts` +
    `inline/shortcuts.spec.ts` — Phase 1 specs rely on Chromium's
    triple-click select-paragraph behaviour
  - Firefox + WebKit synthetic-DataTransfer clipboard tests
    (4 specs each) — engines null `clipboardData` on
    `new ClipboardEvent('paste', { clipboardData })`
- **Local runtime ~30 s** for the full matrix; ~3 s Chromium-only.

---

## Phase 2 — Cross-browser matrix + drag / IME ✅ landed

Unlocks Firefox + WebKit, and the input/drag flows that don't survive cross-engine differences.

### Cross-browser

- [x] Uncomment `firefox` + `webkit` projects in `playwright.config.ts`.
- [x] Drop the `--project=chromium` filter from `pnpm e2e`; add `pnpm e2e:firefox` / `pnpm e2e:webkit` aliases for targeted runs. — **2026-12-16 复核：脚本名现在是 `e2e:firefox` / `e2e:webkit`（在 `packages/muya/e2e` 工作区里，`packages/muya/e2e/package.json`），仓库根没有 `e2e` 脚本**。
- [x] `ci-e2e.yml`: install all three browsers (`playwright install --with-deps`), bump runner concurrency. — **2026-12-16 复核：工作流文件现在是 `.github/workflows/muya-e2e.yml`，并且矩阵只装/只跑 Chromium**（`muya-e2e.yml:41,47`）。

### IME composition

- [x] CJK candidate flow: `compositionstart` → multiple `input` events with `isComposing=true` → `compositionend`. Assert that the committed text lands AFTER compositionend (mid-burst, state stays at pre-composition text).
- [x] CJK in lists / table cells (different parent contexts).

### Drag and drop

- [x] **TableDragBar column reorder.** Hover just below a header cell → bar appears (asserted via the wrapper's opacity:1 transition) → mousedown + 300 ms hold + mousemove past next column + mouseup → assert `getMarkdown()` returns the columns in swapped order. NOTE: the bar is a _reorder_ tool, not a _resize_ tool — cells don't carry a width meta, so the original BACKLOG framing ("assert column meta width changed") was based on a misreading.
- [x] **ParagraphFrontButton block reorder.** Drag the front handle from paragraph A to position below paragraph B → assert `getMarkdown` order swapped.
- [x] **ImageResizeBar.** Click block-aligned image (data URI to avoid network) → drag the right handle → assert `<img width="…">` lands in the final markdown.

### E2E TypeScript typecheck

- [ ] Add `lint:types` script to `e2e/package.json` (currently absent because the imported `@muyajs/core` source pulls in `__MUYA_BLOCK__` / module-augmentation globals that aren't re-declared in `e2e/types.d.ts`). Carried to Phase 3. — **2026-12-16 复核：仍未加**（`e2e/package.json` 的 scripts 里没有 `lint:types`）。
- [ ] Either re-declare the needed globals in `e2e/types.d.ts`, or include `packages/muya/src/types/global.d.ts` from the e2e tsconfig. — **2026-12-16 复核：路径订正**，全局声明文件现在是 `packages/muya/src/types/global.d.ts`（原文档写的 `packages/core/src/types/global.d.ts` 已不存在）；`e2e/tsconfig.json` 的 `include` 目前仍只有 `host/**/*`、`tests/**/*`、`types.d.ts` 与三个配置文件。

### Real HTML clipboard

- [x] Replace the `test.fixme` in `tests/editing/clipboard.spec.ts` with a real paste via synthetic `ClipboardEvent` + populated `DataTransfer`. Chromium-only — Firefox nulls `clipboardData` on synthetic ClipboardEvents (bug 1456493) and WebKit denies the permission in headless mode. The keyboard `Cmd/Ctrl+V` path doesn't work either: headless Chromium has an empty OS clipboard so the keystroke fires `clipboardData: null`. The synthetic-DataTransfer path mirrors what the editor sees from a real paste end-to-end (same `pasteHandler` code path), at the cost of Chromium-only coverage. Tracked alongside Firefox/WebKit clipboard parity in Phase 3.
- [x] Cover: paste `<b>` → `**…**`, paste `<a href>` → `[…](url)`, paste `<table>` → GFM table, paste plain text fallback.

### Phase 2 carryovers to Phase 3

- Cross-engine `editing/search-replace.spec.ts` rewrite (Firefox + WebKit both gated). Root cause: the host toolbar fires `replace()` synchronously and both engines swallow mid-flight DOM selection changes.
- Cross-engine `inline/format-toolbar.spec.ts` + `inline/shortcuts.spec.ts` rewrite — both rely on Chromium's triple-click select-paragraph behaviour.
- WebKit IME — synthetic CompositionEvent + InputEvent path reads stale block state under parallel-matrix load. Unit tests in `packages/muya/src/block/base/__tests__/autoPair.spec.ts` cover the composeHandler branches. — **2026-12-16 复核：路径订正**（原文档写的 `packages/core/src/block/base/__tests__/autoPair.spec.ts` 已不存在）。
- Firefox + WebKit clipboard parity (above).

---

## Phase 3 — Render depth + remaining blocks + security

Landed: 23 new tests across `tests/diagrams/`, `tests/blocks/`, `tests/security/`.
Local runtime ~+2s on top of Phase 1 baseline.

### Diagrams

- [x] **Vega-Lite.** Inject a Vega-Lite spec via `setContent` → wait for `.mu-diagram-preview svg` → count `path|rect` mark elements to verify the chart actually rendered. (`tests/diagrams/vega-lite.spec.ts`, 2 tests)
- [x] **PlantUML.** `@startuml…@enduml` round-trips through `setContent` + `getMarkdown`. `plantuml.com/**` is mocked via `page.route` for hermeticity; the spec asserts the encoded URL shape and `getMarkdown` preserves source. (`tests/diagrams/plantuml.spec.ts`, 2 tests)

### Remaining block types

- [x] **Frontmatter (yaml / toml / json `;;;` / json `{}`).** All four delimiter styles round-trip through `setContent` + `getMarkdown`. (`tests/blocks/frontmatter.spec.ts`, 4 tests)
- [x] **HTML inline formats.** `<u>`, `<mark>`, `<sup>`, `<sub>` each round-trip via the generic `htmlTag` renderer; `<ruby>` is split out because it routes through the dedicated `htmlRuby` renderer (mounts `span.mu-ruby` not `*.mu-raw-html`). (`tests/blocks/html-inline.spec.ts`, 5 tests)
- [x] **ReferenceLink / ReferenceImage round-trip.** Direct PR-16 regression coverage including case-insensitive label resolution. Reference images mock `example.test/**` to make `loadImage` resolve. (`tests/blocks/reference-link-image.spec.ts`, 4 tests)
- [x] **Footnote.** Multiple `[^a]` refs sharing a definition, definition appearing before vs after the first ref, and the deliberate "no auto-cleanup of orphan defs" current contract. (`tests/blocks/footnote-scenarios.spec.ts`, 3 tests)

### Sanitize / XSS

- [x] Inject `<script>(window).__pwned = true</script>` via setContent → assert `window.__pwned` never set. Canary declared on `Window` in `e2e/types.d.ts`.
- [x] Inject `<a href="javascript:alert(1)">x</a>` → assert anchor's rendered `href` is either dropped or no longer contains `javascript:`.
- [x] Inject `<img src=x onerror="…">` → assert `onerror` attribute is stripped + canary not set.
- [x] Static export via `new MarkdownToHtml(md).generate()` against same payloads → assert sanitized HTML output. **2026-12-16 复核：这一条已在 Phase 4 落地**（见下面「MarkdownToHtml static export」一节），Phase 3 的这条待办可以关掉。

---

## Phase 4 — Stability / perf / a11y guardrails

### Listener-leak regression (PR-17 redux)

- [x] Loop `setContent` / `locale()` / `destroy()` + `new Muya()` 50× → assert `EventCenter` listener count stays bounded. → `e2e/tests/stability/listener-leak.spec.ts`. Asserts on `eventCenter.events.length` (DOM listener array, NOT a Map as the original brief described) and `eventCenter.listeners` (custom pub/sub) — both stay within ±5 across 49 rebuild cycles.
- [ ] Snapshot `MutationObserver` count and listeners on `domNode`. → deferred. muya doesn't currently expose any `MutationObserver` registration through the public API; would require an internal hook.

### Performance smoke

- [x] Construct 10 000-paragraph markdown → time `setContent`. → `e2e/tests/stability/perf.spec.ts`. Budget is currently 60 s (not the 5 s target the brief asked for) — local Chromium against the Vite dev server lands in ~20 s; the muya render path runs synchronous per-block. Phase 5 should tighten this against a production bundle. — **2026-12-16 复核：`setContent` 的耗时断言仍然通过**，但该用例后半段的"滚动可达"断言现在稳定红：视口虚拟化从首帧生效后，1 万段文档的尾部在编辑器滚动容器真正滚动之前不挂载，而用例滚的是 `window`（详见上方「现状」一节）。
- [x] Scroll to bottom — last paragraph visible within 5 s. — **2026-12-16 复核：当前红**（同上，虚拟化首帧生效导致尾部未物化）。

### Accessibility

- [x] Add `@axe-core/playwright` devDep.
- [x] Scan the host page after init (clean state).
- [x] Scan with each floating plugin shown (IFT, slash, link tools, image tools, table tools). PreviewToolBar covered in Phase 3.
- [x] Fail on any `critical` violation. → `.exclude(['.tools'])` keeps test-harness toolbar markup out of the scan (it's unlabeled `<select>`/`<button>` only used by tests; not part of muya's a11y surface).

### Option matrix

- [x] `autoPairBracket` / `autoPairMarkdownSyntax` / `autoPairQuote` — full on/off matrix × representative input sequences. → `e2e/tests/options/autopair.spec.ts`.
- [x] `focusMode: true` — option round-trips. → `e2e/tests/options/focus-mode.spec.ts`. **2026-12-16 复核：原先"focusMode 是个 no-op、没有渲染路径加 class"的备注已经过时**——`focusMode: true` 在构造时就会给编辑器根节点加 `MU_FOCUS_MODE` class（`packages/muya/src/muya.ts:1760-1763`），`Muya#setFocusMode(bool)` 负责运行时切换（`packages/muya/src/muya.ts:415-422`），用例现在直接断言 class 与"非活动块 opacity 0.25"的变暗效果。
- [x] `spellcheckEnabled` — assert `spellcheck` attribute reflects. → `e2e/tests/options/spellcheck.spec.ts`.
- [x] `disableHtml` — assert raw HTML stays unrendered. → `e2e/tests/options/disable-html.spec.ts`.

### Edge inputs

- [x] Empty document (`setContent('')`) — cursor placement, no crash.
- [x] Single-character document — cursor at index 0/1 correct.
- [x] 10× rapid setContent without awaits — final state matches the last call.

### MarkdownToHtml static export

- [x] Static export shape: heading, list, code-block, KaTeX class, mermaid container.
- [x] Script-injection sanitised away by DOMPurify (no `<script>` survives `generate()`, mounting the output into the DOM does not execute the injected script).

### Phase 4 follow-ups → Phase 5 idea bank

- **a11y violations.** axe-core surfaced these non-critical findings during Phase 4 (logged in CI). Triage and either fix or document as known accepted: `landmark-one-main` (moderate), `region` (moderate), `scrollable-region-focusable` (serious), `page-has-heading-one` (moderate), `color-contrast` (serious, slash menu). The Phase 4 a11y bar is critical-only; Phase 5 should tighten to `serious+`.
- **a11y of host test-harness toolbar.** `e2e/host/index.html`'s `.tools` block has unlabeled form controls (`<select id="language-select">` etc.) — excluded from axe scans in Phase 4. Add labels so we can drop the exclusion.
- **Perf against production bundle.** Phase 4 perf spec runs against the Vite dev server (unbundled, no minification). 10k-paragraph `setContent` budget is 60s; against a production bundle the target should be the brief's original 5s. Wire a `vite build` + preview server option to e2e/ for a dedicated `@perf` lane.
- **focusMode render path.** ~~Surface `MU_FOCUS_MODE` class on the editor root when `focusMode: true`, then tighten `e2e/tests/options/focus-mode.spec.ts` to assert the visual marker.~~ **2026-12-16 复核：已完成** —— class 在构造时就会加上（`packages/muya/src/muya.ts:1760-1763`），用例也已断言 class 与变暗效果。
- **MutationObserver leak guard.** Extend the listener-leak spec to also count `MutationObserver` registrations once muya exposes that surface.

---

## Phase 5 (out of scope; idea bank)

- nightly `schedule: cron` running the full matrix; PR runs a `@smoke`-tagged subset only — **2026-12-16 复核：部分落地**。仓库已有 nightly 工作流（`.github/workflows/nightly.yml`，每日定时调用全部 10 条腿，其中包含 `muya-e2e`），但 `muya-e2e.yml` 的矩阵仍只有 Chromium，且 PR 侧没有按 `@perf` 标签裁剪的子集（`perf.spec.ts` 的 `@perf` 标签目前只用于标注）。
- visual regression via `expect(page).toHaveScreenshot(...)` for key float-positioning scenarios
- collaboration / OT transport simulation (muya emits ot-json1 ops on `json-change` but ships no transport)
