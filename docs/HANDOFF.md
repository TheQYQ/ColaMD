# ColaMD Rust 重写 — 交接文档

> **日期**：2026-12-17
> **目标**：将 Electron + Vue + muya（~30k 行 TS）的 Markdown 编辑器用纯 Rust 重写
> **状态**：Phase 0-4 + UI 移植完成，有若干已知问题待修

> **2026-12-20 交接：剩余队列与验证方法见仓库外的 `D:\code\VibeCoding_Self\tmp\HANDOFF.md`。**
> 三轮视觉改造（色板分层 / 按钮三档 / 无边框窗口 / 表格与空状态 / 窗口按钮字形）已合并并推送
> （PR #210），表格列对齐 widget（PR #212）与查找条浮层统一随后完成；`main` 受保护，改动走
> `develop` → PR → `main`。四道门禁全绿。剩余按顺序：自绘圆角阴影（无边框窗口没有 DWM 阴影/圆角/
> 吸附）→ 主题菜单接入 65 个预设（现在只有浅/深两档）→ 设置面板补内容（现在只有 3 项）→ 小项。
> Windows 安装包由 `packaging/windows/ColaMD.iss` 生成，`.github/workflows/release.yml` 在 `v*`
> 标签上构建并发布 GitHub Release，也可手动触发只产出 artifact。
> 那份文档里还有每项的 owner 文件、GUI 自动化脚本用法（`D:\code\VibeCoding_Self\ColaMD\.tmp_review\`）、
> 以及 5 条"看起来像 bug 但不是"的说明，接手前先读一遍。

> **2026-12-19 更新：egui 新外壳。** 分支 `feature/ui-refresh` 上的 egui 0.29 + eframe 外壳在
> `crates/app/src/bin/colamd_egui/`（`cargo run --bin colamd_egui [文件夹] [文件…]`）。设计 token 在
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
>   代价：没有系统阴影和圆角，也不能靠拖到屏幕边缘吸附。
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
>   已知限制：egui 0.29 的 TextEdit 在软换行后把续行重置到 x=0，列表悬挂缩进与表格续行暂未实现
>   （续行从 x=0 起，可能穿到列线后面）。
> 未完成：数学公式渲染、撤销/重做菜单项（egui 的 undoer 不对外公开，编辑器内 Ctrl+Z 可用）。
> 下文凡提到 iced 的内容只描述旧二进制 `colamd`，功能对齐后它会删除。

---

## 一、项目概况

原版 ColaMD 是 Typora 式 WYSIWYG Markdown 编辑器（Electron + Vue 3 + muya TS 引擎）。
本项目在仓库根目录用 Rust 完整重写（新外壳 egui 0.29，旧外壳 iced 0.14 + cosmic-text），**无 Chromium、无 GPL**。

| 维度 | 原版 | Rust 重写 |
|---|---|---|
| 运行时 | Electron（Chromium + Node） | iced 0.14 + cosmic-text |
| 编辑引擎 | muya（~30k 行 TS） | colamd-editor（Rust） |
| Markdown 解析 | forked marked | pulldown-cmark 0.13 |
| 主题 | 65 个 CSS 文件 | 36 个 Rust 预设（build.rs 自动解析 CSS） |
| 协议 | MIT | MIT（无 GPL 依赖） |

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

**测试**：`cargo test --workspace` 全绿（158 个，含 egui 新外壳 29 个）

**CI**：`.github/workflows/ci.yml`（fmt / clippy / test / build，ubuntu + windows 双腿）。

---

## 三、crate 架构

```
ColaMD/
├── Cargo.toml           # workspace（7 crate）
├── assets/
│   ├── fonts/           # 内嵌字体（OFL）
│   ├── icons/           # icon.ico / icon.png / icon.icns（从原版复制）
│   └── themes/          # Typora/CodeMirror/Prism 主题 CSS（build.rs 解析）
├── crates/
│   ├── app/             # 二进制：iced 旧壳 + egui 新壳 + UI（菜单/侧栏/标签/设置/主题）
│   ├── editor/          # 编辑内核：Widget + Content + History + SyntaxHighlighter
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

### 编辑内核（colamd-editor）
- ✅ 光标/选区/键盘/鼠标/滚动（基于 iced 内置 cosmic-text Editor）
- ✅ IME 输入（中文）
- ✅ undo/redo（快照式，Ctrl+Z/Y）
- ✅ 语法高亮（syntect，~200 语言，代码块彩色 token）

### Markdown（colamd-markdown + colamd-document）
- ✅ 块模型：Paragraph / Heading / CodeBlock / ThematicBreak / BlockQuote / List
- ✅ 解析 + 序列化往返
- ✅ GFM 一致性：576/672 = 85.7%（阈值断言 ≥85%，只升不降）

### WYSIWYG 渲染（colamd-editor）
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
- ✅ 设置面板（Ctrl+,：字体大小/行高/主题切换）
- ✅ 主题系统（36 个预设：build.rs 解析 CSS 生成）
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

5. **GFM 往返一致性 85.7%，有 96 个失败**
   - 位置：`crates/markdown/src/lib.rs` 的 `serialize()`
   - 失败模式：setext 标题多行文本、转义字符丢失、缩进代码块边界
   - 语料：`crates/markdown/tests/fixtures/gfm-spec-0.29-gfm.json`（原版副本在 `D:\code\VibeCoding_Self\tmp\acrhive\packages\muya\test\spec\fixtures\`）

6. **设置面板的 font_size/line_height 未持久化**
   - 位置：`crates/app/src/main.rs`，设置只在内存中
   - 建议：用 `directories` crate + JSON 文件持久化

### 🟢 优先级低

7. **config crate 是空占位**，需要实现设置持久化
8. **搜索栏只显示输入框**，未接编辑器搜索（可复用 `colamd-editor` 的搜索 API）
9. **原版 65 个 CSS 主题只生成了 34 个**（build.rs 的 export 子目录扫描不完整）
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

1. **自绘圆角 + 阴影**（先定取舍：阴影/圆角，还是继续要"没有白色标题栏"）
2. **主题菜单接入 65 个预设**（`presets()` 已有，缺 CSS 变量 → `Tokens` 的映射层）
3. **设置面板补内容**（字号、行高、预览宽度、自动保存；顺手接上 font_size/line_height 持久化）
4. **图标笔画重量统一**（窗口按钮 1.5px，应用内图标 1px：统一或在注释里说明为什么不同）
5. **表格续行缩进**（软换行续行从 x=0 起；彻底解决需要独立的表格 widget）
6. **提高 GFM 往返一致性**（修 serialize 的边角情况）

打包/发布：`packaging/windows/ColaMD.iss`（Inno Setup 6，先 `cargo build --release -p colamd-app --bin colamd_egui`），
CI/CD 见 `.github/workflows/release.yml`（推 `v*` 标签发布，或手动触发只上传 artifact）。

---

## 九、技术备忘

- **iced 的 `fill_editor()`** 不能自定义颜色——要改编辑器文字颜色需要用 `fill_text()` 逐段绘制
- **iced 的 `column![]`** 会拉伸子元素——限制宽度要包 `row![]` + `width(Length::Shrink)`
- **`image::Renderer` 的 trait bound** 需要 `iced` 启用 `features = ["image"]`，否则 `draw_image` 不可用
- **`winresource` 的路径**要用 `canonicalize()` 且从 `CARGO_MANIFEST_DIR` 上跳两级到仓库根
- **build.rs 的 `env!("CARGO_MANIFEST_DIR")`** 在 `crates/theme/` 下，指向仓库根要 `../../../`
