# ColaMD Rust 重写 — 交接文档

> **日期**：2026-12-17
> **目标**：将 Electron + Vue + muya（~30k 行 TS）的 Markdown 编辑器用纯 Rust 重写
> **状态**：Phase 0-4 + UI 移植完成，有若干已知问题待修

> **2026-12-19 更新：界面迁往 egui。** 分支 `feature/ui-refresh` 上新增了 egui 0.29 + eframe 外壳，
> 在 `crates/app/src/bin/colamd_egui/`（`cargo run --bin colamd_egui [文件夹] [文件…]`）。设计 token 在
> `crates/theme/src/lib.rs` 的 `Tokens`（亮暗两套，带对比度测试），字体全部内嵌在 `assets/fonts/`（OFL）。
> 已完成：Typora 式布局（菜单栏；侧栏页签与标签页同排；文件树/大纲侧栏；居中正文列；底栏）、字体加载、
> 亮暗切换、随主题变色的系统标题栏、标签页与文件读写（新建/打开/保存/另存为/关闭、未保存提示、最近文件、
> 编码保真）、编辑器内核（模块 2：真正的文本编辑与光标选区；Markdown 语义着色 - 标题、粗体、斜体、
> 删除线、行内代码、代码块、链接、引用都按 token 排版）、块级装饰（模块 3：代码块整块底色、引用竖条、
> 分隔线、列表标记弱化、表头底色，见 `editor/decorations.rs`）、编辑/段落/格式菜单与文本命令
> （`commands.rs`：粗体、斜体、删除线、行内代码、链接、标题 1-6/正文、无序/有序列表、引用、代码块、
> 复制/剪切/全选）、Markdown 定界符隐藏（`#`、`**`、反引号、链接目标、引用前缀、代码围栏在视野中缩到
> 不可见，缓冲区里仍是可编辑的原文；光标所在行恢复显示原文，像 Typora 一样）、表格（隐藏 `|`、按列对齐、
> 表头底色与分隔线、列线）、代码块（整块底色、语法着色 `editor/syntax.rs`、右上角语言标签）、
> 列表标记画成圆点且有序列表数字对齐、任务列表的 `[ ]` 画成复选框（点击切换、记入撤销历史）、大纲高亮光标所在标题、新打开页面光标在开头、空行间距压缩、图片（独占一行的图片段落居中显示，与文字混排的行内图片按图片宽度预留位置后绘制，`editor/images.rs` 缓存纹理；
> 缺图或远程 URL 回退为 alt 文本）、查找栏（Ctrl+F，大小写不敏感、不跨行，匹配高亮 + 当前项描边，
> Enter/Shift+Enter 或按钮切换，Esc 关闭；Ctrl+H 展开替换行，单个/全部替换并记入撤销历史）、源码模式（Ctrl+/ 或 视图 菜单，纯文本显示 Markdown）、
> 设置对话框（Ctrl+, 或 文件 菜单：语言、主题、侧栏开关）、窗口大小与上次打开的标签在下次启动时恢复、
> 崩溃恢复（未保存的缓冲区每 5 秒写入配置目录下的 `recovery/`，下次启动弹出恢复对话框）。
> 未完成：表格目前是
> 文本对齐加装饰线，还不是独立的表格 widget）、
> 其余菜单项（撤销/重做等）、搜索、命令面板、版本历史、
> 外部修改保护、拖放打开。下文凡提到 iced 的内容只描述旧二进制 `colamd`，功能对齐后它会删除。

---

## 一、项目概况

原版 ColaMD 是 Typora 式 WYSIWYG Markdown 编辑器（Electron + Vue 3 + muya TS 引擎）。
本项目在 `colamd-rs/` 目录下用 Rust + iced + cosmic-text 完整重写，**无 Chromium、无 GPL**。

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
cd colamd-rs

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

**CI**：`.github/workflows/rust.yml`（ubuntu + windows 双腿），已接入 `nightly.yml`。

---

## 三、crate 架构

```
colamd-rs/
├── Cargo.toml           # workspace（7 crate）
├── assets/icons/        # icon.ico / icon.png / icon.icns（从原版复制）
├── crates/
│   ├── app/             # 二进制：iced 应用 + UI（菜单/侧栏/标签/设置/主题）
│   ├── editor/          # 编辑内核：Widget + Content + History + SyntaxHighlighter
│   ├── document/        # 块树模型（Block 枚举 + ListItem）
│   ├── markdown/        # pulldown-cmark 解析 + 序列化
│   ├── fs/              # 编码探测 + 原子写 + 文件监听
│   ├── theme/           # 主题模型 + CSS 解析器 + build.rs 自动生成
│   └── config/          # 设置（占位，未实现）
└── HANDOFF.md           # 本文件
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
   - 语料：`crates/markdown/tests/fixtures/gfm-spec-0.29-gfm.json`（原版副本在 `acrhive/packages/muya/test/spec/fixtures/`）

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

> 2026-12-19 起原版 TypeScript 项目整体移入 `D:\code\VibeCoding_Self\ColaMD\acrhive\`（不会删除）。
> 主题 CSS 与 GFM 语料已复制进本工程，构建不再依赖原版目录。

| 路径 | 用途 |
|---|---|
| `assets/themes/*.theme.css` | 65 个主题 CSS（build.rs 解析用；已从原版复制进来） |
| `crates/markdown/tests/fixtures/gfm-spec-0.29-gfm.json` | GFM 一致性语料（已从原版复制进来） |
| `acrhive/packages/muya/test/spec/expected-failures.json` | 原版 muya 的回归锁清单 |
| `acrhive/packages/desktop/static/` | 图标、locale、preference.json |
| `acrhive/packages/muya/src/` | 原版 muya 引擎源码（行为参照） |

---

## 八、下一步建议

按优先级：

1. **修下拉菜单布局**（用户反复抱怨）
2. **编辑器背景色跟随主题**（深色主题下编辑区必须是深色）
3. **行内格式精确对齐**（用 cosmic-text glyph 位置）
4. **搜索功能**（Ctrl+F 输入框接编辑器搜索）
5. **设置持久化**（font_size/line_height/主题 存文件）
6. **提高 GFM 往返一致性**（修 serialize 的边角情况）

---

## 九、技术备忘

- **iced 的 `fill_editor()`** 不能自定义颜色——要改编辑器文字颜色需要用 `fill_text()` 逐段绘制
- **iced 的 `column![]`** 会拉伸子元素——限制宽度要包 `row![]` + `width(Length::Shrink)`
- **`image::Renderer` 的 trait bound** 需要 `iced` 启用 `features = ["image"]`，否则 `draw_image` 不可用
- **`winresource` 的路径**要用 `canonicalize()` 且从 `CARGO_MANIFEST_DIR` 上跳两级到仓库根
- **build.rs 的 `env!("CARGO_MANIFEST_DIR")`** 在 `crates/theme/` 下，指向仓库根要 `../../../`
