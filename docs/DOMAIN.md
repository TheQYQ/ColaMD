# 领域语言与核心不变量

这份文档是 SodaMD 的 DDD-lite 参考：把编辑器的核心名词、所有权边界和
不变量写清楚，供修 bug、加测试和评审时对照。它不是架构改造方案——项目
不引入 DDD 框架、额外分层、Repository trait 或事件总线，crate 与现有模块
边界保持不变。

## 边界（Bounded Context）

| 上下文 | 所在 | 只关心 |
|---|---|---|
| 文档编辑 | `crates/app/src/bin/sodamd/editor/`、`commands.rs`、`tabs.rs` | 缓冲区文本、选区、撤销、Markdown 语义分段、排版与表格网格 |
| 文件与持久化 | `crates/fs/`、`crates/config/`、`crates/document/src/history.rs` | 编码、原子写、监听、版本快照、偏好设置 |
| Markdown 与导出 | `crates/markdown/` | 块树一致性语料、GFM HTML/独立 HTML 导出 |
| 外观与文案 | `crates/theme/`、`crates/app/src/i18n.rs` | 设计 Token、主题预设、中英文词条 |
| 平台边界 | `crates/app/src/bin/sodamd/chrome.rs`、`pdf_export.rs` | Win32 原生窗口行为、系统打印、PDF 排版 |

跨边界的协作通过现有入口完成：crate 公开函数、`Tab` 的方法、`Shell` 的
命令分派与 `mpsc` 后台结果通道。不要在 UI 层直接解析文件格式，也不要把
平台细节带进编辑核心。

## 领域语言

- **Tab（打开文档）**：`Tab.text` 是运行时唯一真源；`revision` 每次编辑
  递增；`dirty` 表示存在未保存改动；`encoding`/`had_bom`/`crlf` 保真写回；
  `outline`/字数统计由 `Tab::refresh` 派生。文件监听只通知变化，不直接改
  文本。
- **Span / Style**：`editor::markdown::spans` 把源文切成有序、不重叠的
  **文档字节**区间；`style.marker` 标记定界符，`style.revealed` 标记光标行
  恢复显示的源码；`Span` 永不覆盖行尾换行。
- **Link / Image**：行内链接与图片同样使用文档字节位置，由
  `markdown::links` / `markdown::images` 提供。
- **TableBlock / TableRow / TableCell**：`commands::table_model` 的 GFM 表格
  字节模型。行区间不含行尾，`TableBlock.range` 含最后一行行尾；单元格
  `range` 含两侧填充，`content` 是裁剪后的有效字符边界区间；分隔行不是
  可编辑单元格；围栏/缩进代码中的管道不是表格。
- **GridState（分段视图状态）**：按 `edit_id(tab.id)` 存在 egui 临时内存。
  `segmented` 表示当前走分段视图；`selection`/`pending.range`/`active_range`
  是**文档字符**偏移；`active_cell`/`active_segment` 记录当前焦点控件；
  `epoch` 表示控件状态代际；`tracked` 是本代渲染过的控件 Id；`history` 是
  当前控件撤销历史的锚点。
- **PendingSelection**：一次性的“下一帧把选区/焦点交给包含它的控件”的请求。
  `focus` 决定是否请求键盘焦点。
- **Jump**：`Line(0-based 行号)` 或 `Range(文档字节区间)`；进入
  `editor::show` 时在整页与分段两条路径各自转换。
- **Pending（未保存提示）**：`Close(tab id)`、`Quit`、`Delete(路径)`、
  `Reload(tab id)`；同一时刻只有一个。
- **BackgroundResult**：后台线程通过通道回报的搜索结果、未引用图片扫描、
  PDF 导出/打印；带 `generation` 的结果只在代号匹配时生效。
- **Recovery / VersionHistory**：恢复快照按进程实例命名，内容带
  `SDMDREC1` 魔数与长度前缀；版本历史是磁盘上的有限快照（默认 50 份）。

## 单位约定

编辑路径同时存在三种偏移，改动时必须先确认单位：

| 单位 | 使用者 |
|---|---|
| 文档**字符**偏移 | `Tab` 选区 API（`editor::selection`、`select_chars`、`active_range`）、`GridState` 的 `selection`/`pending`/`active_range`、`commands::*` 的输入输出、`TextEditState` 光标 |
| 文档**字节**偏移 | `markdown::Span`/`Link`/`Image`、`TableBlock` 及其单元格、`Page.found.matches`、`Jump::Range`、`Page.jump` 的字节侧、`decorations` 的区间 |
| 控件**本地字符**偏移 | 分段/单元格 `TextEditState` 光标、`CellMap` 的转义/解码映射；分段内 `local_spans` 使用**片段本地字节** |

转换入口：`view::byte_at`/`char_index`、`commands::byte_of`/`char_of`、
`table_grid::byte_at` 与 `CellMap`、`table_grid::cell_char_range`。不要在
新代码里重新手写一套 char/byte 换算。

## 核心不变量

1. **文本真源**：`Tab.text` 在内存里始终使用 LF；CRLF 只在 `Tab::save`
   写盘时还原。任何编辑都必须调用 `Tab::edited()`，使 `dirty=true` 且
   `revision` 递增。
2. **外部改写闭环**：不经过 `TextEdit` 的文本修改（命令、剪切、粘贴、查找
   替换、表格工具栏、代码块语言、任务框）依次经过
   `tab.edited()` → `editor::select_chars` → `editor::text_replaced` →
   `editor::feed_undo`，缺一不可。
3. **Span 有序不重叠**：`spans(text)` 返回按 `range.start` 排序、互不重叠、
   不覆盖行尾换行的字节区间；`layout` 必须精确覆盖源文一次，否则 egui
   光标偏移会错位（见 `editor.rs` 测试）。
4. **表格模型按字节**：`TableBlock`/`TableCell` 区间是文档字节，单元格
   `content` 必须落在字符边界；`tables()` 跳过围栏与缩进代码，只认可结构
   有效的表头+分隔行+连续表体行。
5. **分段视图的控件状态**：分段/单元格控件 Id 包含 `epoch`；`invalidate`
   递增 `epoch`、清空 `tracked` 与活动控件状态，之后旧 `TextEditState`
   不会再被使用；`reset` 重置全文状态与整页 `TextEditState`。
6. **Pending 必须落在单个控件**：分段的 `selection`/`pending.range`/`active_range`
   必须落在一个文本段或一个单元格内容内；整篇范围的请求没有控件能消费，
   不允许写入 `pending`。
7. **状态清理与缓存**：任何新增的按 `tab.id` 存放的缓存/状态都必须能在
   `view::clear_state` 里被清理；按 `revision` 失效的缓存不得跨编辑复用。
8. **保存保真**：打开时保留编码与 BOM；保存使用原子写；写盘成功后通知
   监听重新挂载；错误通过 `Shell.error` 展示而非吞掉。
9. **提示与冲突**：同一时刻最多一个 `Pending`；删除文件夹先处理全部未保存
   标签；外部修改冲突排队并按顺序弹出；非活动标签的恢复快照不得覆盖活动
   标签的文本。
10. **界面 Token**：颜色、字号、间距、圆角与动效时长全部来自
    `sodamd_theme::Tokens`；界面文案全部来自 `i18n::strings(lang)` 的
    EN/ZH 成对词条；不新增基础依赖。

## 修改时的自检

- 先确认改动属于哪个边界、操作的是哪种偏移单位。
- 如果修改了文档文本，是否走完了“外部改写闭环”？
- 如果新增了按标签/控件持久的状态，`clear_state` 或 `invalidate` 会清理吗？
- 是否给分段视图与整页视图两条路径都补了行为与回归测试？
- 四道门禁（fmt / clippy / test / build）是否全绿，GFM 断言是否不降？

已知限制与历史变更记录见 `docs/HANDOFF.md`。
