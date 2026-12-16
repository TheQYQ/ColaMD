# getState() 调用方审计（M1.1.1）

> **2026-12-16 复核：以下描述与当前实现已分叉。** 本次只做事实订正，未重写结构；下文各节仍是 2026-09-09 审计（基线 `main` @ 601d5c3）的原文骨架，行号需按本清单重新定位。分叉点与证据：
>
> 1. **PR-3 已经落地**：json-change 载荷里的 `doc` 字段已被删除。`JSONState.dispatch`（`packages/muya/src/state/index.ts:247-251`）与 `_flushOperationCache`（`packages/muya/src/state/index.ts:351-355`）现在只发 `{ op, source, prevDoc }`，原文 §6(a) 与 §7 描述的「删掉 `doc` 槽」已经发生，两处 `// TODO: remove doc in future` 标记都不在了。
> 2. **`prevDoc` 不再是克隆**：`state/index.ts:243`（dispatch）与 `state/index.ts:331`（flush）直接取 `this._state`，靠 ot-json1 的 copy-on-write 保证旧引用仍然有效。原文「prevDoc = 全文档克隆」的表述不再成立。
> 3. **新增了 live 读取原语**：`JSONState.getStateLive()`（`state/index.ts:264-266`）、`JSONState.getMarkdownLive()`（`state/index.ts:276-278`）、`Muya.getMarkdownLive()`（`packages/muya/src/muya.ts:234-236`）。
> 4. **每键的全文档 `structuredClone` 已降到 0 次**（原文 §1 说 4 次）：`inlineRenderer` 读的是 live 树（`packages/muya/src/inlineRenderer/index.ts:124`）、flush 的 `prevDoc` 是 live 树、desktop 的 json-change 回调走 `getMarkdownLive()`（`packages/desktop/src/renderer/src/components/editorWithTabs/lazyMarkdownPipeline.ts:81,107`），且 desktop 渲染端已无任何 `.getState()` 调用（对 `packages/desktop/src/renderer/src` 全目录检索 `\.getState\(\)` 命中 0 处）。
> 5. **行号整体位移**：`getState()` 由 `:222-224` 移到 `:254-256`；`_apply` 由 `:59-66` 移到 `:57-65`；`_emitStateChange` 由 `:245-265` 移到 `:295-303`；`flush()` 现在是 `:308-315`（原文没有它）；`_flushOperationCache` 由 `:267-298` 移到 `:317-356`；`getMarkdown()` 在 `:268-270`；`buildReplaceOp` 的 `prevState` 由 `:131` 移到 `:134`。
> 6. **§5 对 `updateState` 的描述已过期**：`ScrollPage.updateState` 现在在 `packages/muya/src/block/scrollPage/index.ts:241`，先走按 key 的 reconcile（只重建变化的块），不再是「先 `empty()` 再全量重建」；`editor/index.ts` 的 4 个调用点（`:280/:422/:488-489/:498-500`）仍传克隆。
> 7. **History 改读 live 树**：`packages/muya/src/history/index.ts:163` 现在是 `jsonState.getStateLive()`，不是原文写的 `getState()`。
> 8. **契约用例扩到 C6**：`packages/muya/src/state/__tests__/getStateContract.spec.ts` 现有 C1–C6（C6 钉住「`prevDoc` 是 apply 前的 live 树，且能跨出同步栈存活」），原文 §8 只列到 C5。
> 9. **desktop 侧的行号全部失效**：原文 §1/§2 引用的 `editor.vue:1898/1912/1918/1924/1942` 对应的是旧版单一 store 文件；desktop 渲染端已重构为 store cluster（`packages/desktop/src/renderer/src/store/`）加 `lazyMarkdownPipeline`。
>
> 与本轮改动的关联：本轮把 `LinkedList.offset` 改成 O(1) 的节点缓存（`packages/muya/src/block/base/linkedList/linkedList.ts:92-113`）、并让视口虚拟化从首帧生效（`packages/muya/src/block/scrollPage/index.ts:186-205`）——两者都进一步降低了击键路径上的树遍历成本，但不改变本文档审计的 `getState()` 克隆语义。

> 依据：原 `ColaMD_WORKPLAN.md` 的 PR-2（该文件已于 2026-09-27 删除，复核见 `docs/OPTIMIZATION_ROADMAP.md` §7）。本文档盘点 `JSONState.getState()`（全文档深拷贝）的全部生产调用方，逐点标注频率、变异行为与 live 共享安全性，作为 PR-3（getState 去克隆 + json-change 瘦身）的改造依据与回归网。
>
> 审计基线：`main` @ 601d5c3（2026-09-09）。行号以该提交为准。

## 0. 核心机制事实

| 事实                                                                          | 位置                                           | 证据                                                                           |
| ----------------------------------------------------------------------------- | ---------------------------------------------- | ------------------------------------------------------------------------------ |
| 全文档克隆唯一入口：`JSONState.getState()` 返回 `deepClone(this._state)`      | `state/index.ts:254-256`（原 `:222-224`）      | `deepClone` = `structuredClone`（`utils/index.ts:134-135`）                    |
| 块级 `getState()`（Parent 及各块 override）不经 deepClone，是重新组装的小对象 | 例 `paragraph/index.ts:38-43`、`cell.ts:74-82` | `{ name: 'paragraph', text: ... }` / `children.map(child => child.getState())` |
| 击键入队 → rAF flush → emit `json-change`                                     | `state/index.ts:295-303, 308-315, 317-356`     | `_emitStateChange` / `flush` / `_flushOperationCache`                          |
| `_apply` 用 `json1.type.apply` 生成新树，不原地改旧树                         | `state/index.ts:57-65`                         | `this._state = asState(json1.type.apply(asDoc(this._state), op))`              |

因此「全文档克隆次数」只由「谁调用了 `JSONState.getState()`（或委托它的 `Muya.getState()` / `getMarkdown()`）」决定；块级 getState 与全文档克隆是两个机制。**2026-12-16 复核**：hot path 已改读 live 树（`getStateLive()` / `getMarkdownLive()`），`getState()` 只剩低频调用方，见文首复核清单第 3、4 条。

## 1. 每次击键热路径（每键必执行）

| #   | 调用点                        | 所在函数                                                          | 时机                                                                                                       | 变异返回值                                               | live 共享初判                                                                                     |
| --- | ----------------------------- | ----------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- | ------------------------------------------------------------------------------------------------- |
| 1   | `inlineRenderer/index.ts:114` | `InlineRenderer._collectReferenceDefinitions`                     | 每次 `patch()` 首行（`:71`）；击键路径每键至少 1 次                                                        | 否。纯读遍历，结果进局部 Map，无返回值引用存留           | **安全**。纯只读、无引用存留、同一同步栈内无并发变异                                              |
| 2   | `state/index.ts:331`          | `JSONState._flushOperationCache` 的 `prevDoc`                     | 每次 flush（击键后 rAF，或 `Muya.flush()`）                                                                | 否。作为 payload `prevDoc` emit；唯一消费者 History 只读 | **安全**。prevDoc 在 `_apply` 前取得，此时 live 树即 prevDoc；`json1.type.apply` 生成新树不改旧树 |
| 3   | ——（已删除）                  | ——                                                                | ——                                                                                                         | ——                                                       | **`doc` 槽已于 PR-3 移除**，flush 只发 `{ op, source, prevDoc }`（`state/index.ts:351-355`）      |
| 4   | `state/index.ts:268-270`      | `JSONState.getMarkdown` → `getMarkdownFromState(this.getState())` | 每次 `Muya.getMarkdown()`（**低频**）；desktop 的 json-change 回调已改走 `getMarkdownLive()`（`:276-278`） | 否。`StateToMarkdown.generate` 纯读序列化                | 安全（若接受「从 live 树序列化」语义）                                                            |

**每键合计：0 次全文档 `structuredClone`**（2026-12-16 复核；原文记的是 4 次）。三处热路径都已改读 live 树：#1 的 `inlineRenderer` 用 `getStateLive()`（`inlineRenderer/index.ts:124`）、#2 的 `prevDoc` 直接取 `this._state`、desktop 的 json-change 回调用 `getMarkdownLive()`（`packages/desktop/src/renderer/src/components/editorWithTabs/lazyMarkdownPipeline.ts:81,107`）。desktop 渲染端已无 `.getState()` 调用（`packages/desktop/src/renderer/src` 全目录检索命中 0 处），因此原文「120ms 防抖 `getState()` ≤1 次/窗口」也已不存在。

击键链证据：`content.ts:584-594 setCursor` → `:589 update({anchor, focus, block})` → 各内容块 `update` override → `inlineRenderer.patch` → 调用点 #1。patch 的生产调用方：`atxHeadingContent:30`、`paragraphContent:212`、`setextHeadingContent:27`、`tableCell:50`、`thematicBreakContent:27`。

## 2. 每次 flush / dispatch（json-change 同步回调链）

| #   | 调用点                 | 所在函数                                               | 时机                                                                                                | 变异                                                                       | live 初判              |
| --- | ---------------------- | ------------------------------------------------------ | --------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------- | ---------------------- |
| 5   | `state/index.ts:243`   | `JSONState.dispatch` 的 `prevDoc`                      | undo/redo / rebuild / 源码回切（`Editor.updateContents`、`rebuildContents`、`Muya.replaceContent`） | 否，History 只读                                                           | 同 #2 机制             |
| 6   | ——（已删除）           | ——                                                     | ——                                                                                                  | ——                                                                         | `doc` 槽已随 PR-3 移除 |
| 7   | `history/index.ts:163` | `History._change` 的 `asDoc(jsonState.getStateLive())` | 每次 undo/redo（低频）                                                                              | 否。`invertWithDoc(op, doc)` 纯函数只读；入栈的是逆 op 不是 doc            | **安全**               |
| 8   | ——                     | desktop `json-change` 回调                             | 每次 flush 后同步执行                                                                               | 回调不读 payload 的 `doc`（该字段已不存在）；内部走 `lazyMarkdownPipeline` | 不构成 live 共享障碍   |

desktop 回调内部的衍生克隆（2026-12-16 复核：desktop 渲染端已重构为 store cluster + `lazyMarkdownPipeline`，原文的 `editor.vue:1898/1912/1918/1924/1942` 行号全部失效）：

| 调用                                | 位置（当前）                     | 频率                        | 性质                                               |
| ----------------------------------- | -------------------------------- | --------------------------- | -------------------------------------------------- |
| `engine.getMarkdownLive()`          | `lazyMarkdownPipeline.ts:81,107` | 每键 1 次（防抖提交）       | **无克隆**，从 live 树序列化                       |
| `editor.value.getHistory()`         | `lazyMarkdownPipeline.ts:134`    | 每键 1 次                   | `deepClone(op.operation)` 克隆 **op 队列**，非文档 |
| `editor.value.getTOC()`             | `lazyMarkdownPipeline.ts:115`    | 每键 1 次（120ms 防抖消费） | 遍历 **live 树**（`getTOC.ts:38`），**无克隆**     |
| `editor.value.getState()`（blocks） | ——（已移除）                     | ——                          | desktop 渲染端已无 `.getState()` 调用              |

## 3. 每次 getMarkdown（低频：手动导出 / 自动保存路径）

| #   | 调用点                                       | 时机                           | 变异         | live 初判 |
| --- | -------------------------------------------- | ------------------------------ | ------------ | --------- |
| 9   | `muya.ts:369` `Muya.setOptions(forceRender)` | 修改解析类选项（低频）         | 否           | 安全      |
| 10  | `editor.vue:1297`                            | 导出（pdf/print/styledHtml）   | 否（string） | 安全      |
| 11  | `editor.vue:1485`                            | 文件加载 `setMarkdownToEditor` | 否           | 安全      |
| 12  | `editor.vue:1613`                            | tab 切换                       | 否           | 安全      |
| 13  | `editor.vue:1817`                            | editor mount seed 合成历史     | 一次         | 安全      |

`getMarkdownFromState(state)` 本身不克隆，克隆发生在调用方。另两个生产调用方：`Muya.getCursorOffset`（`muya.ts:1180`，源码模式切换，低频，不变异）；`Muya._wrapSelectedBlocksInCodeBlock`（`muya.ts:874-876`，块级小对象，低频）。

## 4. 低频 UI / 用户操作路径（块级 getState，不在全文档克隆问题域）

全部为块级 `getState()`（重组装的小对象）或其上的冗余 `deepClone`，均只读或产新对象，不持有 live 树引用：

| 分组                    | 调用点（文件:行）                                                                                                  | 时机                                    | 备注                                                           |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------ | --------------------------------------- | -------------------------------------------------------------- |
| Muya 结构转换           | muya.ts:853-854/863/875/891/914/944/1289/1424/1439/1478-1483/1518/1540+1550/1624+1630                              | 用户段落操作                            | 部分外层 deepClone 为二次克隆（低频）                          |
| Parent 基类             | parent.ts:83（clone）；126/202（append/insertBefore user-source → operationCache）                                 | 结构编辑                                | 触发 flush（含 §1 #2/#3）                                      |
| 段落/列表转换           | paragraphContent:409/472/508/846；format.ts:930/975                                                                | enter/backspace 转换                    | 块级                                                           |
| 表格                    | table/index.ts:88/135/314+322-323；tableDragBar:443                                                                | 表格编辑/拖拽                           | 块级                                                           |
| 剪贴板                  | copyData.ts:130/168/265/272/294/325；paste.ts:99/309                                                               | 复制/剪切/粘贴                          | `copyData.ts:265` 展开覆盖是块级 state 可安全展开的直接证据    |
| UI 菜单                 | paragraphFrontMenu:200（后续 :218/:226/:244/:339 块级 deepClone）                                                  | 菜单点击                                | 块级                                                           |
| Editor 生命周期         | editor/index.ts:280（init）/422（失败恢复）/488（rebuildContents）/497（setContent）；muya.ts:377（\_forceRender） | init/恢复/undo-redo rebuild/加载/切 tab | **5 处全文档克隆返回值直接传 `ScrollPage.updateState`**，见 §5 |
| 占位实现（调用即 warn） | scrollPage:83-87；parent.ts:73-77；taskListCheckbox:253-255；headingCopyLink:120-122                               | —                                       | 误用即暴露                                                     |

## 5. ScrollPage.updateState 与 live 树（风险注记）

`updateState` 现在在 `scrollPage/index.ts:241`。**2026-12-16 复核：原文描述的「先 `empty()` 再全量重建」已不是唯一路径**——当前实现先走按 key 的 reconcile（只重建变化的块，未变的块保留原 DOM），全量重建只作为 `force` 分支。块 constructor 直接持有传入 state 的子对象引用——证据：`codeBlock/index.ts:106`（`this.meta = meta`）、`cell.ts:66`（`this.meta = meta`）、`blockQuote/index.ts:13-17`（children 递归 create）。

即：块实例**长期持有 state 子对象引用**。editor/index.ts:280/422/488/498 与 muya.ts:391-393 这 5 处传入克隆是当前实现的安全前提。若未来改传 live 树，块实例将与 `jsonState._state` 共享对象图——op apply 虽生成新树不原地改，但块实例持有的 meta 引用会与后续 apply 结果脱钩。**不得把 live 树直接塞给 `ScrollPage.updateState`**（与工作计划 §5 结论一致）。

## 6. 专项确认

### (a) json-change payload 的 `doc` 字段全仓零读取 — 成立，且已按此结论删除

- emit 点 2 处：`state/index.ts:247-251`（dispatch）、`:351-355`（flush）。**2026-12-16 复核：两处都已经只发 `{ op, source, prevDoc }`，`doc` 字段不存在了。**
- 生产 listener 全仓仅 2 个：
  1. `History._listen`（history/index.ts:123-153）：解构 `({ op, source, prevDoc })`；运行时零读取 `doc`；`_record(op, prevDoc)` 也只收 op 与 prevDoc。
  2. desktop `editor.value.on('json-change', ...)`（`packages/desktop/src/renderer/src/components/editorWithTabs/editor.vue:1616`）：回调不读 `doc`。
- 疑似点逐一排除：`buildReplaceOp` 的 prevState/nextState 是函数返回值字段；desktop `FileChangePayload`、`criticalPayload`、`RipgrepPayloadEnvelope` 等同名 payload 属 bus/IPC/搜索域，与编辑器事件无关；测试 listener 均无参或不读 doc。
- 旁证（已失效）：`// TODO: remove doc in future`（原 `state/index.ts:211` 与 `:283`）两处标记都已删除。
- 另：desktop 全 src 检索 `prevDoc` 命中 0 处。

### (b) History 只读 prevDoc — 成立

- 解构只取 `{ op, source, prevDoc }`（history/index.ts:126-137）。
- 消费：`_record` 内 `json1.type.invertWithDoc(op, asDoc(doc))`（:319）纯函数读 doc 计算逆 op；结果 undoOperation（op 非 doc）入栈；对 doc 零写入、零字段读取。
- `recordRebuild`（:368-372）同样仅 `invertWithDoc`（:372）只读。
- **2026-12-16 复核**：`prevDoc` 现在是 apply 前的 live 树（不是克隆），但仍只在单次 `_record` 同步栈内使用；跨栈存活的安全性由 `getStateContract.spec.ts` 的 C6 钉住。

### (c) 单次 flush 的全文档 structuredClone 清单 — 每键 0 次（2026-12-16 复核）

| #   | 位置                                             | 阶段             | 每键必发                    |
| --- | ------------------------------------------------ | ---------------- | --------------------------- |
| 1   | inlineRenderer/index.ts:124（`getStateLive()`）  | flush 前（渲染） | 是，但**不克隆**            |
| 2   | state/index.ts:331（flush prevDoc，`_apply` 前） | flush 内         | 是，但**不克隆**（live 树） |
| 3   | ——（`doc` 槽已删除）                             | ——               | ——                          |
| 4   | ——（desktop 已改 `getMarkdownLive()`）           | flush 后         | 是，但**不克隆**            |
| 5   | ——（desktop 渲染端已无 `.getState()`）           | ——               | ——                          |

dispatch 路径（state/index.ts:243）另有 1 次 `prevDoc` 引用，同样**不克隆**；它属 undo/redo/rebuild 低频路径，不在击键 rAF flush 内。

## 7. PR-3 事实切口（只列事实）—— 已全部落地（2026-12-16 复核）

- `doc` 槽零消费 → 已删除（`state/index.ts:247-251`、`:351-355`）。
- inlineRenderer 纯只读 → 已改读 live 树（`inlineRenderer/index.ts:124` 的 `getStateLive()`）。
- desktop getMarkdown → 已改从 live 树序列化（`lazyMarkdownPipeline.ts:81,107` 的 `getMarkdownLive()`；`StateToMarkdown.generate` 纯读）。
- `Muya#getState` 公开 API（muya.ts:222-224）**维持克隆语义**——desktop 侧已无生产消费点，克隆只留在外部调用方手里。
- 结果：每键 4 → **0**。`getState()`（克隆语义）与 `getStateLive()`（live 语义）并存，外部代码继续用前者。

## 8. 契约测试

`src/state/__tests__/getStateContract.spec.ts` 钉死以下前提，必须保持全绿：

- C1：外部变异 `getState()` 返回值不影响引擎状态（公开 API 保持克隆语义）。
- C2：listener 内 `prevDoc` 反映 apply 前内容。
- C3：从 `getState()` 克隆重建的块与后续外部变异隔离。
- C4：`getMarkdown()` 快照不受后续 live 树编辑影响。
- C5：两次 `getState()` 返回相互独立的深拷贝。
- C6（M1.2 追加）：`prevDoc` 是 **apply 前的 live 树**（不是克隆），且跨出同步监听栈后仍然完好——这是 PR-3 把 `prevDoc` 改成 live 引用的安全前提。

## 9. 生产代码调用点完整清单（供逐点核对）

**2026-12-16 复核**：下列行号按当前代码重新定位。全文档克隆点（`getState()` 语义，仍会 `structuredClone`）：`state/index.ts:134`（buildReplaceOp 的 prevState，replaceContent 低频）、`:254-256`（`getState()` 本身）、`:269`（`getMarkdown()` 内部调用）；`editor/index.ts:280/422/488/498`（5 处重建时传克隆给 `ScrollPage.updateState`）；`muya.ts:222-224`（公开 API）/`:391-393`（`_forceRender`）/`:1214`（getCursorOffset）。**不再克隆的 live 读取点**：`state/index.ts:243`（dispatch 的 prevDoc）、`:331`（flush 的 prevDoc）、`:264-266`（`getStateLive()`）、`:276-278`（`getMarkdownLive()`）；`history/index.ts:163`；`inlineRenderer/index.ts:124`。desktop 侧已无 `.getState()` 调用。

块级调用点（2026-12-16 复核后，行号随文件位移，语义不变）：`muya.ts:871/872/881/893/909/1172/1323/1458/1473/1512/1552/1574/1658`；`parent.ts:83/126/202`；`format.ts:930/975`；`paragraphContent:409/472/508/846`；`table:88/135/314+322-323`；`copyData.ts:130/168/265/272/294/325`；`paste.ts:99/309`；`paragraphFrontMenu:200`；`tableDragBar:443`。

`getState` 定义点：`state/index.ts:254`（全文档克隆唯一入口）；`muya.ts:222`（委托）；`parent.ts:73`（warn 占位）及各块 override；warn 占位：`scrollPage`、`taskListCheckbox`、`headingCopyLink`。

---

_本文档由 M1.1.1 只读审计产出（2026-09-09），行号基于 601d5c3；2026-12-16 复核并订正了与当前实现的分叉（见文首复核清单）。_
