### MUYA

> **2026-12-16 复核**：本文件逐条对照当前代码核对过。已完成的条目标 `[x]` 并注明落地位置；代码已证伪的条目保留原文并注明；无法核实的条目标注"未核实"，不删除。

**2023 version 1.0.0 released**

Optimization:

Support TypeScript

- [x] Convert JS code to TS code.**(P0)**
- [x] Support strict mode for TS compilation.**(P0)** — `strict: true`（另含 `noImplicitOverride` / `noUnusedLocals` / `noUnusedParameters`）已开在 `packages/muya/tsconfig.json:17-21`；`pnpm -C packages/muya lint:types`（`tsc --noEmit`）是门禁之一。
- [ ] Complete all missing types(no any).**(P0)** — 仍未完成：`packages/muya/src/` 下还有 23 处 `: any` 与 11 处 `as any`。

Better Code Design

- [x] Patch the latest marked to muya.**(P0)** — 当前依赖 `marked@^18.0.5`（`packages/muya/package.json:80`）。
- [x] Remove use axios and XMLHttpRequest etc
- [x] Use constructor mixin to replace property mixin
- [~] diagram: sequence and flowchart are deprecated — **与当前代码相反（已证伪）**：`flowchart` 与 `sequence` 都是受支持的图表类型（`packages/muya/src/block/extra/diagram/diagramPreview.ts:79,91`），渲染器另有专门的回归用例（`packages/muya/src/state/__tests__/diagramFlowchartSequence.spec.ts`）。
- [x] Optimization of turndown service for better paste
- [ ] Optimization of markdownToHtml UI style, remove unused codes — **未核实**（无法从当前代码判定该清理是否已完成）。
- [ ] Use DI?
- [ ] Use TSX to replace snabbdom(The ecology is better and easier to read)? — 仍然开放：snabbdom 仍是内联渲染层（`packages/muya/src/utils/snabbdom.ts`）。

Compatibility

- [x] Compatible with Firefox.**(P0)** — Playwright 的 `firefox` project 已配置（`packages/muya/e2e/playwright.config.ts:49-63`）。
- [ ] Safari.**(P0)** — **未核实**：`webkit` project 已配置（`packages/muya/e2e/playwright.config.ts:64-76`）且只排除了 3 个 spec，但 CI 矩阵目前只跑 Chromium（`.github/workflows/muya-e2e.yml:41`），没有真实 Safari 的验证记录。
- [ ] Edge.**(P0)** — **未核实**：仓库里没有 Edge 专用的浏览器工程，Chromium 系的兼容性未被单独验证。

Documents

- [ ] Website(docs, demo)**(P0)** — demo 已有（`packages/muya/examples/`），独立的文档站仍未核实。
- [~] Documents.**(P0)** — 部分完成：包内有 `README.md`、`ENGINE_GUIDE.md`、`CONTRIBUTING.md` 与 `docs/`（`ROADMAP.md`、`jsonState.ts`、`perf-baseline.md`、`getState-callers.md`、`tabMarkdown-readers.md`）；对外的文档站仍未核实。
- [x] Comments — 注释规范已成文：`.github/COMMENTING-GUIDELINES.md`。

CI and CD

- [x] Optimization of build process，replace webpack with vite and build using rollup
- [x] Speed up the development process and replace webpack with vite
- [~] Add and publish Github Action, modify the version number of the package.json, automatically tag and publish the new version to npm after merging or push to master — **部分完成**：CI 工作流已就位（`.github/workflows/muya-{build,lint,test,spec,circular,e2e}.yml`），但**没有任何工作流把 `@muyajs/core` 发到 npm**——`release.yml` 发布的是桌面应用，本仓库也不发布引擎包（`packages/muya/ENGINE_GUIDE.md:115`）。

Test

- [x] Unit test(P1) — 225 个测试文件 / 1,516 条用例（`pnpm -C packages/muya test`），另有 1,359 条 CommonMark / GFM 一致性用例（`pnpm -C packages/muya test:spec`）。
- [x] e2e test(Optional) — 独立 Playwright 工作区 `packages/muya/e2e`（包名 `muya-e2e`），71 个 spec 文件。

**June 2020**

**Goal: Support the basic version of three blocks**

- [x] Inline styles supported by GFM and Commonmark Spec
- [x] Inline pictures (local pictures are not supported) and picture editing menu
- [x] atx and setext headers
- [x] Quote block
- [x] Horizontal dividing line
- [x] Support inline style format method and toolbox
- [x] Various event processing backspace, delete, arrow, tab, enter, input, etc.
- [x] Selection and deletion of multiple paragraphs
- [x] Paragraph drag and drop
- [x] Ordinary paragraph

**July 2020**

**Goal: more blocks, support input and output**

- [x] Copy and paste in lines and paragraphs
- [x] Select multiple paragraphs to copy and paste
- [x] Ordered list
- [x] Bullet list
- [x] Task list
- [x] Drag and drop the list and put finished item to the end automatically.
- [x] Code block
- [x] html block
- [x] table block
- [x] Handle history function
- [x] Input and output to other file type(markdown and html)

**August 2020**

**Goal: Full-featured version, the plugin supports more functions**

- [x] Math formula block
- [x] mermaid
- [x] ~~flowchart~~
- [x] ~~sequence~~
- [x] footnote — 已落地：块类 `packages/muya/src/block/extra/footnote/index.ts` + 浮动工具 `packages/muya/src/ui/footnoteTool/`，导出脚注定义并带 HTML 回链。
- [x] front matter
- [x] Superscripts, subscripts, mathematical formulas, etc.
- [x] Pre-paragraph menu
- [x] Quick insert menu
