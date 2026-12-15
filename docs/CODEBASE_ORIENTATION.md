# ColaMD 代码库速览（新人导向）

> **口径**：2026-12-15 实测，工作区分支 `perf/g1-hot-paths`。
>
> **本文的定位**：这是**阅读导引**，用来快速建立系统性认知，不是权威文档。冲突时以 `docs/PROJECT_GUIDE.md` 与源码为准；本文里凡是新增/更新的结论都标了 `路径:行号`，可自行复核。
>
> **规模**：桌面端 `packages/desktop` 233 个 `.ts` + 48 个 `.vue`；引擎 `packages/muya` 222 个 `.ts`（不含测试）/ 450 个（含测试）。测试：桌面单测 150 个 spec 文件、桌面 E2E 83 个、引擎单测 227 个、引擎一致性 5 个、引擎 E2E 71 个。

---

## 0. 三十秒版本

ColaMD 是一个 **Electron 桌面端所见即所得（WYSIWYG）Markdown 编辑器**，Typora 风格界面，是 MarkText 的 fork（MIT）。仓库是 pnpm monorepo，两个包：

| 包                 | 名             | 角色                                                                 |
| ------------------ | -------------- | -------------------------------------------------------------------- |
| `packages/desktop` | `colamd`       | Electron 壳：主进程（Node 全权）+ preload（沙箱桥）+ 渲染端（Vue 3） |
| `packages/muya`    | `@muyajs/core` | 自带的 Markdown 编辑引擎，独立发布、独立工具链                       |

核心心智模型一句话：**主进程管一切系统能力（文件、窗口、菜单、偏好、搜索、自动更新），渲染端只管界面与状态，引擎只管文档内容树**；三者之间靠 **typed IPC 契约** + **mitt 事件总线**连接。

---

## 1. 项目架构

### 1.1 仓库结构

```
ColaMD/
├── package.json              工作区编排层：所有面向 CI 的命令用 pnpm --filter colamd 代理
├── pnpm-workspace.yaml       packages/* + muya 的 examples / e2e 两个子工作区
├── eslint.config.js          根 ESLint 9 flat config，显式忽略 packages/muya/**
├── knip.json                 只配了 ignoreDependencies / ignoreBinaries
├── scripts/                  postinstall、minify-locales、许可证三件套、2 个 Python 脚本
├── docs/                     PROJECT_GUIDE（权威）、UI_REDESIGN_GUIDE、CI_RUN_LEDGER、PERF_HANDOFF
├── dist/                     electron-builder 产物目录（git-ignored）
└── packages/
    ├── desktop/              包名 colamd
    │   ├── src/{main,preload,renderer,common,shared,types}
    │   ├── static/{locales,welcome,preference.json,icons}
    │   ├── build/            electron-builder 资源（图标、mac entitlements、NSIS installer.nsh）
    │   ├── patches/          pnpm 目录下手工维护的 2 个 .patch（native-keymap / ced）
    │   └── test/{unit,e2e}
    └── muya/                 包名 @muyajs/core
        ├── src/              block / state / inlineRenderer / editor / ui / …
        ├── test/spec/        CommonMark 0.31 + GFM 0.29-gfm 一致性套件
        ├── examples/         Vite vanilla-TS 演示（独立工作区）
        └── e2e/              Playwright 真浏览器套件（独立工作区）
```

根目录**没有** `src/`、`test/`、`static/`、`build/`——都在 `packages/desktop/` 里。

### 1.2 技术栈

| 层次     | 选型                                                                              | 备注                                            |
| -------- | --------------------------------------------------------------------------------- | ----------------------------------------------- |
| 语言     | TypeScript 6.0，`strict: true`                                                    | 桌面端 target ES2022；引擎 ES2020               |
| 桌面壳   | Electron ~42.10                                                                   | ABI `node-v146`，决定原生模块预编译目录         |
| 构建     | electron-vite 5 → `out/{main,preload,renderer}`                                   | 打包用 electron-builder 26                      |
| 前端     | Vue 3 + Pinia 3 + Vue Router 4 + Element Plus                                     | 路由 `createWebHashHistory`                     |
| 编辑引擎 | `@muyajs/core`：`ot-json1` + `ot-text-unicode` + `snabbdom` + `marked` 18 + RxJS  | 见 §3.3 / §4.4                                  |
| 源码模式 | CodeMirror **5**（不是 6）                                                        | `packages/desktop/src/renderer/src/codeMirror/` |
| 全文检索 | `@vscode/ripgrep`（主进程 spawn 子进程）                                          | `packages/desktop/src/main/ipc/ripgrep.ts`      |
| 测试     | Vitest 4（单测/一致性）+ Playwright（E2E，`_electron.launch`）                    | 见 §5.4                                         |
| 包管理   | pnpm 10 workspace，`shamefully-hoist=true`                                        | Node ≥ 20.19                                    |
| 质量门   | ESLint 9 flat（根）+ ESLint 10 antfu（引擎）+ Prettier + knip + husky/lint-staged | 两套 lint 互不覆盖                              |

### 1.3 运行时架构：三进程 + 一引擎

```
┌─ main（packages/desktop/src/main，Node 全权）───────────────────────┐
│ 窗口/菜单/原生对话框 · 文件系统与原子写入 · 偏好存储 · 会话缓冲 ·   │
│ 版本历史 · 拼写检查 · ripgrep 子进程 · 自动更新 · 路径安全域        │
└────────────▲───────────────────────────────┬──────────────────────┘
             │ typed IPC（mt:: 通道，109 个唯一名）  │
┌────────────┴───────────────────────────────▼──────────────────────┐
│ preload（src/preload/index.ts，单文件，sandbox: true）             │
│   contextBridge 暴露 11 个全局                                   │
└────────────▲───────────────────────────────┬──────────────────────┘
             │ window.electron.* / fileUtils.* / window.ripgrep.*    │
┌────────────┴───────────────────────────────▼──────────────────────┐
│ renderer（src/renderer，Vue 3 + Pinia，每个编辑器窗口一个进程）    │
│   界面与状态 · 命令面板 · 菜单 · 导出 · 主题 · i18n                 │
│   ├── @muyajs/core（WYSIWYG 所见即所得）                          │
│   └── CodeMirror 5（源码模式，按需异步加载）                       │
└───────────────────────────────────────────────────────────────────┘
```

编译口径：**`main` 与 `preload` 是 CommonJS，`renderer` 只有 ESM**（renderer 里禁止 `require()`）。

### 1.4 目录职责速查

**主进程 `packages/desktop/src/main`**

| 目录                 | 职责                                                                                                                         | 关键文件                                                                             |
| -------------------- | ---------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| `app/`               | `App` 控制器（ready/second-instance/开窗/路径打开）、`Accessor` DI、`WindowManager`（窗口注册表 + `findBestWindowToOpenIn`） | `app/index.ts`、`app/accessor.ts`、`app/windowManager.ts`                            |
| `cli/`               | argv 解析（`--user-data-dir`/`--safe`/`--disable-gpu`/`--help`/`--version`）；dev 模式强制 userData 为 `colamd-dev`          | `cli/index.ts`                                                                       |
| `commands/`          | 主进程侧命令注册（多数命令在渲染端）                                                                                         | `commands/index.ts`                                                                  |
| `contextMenu/`       | 编辑区**原生**右键菜单；拼写建议必须走 `context-menu` 事件（Electron#28684）                                                 | `contextMenu/editor/index.ts`                                                        |
| `dataCenter/`        | 图片/截图目录与上传器设置（electron-store + schema）                                                                         | `dataCenter/index.ts`                                                                |
| `editorBufferStore/` | **未保存标签内容的磁盘副本**，崩溃/会话恢复用                                                                                | `editorBufferStore/index.ts`                                                         |
| `filesystem/`        | 原子写、Markdown 读取与**编码探测**、每窗口 chokidar watcher                                                                 | `filesystem/watcher.ts`、`filesystem/encoding.ts`                                    |
| `ipc/`               | 沙箱安全 handler 层，一域一文件，由 `ipc/index.ts:15-28` 统一注册 12 组                                                      | `ipc/{fs,menu,shell,ripgrep,window,i18n,fonts,dialog,path,cmd,uploader,bootInfo}.ts` |
| `keyboard/`          | `native-keymap` 键盘布局监听 + 加速器→命令派发                                                                               | `keyboard/index.ts`、`keyboard/shortcutHandler.ts`                                   |
| `menu/`              | **两套并存**：原生 `Menu`（macOS/Windows 菜单）+ 无边框窗口在渲染端自绘菜单条                                                | `menu/index.ts`、`menu/{actions,templates}/`                                         |
| `preferences/`       | 只存不窗：electron-store + schema + 迁移 + 同步广播                                                                          | `preferences/index.ts`                                                               |
| `security/`          | **pathScope**：写/删/移动类操作的白名单根目录                                                                                | `security/pathScope.ts`                                                              |
| `spellchecker/`      | Chromium/Electron 内置拼写检查的薄封装（不是自研词典）                                                                       | `spellchecker/index.ts`                                                              |
| `utils/`             | 内部事件封装、pandoc、离屏打印窗导出图片、生成 GitHub issue                                                                  | `utils/{internalIpc,imageExport,pandoc}.ts`                                          |
| `versionHistory/`    | 按文件快照存：**每文档一个目录**（`index.json` 只放元数据 + 每快照一个正文文件），每文件上限 50 条；旧版单文件自动迁移       | `versionHistory/index.ts`                                                            |
| `windows/`           | `BaseWindow`/`EditorWindow`/`SettingWindow` + `SendGate`（渲染端 ready 闸门）                                                | `windows/{base,editor,setting,sendGate}.ts`                                          |

**渲染端 `packages/desktop/src/renderer/src`**

| 目录              | 职责                                                                                                                                                                                                                  |
| ----------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `components/`     | 界面骨架：`editorWithTabs`（编辑区）、`sideBar`（files/toc/history 三视图）、`titleBar`、`statusBar`、`menuBar`、`commandPalette`、`search`、`unsavedDialog`、`exportSettings`、`import`、`rename`、`recent`、`about` |
| `store/`          | 9 个真 store + 约 14 个"外提的模块函数簇"（见 §3.4）                                                                                                                                                                  |
| `commands/`       | 渲染端命令描述符 + 5 个命令类（QuickOpen / FileEncoding / LineEnding / SpellcheckerLanguage / TrailingNewline）                                                                                                       |
| `codeMirror/`     | CodeMirror 5 封装：4 个自定义 mode（overlay / multiplex / markdownMath / loadmode）                                                                                                                                   |
| `bus/`            | mitt 事件总线 + `listenBoth()`（同时订阅 IPC 与 bus）                                                                                                                                                                 |
| `menu/`           | 无边框窗口自绘菜单的 schema 生成器（与 `main/menu/templates/` 平行）                                                                                                                                                  |
| `prefComponents/` | 设置窗口的 7 个分类页（general/editor/markdown/spellchecker/theme/image/keybindings）                                                                                                                                 |
| `util/`           | 导出（html/pdf/docx）、主题、主题市场、图片清理、TOC 工具                                                                                                                                                             |
| `i18n/`           | 桌面端 i18n（11 语种，只静态打包 en，其余惰性加载）                                                                                                                                                                   |

**引擎 `packages/muya/src`**

| 目录                                | 职责                                                                          |
| ----------------------------------- | ----------------------------------------------------------------------------- |
| `block/`                            | 块类型实现（commonMark / gfm / extra / content / base / scrollPage / mixins） |
| `state/`                            | 文档状态层：`JSONState`（ot-json1）、markdown↔state↔html 转换、TOC            |
| `inlineRenderer/`                   | 自研行内 lexer + rules + 渲染器（KaTeX/Prism/Mermaid/Vega/PlantUML）          |
| `editor/`                           | `Editor`：合并 DOM 事件（RxJS），路由给活动块，维护块树与 JSON 状态同步       |
| `ui/`                               | 浮动 UI 工具体系（`baseFloat`/`baseScrollFloat` + 17 个工具）                 |
| `history/`                          | 真 OT 撤销栈（`invertWithDoc`/`compose`）                                     |
| `selection/` `search/` `clipboard/` | 选区、全文搜索、剪贴板                                                        |
| `event/`                            | `EventCenter` 事件总线                                                        |
| `config/`                           | 默认选项（约 45 项）+ 空块模板（13 种）                                       |

---

## 2. 核心流程

### 2.1 主进程启动时序（`packages/desktop/src/main/index.ts`，118 行）

顶层只有副作用，按执行顺序：

1. `import './globalSetting'` → 写 `global.__static`（打包态 `process.resourcesPath/static`，开发态 `app.getAppPath()/static`）。
2. 写 `process.env.COLAMD_VERSION` / `COLAMD_VERSION_STRING`（`index.ts:18-19`，值由 electron-vite `define` 注入）。
3. `setupExceptionHandler()` → 启 crashReporter、注册 `uncaughtException`/`unhandledRejection`、注册 `mt::handle-renderer-error`。
4. `cli()` 解析 argv → `setupEnvironment(args)`（补 PATH、建 `AppPaths`、`app.setPath('userData')`、建目录）→ `initializeLogger()`。
5. `--disable-gpu` → `app.disableHardwareAcceleration()`。
6. 非 macOS 且非开发态 → 单实例锁，失败即退出。
7. `new Accessor(appEnvironment)`——**DI 容器**，按序构造：`Preference → DataCenter → EditorBufferStore → VersionHistoryStore → CommandManager → Keybindings → AppMenu → WindowManager`。
8. `registerSandboxIpcHandlers(accessor)`——统一注册 preload 用的 12 组沙箱 IPC（**必须在 Accessor 之后**，因为 uploader 处理器要读主进程自己的上传器设置）。
9. `new App(accessor, args).init()`——**只注册** `app.on('ready' | 'second-instance' | 'open-file' | 'activate' | 'web-contents-created')`。
10. `app.on('ready')` → `App.ready()`：初始化语言 → 授予 pathScope 根 → 解析启动计划（恢复会话 / 打开 argv 文件 / 空白窗）→ 应用主题 → 注册偏好广播通道 → `createWindow()`。

两处非显然的"只跑一次"保护：Linux 用 `nativeTheme.once('updated')` 与 150ms 定时器赛跑决定开窗时机；系统主题监听用标志位避免重复注册。

### 2.2 渲染端启动时序

1. `src/renderer/src/main.ts:23-24`：`window.colamd = {}` → `bootstrapRenderer()`（**在 Vue 之前**）。
2. `bootstrap.ts`：注册 `error`/`unhandledrejection` 处理器 → 从 `location.search` 解析 `cff/cfs/debug/hsb/theme/tbs/udp/wid/type` → 构造 `RendererPaths` → 写 `window.colamd = { initialState, env, paths }`。
3. `main.ts:30-46`：`createApp(Main)` → `createRouter(createWebHashHistory())` → `app.use(router / pinia / i18n)` → `mount('#app')`。Element Plus 的**样式全局引入**、**组件按需解析**（unplugin-vue-components）。
4. 路由只有两页：`/editor` → `pages/app.vue`；`/preference` → `pages/preference.vue`（7 个子路由）。**全部组件懒加载**（PERF-01 拆包：设置窗不该解析编辑器 chunk）。
5. `pages/app.vue:180-235` 挂载时集中注册约 30 个 `LISTEN_*`，**最后**才发 `mt::renderer-ready`——主进程在此之前一直持有 `mt::*` 发送（由 `SendGate` 闸门保证）。

**渲染端 ready 握手**（防止主进程早于渲染端就绪就推送消息）：

1. `EditorWindow` 持有一个 `SendGate`（`windows/sendGate.ts:19-37`）。
2. `did-finish-load` 时设 5000ms 兜底定时器，并把 bootstrap 发送包进 `whenReady()`。
3. 渲染端发 `mt::renderer-ready` → 主进程**按 sender 解析窗口**（不信渲染端自报 id）→ `editor.markRendererReady()` → `SendGate.release()` 冲刷队列。
4. `reload()` 时 `SendGate.rearm()` 重新武装。

### 2.3 打开 → 编辑 → 保存 → 关闭（端到端链路）

**打开**

```
用户双击文件 / 命令行 argv / 文件关联
  → main: App._openPathList()          对目录 addAllowedRoot(dir)，对文件 addAllowedRoot(dirname)
  → main: WindowManager.findBestWindowToOpenIn(path)   按文件路径给候选窗口打分
  → main → renderer: mt::open-file / mt::open-file-by-window-id / app-open-file-by-id
  → renderer: store/editor.ts LISTEN_FOR_BOOTSTRAP_WINDOW → 建 tab → 读文件
  → renderer: editor.vue → muya.setContent(markdown)
```

- 读文件在主进程（`mt::fs::read-file`），带**编码探测**（`ced` 猜编码 → `iconv-lite` 转码，`main/filesystem/encoding.ts:73-78`）。
- **pathScope**：读通道刻意不设限（读是用户已授权打开的文档），写/删/移动类通道逐个 `assertPathInScope`。

**编辑**

```
击键
  → muya: Content.text setter → fast-diff 生成文本 op → jsonState.editOperation()
  → rAF 批处理落 op → emit('json-change')
  → renderer: editor.vue lazyPipeline.onJsonChange()   懒序列化，省掉每次按键的全文档序列化
  → muya: Editor.updateContents() 的 pick/drop walker 只对那一个 content block 施加 op
  → 只重写该 block 的 innerHTML
  → renderer: store/editor.ts LISTEN_FOR_CONTENT_CHANGE → 更新 dirty 标记 / TOC / 字数
```

**保存**

```
Ctrl+S / 自动保存（autoSave + autoSaveDelay 毫秒）
  → renderer: store/fileSave.ts saveFile()
  → main: mt::response-file-save → main/menu/actions/file.ts
  → main: filesystem 原子写（write-file-atomic + fsync）→ 回 mt::tab-saved
  → renderer: store/editor.ts 标记 tab 已保存
```

- 崩溃缓冲另有一路：未保存内容写 `{userData}/editorStates/{uuid}_editor_buffer_store.json`（主进程侧，`write-file-atomic` + 每文件 promise 队列串行化）。

**关闭**

```
关闭标签 / 关闭窗口
  → renderer: store/tabClose.ts closeTab() → 有未保存 → bus.emit('show-unsaved-dialog')
  → 组件 unsavedDialog 显示（最多 5 个文件名 + 隐藏计数）→ 用户选择
  → main: mt::close-window-confirm / mt::unsaved-dialog-response
  → main: 关 watcher、删缓冲副本、窗口生命周期收尾
```

### 2.4 命令执行：三入口一条路径

菜单、原生快捷键、命令面板**共用同一套命令 id**：

```
common/commands/constants.ts        COMMANDS 常量表 + CommandId 类型（约 90 个 id，Object.freeze）
   ↓
main/commands/                      CommandManager 单例（Map 存储，重复 id 抛错），主进程侧实现
renderer/src/commands/              CommandDescriptor { id, description?, shortcut?, subcommands?, execute? }
   ↓
触发三入口：
  ① 原生菜单（macOS/Windows）        main/menu/actions/* → 直接调主进程实现
  ② 键盘快捷键                       main/keyboard/shortcutHandler.ts → 加速器 → 命令 id → execute
  ③ 命令面板 Ctrl+Shift+P            renderer/components/commandPalette → commandCenter.executeCommand(id)
   ↓
渲染端动作统一走 bus.emit('cmd::execute', commandId)
```

- **快捷键默认值在主进程**，按平台三份：`main/keyboard/keybindingsWindows.ts` / `keybindingsLinux.ts` / `keybindingsDarwin.ts`，格式 `Map<命令id, accelerator 串>`（如 `['file.save','Ctrl+S']`），未绑定写空串。
- 渲染端通过 `mt::keybindings-response` 拿到 `{commandId: accelerator}`，命令中心拆 token 填进每条命令的 `shortcut`（`store/commandCenter.ts:50-58`）。
- `src/common/keybinding/index.ts` **不含 keymap**，只有 accelerator 归一化工具 `isEqualAccelerator`。
- 菜单里的快捷键提示优先读命令中心已填的 `shortcut`，少数项走硬编码 `FALLBACK_HINTS`。

### 2.5 全文搜索链路

```
渲染端 node/ripgrepSearcher.ts
  → preload window.ripgrep.start({ pattern, cwd, ... })
  → main: ipc/ripgrep.ts spawn ripgrep 子进程（--json 输出流式解析）
  → main → renderer: mt::rg::match / mt::rg::progress / mt::rg::done / mt::rg::error / mt::rg::cancelled
  → 渲染端渲染结果列表
```

- ripgrep 二进制路径：`COLAMD_RIPGREP_PATH` 覆盖，否则用 `@vscode/ripgrep` 自带（`ipc/bootInfo.ts:28-33`）。
- 通道载荷类型放在 `src/shared/types/ripgrep.ts`，曾因 `unknown` 载荷被收紧过。
- 引擎内部还有一套独立的全文搜索（`src/search/index.ts`），走块树扫描，与 ripgrep 是两回事。

### 2.6 导出链路

```
菜单 → bus.emit('showExportDialog', type) → components/exportSettings/index.vue
     → bus.emit('export', options) → editor.vue handleExport
     → 分支：
        styledHtml / pdf  → util/{exportHtml,pdf}.ts + services/printService.ts
        docx              → util/exportDocx.ts + util/docx/（零依赖，DOMParser 解析 HTML → 手写 OOXML + 自写 STORE-only ZIP）
        png / jpeg        → main/utils/imageExport.ts::exportDocumentImage（离屏窗）
        epub / latex / rtf / opml → main/utils/pandoc.ts::exportViaPandoc（外部 pandoc CLI，缺失则预检提示）
```

共 **8 种格式**，其中 **4 种依赖外部 pandoc**。导入走 pandoc：`main/menu/actions/file.ts` → `openPandocFile` → `pandoc(path, 'markdown')`。

---

## 3. 接口与组件

### 3.1 IPC 契约面（唯一的跨进程契约）

**单一事实来源**：`packages/desktop/src/shared/types/ipc.ts`（实测 **472 行**），四张表：

| 表                     | 条目数 | 语义                                                    |
| ---------------------- | ------ | ------------------------------------------------------- |
| `IpcInvokeChannels`    | 45     | 渲染端 `invoke` → 主进程 `handle`，带 `args`/`ret` 类型 |
| `IpcSendChannels`      | 83     | 主进程 `send` → 渲染端 `on`，单向推送                   |
| `IpcSyncChannels`      | 2      | 同步：`mt::boot-info`、`mt::paths::is-same-sync`        |
| `IpcMainEventChannels` | 70     | 主进程 → 渲染端事件（菜单点击、窗口事件等）             |

实测注册点：`typedHandle` **45**、`typedOn` **63**、`typedSyncOn` **2**（唯一通道名 **109** 个，注册点 **110** 个——`mt::shell::open-external` 同时注册了 handle 与 on）。

**注册包装器**：`ipc/typedHandle.ts:18`、`ipc/typedOn.ts:25`/`:39`。裸 `ipcMain.handle`/`ipcMain.on` 被根 ESLint 禁止，仓库内唯一例外是 `utils/internalIpc.ts:13`（进程内通道，运行时字符串、不进契约）。

**命名不统一**：`mt::` 是主流但不彻底——例外如 `update-buffer-state`、`app-create-editor-window`、`menu-clear-recently-used`、`settings::change-tab`、`language-changed`；`mt::` 内部层级也不统一（`mt::fs::read-file` 双冒号 vs `mt::fs-trash-item` vs `mt::version-history:save`）。

**按功能分组的通道面**（节选，完整见 `src/shared/types/ipc.ts`）：

| 组              | 代表通道                                                                                                                                                                             |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 文件系统        | `mt::fs::read-file` `readdir` `is-file` `is-directory` `path-exists` `copy` `move` `write-file` `output-file` `unlink` `ensure-dir` `is-executable`、`mt::fs-trash-item`             |
| 对话框          | `mt::dialog::open` `save` `message-box` `error-box`                                                                                                                                  |
| 窗口            | `mt::win::is-maximized` `is-fullscreen` `minimize` `maximize` `unmaximize` `close` `set-fullscreen` `toggle-fullscreen`                                                              |
| Shell / 剪贴板  | `mt::shell::open-external` `open-path` `show-item`、`mt::clipboard::read-text` `write-text` `guess-file-path`                                                                        |
| 路径            | `mt::paths::is-image`                                                                                                                                                                |
| 搜索            | `mt::rg::start` `cancel`；推送 `mt::rg::match` `progress` `done` `error` `cancelled`                                                                                                 |
| 版本历史        | `mt::version-history:save` `list` `get-content` `delete` `clear`                                                                                                                     |
| 拼写检查        | `mt::spellchecker-get-available-dictionaries` `-get-custom-dictionary-words` `-remove-word` `-set-enabled` `-switch-language`                                                        |
| 快捷键          | `mt::keybinding-get-keyboard-info` `-get-pref-keybindings` `-save-user-keybindings`                                                                                                  |
| 偏好 / 用户数据 | `mt::ask-for-user-preference` `set-user-preference` `ask-for-user-data` `set-user-data` `broadcast-preferences-changed` `broadcast-user-data-changed`                                |
| 菜单            | `mt::menu::popup` `click` `closed` `open-path` `get-recent-documents` `native-clipboard`                                                                                             |
| 编辑器动作      | `mt::editor-edit-action` `editor-format-action` `editor-paragraph-action` `editor-ask-file-save` `editor-close-tab`                                                                  |
| 文件保存回执    | `mt::response-file-save` `-save-as` `-move-to` `mt::response-export` `mt::response-print` `mt::tab-saved` `mt::tab-save-failure`                                                     |
| 标签与窗口      | `mt::switch-tab-by-index` `-by-file_path` `tabs-cycle-left` `-right` `window-add-file-path` `window-change-file-path` `window-file-saved` `window-close-by-id` `window-reload-by-id` |
| 目录树          | `watcher-watch-file` `-directory` `unwatch-file` `-directory` `-all-by-id`、`mt::update-file`、`mt::update-object-tree`                                                              |
| 导入导出辅助    | `mt::show-export-dialog` `mt::export-success` `mt::pandoc-not-exists` `mt::make-screenshot` `mt::screenshot-captured`                                                                |

**通道类型强度**：`unknown` 载荷是**棘轮管理的债**，不是自由区——`test/unit/specs/ipc-unknown-ledger.spec.ts` 按定位器核对台账，新增 unknown 即红、总数只减不增。

### 3.2 preload 暴露的 API

`packages/desktop/src/preload/index.ts:312-323` 通过 `contextBridge` 暴露 **11 个全局**：

| 全局                    | 内容                                                                                                                                                                                                                              |
| ----------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `window.electron`       | `ipcRenderer`（6 方法）、`shell`（3）、`clipboard`（3）、`dialog`（4）、`webFrame`（1）、`webUtils`（1）、`windowControl`（9，含 `popupMenu`）、`process`（platform/arch/versions/env/resourcesPath/cwd）、`paths`、`isUpdatable` |
| `window.process`        | 浏览器安全的 shim（platform/arch/versions/env/resourcesPath/cwd/nextTick）                                                                                                                                                        |
| `window.rgPath`         | ripgrep 二进制路径                                                                                                                                                                                                                |
| `window.fileUtils`      | isFile/isDirectory/copy/ensureDir/outputFile/move/writeFile/readFile/pathExists/unlink/readdir/isExecutable + 纯函数 isChildOfDirectory/hasMarkdownExtension/isSamePathSync/isImageFile                                           |
| `window.path`           | pathe 的 12 个路径函数（**故意不暴露 posix/win32**：自引用会破坏结构化克隆）                                                                                                                                                      |
| `window.commandExists`  | `{ exists(name) }`                                                                                                                                                                                                                |
| `window.i18nUtils`      | `{ loadTranslations(language) }`                                                                                                                                                                                                  |
| `window.ripgrep`        | start/cancel/onMatch/onProgress/onDone/onError/onCancelled                                                                                                                                                                        |
| `window.uploader`       | `{ uploadImage(req) }`                                                                                                                                                                                                            |
| `window.versionHistory` | save/list/getContent/delete/clear                                                                                                                                                                                                 |
| `window.fonts`          | `{ list() }`                                                                                                                                                                                                                      |

**沙箱设置**（`src/main/config.ts:11-26`）：三类窗口全部 `contextIsolation: true` + `sandbox: true` + `nodeIntegration: false`；开发态放宽 `webSecurity` 以便 Vite dev server 加载 `file://` 图片。`app/index.ts:133-143` 拒绝 `will-attach-webview`、`will-navigate`、`setWindowOpenHandler`。

**preload 的两个特殊约束**：

- 启动时一次**阻塞**的 `ipcRenderer.sendSync('mt::boot-info')`（`:58`）——免 `await` 读平台信息。
- 拖放信任锚：`mt::window::drop` 只允许 preload 自己的监听器发送，页面脚本调用被静默丢弃（`preload/dropBridge.ts:14-20`）——因为 `webUtils.getPathForFile` 对 JS 构造的 File 返回空串。

> 改动 preload 时要同步改三处：契约 `shared/types/ipc.ts`、preload 本身、ambient 声明 `src/types/global.d.ts`。

### 3.3 引擎公开 API（`@muyajs/core`）

**包导出**（`packages/muya/src/index.ts`）：`Muya` 主类；类型 `IMuyaOptions`/`IMuyaPluginConstructor`/`IPluginEntry`/`TState`/`ITocItem`/`IRenderToStaticHTMLOptions`/`ILocale`；函数 `MarkdownToHtml`、`renderToStaticHTML`、`escapeHTML`/`sanitize`/`unescapeHTML`/`wordCount`/`generateGithubSlug`/`getImageInfo`；**17 个 UI 工具**；10 个 locale。

**`Muya` 类**（`packages/muya/src/muya.ts`）：

| 分类       | 方法                                                                                                                                                                                                                                                                                                  |
| ---------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 生命周期   | `constructor(element, options?)`、`init()`、`destroy()`、`setOptions(options, forceRender?)`、`locale(ilocale)`                                                                                                                                                                                       |
| 事件       | `on` / `off` / `once`（走 `EventCenter`）                                                                                                                                                                                                                                                             |
| 读取       | `getState()`、`getMarkdown()`、`getMarkdownLive()`（热路径用，不做全量深拷贝）、`getTOC()`、`getTocBlockElement(slug)`、`getHistory()`                                                                                                                                                                |
| 编辑       | `setContent(content, autoFocus?)`、`replaceContent(content, recordSelection?)`（**单一撤销边界**）、`format(type)`、`updateParagraph(type)`、`resetToParagraph(block)`、`duplicate()`、`insertParagraph()`、`deleteParagraph()`、`createTable()`、`insertImage()`、`replaceCurrentWordInlineUnsafe()` |
| 选区与光标 | `getSelection()`、`setCursor()`、`setCursorByOffset()`、`getCursorOffset()`、`selectAll()`、`focus()`、`hasFocus()`、`blur()`                                                                                                                                                                         |
| 撤销重做   | `undo()`、`redo()`、`setHistory()`、`clearHistory()`                                                                                                                                                                                                                                                  |
| 搜索       | `search(value, opts)`、`find('previous'\|'next')`、`replace(value, opt)`                                                                                                                                                                                                                              |
| 复制粘贴   | `copyAsMarkdown()`、`copyAsHtml()`、`copyAsRich()`、`pasteAsPlainText()`、`pasteImage(src)`                                                                                                                                                                                                           |
| 浮层       | `hideAllFloatTools()`、`setFocusMode(b)`、`setListIndentation(n)`、`invalidateImageCache()`、`flush()`                                                                                                                                                                                                |
| 插件       | 静态 `Muya.use(plugin, options)` 注册全局 UI 插件                                                                                                                                                                                                                                                     |

**宿主钩子**（`IMuyaOptions` 里的 5 个回调，引擎不知道 Electron 存在，靠宿主喂）：

| 钩子                           | 用途                                                                       |
| ------------------------------ | -------------------------------------------------------------------------- |
| `imageAction(src, alt, title)` | 图片持久化策略（复制到资源目录 / 上传图床 / 保留路径），返回写入文档的 src |
| `clipboardFilePath()`          | 剪贴板里是**文件**时解析成绝对路径（`webUtils.getPathForFile`）            |
| `clipboardText()`              | 读系统剪贴板纯文本（沙箱渲染端够不着，只能靠 IPC 桥）                      |
| `getPathForFile(file)`         | 拖放文件 → 本地路径                                                        |
| `plugins[]`                    | 实例级插件（与全局 `Muya.use()` 同名时**实例级优先**）                     |

### 3.4 公共组件与状态模块

**9 个真 store**（Pinia，7 个 setup 风格 + `editor`/`preferences` 两个 options 风格）：

| Store                                            | 文件                                        | 核心职责                                                            |
| ------------------------------------------------ | ------------------------------------------- | ------------------------------------------------------------------- |
| `main`                                           | `store/index.ts`                            | 平台、版本、窗口激活状态、初始化标志                                |
| `editor`                                         | `store/editor.ts`（32 KB，约 90 个 action） | 标签、当前文件、TOC、保存/导出/关闭/切换/自动存——事实上的上帝 store |
| `preferences`                                    | `store/preferences.ts`                      | 全部用户偏好，经 `mt::set-user-preference` 同步                     |
| `project`                                        | `store/project.ts`                          | 打开的目录与文件树、新建/粘贴/重命名                                |
| `commandCenter`                                  | `store/commandCenter.ts`                    | 命令注册表 + `executeCommand`；接收 `mt::keybindings-response`      |
| `layout`                                         | `store/layout.ts`                           | 面板可见性与宽度                                                    |
| `autoUpdates` / `notification` / `listenForMain` | 同名文件                                    | 自动更新 / 通知 / IPC→bus 中继                                      |

**约 14 个"外提的模块函数簇"**——不是 store，导出 `(store, ...)` 纯函数，由 store 的 action 转委托：

| 簇                                    | 导出                                                                                                         |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `store/fileSave.ts`                   | saveFile / saveFileAs / setPathname / markTabSaved / tabSaveFailure / moveFileTo / rename / renameIfNeeded   |
| `store/fileChange.ts`                 | applyFileChange / setSaveStatusWhenRemove / listenForClose                                                   |
| `store/contentEvents.ts`              | listenForContentChange / handleAutoSave / handleDiskChange                                                   |
| `store/tabLifecycle.ts`               | exchangeTabsById / cycleTabs / switchTabByFilepath / switchTabByIndex / newUntitledTab / newTabWithContent   |
| `store/tabClose.ts`                   | closeTab / forceCloseTab / closeUnsavedTab / closeOtherTabs / closeSavedTabs / closeAllTabs / closeTabsByIds |
| `store/tabOps.ts`                     | selectTabAfterClose / nextCycleIndex / exchangeTargetIndex / initialTabsToOpen（纯下标代数）                 |
| `store/selectionState.ts`             | invalidateSelectionMenuCache / updateTocState / selectionChange / persistCursor / selectionFormats           |
| `store/exportPrint.ts`                | captureExportSource / sendExportResponse / listenForExportSuccess / sendPrintResponse                        |
| `store/imageCleanupActions.ts`        | askForImageAutoPath / imageDeleted / cleanupUnreferencedImage                                                |
| `store/help.ts`                       | 文件状态工厂 + 换行归一 + crash-buffer 格式                                                                  |
| `store/bufferedState.ts`              | 会话缓冲（5s debounce / 30s maxWait）                                                                        |
| `store/treeCtrl.ts` / `treeEvents.ts` | addFile / addDirectory / resortTree / unlinkFile / processTreeEvent                                          |
| `store/windowSession.ts`              | applyBootstrapEditor / restoreBufferedEditorState                                                            |

> **约定**（AGENTS.md）：store 内部的调用必须仍走 `store.X()`，绕过动作分派会被现有测试抓到。

**引擎侧的公共组件**：`src/ui/` 下 17 个工具，每个带 `static pluginName`（`formatPicker`/`emojiPicker`/`quickInsert`/`frontMenu`/`linkTools`/`imageToolbar`/`tablePicker`/`codePicker`/`previewTools`/`footnoteTool`/`tableColumnTools`/`tableRowColumMenu`/`tableDragBar`/`imageSelector`/`imagePathPicker`/`transformer`），经 `Muya.use()` 或 `options.plugins` 注册。

### 3.5 引擎 → 桌面的桥接

- **渲染端 → 引擎**：mitt 事件总线（`renderer/src/bus/index.ts`）。`listenBoth(channel, fn)` 一次订阅同时挂 IPC 与 bus，于是原生菜单、窗口内菜单、命令面板共用同一条动作路径。编辑器订阅的全部 bus 事件集中在 `editorBusHandlers` 一张表（`editor.vue:1509-1541`），挂载时 bind、卸载时 unbind。
- **引擎 → 渲染端**：直接用引擎的 `.on(...)`：`json-change`（→ 懒序列化管线）、`selection-change`（→ 选区菜单状态）、`image-deleted`、`heading-copy-link`、`format-click`、`preview-image`。

---

## 4. 数据模型

### 4.1 这个项目**没有数据库**

所有持久化都是**本地文件**，共四种落地方式：

| 方式                                 | 用在哪                       | 库                     |
| ------------------------------------ | ---------------------------- | ---------------------- |
| electron-store（JSON + schema 校验） | preferences、dataCenter      | `electron-store` v11   |
| write-file-atomic（原子写 + fsync）  | 会话缓冲、版本历史、文档保存 | `write-file-atomic` v7 |
| 手写 JSON（fs.writeFileSync）        | 最近文档列表                 | 原生 fs                |
| 目录 + 二进制                        | 图片、截图、日志             | 原生 fs                |

### 4.2 磁盘布局

用户数据根 = `app.getPath('userData')`（dev 模式为 `colamd-dev`）。

| 落点                                                      | 内容                                                                                                       | 位置                                                             |
| --------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------- |
| `{userData}/preferences.json`                             | 用户偏好（electron-store，name=`preferences`）                                                             | `main/preferences/index.ts:28,71-74`                             |
| `{userData}/dataCenter.json`                              | 图片目录、截图目录、上传器设置、已上传图片清单                                                             | `main/dataCenter/index.ts:18,57-60`                              |
| `{userData}/editorStates/{uuid}_editor_buffer_store.json` | 未保存标签的磁盘副本（崩溃恢复）                                                                           | `common/envPaths.ts:27`；`main/editorBufferStore/index.ts:50-52` |
| `{userData}/versionHistory/{sha1(path)}/`                 | 每文档一个目录：`index.json`（快照元数据 + 正文 sha1）+ 每份快照一个 `{file}.md`（正文），每文件上限 50 条 | `main/versionHistory/index.ts`                                   |
| `{userData}/recently-used-documents.json`                 | 最近 12 条路径                                                                                             | `main/utils/recentDocuments.ts:6`                                |
| `{userData}/images/`、`{userData}/screenshot/`            | 上传图片与截图                                                                                             | `main/dataCenter/index.ts:67-68`                                 |
| `{userData}/logs/{YYYY}{M}/main.log`、`renderer-{id}.log` | 主进程/渲染端日志                                                                                          | `common/envPaths.ts:21-25`                                       |

**损坏自愈**：preferences 与 dataCenter 在构造 Store **之前**先做 schema 校验与隔离（quarantine），避免崩溃循环——`preferences/index.ts:67-70`、`preferences/preferencesFileGuard.ts`。

**写入串行化**：`editorBufferStore` 用模块级 `Map<string, Promise<void>>` 按文件串行化原子写，且队列链永不 reject（`editorBufferStore/index.ts:187-206`）。

### 4.3 偏好 schema（79 个键）

`packages/desktop/src/main/preferences/schema.json` 是**扁平**的 `键 → JSON Schema` 映射（electron-store 直接吃这个形状），按域分：

| 域          | 代表键                                                                                                                                                                                                                                                                                                                                                             |
| ----------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 通用        | autoSave / autoSaveDelay / titleBarStyle / openFilesInNewWindow / zoom / hideScrollbar / alwaysEnableAccessibility / fileSortBy / fileSortOrder / lastOpenedFolder / startUpAction / defaultDirectoryToOpen / language                                                                                                                                             |
| 编辑器      | editorFontFamily / fontSize / lineHeight / wrapCodeBlocks / editorLineWidth / codeFontSize / codeFontFamily / codeBlockLineNumbers / autoNumberMathBlocks / sideBarOverlay / trimUnnecessaryCodeBlockEmptyLines / autoPairBracket / autoPairMarkdownSyntax / autoPairQuote / endOfLine / defaultEncoding / autoGuessEncoding / trimTrailingNewline / textDirection |
| Markdown    | hideQuickInsertHint / hideLinkPopup / autoCheck / autoNormalizeLineEndings / preferLooseListItem / bulletListMarker / orderListDelimiter / tabSize / listIndentation / frontmatterType / superSubScript / footnote / mathLatexDelimiters / inlineComment / definitionList / isHtmlEnabled / isGitlabCompatibilityEnabled                                           |
| 主题        | theme / followSystemTheme / lightModeTheme / darkModeTheme / restoreLayoutState / customCss                                                                                                                                                                                                                                                                        |
| 图表        | sequenceTheme / plantumlServer                                                                                                                                                                                                                                                                                                                                     |
| 拼写        | spellcheckerEnabled / spellcheckerNoUnderline / spellcheckerLanguage                                                                                                                                                                                                                                                                                               |
| 图片        | imageInsertAction / imagePreferRelativeDirectory / imageRelativeDirectoryBase / imageRelativeDirectoryName                                                                                                                                                                                                                                                         |
| 侧栏 / 标签 | sideBarVisibility / tabBarVisibility / sourceCodeModeEnabled / openedFilesInSidebar / treeShowNonMarkdownFiles / treeShowHiddenFiles / treePathExcludePatterns                                                                                                                                                                                                     |
| 搜索        | searchExclusions / searchMaxFileSize / searchIncludeHidden / searchNoIgnore / searchFollowSymlinks                                                                                                                                                                                                                                                                 |
| 文件监听    | watcherUsePolling                                                                                                                                                                                                                                                                                                                                                  |

**枚举必须四份一致**：schema / TS 类型 / UI 下拉 / 解析器，由 `test/unit/specs/preferences-contract-parity.spec.ts` 机械对账。

### 4.4 引擎的内存数据模型

**权威状态是一棵 JSON 树**：

```
TState[]（叶子 TLeafState | 容器 TContainerState）
  └─ JSONState._state        packages/muya/src/state/index.ts:51
     用 ot-json1 op 变更，rAF 批处理落 op，带 revision 计数
```

**运行时是同一棵树的活对象镜像**：

```
TreeNode（prev/next 双向链表节点）        src/block/base/treeNode.ts:11
  ├─ Parent（容器：children: LinkedList<TreeNode> + attachments）  src/block/base/parent.ts:16
  │    └─ 具体块：paragraph / atx-heading / code-block / table / task-list / math-block / diagram / toc-block / footnote / def-list …
  └─ Content（叶子：文本在 _text）        src/block/base/content.ts:332
       └─ Format（可加行内格式的叶子）     src/block/base/format.ts:222
```

- **文本修改**：setter 用 `fast-diff` 生成文本 op → 派发到 jsonState → 只重渲染该 block。
- **聚焦态**：`Parent._active` 布尔 + `mu-active` class，由 `ScrollPage._updateActiveStatus` 批量切换。
- **选区**：`src/selection/index.ts`，三类选择器 `TextSelection`/`ImageSelection`/`TableRectSelection`。
- **块类型注册**：`src/block/index.ts:49-102` 的 `registerBlocks()` 一次性注册 **43 个** block。**新增块类型不在这里注册，`loadBlock` 会返回 undefined。**
- **Markdown 往返**：`markdownToState`（marked）/ `stateToMarkdown` / `markdownToHtml` / `htmlToMarkdown`（turndown + GFM 插件）。引用式链接定义**不是**一等块类型，`case 'def'` 把原始定义行塞回 paragraph 以保证往返无损。

**渲染机制**（与直觉不同，容易踩）：

- 正文**不是** snabbdom patch 驱动——block 用真实 DOM 节点，正文走 `innerHTML` 写入。
- snabbdom 只用于**浮动 UI 工具的 VNode 树**。
- 块级解析用 `marked`（每次 `new Marked()` 独立实例，避免扩展粘滞）+ 自研扩展（math/footnote/defList/frontMatter/taskList）。
- 行内解析是**引擎自研**的字符级 lexer（`src/inlineRenderer/lexer.ts`，944 行）+ rules + 渲染器。

**增量更新的六条路径**（性能工作的落点）：单块文本 op → 只重写该 block 的 innerHTML；顶层块 keyed reconcile（裁公共前后缀，只重建变化的块）；搜索跳转只重渲染涉及的两个块；引用式链接定义变化只重渲染提到该 label 的段落；视口虚拟化（视口外顶层块摘除 DOM、保留块树）；单块超 20000 字符降级为转义纯文本。

**撤销栈是真 OT**，不是快照栈：`ot-json1` 的 `invertWithDoc`/`compose`，按时间窗（1000ms）与词边界合并，IME 恒等 op 有防护。架构上为协同编辑预留了 `transform`，但**没有任何 transport 接上**。

### 4.5 缓存与内存态

| 缓存                                      | 位置                                           | 失效策略                                                       |
| ----------------------------------------- | ---------------------------------------------- | -------------------------------------------------------------- |
| `engineHistoryByTab` + `SyntheticHistory` | `components/editorWithTabs/editor.vue:241-280` | 引擎历史与桌面历史形状不同，另维护按 tab 的映射                |
| `canonicalRootCache`                      | `main/security/pathScope.ts:122`               | 授权根的 realpath 惰性缓存，**无失效机制**（仅测试可清）       |
| `bufferStores`                            | `main/editorBufferStore/index.ts:34`           | 懒加载后常驻；`clearBufferStoresWithAllSaved()` 与窗口关闭时清 |
| 渲染端 `lazyPipeline`                     | `components/editorWithTabs/editor.vue`         | 延迟序列化，避免每次按键全文档序列化                           |
| 渲染端 i18n 在途去重 Map                  | `renderer/src/i18n/index.ts`                   | 语言加载在途去重                                               |
| `pathScope` 授权根 Set                    | `main/security/pathScope.ts:65`                | 进程内全局可变，**无 TTL**，随打开目录线性增长                 |

### 4.6 没有消息队列——进程内替代物

| 需求           | 本项目的做法                                                                                                          |
| -------------- | --------------------------------------------------------------------------------------------------------------------- |
| 跨进程异步通知 | typed IPC 的 `IpcSendChannels` / `IpcMainEventChannels`                                                               |
| 渲染端内部解耦 | mitt 事件总线（`renderer/src/bus/index.ts`），订阅时做异常隔离                                                        |
| 主进程内部广播 | `utils/internalIpc.ts`（进程内 `ipcMain.on`，**不进契约**，渲染端可伪造——所以这三个通道各自补了 `assertPathInScope`） |
| 搜索结果流     | ripgrep 子进程 + `mt::rg::*` 流式事件                                                                                 |
| 引擎内部       | `EventCenter`（`src/event/index.ts`）                                                                                 |

---

## 5. 配置与部署

### 5.1 环境变量

| 变量                                                   | 作用                                                                                                                                  | 位置                                   |
| ------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------- |
| `NODE_ENV`                                             | `development` 决定 dev userData、单实例锁跳过、`webSecurity` 放宽、日志级别                                                           | 多处                                   |
| `COLAMD_VERSION` / `COLAMD_VERSION_STRING`             | 构建期注入的版本号                                                                                                                    | `electron.vite.config.ts:32-35`        |
| `COLAMD_DEBUG` / `COLAMD_VERBOSE` / `COLAMD_SAFE_MODE` | 调试/详细日志/安全模式                                                                                                                | `main/app/env.ts:71-104`               |
| `COLAMD_EXIT_ON_ERROR` / `COLAMD_ERROR_INTERACTION`    | 启动失败时是否弹框退出                                                                                                                | `main/index.ts:95-96`                  |
| `COLAMD_FORCE_ACCESSIBILITY`                           | 强制构建无障碍树（每个按键成本 10-45 倍）                                                                                             | `main/app/index.ts:53`                 |
| `COLAMD_DEBUG_KEYBOARD`                                | 打印键盘布局调试信息                                                                                                                  | `main/keyboard/shortcutHandler.ts:157` |
| `COLAMD_PANDOC`                                        | pandoc 可执行文件路径覆盖                                                                                                             | `main/utils/pandoc.ts:14`              |
| `COLAMD_RIPGREP_PATH`                                  | ripgrep 二进制路径覆盖                                                                                                                | `main/ipc/ripgrep.ts:14`               |
| `PERF_TESTING`                                         | 性能测试模式（影响日志/初始化）                                                                                                       | `common/i18n.ts:33`                    |
| `ELECTRON_FORCE_IS_PACKAGED`                           | **本机 e2e 的头号坑**：置真会让 `app.isPackaged` 变真，静态资源解析到 `resources/` 而非 `packages/desktop/static`，整轮 0 passed      |
| `ELECTRON_RUN_AS_NODE`                                 | **本机 e2e 的第二坑**：置 `1` 时 electron 以纯 Node 模式启动，主进程第一行就抛 `TypeError`，Playwright 报 `Process failed to launch!` |

### 5.2 构建管线

`packages/desktop/electron.vite.config.ts` 产三个目标到 `out/{main,preload,renderer}`：

| 目标     | 形态     | 关键配置                                                                                                                                                                                                                    |
| -------- | -------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| main     | CommonJS | `externalizeDeps.exclude: ['electron-store','plist']`（plist 5 是纯 ESM，不排掉启动即 `ERR_PACKAGE_PATH_NOT_EXPORTED`）、`include: ['native-keymap']`、注入 `COLAMD_VERSION`                                                |
| preload  | CommonJS | `exclude: ['pathe']`——沙箱 preload 只能 `require('electron')`                                                                                                                                                               |
| renderer | **ESM**  | `define: { global: 'globalThis' }`（dragula→custom-event 读 Node `global`）、`assetsInclude: ['**/*.md']`、postcss `stage: 0` 且关掉 `logical-properties-and-values`（#4673 RTL）、`manualChunks` 拆 `vue-vendor` 与 `muya` |

**别名三处一致**（vite / vitest / tsconfig）：`@` → `src/renderer/src`、`common` → `src/common`、`@shared` → `src/shared`；渲染端额外把 `path` 映射到 `pathe`。

**原生模块** `ced` 与 `native-keymap` 需要 C++20 工具链，因此列为 `optionalDependencies` + 由 `scripts/postinstall.ts` 驱动 rebuild；`packages/desktop/patches/` 里两个补丁分别给 `native-keymap` 打开 stdcpp20、给 `ced` 加预编译 `.node` 兜底。

### 5.3 打包与发布

`packages/desktop/electron-builder.yml`：`appId com.colamd.app`、`directories.output: ../../dist`（产物落在仓库根 `dist/`，CI 通配 `dist/*`）、`npmRebuild: false`（rebuild 交给 postinstall）、`electronLanguages: [en-US]`、NSIS 走 `build/windows/installer.nsh`、mac `notarize: false`、extraResources 排除非 min locale、并用 `!*.log` 防 asar 偏移损坏。

- 平台：Windows x64/arm64（NSIS + zip）、macOS x64/arm64（dmg + zip）、Linux（AppImage/snap/deb/rpm/tar.gz）。
- **没有 `publish:` 块**——所有 build 脚本都 `--publish never`，发布只在 `release.yml` 里做。
- 文件关联：`.md`/`.markdown`/`.mmd`/`.mdown`/`.mdtxt`/`.mdtext`。

### 5.4 CI 与质量门

14 个工作流（`.github/workflows/`），按触发组合分六类：

| 类别                                                   | 工作流                                                                                                 |
| ------------------------------------------------------ | ------------------------------------------------------------------------------------------------------ |
| `pull_request` + `workflow_call`                       | `muya-build` `muya-circular` `muya-lint` `muya-test` `muya-e2e`                                        |
| `pull_request` + `workflow_dispatch` + `workflow_call` | `build` `e2e` `muya-spec`                                                                              |
| `pull_request` + push 到 `develop` + `workflow_call`   | `lint` `test`                                                                                          |
| `pull_request` + push 到 `develop`                     | `validate-licenses`（仅 `package.json`/`pnpm-lock.yaml` 变化时起）                                     |
| 只认 `v*` 标签                                         | `release`                                                                                              |
| schedule + `workflow_dispatch`                         | `audit`（每周一 UTC 02:23）、`nightly`（每天 UTC 03:17，workflow_call 调全部 10 条腿，**无路径过滤**） |

**关键结论（新人最容易误解的地方）**：

- 合进 `develop` 只拿到 **lint + 桌面单测（ubuntu/windows）+ 非阻断 coverage**；**E2E 与打包只在 PR 上跑**。合并到 `main` **不产生任何 CI run**（没有工作流认 push 到 `main`）。
- 桌面四条工作流对 `packages/muya/**` 是 `paths-ignore`，muya 六条是 `paths` 包含过滤——所以**纯桌面批次拿不到任何引擎验证，纯引擎批次拿不到任何桌面验证**；但两条路径**都包含 `pnpm-lock.yaml`**，所以改锁文件的依赖批次能拿全套。
- `nightly` 每天在默认分支跑全套 10 条腿，这是 `main` 唯一的自动验证；要验 `develop` 的即时集成态，用 `nightly` 的 `workflow_dispatch` 手跑。

**门禁基线**（实测，见 `AGENTS.md`）：`pnpm check` = lint + typecheck（**86 warnings / 0 errors**）；`pnpm test:unit` = **150 文件 / 1421 通过 + 1 跳过**；`pnpm knip:full` 已清零并成为门禁；`python3 scripts/check-theme-contrast.py` 校验 32 份主题 CSS 的对比度 ≥ 4.5:1；引擎侧 `pnpm -C packages/muya lint` = 9 warnings / 0 errors；`test:spec` = CommonMark **88.0%** / GFM **86.6%**。

### 5.5 本机开发/测试的坑（AGENTS.md 摘要）

| 症状                                                                   | 真因                                                          | 处理                                                                                       |
| ---------------------------------------------------------------------- | ------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| e2e 启动阶段全红（`0ms` + `Can not load static preference.json file`） | shell 里有 `ELECTRON_FORCE_IS_PACKAGED=true`                  | `Remove-Item Env:ELECTRON_FORCE_IS_PACKAGED`                                               |
| e2e 全部 `Process failed to launch!`                                   | shell 里有 `ELECTRON_RUN_AS_NODE=1`                           | `Remove-Item Env:ELECTRON_RUN_AS_NODE`（自检：`electron --version` 应打 v42.x 而非 v24.x） |
| 单测 `localStorage is undefined`                                       | Node 26 默认暴露实验性 `localStorage` 全局，盖住 jsdom 注入的 | `$env:NODE_OPTIONS='--no-experimental-webstorage'`                                         |
| `Could not locate the bindings file`                                   | 用了 `pnpm install --ignore-scripts`，`ced.node` 消失         | 补一次**带脚本**的 `pnpm install`（自检深度别写小：产物在 `.pnpm` 下第 6 层）              |
| 改了 `main`/`preload` 没生效                                           | 只有渲染端接了 Vite HMR                                       | 重启 `pnpm dev`                                                                            |
| 改文件后 eslint 报 `unicode-bom` / `eol-last`                          | 用 PowerShell 的 `Set-Content`/`Out-File`/`>` 写过文件        | 用编辑工具改文件；已污染用 `eslint --fix <files>` 修                                       |

---

## 6. 上手路线

**读代码的推荐顺序**（每一步都能独立跑起来看效果）：

1. `packages/desktop/src/main/index.ts`（118 行）→ `src/main/app/index.ts` 的 `ready()` → `src/main/app/accessor.ts`（DI 容器，看清谁依赖谁）。
2. `src/main/ipc/index.ts` + `src/shared/types/ipc.ts`（**跨进程契约，先看这个**）。
3. `packages/desktop/src/preload/index.ts`（渲染端能碰到什么，全在这里）。
4. `src/renderer/src/main.ts` → `bootstrap.ts` → `pages/app.vue`（界面怎么搭起来的）。
5. `src/renderer/src/store/editor.ts` + `store/fileSave.ts` + `store/tabClose.ts`（核心业务）。
6. `src/renderer/src/components/editorWithTabs/editor.vue`（实测 1712 行，最大的文件；引擎的接入点都在这）。
7. `packages/muya/src/muya.ts`（引擎主类）→ `src/editor/index.ts` → `src/state/index.ts` → `src/block/index.ts`（块注册表）。
8. `packages/muya/src/inlineRenderer/`（渲染机制，最容易与直觉不符的部分）。

**第一次改动建议的落点**（都是低风险、有现成测试兜底的地方）：

- 改一个偏好项 → `preferences/schema.json` + `store/preferences.ts` + `prefComponents/*/config.ts`（**四份枚举要一致**）。
- 加一个菜单项 → `renderer/src/menu/menus.ts`（自绘）+ `main/menu/templates/`（原生）**两处**。
- 加一个命令 → `common/commands/constants.ts` + `renderer/src/commands/index.ts` + `main/commands/`（**三处**）。
- 加一个引擎块类型 → `packages/muya/src/block/<kind>/` + `src/block/index.ts` 的 `registerBlocks()`（**不注册就不生效**）。
- 加一个 IPC 通道 → `shared/types/ipc.ts` + 注册处 + `src/types/global.d.ts`（若走 preload）。

---

## 7. 实测到的文档漂移（供回修 `docs/PROJECT_GUIDE.md`）

| 项                             | PROJECT_GUIDE 记的                    | 实测                                                                                                                |
| ------------------------------ | ------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `shared/types/ipc.ts` 行数     | 489 行（§6.1）                        | **472 行**                                                                                                          |
| preload 暴露全局数             | §4 图写 11 个、§6.2 写 12 个          | **11 个**（§4 对、§6.2 多算了一个）                                                                                 |
| 渲染端文件数                   | 216 文件 / 47 `.vue` + 89 `.ts`（§7） | **48 `.vue` + 122 `.ts`**（仅 `renderer/src`）                                                                      |
| desktop 单测 spec 文件         | 134（§10.3）                          | **150**（AGENTS.md 已更新，PROJECT_GUIDE 未同步）                                                                   |
| desktop E2E spec 文件          | 73（§10.3）                           | **83**                                                                                                              |
| muya 单测 spec 文件            | 224（§10.3）                          | **227**                                                                                                             |
| `ced` 的职责                   | 未言明，易被误解为语法高亮            | **字符编码探测**（`main/filesystem/encoding.ts:73-78`）                                                             |
| `EnvPaths.preferencesFilePath` | —                                     | 返回单数 `preference.json`，实际文件是 `preferences.json`；**全仓无消费者，是死代码**（`common/envPaths.ts:11,32`） |
| 引擎 locale 数                 | 10（`src/index.ts` 导出 10 个）       | 桌面端 11 语种（含 `nl`），引擎只有 10——`MUYA_LOCALES` 映射缺 `nl`，回退 `en`                                       |
| Windows 上 `window-all-closed` | —                                     | **被注册两次**（`main/index.ts:114-118` 与 `main/app/index.ts:131-140`）                                            |
| `editor.vue` 行数              | 1777（§7.3，2026-10-03 测）           | **1712**（文件此后有改动）                                                                                          |

---

## 附：相关文档索引

| 文档                            | 内容                                                                      |
| ------------------------------- | ------------------------------------------------------------------------- |
| `docs/PROJECT_GUIDE.md`         | **权威文档**：结构、模块地图、功能→代码定位表、实测基线面板               |
| `AGENTS.md`                     | 动手须知：环境坑、门禁基线、代码约定、流程                                |
| `packages/muya/ENGINE_GUIDE.md` | 引擎专属指南                                                              |
| `docs/PERF_HANDOFF.md`          | 性能交接（含 G1/R1/R4 各分支实施记录）                                    |
| `docs/UI_REDESIGN_GUIDE.md`     | 界面规范 V1                                                               |
| `docs/CI_RUN_LEDGER.md`         | CI 实跑台账                                                               |
| `README.md` / `README.en.md`    | 对外宣传口径，**Features 段有已知漂移**，看功能请以 PROJECT_GUIDE §9 为准 |
