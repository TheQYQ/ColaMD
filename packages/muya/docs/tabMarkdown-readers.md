# `tab.markdown` 读取方审计（M1.2b 前置）

> **2026-12-16 复核：以下描述与当前实现已分叉。** 本次只做事实订正，未重写结构。分叉点与证据：
>
> 1. **§2 表格里标 `❌ 无 flush` 的行（R5 / R6 / R7 / R8 / R9 / R11）现在都有 flush 了**——文首「状态（2026-09-12）」那一段说的"R5/R6/R7/R8/R9/R11 漏点已在 PR #23 补齐、M1.2b 本体见 PR #25"是**对的**，与表格内容矛盾的是表格本身。逐条证据见 §2 表的"当前是否先 flush"列。
> 2. **行号全部位移，且 store 已拆成 cluster。** `packages/desktop/src/renderer/src/store/editor.ts` 现在只保留 action 入口，实现散到同目录的 `fileSave.ts` / `contentEvents.ts` / `bufferedState.ts` / `tabClose.ts` / `fileChange.ts` 等模块；原文写的 `store/editor.ts ~L555 / ~L584 / ~L769 / ~L812 / ~L730 / ~L1546 / ~L1755 / ~L2153 / ~L1864 / ~L1066 / ~L1156 / ~L1057 / ~L1491` 全部失效。当前位置见 §2 表。
> 3. **序列化管线换成了 lazy pipeline。** json-change 回调不再每次 `getMarkdownLive()`，而是交给 `packages/desktop/src/renderer/src/components/editorWithTabs/lazyMarkdownPipeline.ts`（引擎侧对应 `JSONState.getMarkdownLive()`，`packages/muya/src/state/index.ts:276-278`）。§3 的 dirty 语义一节据此仍然成立。
> 4. **"统一原语"仍然成立，但多了一条更底层的通道**：`bus.emit('flush-active-editor')` → `editor.vue` 的 `flushActiveEditor()`（`packages/desktop/src/renderer/src/components/editorWithTabs/editor.vue:1434-1440`）→ `lazyPipeline.flushActive()`（引擎侧 `Muya.flush()` / `JSONState.flush()`，`packages/muya/src/state/index.ts:308-315`）。

> 目的：M1.2b 把每击键的 `getMarkdownLive()` 全文序列化（1MB ≈ 59ms）改为"脏标记 + flush-on-read"。
> 前提是**每一个**读取 `tab.markdown` / 活动引擎 markdown 的路径在读取前保证内容是最新的。
> 漏挂一个 flush 钩子 = 存盘丢数据。本文档是 M1.2b 实施时的核对清单。
>
> 状态（2026-09-12）：R1–R4/R10 已有守卫（#3803/#2938）；R5/R6/R7/R8/R9/R11 漏点已在 PR #23 补齐；M1.2b 懒序列化本体见 PR #25（`lazyMarkdownPipeline`，flush-on-read 升级了 R1–R11 共用的 `flush-active-editor` 通道）。
>
> 引擎事实（`packages/muya/src/state/index.ts`）：操作经 `requestAnimationFrame` 延迟 apply，
> 任何 `getMarkdown()` / `getMarkdownLive()` / `getState()` 都只反映**已 flush** 的状态，
> 未 flush 的 pending op 不在序列化结果里。因此"读最新内容"的统一原语是：
> **`bus.emit('flush-active-editor')`（即 `editor.flush()`）→ 立即 `getMarkdownLive()`**。
> store 已有 `flushActiveEditor()` action（#3803 引入），保存流已在用。

## 1. 写路径（`tab.markdown` 的唯一写入点）

- `LISTEN_FOR_CONTENT_CHANGE`（`store/editor.ts:718` → `store/contentEvents.ts:148` `listenForContentChange`）：`tab.markdown = markdown`。
  critical 层载荷来自 editor.vue `json-change` 回调（`packages/desktop/src/renderer/src/components/editorWithTabs/editor.vue:1616`），M1.2b 之后该回调交给 `lazyMarkdownPipeline`，不再每键做全文序列化；
  派生层（`markdown: null`）不写 markdown。
- 载入/切 tab：`file-changed` → editor.vue `setContent` 路径写入新文档基线。

## 2. 读路径逐个核对（M1.2b 必须逐一覆盖）

> **2026-12-16 复核**："当前是否先 flush" 一列按当前代码重新核对；实现已从单一 `store/editor.ts` 拆到 `store/` 下的 cluster 模块，位置列给出的是当前的文件:行。

| #   | 位置（当前）                                                                                                   | 用途                                                                     | 当前是否先 flush                                       | 当前状态                            |
| --- | -------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ | ------------------------------------------------------ | ----------------------------------- |
| R1  | `store/fileSave.ts:46`（`sendSaveRequest`，`store/editor.ts:332` `FILE_SAVE` 进入）                            | 手动保存                                                                 | ✅ `store.flushActiveEditor()`                         | 无需改                              |
| R2  | `store/fileSave.ts:46`（同上，`store/editor.ts:349` `FILE_SAVE_AS` 进入）                                      | 另存为                                                                   | ✅                                                     | 无需改                              |
| R3  | `store/fileSave.ts:146`（`moveFileTo`，`store/editor.ts:447` `MOVE_FILE_TO`）                                  | 移动到新文件夹（新文件首存）                                             | ✅                                                     | 无需改                              |
| R4  | `store/fileSave.ts:159`（`responseForRename`，`store/editor.ts:463` `RESPONSE_FOR_RENAME`）                    | 未命名文件改名前保存                                                     | ✅                                                     | 无需改                              |
| R5  | `store/editor.ts:417`（`ASK_FOR_SAVE_ALL`，`store/editor.ts:413`）                                             | 全部保存/关闭：`isSaved && markdown 非空` 过滤 + 组装保存载荷            | ✅ **（复核后已补 flush）**                            | 无需改                              |
| R6  | `store/contentEvents.ts:198`（`handleAutoSave`，`store/editor.ts:722` `HANDLE_AUTO_SAVE`）                     | 自动保存写盘                                                             | ✅ **（复核后已改为 flush 后重读 `tab.markdown`）**    | 无需改                              |
| R7  | `store/contentEvents.ts:251`（`handleDiskChange`，`store/contentEvents.ts:217`）                               | 外部文件变更比对（`newMarkdown === tab.markdown` 判"内容无变化"，#1861） | ✅ **（复核后已补 flush）**                            | 无需改                              |
| R8  | `store/bufferedState.ts:64`（`sendBufferedState` / `createBufferedTabState`）                                  | 崩溃恢复缓冲写 localStorage                                              | ✅ **（复核后已在序列化前统一 flush）**                | 无需改                              |
| R9  | `store/tabClose.ts:44`、`:91`（`SAVE_VERSION_SNAPSHOT`，`store/editor.ts:905`）                                | 版本快照（Manual/Auto/Session End/Pre-restore）                          | ✅ Manual 跟 R1/R2、Auto 跟 R6、Session End 已补 flush | 无需改                              |
| R10 | `store/editor.ts:483`（切 tab 前 flush 旧 tab）                                                                | 切走后用 `fileState.markdown` 恢复邻 tab                                 | ✅ 邻 tab 是非活动 tab，markdown 静态                  | 无需改                              |
| R11 | `packages/desktop/src/renderer/src/components/editorWithTabs/editor.vue:1006`（导出前 `editor.value.flush()`） | 导出全文                                                                 | ✅ **（复核后已补 flush）**                            | 无需改                              |
| R12 | `packages/desktop/src/renderer/src/components/editorWithTabs/editor.vue:1434`（`flushActiveEditor`）           | 源码模式切换（取 `getCursorOffset()`）                                   | ✅                                                     | 无需改                              |
| R13 | `getOptionsFromState` 一带（R8 构造）                                                                          | 崩溃缓冲/自动保存选项                                                    | — 只读 options，不读 markdown                          | 随 R8 覆盖                          |
| R14 | 非活动 tab 的 `tab.markdown` 所有读取                                                                          | —                                                                        | — 非活动 tab 无活引擎，markdown 天然静态               | **任何 flush-on-read 方案不得触碰** |

## 3. dirty 语义（Phase G — G6，不可退化）

- 现状（**2026-12-16 复核已变**）：M1.2b 落地后，**每击键不再做全文序列化与 hash**。`lazyMarkdownPipeline.ts` 把 json-change 分成三层——击键层（`source: 'user'`）只标脏并重挂自动保存计时器，**O(1)/键**；undo/redo 层（`source: 'history'`）立即序列化 + hash（此时必须判定"干净"）；防抖暂停层（最后一次击键后约 120ms）做一次序列化，同时喂给 markdown + hash + TOC + wordCount。hash 本身仍是 FNV-1a 64bit（`syntheticHistory.ts:41-56`），只是不再每键都算。
- 折中（WORKPLAN §6 既定，已按此实现）：
  - **确定态**：正常新编辑（非 undo/redo）→ 直接 `isSaved = false`，不序列化、不 hash；
  - **不确定态**：仅 undo/redo 后才惰性序列化 + hash（此时必须知道"内容是否回到已保存版本"）。
  - 引擎 `json-change` 的 `source` 字段已经提供"本次变更是否来自 undo/redo"的信息（`packages/muya/src/state/index.ts:247-251` 的 dispatch 与 `:351-355` 的 flush 都带 `source`）。
- 保存时更新 `lastSavedHistoryId` 的逻辑要与新 id 分配时机对齐：保存发生在 flush-on-read 之后，
  此时内容已序列化，可顺路给该内容分配/记录 synthetic id，与现语义等价。

## 4. 实施切分建议（每步可独立验证）—— 均已落地

1. **PR-a（本审计）**：文档入库。
2. **PR-b 补漏**：R5 / R6 / R7 / R8 / R9(FORCE_CLOSE_TAB) / R11 先补 flush —— 这是**现状就缺**的防御，
   与懒序列化解耦，先行落地可独立回归（不改变每击键行为）。**✅ 已落地**，位置见 §2 表。
3. **PR-c 懒序列化**：json-change 去掉 `getMarkdownLive()`，脏标记 + undo/redo 惰性 hash，
   `flush-on-read` 桥（store 侧 `ensureFreshMarkdown(id)`：flush → 序列化 → 走既有
   `LISTEN_FOR_CONTENT_CHANGE` critical 路径更新 tab + synthetic history）。**✅ 已落地**，实现在
   `packages/desktop/src/renderer/src/components/editorWithTabs/lazyMarkdownPipeline.ts`。
   回归网：`getStateContract`、`flushPendingOps`、PG15 脏净 e2e、804 desktop 单测。
