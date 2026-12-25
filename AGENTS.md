# AGENTS.md

面向人类贡献者与 AI 编码代理的动手须知：只记录"不知道就会做错"的事实、规矩和路径。
本文件覆盖整个 SodaMD 仓库；项目状态（已完成功能、已知限制、技术备忘）见 `docs/HANDOFF.md`，
交接提示词见 `docs/HANDOFF_PROMPT.md`。

## 1. 项目是什么

SodaMD 是一个 Typora 式所见即所得 Markdown 桌面编辑器，界面支持中文/英文切换。

- 仓库根目录就是**当前产品**：单 Cargo workspace（`Cargo.toml` + `crates/*`），纯 Rust 重写，GUI 用 egui 0.29 + eframe，可构建、可运行。
- 原版参考实现在 `D:\code\VibeCoding_Self\tmp\acrhive\`（Electron + Vue 3 + Pinia + CodeMirror 5 + 自研 muya 引擎），已归档到仓库外。只读：不要修改、不要删除；行为不确定时对照它。
- 根 `README.md` / `README.en.md` 是仓库门面（构建、门禁、布局与文档索引）：`README.md` 为完整简体中文，`README.en.md` 为完整 English；两文件顶部提供可点击的语言互链，两版必须同步。

**硬约束（不可协商）**

- 不引入 Chromium / Electron：GUI 必须是纯 Rust（egui 0.29 + eframe，`crates/app/src/bin/sodamd/`）。
- 不引入 GPL 依赖：第三方依赖只用 `deny.toml` 允许的宽松许可（MIT、Apache-2.0、BSD、MPL-2.0、BSL-1.0 等）；项目自身采用 MITNC-1.0（非 OSI 开源许可，见 `LICENSE`）。
- GFM 一致性只升不降：块树往返锁 672/672（100%），GFM HTML 导出断言下限 664/672（98.81%）。
- 四道门禁（fmt / clippy / test / build）必须全绿才能交付。

技术栈：Rust 2024 edition · egui/eframe 0.29 · pulldown-cmark 0.13 · syntect 5 ·
serde/serde_json · chardetng/encoding_rs · notify · rfd。字体全部内嵌（`assets/fonts/`，OFL），不读系统字体。

## 2. 核心原则（CRITICAL）

**最小改动优先。动作层级：Delete > Replace > Add。**

1. **在归属处修复**：把行为放进拥有或观察它的代码路径。修 bug 时不要用"过期检查、初始化标志、跳过首次调用、try/catch 包住坏逻辑"来掩盖症状；要挪动触发点、删掉错误路径。加功能时扩展现有 owner，而不是另起一套并行抽象。
2. **先搜索、再复用**：新建功能、组件、helper、工作流之前先搜全仓库。能复用就复用或改造，能在共享 owner 里合并重复就合并，并删除重复路径。三行相似的代码好过一个没人调的 helper。
3. **先删改、后新增**：bugfix 默认应该是净减少代码，除非能证明删除与挪动不可行。新文件必须先证明它放不进已有的 owner。
4. **范围最小**：只实现最简单的完整方案。不要投机性开关、兼容垫片、策略脚手架、无关清理。测试默认不在范围内：依赖既有覆盖与针对性验证，只有未被覆盖的高风险回归路径才值得补最小测试。
5. **零回归、可交付**：理解你删掉的东西，而不是把坏代码留着当保险。删除无用的 import / 函数 / 类型 / 文件 / 注释，跑相关检查，彻底调试改动的 owner。除非 PR 有意移除并有证据，不要破坏现有功能或工作流。

**Review gate**：每一个新增，评审者都要判断"删掉或改动已有代码是否就能解决问题"——如果能，就是 blocking finding。
缺失或单薄的 PR 描述本身不算 finding。

**不新增基础依赖**：用标准库或已有依赖。确实需要时，先说明理由并确认许可在 `deny.toml` 允许列表内。

## 3. 技术架构

仓库根目录是单 workspace（`crates/*`），产品二进制 `sodamd` 在 `sodamd-app`：

| crate | 职责 |
|---|---|
| `app` | 应用壳：窗口、菜单栏、标签页、侧栏、面板、快捷键、i18n、消息分派；egui 界面在 `src/bin/sodamd/` |
| `document` | Markdown 块树（`Block`，只供 GFM 一致性语料）、版本历史（磁盘快照）、大纲（heading 提取）；**不是**编辑器的运行时模型 |
| `markdown` | pulldown-cmark 解析/序列化、HTML 导出、GFM 一致性语料 |
| `fs` | 编码检测、原子写、文件监听（notify）、目录树操作 |
| `theme` | 设计 token `Tokens`（亮暗两套基础外观，界面所有颜色/字号/间距的来源）；`Theme` 是各预设的编辑器调色板，由 build.rs 从 `assets/themes/*.theme.css` 生成 65 个，并经 `Theme::tokens()` 派生对应的 `Tokens` |
| `config` | 设置持久化（`%APPDATA%\sodamd\preferences.json`） |

- 依赖方向保持单向：`app` → 其余全部；`markdown` → `document`；`fs`/`config` 尽量只依赖 std 与 serde。不要制造环。
- 数据流（运行时）：磁盘文件 → `fs`（检测/读取）→ `Tab.text`（编辑器唯一真源）→ `editor::markdown::spans`（pulldown-cmark 的字节区间 + 样式标志）→ `editor::layout`（LayoutJob / Galley）→ `app`（绘制、编辑与消息）。
- `document::Block` 块树**不在编辑路径上**：它只支撑 GFM 一致性语料（`crates/markdown/tests/conformance.rs` 的块树往返 672/672），app 侧只用 `document` 的 `history` 与 `outline`。撤销/重做由 egui 的 `TextEdit` undoer 承担，不在 `document` 里。
- 所有 UI 状态集中在 `Shell` 结构体，`update()` 是唯一的帧入口；面板按职责拆在 `crates/app/src/bin/sodamd/` 的模块里。
- 浮层（下拉菜单、对话框、命令面板）叠在正文之上，**不挤压**正文布局。
- 零 `unsafe`（整个 workspace），唯一例外是 `crates/app/src/bin/sodamd/chrome.rs` 里的 Win32 调用
  （用户授权的平台边界，用于无边框窗口的原生圆角与系统 PDF 打印）。

## 4. 环境与命令

本机（Windows + MSYS bash）注意：

```bash
export PATH="/d/develop/rust-tool/cargo/bin:$PATH"   # cargo 不在默认 PATH
# bash 的 ls/grep/head 等不在 PATH 上时用 /usr/bin/ls 等绝对路径
```

**常用命令**（在仓库根目录下）：

```bash
cargo run --bin sodamd               # 空编辑器
cargo run --bin sodamd -- README.md  # 启动即打开文件
cargo run --bin sodamd -- docs/      # 启动即打开目录作为工作区
cargo build --workspace
cargo test --workspace
```

**四道门禁（交付前必须全跑）**：

| 门禁 | 命令 |
|---|---|
| 格式 | `cargo fmt --all -- --check` |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| 测试 | `cargo test --workspace` |
| 构建 | `cargo build --workspace` |

- 有 warning 就修，不要用 `#[allow]` 绕过（除非附注释说明理由）。
- 报告门禁时必须给退出码，也要明说哪一门没跑。
- 构建前先关掉正在运行的 `sodamd.exe`，否则 Windows 文件锁会报 `拒绝访问 (os error 5)`。
- CI（`.github/workflows/ci.yml`）在 ubuntu 上跑 fmt，在 ubuntu 与 windows 上跑 clippy / test / build，并额外运行 `--locked` 的 release 测试、rustdoc（`-D warnings`）、MSRV 1.98、未使用依赖、actionlint、行覆盖率（≥76%）、依赖审计/许可证检查与 Windows 安装包干跑；`main` 的必需检查是聚合的 `CI gate`。CI 红与本地门禁红同等对待。
- 依赖审计基线在 `deny.toml` 与 `.cargo/audit.toml`；新增漏洞忽略项必须写明原因并同步两处，unmaintained 忽略项只记入 `deny.toml`。

## 5. 开发流程

1. **接手**：读 `docs/HANDOFF.md` → 跑基线（四道门禁）→ 确认当前状态。
2. **定位**：找到问题的 owner（见第 7 节路径地图），对照仓库外的原版行为（`D:\code\VibeCoding_Self\tmp\acrhive\`）。
3. **修改**：小步、一处一个改动；先删改再新增；保持 `cargo check` 常绿。
4. **验证**：四道门禁 + （涉及界面时）启动程序实机点击验证。
5. **交付**：说明改了什么、每道门禁的结果、没跑的门和原因。

**并行子代理协议**（本仓库大量使用多代理并行）：

- 按**文件**划分写作用域：同一时间一个文件只有一个写者；跨文件公共 API 由集成者（lead）统一改。
- 共享任务板上登记任务、owner、写作用域；完成后标记 complete。
- 子代理交付三项：改动文件、测试结果、门禁退出码。集成者负责最终全量门禁与 diff 复核。
- 子代理报"门禁红"时先分辨是不是别人的在途改动造成的，再修。

## 6. 代码规范

- `cargo fmt` 是唯一格式来源；`clippy -D warnings` 是唯一 lint 来源。
- 注释只写"为什么"不明显的地方（隐藏约束、微妙不变量、绕开某个 bug 的原因），不写"下一行在做什么"。
- 公开 API 有文档注释；crate 内 `#![deny(missing_docs)]` 类的守卫不要移除。
- 测试：单元测试与代码同 crate（`#[cfg(test)]`），集成测试放 `tests/`；新行为带最小回归测试。
- UI 字符串**一律**走 `crates/app/src/i18n.rs`（EN/ZH 成对），不要硬编码。
- 颜色、字号、间距、圆角一律取自 `sodamd_theme::Tokens`，不要硬编码。
- 文件写盘用原子写（临时文件 + rename）；不要覆盖别的应用的数据目录。
- Markdown 语义以 CommonMark/GFM 为准，改动后必须确认一致性分数不降。
- 不新增依赖：先 std，再已有依赖；确实需要时说明理由并检查许可证。

## 7. 关键文件地图

改动类型 → 先看哪里（路径相对仓库根目录）：

- 应用壳各模块 → `crates/app/src/bin/sodamd/`；内嵌字体在 `fonts.rs`，token 到 egui 样式的映射在 `style.rs`，模态对话框与浮层窗口在 `dialogs.rs`，菜单栏与菜单在 `menus.rs`，编辑器在 `editor/`（绘制 `view.rs`、装饰 `decorations.rs`、列布局 `layout.rs`）
- 设计 token（亮暗两套的颜色/字号/间距）→ `crates/theme/src/lib.rs` 的 `Tokens`
- 界面文案、中英文 → `crates/app/src/i18n.rs`（字段 + `EN`/`ZH` 两份静态表）
- 一致性块树 → `crates/document/src/lib.rs`；大纲 → `outline.rs`；版本历史 → `history.rs`（编辑器 undo/redo 用 egui 的 `TextEdit` undoer，在 `crates/app/src/bin/sodamd/editor/view.rs`）
- Markdown 解析/序列化 → `crates/markdown/src/lib.rs`；HTML 导出 → `export.rs`；GFM 一致性 → `tests/conformance.rs` + `tests/fixtures/gfm-spec-0.29-gfm.json`
- 文件读写、编码、监听、目录操作 → `crates/fs/src/`
- 主题配色与预设 → `crates/theme/src/lib.rs` + `assets/themes/*.theme.css`
- 设置持久化 → `crates/config/src/lib.rs`

## 8. 常见坑（Pitfalls）

- **下拉不挤压正文**：菜单/对话框叠在正文之上；下拉项有自己的内边距，自动化点击要落在按钮中心而不是菜单边框上。
- **丢数据路径**：关标签、关窗口、删除文件、重载被外部修改的标签都必须过未保存对话框（`Pending` 统一处理）；打开文件会新开或切到已有标签，不替换当前标签。
- **配置目录**：Rust 版是 `%APPDATA%\sodamd`；`%APPDATA%\colamd` 属于原版 Electron 应用，绝不能覆盖。
- **主题数量**：65 个预设由 `build.rs` 从 `assets/themes/` 生成（另有手写 Light/Dark）；移动/删除该目录会让生成的预设减少或归零，普通构建只发 `cargo:warning`，但 `cargo test` 会因 65 个预设的断言失败。
- **GUI 自动化（本机）**：窗口坐标每次启动都变（先 `GetWindowRect`）；中文 IME 激活时 `SendKeys` 输入不可靠（用剪贴板粘贴）；截图用 Pillow `ImageGrab` 按窗口矩形；bash 单行命令里的 `$` 会被吞，PowerShell 脚本要写成 `.ps1` 文件执行。
- **构建前关程序**：见第 4 节，Windows 会锁住 exe。
- **行尾假阳性**：本机 `core.autocrlf=true`（检出为 CRLF），而 `.editorconfig` 要求 LF；被工具以 LF 重写的文件会被 `git status` 标成已修改，但 `git diff` 为空（索引按文件大小判断，LF 比 CRLF 每行少 1 字节）。`git diff` 确认为空后，对该路径 `git add` 只刷新索引里的缓存大小，不会暂存任何内容。
- **实机验证可用**：本机能启动原生 `egui_glow` 窗口（2026-12-26 实测）；用 `SODAMD_CONFIG_DIR` 指向临时目录启动，就不会改动真实的 `preferences.json`。

## 9. Git 与多会话安全

本仓库可能同时有多个会话/代理在改不同文件。会碰到你工作之外文件的 git 操作会毁掉别人的工作：

- 只提交**本次会话你改过的**文件；`git add <明确路径>`，禁止 `git add -A` / `git add .`。
- 提交前 `git status` 核对暂存范围。
- **禁止**：`git reset --hard`、`git checkout .`、`git clean -fd`、`git stash`、force push、`git commit --no-verify`。
- 一个逻辑改动一个提交；信息采用 `type(scope): 简述` 约定，例如 `feat(app): ...`、`fix(markdown): ...`、`docs: ...`、`chore(ci): ...`（详见 `CONTRIBUTING.md`）。
- 不提交构建产物（`target/`、`node_modules/`、`dist/`、`out/`）。
- rebase 冲突只解决你改过的文件；冲突在别人改的文件里就中止并询问。

### 分支流程（强制）

1. 开始新改动前，先执行 `git fetch origin`，从最新的 `develop` 创建分支（如 `git switch -c <type>/<short-name> origin/develop`）；不要在 `main` 或 `develop` 上直接开发。
2. 改动和提交留在该分支；完成后把分支合并回 `develop`，在 `develop` 上确认合并无误并通过四道门禁。
3. `develop` 验证通过后，再把 `develop` 合并回 `main`；在 `develop` 合并验证前不得合并到 `main`。
4. `main` 和 `develop` 只接收经过验证的合并，不绕过 `develop` 直接向 `main` 合并。
5. GitHub 上的 `main` 受分支保护，直推会被拒绝（"Changes must be made through a pull request"）：本地合并后还要从 `develop` 向 `main` 开 PR，等必需检查 `CI gate` 通过再合并；`develop` 可以直推。

## 10. 团队与协作

- 团队小（人类维护者 + AI 编码代理），本文件的规则同时面向人和代理。
- 并行工作时：写作用域互斥（见第 5 节）、任务板沟通、集成者最后统一跑门禁。
- 子代理之间不直接改同一文件；需要跨文件重构时由集成者串行执行。
- 报告要可验证：命令 + 退出码 + 关键输出，不用"应该没问题"。

## 11. 文档

- `docs/README.md`：文档索引入口（状态、交接、计划与样例）。
- `docs/HANDOFF.md`：状态文档，功能完成/问题变化时更新；`docs/HANDOFF_PROMPT.md` 是交接提示词。
- `docs/plans/`：设计与实现计划存档（如 CI/CD 流水线）；历史记录不改写，现状以当前配置与 `docs/HANDOFF.md` 为准。
- `docs/samples/`：手工测试样例（如冲突对话框用的 Markdown）。
- `CONTRIBUTING.md` / `SECURITY.md` / `CODE_OF_CONDUCT.md`：对外协作规范。
- `README.md`（简体中文）/ `README.en.md`（English）：门面，两文件顶部提供可点击的语言互链；改版时同步中英两版（功能、构建、门禁、工作区、布局、文档索引任一变化都要同步），并保持语言切换链接可用。
- 文档里的 `路径:行号` 没有任何工具在守，改结构后要自己复核引用。

## 12. 用户优先

用户指令与本文件冲突时，先说明冲突并请求明确确认，确认后才覆盖；不要默默违反，也不要默默拒绝。
