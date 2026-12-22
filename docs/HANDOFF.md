# ColaMD Rust 重写 — 交接文档

> **日期**：2026-12-17
> **目标**：将 Electron + Vue + muya（~30k 行 TS）的 Markdown 编辑器用纯 Rust 重写
> **状态**：Phase 0-4 + UI 移植完成，有若干已知问题待修

> **2026-12-20 交接：剩余队列与验证方法见仓库外的 `D:\code\VibeCoding_Self\tmp\HANDOFF.md`。**
> 三轮视觉改造（色板分层 / 按钮三档 / 无边框窗口 / 表格与空状态 / 窗口按钮字形）已合并并推送
> （PR #210），表格列对齐 widget（PR #212）与查找条浮层统一随后完成；`main` 受保护，改动走
> `develop` → PR → `main`。四道门禁全绿。主题菜单已接入全部 65 个预设（可切换、可记忆）。
> 剩余队列已清空：圆角/阴影（DWM 原生圆角属性）、图标笔画（统一 1px）、表格续行（列线在续行处断开；
> 真正的续行缩进需要独立的表格 widget）、GFM 往返一致性（672/672 = 100%）。
> Windows 安装包由 `packaging/windows/ColaMD.iss` 生成，`.github/workflows/release.yml` 在 `v*`
> 标签上构建并发布 GitHub Release，也可手动触发只产出 artifact。
> 那份文档里还有每项的 owner 文件、GUI 自动化脚本用法（`D:\code\VibeCoding_Self\ColaMD\.tmp_review\`）、
> 以及 5 条"看起来像 bug 但不是"的说明，接手前先读一遍。

> **2026-12-20 更新：egui 外壳成为产品。** egui 0.29 + eframe 外壳在
> `crates/app/src/bin/colamd/`（`cargo run --bin colamd [文件夹] [文件…]`），iced 旧外壳已删除。设计 token 在
> `crates/theme/src/lib.rs` 的 `Tokens`（亮暗两套，带对比度测试），字体全部内嵌在 `assets/fonts/`（OFL）。
> 已完成：
> - 外壳与布局：纸张桌面式界面（菜单栏只留菜单，最小化/最大化/关闭自绘在菜单栏右端；
>   文档标签栏只占内容窗格，新建标签按钮紧随标签，标签过长省略；
>   侧栏内自绘文件/大纲页签；
>   居中圆角纸页与轻阴影；安静的底栏）、文件树与大纲整行可点自绘、统一勾选式菜单，亮暗切换与随主题
>   变色的系统标题栏、窗口大小与上次会话恢复、设置对话框（Ctrl+,）、快捷键速查表。
>   外壳分三层：菜单栏/标签栏/侧栏/底栏同色，文档画布深一档作桌面，纸页最亮，层间 1px 分隔线；
>   品牌红用在主动作与选中态，光标与输入框焦点环用中性色，错误红只留给错误。
>   窗口去掉系统边框（`with_decorations(false)`）：自绘窗口按钮，菜单栏空白处拖动窗口、双击最大化、
>   四边与四角拖动缩放（`ViewportCommand::StartDrag` / `BeginResize`），窗口边缘自绘 1px 描边。
>   Win11 下用 DWM 属性补回圆角（`chrome.rs` 里唯一一处平台 `unsafe`）；阴影一直由系统绘制，
>   只是深色壁纸下看不见。仍不能靠拖到屏幕边缘吸附。
> - 文档：多标签（新建/打开/保存/另存为/关闭、未保存提示、最近文件、编码与换行符保真、LF/CRLF 切换）、
>   文件树与大纲侧栏、版本历史、外部修改保护、崩溃恢复（未保存缓冲区每 5 秒写入 `recovery/`）、拖放打开。
>   空状态不再画纸页（整页白纸是块空地），改为直接落在桌面上；大纲行距收紧、层级缩进加大；
>   命令面板补上与其他浮层一致的标题行。
> - 编辑器：Markdown 语义着色与定界符隐藏（光标行恢复原文）、标题/列表/引用/代码块/表格/图片/脚注/
>   front matter 排版、语法着色与语言标签、任务列表复选框（可点击）、表格（列对齐、表头底色与列线、
>   Tab 跳格、增删行列、列对齐）、行内与独占图片（`editor/images.rs` 缓存纹理）、空行间距压缩、
>   专注模式与打字机模式、源码模式。
>   表格：表头只是一条贴着头部文字的底色带（分隔行不属于表头），列线从头贯到尾，头身一套画法；
>   单元格里的行内代码只留等宽字形、不铺底色（底色会盖过列线，整列会读成一摞灰块）；
>   代码块的语言标签改成带底色的小胶囊，不再是贴边的一行灰字。
> - 命令：编辑/段落/格式菜单与文本命令（`commands.rs`）、命令面板（Ctrl+Shift+P）、查找替换
>   （Ctrl+F / Ctrl+H）、跨文件搜索（Ctrl+Shift+F）。浮层统一为遮罩、强调色标题条、细分隔线与
>   共享 `text_input`/按钮三档（主动作实心强调色、次要动作浅底描边、关闭为无填充文字）：设置、关于、快捷键、版本、恢复与确认对话框，以及命令面板和查找条；
>   窄窗口下快捷键表可滚动、查找条收窄，结果与空态齐备；点击跨文件搜索结果随开随关，查找跳转
>   不再抢走查询框焦点。
> - 排版：标题按等级拉开上方留白并收紧与下文的距离，连续空行合并为一个间距，松散列表项更紧，
>   有序编号右对齐；纸页边距随宽高收放，并为浮动滚动条预留 gutter；引用竖线移入左侧沟槽，
>   代码块按整块铺底并留左右内边距，语言标签内缩；表格按列几何排版，列线画在列与列的分界上，
>   不再依赖字形盒之间的空隙。
>   当时的已知限制：软换行续行回到 x=0、数学公式与撤销/重做菜单项尚未完成；这三项都已在下方
>   2026-12-21「编辑体验补完」中处理（实现边界见该段）。
> 下文凡提到 iced 的内容只是旧外壳的历史记录。

> **2026-12-21 更新：现代编辑器套件。** 设计规格在
> `docs/superpowers/specs/2026-12-21-modern-editor-suite-design.md`，第一阶段计划在
> `docs/superpowers/plans/2026-12-21-phase1-modern-shell.md`。已完成：
> - 外观：石墨中性面 + 可乐红强调色（`Tokens`），标签与控件层级简化；亮暗两套都有对比度守卫。
> - 性能：Markdown 语义分段按文档修订号缓存（`Tab::revision` 失效），命中时不再整篇比较文本。
> - 表格：真正的表格 widget（`editor/table_grid.rs` + `commands/table_model.rs`）。每个单元格是独立
>   TextEdit，Tab/Shift+Tab 跳格、末行 Tab 续行、失焦提交，只回写该单元格的源码范围；
>   查找替换、撤销、版本恢复、外部修改和关闭都不会丢表格数据。分段视图里的普通段落仍绘制
>   列表圆点、引用竖线、代码块底色等块级装饰。
> - GFM HTML 导出：表格对齐与 thead/tbody、任务列表复选框、引用与 alert 的转义；
>   一致性 651/672 = 96.875%（断言下限 651），块树往返仍 672/672。
> - 导出/打印：`pdf_export.rs` 用 printpdf 0.14 生成 A4 PDF，内嵌 Inter / Noto Sans SC /
>   JetBrains Mono / Noto Emoji；中英文可选中可搜索，表格、代码、图片、页码齐备，原子写盘；
>   “打印”把临时 PDF 交给系统 PDF 处理器。
> - 许可：项目改用 MITNC-1.0（禁止商用），`LICENSE` 与 Cargo 元数据同步。
> - 图标：独立的 Markdown 文档图标；Windows 安装包可选注册文件关联。
> 四道门禁全绿；表格编辑、亮暗主题和 PDF 文本层均已实机验证。

> **2026-12-21 更新：数学公式与 GFM 自动链接。** 分支 `feat/math-and-gfm-html`。
> - 数学公式：编辑器把 `$…$`（行内）与单独成行的 `$$…$$`（展示）渲染为公式
>   （`crates/app/src/bin/colamd/editor/math.rs`）。TeX 子集覆盖希腊字母与常用符号、
>   上下标、`\frac`、`\sqrt`、`\text`/`\mathrm`；分式横线与根号上划线用画笔绘制，
>   其余用内嵌字体排版，标识符斜体。源码始终留在缓冲区里：光标所在行显示原文便于编辑，
>   其余行隐藏源码、拉伸到公式宽度，再把公式画在原文位置上。解析不了的公式保持源码可见。
>   已知限制：多行 `$$` 块与表格单元格内的公式仍显示源码。
> - GFM HTML 导出：补齐自动链接字面量（`www.`、URL、邮箱，带尾随标点、括号与实体裁剪）
>   和内联 HTML 的 tagfilter；一致性 659/672 = 98.07%（断言下限 659），块树往返仍 672/672。
>   剩余差异：9 例强调嵌套（pulldown-cmark 与 cmark 的解析差异）、#616/#619/#620（语料在
>   非扩展章节期望 CommonMark 行为）、#652（语料只在扩展章节期望 tagfilter）。
> 四道门禁全绿（fmt / clippy / test / build），测试 296 项。

> **2026-12-21 更新：编辑体验补完。** 分支 `feat/editing-polish`，基于 `develop`；经用户确认后，
> 已合入 `develop`、合并进 `main`，并推送到 `origin`。
> - 编辑：Enter 续写列表、任务列表与引用（嵌套标记、围栏代码、任务框重置、有序编号上限；
>   表格与代码块内不会误触），普通段落与源码模式仍把 Enter 留给 TextEdit。表格单元格里的链接也支持
>   Ctrl+Click。格式菜单与命令面板新增「图片…」，用 rfd 选择图片并插入相对路径的 Markdown 图片语法。
> - 菜单与命令：编辑菜单接入撤销/重做，覆盖整页与表格单元格；命令面板扩至 72 条（1–6 级标题及
>   段落/格式/编辑命令），补齐 Ctrl+Shift+M 数学块；缩放记忆，剪切进入撤销栈。
> - 排版：列表、任务与引用的续行按标记宽度悬挂缩进（`layout::hang`）；表格单元格渲染行内 `$…$`；
>   独立成块的多行 `$$…$$` 展示公式按一个公式排版、隐藏源码，光标行恢复原文。
> - 一致性：GFM HTML 664/672 = 98.81%（断言下限 664，只升不降），块树往返 672/672；剩余 8 例为
>   强调嵌套的解析器差异与扩展章节语料口径。
> - 稳健：分段视图在文本改写后用新 spans 重排（避免旧 spans 字节切片越界）；文件监听补外部原子替换
>   与删除；原子写使用唯一临时名并清理失败残留；允许仅改大小写的重命名；大纲修正多行 Setext 标题、
>   表格/HTML 边界与引用识别，并收窄表格近似判定（ATX 标题、围栏、HTML 块、列数不匹配、不打断段落）；
>   配置加载剥 UTF-8 BOM 并安全处理空环境目录；版本历史失败时不留孤儿。Enter 续写还覆盖多行列表项之后
>   与表格行之后的有序标记，且不会把畸形表头、标题、围栏、列表或 HTML 开头的管道文本误当表格。
> - 当前限制：LaTeX 仍是内嵌字体的子集（不支持的语法保留源码）；表格内展示公式与 `\begin{…}` 环境
>   等仍按源码显示；悬挂缩进由排版层完成，极宽内容在窄窗口可能触及右侧裁切；大纲的表格识别是近似
>   模型（表体遇到不含 `|` 的行即结束，与 pulldown-cmark 对无管道表体行的处理不同）；Enter 续写
>   保守地把以 `<` 开头的候选表头排除，因此列表不会在内联 HTML 表头之后自动续号。
> 四道门禁全绿（fmt / clippy / test / build），测试 405 项。

> **2026-12-22 更新：补齐剩余编辑体验缺口。** 分支 `feat/remaining-gaps`（本轮由 Lead 与多名子代理
> 按不重叠写域并行完成，独立只读 QA 复核）。此前更新中标注的限制现况：
> - 数学公式（`editor/math.rs`）：新增矩阵族、`cases`、`aligned`/`gathered`/`split` 等环境，`&` 分列、
>   `\\` 分行与 `\\[..]` 行距；`\newcommand`/`\renewcommand`/`\def` 宏（#1–#9、预算上限）、`\binom`、
>   `\sqrt[n]{x}`、`\overline`/`\underline` 与重音、字体命令与常用算子名。递归深度、宏展开字符数与行距
>   都有上限，畸形/超限输入返回 `None` 保留源码。嵌套环境、非法定界符与未知环境仍属已知限制。
> - 表格单元格里的数学公式（`editor/table_grid.rs`）：行内 `$…$`、单行 `$$…$$` 与上述环境按公式绘制并
>   隐藏源码；光标触及的公式恢复原文。展示公式仍只支持单行，跨行、图片/多行 TeX 或解析失败保留源码。
> - 多行展示公式：独立成块的 `$$…$$` 内带 `\\`、环境或 CRLF 时仍按一个居中公式排版；只有开闭 `$$`
>   各自独占行才识别为展示块，行内 `$$` 与跨行行内 `$` 不误判。
> - 悬挂缩进（`layout::hang_fitted`）：列表/任务/引用的续行在窄窗口按剩余宽度重新折行（最多 4 次，
>   保留 elided 与无溢出快路径）；调用方与 Chrome 使用同一策略。极窄宽度（`< 24px` 或重排后小于该值）
>   与单个字形宽于可用宽度时仍可能右溢出。
> - IME 组合输入守卫（`main.rs` 的 `raw_input_hook`）：组合态中 Enter/Tab/Escape/方向键交给输入法，
>   提交/取消后才恢复给编辑器、浮动面板与重命名框；普通输入路径不变。已由自动化状态机测试覆盖，
>   尚未在真实微软拼音下完成实机回归（详见 `main.rs` 末尾测试）。
> - Enter 续写（`commands.rs`）：表格候选表头按 pulldown-cmark 的 HTML 块规则区分内联 HTML
>   （`<b>a</b> | b` 可续写）与块级 HTML/注释/声明（不续写）；同时覆盖缩进分隔行、列表项内表格与引用。
>   仅在疑似表格时线性扫描前文，未在列表项内嵌 HTML 块等更罕见组合上建模。
> - 四道门禁全绿（fmt / clippy / test / build，退出码均为 0），测试 456 项（app 305、config 12、
>   document 44、fs 33、markdown 42、conformance 3、theme 17）。

---

## 一、项目概况

原版 ColaMD 是 Typora 式 WYSIWYG Markdown 编辑器（Electron + Vue 3 + muya TS 引擎）。
本项目在仓库根目录用 Rust 完整重写（egui 0.29 + eframe），**无 Chromium、无 GPL**。

| 维度 | 原版 | Rust 重写 |
|---|---|---|
| 运行时 | Electron（Chromium + Node） | egui 0.29 + eframe |
| 编辑引擎 | muya（~30k 行 TS） | colamd-app 的 egui 编辑器（Rust） |
| Markdown 解析 | forked marked | pulldown-cmark 0.13 |
| 主题 | 65 个 CSS 文件 | 65 个 Rust 预设（build.rs 自动解析 CSS） |
| 协议 | MIT | MITNC-1.0（非商用；无 GPL 依赖） |

---

## 二、构建与测试

```sh
# 构建
cargo build --workspace

# 运行（打开编辑器窗口）
cargo run --bin colamd

# 四道门禁（CI 也跑这些）
cargo fmt --all -- --check    # 格式
cargo clippy --workspace --all-targets -- -D warnings  # lint
cargo test --workspace         # 测试
cargo build --workspace        # 编译
```

**测试**：`cargo test --workspace` 全绿（456 个）

**CI**：`.github/workflows/ci.yml`（fmt / clippy / test / build，ubuntu + windows 双腿）。

---

## 三、crate 架构

```
ColaMD/
├── Cargo.toml           # workspace（6 crate）
├── assets/
│   ├── fonts/           # 内嵌字体（OFL）
│   ├── icons/           # icon.ico / icon.png / icon.icns（从原版复制）
│   └── themes/          # Typora/CodeMirror/Prism 主题 CSS（build.rs 解析）
├── crates/
│   ├── app/             # 二进制 colamd：egui 外壳 + 编辑器（菜单/侧栏/标签/设置/主题）
│   ├── document/        # 块树模型（Block 枚举 + ListItem）
│   ├── markdown/        # pulldown-cmark 解析 + 序列化
│   ├── fs/              # 编码探测 + 原子写 + 文件监听
│   ├── theme/           # 主题模型 + CSS 解析器 + build.rs 自动生成
│   └── config/          # 设置持久化
├── docs/                # HANDOFF.md（本文件）+ HANDOFF_PROMPT.md + samples/
└── .github/             # CI、issue 表单、PR 模板
```

---

## 四、已完成功能

### 编辑内核（`crates/app/src/bin/colamd/editor/`）
- ✅ 光标/选区/键盘/鼠标/滚动（egui TextEdit + 自绘装饰）
- ✅ IME 输入（中文）
- ✅ undo/redo（快照式，Ctrl+Z/Y）
- ✅ 语法高亮（syntect，~200 语言，代码块彩色 token）

### Markdown（colamd-markdown + colamd-document）
- ✅ 块模型：Paragraph / Heading / CodeBlock / ThematicBreak / BlockQuote / List
- ✅ 解析 + 序列化往返
- ✅ GFM 往返一致性：672/672 = 100%（断言锁在 100%，只升不降）；解析器启用 GFM 扩展
  （表格、删除线、任务列表、GFM 自动链接），表格以规范化的管道表格原文保留在块树里

### WYSIWYG 渲染（`crates/app/src/bin/colamd/editor/`）
- ✅ 块级覆盖层：标题蓝色、引用黄色、代码块灰色
- ✅ 行内格式：粗体/斜体/代码/链接彩色背景
- ✅ 表格：交替行背景 + 列分隔线
- ✅ 图片：`draw_image` 真实渲染 + 错误占位框

### 文件操作（colamd-fs）
- ✅ 编码探测（BOM + chardetng + UTF-8 回退）+ 编码保真写回
- ✅ 原子写（temp + rename）
- ✅ rfd 对话框（打开/保存/另存为/打开文件夹）
- ✅ notify 文件监听（外部变更自动重载 + 脏标记保护）

### UI（colamd-app）
- ✅ 菜单栏（File/Edit/View/Help 下拉，快捷键标注）
- ✅ 标签页（多文件 + 切换 + 关闭 + 脏标记）
- ✅ 侧栏文件树（打开文件夹 + 点击打开文件）
- ✅ 命令面板（Ctrl+P）
- ✅ 搜索栏（Ctrl+F）
- ✅ 设置面板（Ctrl+,：语言/主题、字号、行高、页面宽度、侧边栏、自动保存；全部持久化到 `preferences.json`）
- ✅ 主题系统（65 个预设：build.rs 解析 CSS 生成；egui 外壳的主题菜单可切换并记忆）
- ✅ 无边框窗口的原生圆角（Win11 DWM 属性；阴影由系统绘制）
- ✅ 窗口图标 + Windows 可执行文件图标嵌入（winresource）
- ✅ About 对话框
- ✅ 中英双语界面（`i18n` 模块；设置面板 / 视图菜单切换）
- ✅ 空状态页（关掉所有标签后显示"新建文件 / 打开文件"）
- ✅ 侧栏可直接打开文件（Open File 按钮）
- ✅ 复制 / 剪切 / 粘贴（Ctrl+C / X / V）

---

## 五、已知问题（需修）

### 🔴 优先级高

（2026-12-18 三个高优先级问题已全部修复并实机验证）

1. ✅ **下拉菜单布局怪异** → 改用 iced `stack` 浮层：下拉悬浮在按钮正下方，宽度按 `Paragraph::min_width()` 实测文字宽度定位，不再推挤正文；悬停高亮、点其它地方自动关闭，并去掉了 `Box::leak`。
2. ✅ **编辑器内容区背景色未跟随主题** → `EditorWidget` 新增 `EditorTheme`（背景/文字/代码底/强调色/选区/边框），由 app 主题注入；搜索栏、命令面板、设置、关于、输入框也一并接了主题色。
3. ✅ **行内格式位置计算不精确** → 行内格式、标题条、引用竖条、表格分隔线、代码块底色全部改用 cosmic-text 真实 glyph 布局（字节索引 → x 坐标），折行也能正确分段。

同日实机测试中发现并修复的其它问题：

- ✅ 编辑器文字只有 1px：`layout()` 从未把真实字号/行高/宽度传给 cosmic-text（`Metrics` 停在 1.0）；现在 `widget.layout()` 调 `content.configure(...)`，行高改用 `LineHeight::Relative`。
- ✅ 空格键打不出空格（iced 把空格报成 `Named::Space`，不是字符文本）。
- ✅ Ctrl+V 粘贴无效；✅ Ctrl+C / Ctrl+X 复制 / 剪切（iced Editor trait 自带 `copy()`）。
- ✅ 代码块闭合围栏被涂一小段高亮（改成逐行 `CodeLineKind::{Fence, Code}` 计划，围栏永远只画底色）。
- ✅ 最后一个标签页关不掉（现在可以关到空，显示空状态页）。
- ✅ 界面只有英文（新增 `i18n` 模块，中/英在设置面板与视图菜单切换；侧栏 EXPLORER 在中文下显示"资源管理器"）。

### 🟡 优先级中

4. ✅ **`mi()` 函数用 `Box::leak` 泄漏内存** → 已改为 `mi(t, label: impl Into<String>, msg, shortcut)`。

5. ✅ **GFM 往返一致性 85.7% → 100%**：672/672 全部往返一致，`serialize()` 的输出也幂等
   （`crates/markdown/tests/conformance.rs` 把阈值锁在 100%）。语料：
   `crates/markdown/tests/fixtures/gfm-spec-0.29-gfm.json`（原版副本在 `D:\code\VibeCoding_Self\tmp\acrhive\packages\muya\test\spec\fixtures\`）。

6. ✅ **设置面板的 font_size/line_height 未持久化** → 设置读写 `%APPDATA%\colamd-rs\preferences.json`。

### 🟢 优先级低

7. ✅ **config crate**：设置持久化已实现（`Preferences`）。
8. ✅ **搜索栏**：查找/替换与跨文件搜索已接编辑器。
9. ✅ **主题数量**：65 个预设全部生成，主题菜单可切换。
10. ✅ **`app.theme` 的颜色未真正应用到编辑器** → 已通过 `EditorTheme` 全部接入（背景/文字/光标/选区/行内高亮/图片占位）。

---

## 六、关键约束

- **不打包 Chromium**（用户明确要求），用系统 WebView 或纯 Rust GUI
- **不引入 GPL 依赖**（用户拒绝 GPL），只用 MIT/Apache 生态
- **GFM 一致性只升不降**：阈值 85%，数字只能往上走
- **四道门禁必须全绿**：fmt / clippy -D warnings / test / build

---

## 七、原版参考（别删）

> 原版 TypeScript 项目 2026-12-19 起收进 `ColaMD\acrhive\`，2026-12-20 再归档到仓库外的
> `D:\code\VibeCoding_Self\tmp\acrhive\`（不会删除，构建与测试都不依赖它）。
> 主题 CSS 与 GFM 语料已复制进本工程，构建不再依赖原版目录。

| 路径 | 用途 |
|---|---|
| `assets/themes/*.theme.css` | 65 个主题 CSS（build.rs 解析用；已从原版复制进来） |
| `crates/markdown/tests/fixtures/gfm-spec-0.29-gfm.json` | GFM 一致性语料（已从原版复制进来） |
| `D:\code\VibeCoding_Self\tmp\acrhive\packages\muya\test\spec\expected-failures.json` | 原版 muya 的回归锁清单 |
| `D:\code\VibeCoding_Self\tmp\acrhive\packages\desktop\static\` | 图标、locale、preference.json |
| `D:\code\VibeCoding_Self\tmp\acrhive\packages\muya\src\` | 原版 muya 引擎源码（行为参照） |

---

## 八、下一步建议

按优先级：

1. **继续提高 GFM HTML 一致性**：当前 664/672，剩余 8 例是强调嵌套的解析器差异与扩展章节语料口径；
   `cargo test -p colamd-markdown --test conformance -- --nocapture` 会打印失败项，断言下限不可降低。
2. **数学子集**：完整 LaTeX 宏包/环境不在内嵌 TeX 子集范围内；表格单元格的展示公式目前仅支持单行，
   更大的公式尺寸或跨行排版可复用 `editor/math.rs` 的布局结果继续扩展。修改时保持「解析不了就保留
   源码可见」的约定，并保留递归/宏/行距预算测试。
3. **编辑体验**：真实中文输入法下的组合/候选/提交建议做一次实机回归；表格单元格内部的悬挂缩进仍
   属于独立 widget 的排版限制；悬挂缩进的极窄窗口（可用宽度接近 24px）与单个超宽字形仍是边界。

打包/发布：`packaging/windows/ColaMD.iss`（Inno Setup 6，先 `cargo build --release -p colamd-app --bin colamd`），
CI/CD 见 `.github/workflows/release.yml`（推 `v*` 标签发布，或手动触发只上传 artifact）。

---

## 九、技术备忘

- **`winresource` 的路径**要用 `canonicalize()` 且从 `CARGO_MANIFEST_DIR` 上跳两级到仓库根
- **build.rs 的 `env!("CARGO_MANIFEST_DIR")`** 在 `crates/theme/` 下，指向仓库根要 `../../../`
- **`encoding_rs` 锁在 `=0.8.35`**：0.8.40+ 的构建脚本依赖 `rustversion`，其
  `build_script_build.exe` 在 Windows 上会被卡巴斯基误报为 `HEUR:Trojan.Win32.Sdum.gen` 并阻止执行；
  升级前先用 `cargo tree -i rustversion` 确认 Windows 构建图里已没有它
