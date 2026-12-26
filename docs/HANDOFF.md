# SodaMD Rust 重写 — 交接文档

> **日期**：2026-12-26
> **目标**：将 Electron + Vue + muya（~30k 行 TS）的 Markdown 编辑器用纯 Rust 重写
> **状态**：egui 0.29 + eframe 外壳为当前产品（iced 旧外壳已删除）；Phase 0-4 + UI 移植 + 现代编辑器套件完成。
> workspace 版本 0.4.1，许可 MITNC-1.0，6 个 crate；四道门禁全绿（657 项测试通过、6 项忽略）。
> **一致性基线**：GFM HTML 导出 664/672 = 98.81%（断言下限 664，只升不降）；块树往返 672/672 = 100%。

---

## 近期变更（2026-12-20 → 2026-12-26）

- **2026-12-26：稳定性与流畅性第一轮（文档级撤销、分段视图交互、容器语义、动效基础）。**
  - 新增 `docs/DOMAIN.md`（DDD-lite 领域语言、边界与不变量），同步 `docs/README.md` 与 `README.md`/`README.en.md` 的文档索引。
  - **分段/表格视图**：修复表格工具栏动作后焦点丢失（`pending` 在 `invalidate` 前被清掉）、分段 `Select All` 落到单个控件、含表格文档任务复选框点击、`Jump::Line` 落在表格行首、改代码块语言后的光标偏移、代码块控件 Id 跨分段/标签冲突、编辑当帧旧偏移叠加层；补齐单元格选区/光标矩形（选区格式条）、查找高亮、专注模式淡化与打字机滚动；`GridState` 新增文档级 delta 撤销栈，分段模式 Ctrl+Z/Y 与菜单共用，`invalidate` 不再清空历史（`reset`/重新加载仍清空）。
  - **大纲与表格**：大纲识别引用块/列表容器内的 ATX 标题，并让容器内围栏/HTML 隐藏标题；列表项表格的表头单元格不再含列表标记，表格编辑命令保留标记并能在删首列后保持单列表格有效；`tables()` 拒绝 ATX 标题表头与紧跟段落的无前导管道表头，并校验列表项表格的分隔行缩进。
  - **状态同步与数据安全**：未保存提示的“不保存”不再提前把标签标成干净（取消/失败时编辑仍受保护），多标签删除/退出逐个确认；Close Others 依次询问所有脏标签；窗口关闭请求覆盖已有未保存提示；恢复缓冲覆盖已打开标签时重置编辑器状态；新建/恢复的新标签绑定文件监听唤醒回调；待跳转按标签隔离（切换/关闭标签与失败的文件夹搜索不再串到别的文档）；切换语言刷新未命名窗口标题；源模式往返清除过期分段 pending；冲突重新加载失败时保留冲突并先展示错误对话框。
  - **流畅性**：`sodamd_theme::Tokens` 新增 `Motion`（fast/normal/slow）；`style::{blend, fade, fade_color, motion}` 统一颜色插值与 egui 动画驱动；菜单行、树/大纲行、命令面板行、标签页、分段按钮、图标按钮、窗口控制按钮的 hover/selected 状态平滑过渡，设置开关滑块与代码块“已复制”反馈加入过渡，Area/Window 淡入时长改用 `motion.normal`。
  - **补充（同轮）**：冲突对话框只能通过 Reload / Keep mine 显式选择（Esc/X 忽略，避免误触“保留我的”）；旧编码保存前检查不可表示字符并拒绝写入、提示改用 UTF-8（`sodamd_fs::unencodable`，EN/ZH 词条 `encoding_unmappable`）；重命名后迁移已打开标签的版本历史（`VersionHistory::relocate`）；Save As 目标已被另一标签打开时拒绝保存并提示（`already_open`）。
  - **性能缓存与动画逐帧点验**：`DocumentScan` 按 `Tab::revision` 缓存表格/分段/虚拟条目（`text_view`/`segmented_view` 不再每帧全量扫描）；分段 `segment_editor` 用二分定位所属 spans；非表格文档与分段各自的图片/公式按 revision/font/theme 缓存（`ImageCache`/`FormulaCache`/`SegmentRenderCaches`，TeX 排版不再每帧重算）；查找高亮改用顺序字节→字符游标（`char_at_byte`），分段匹配用 `partition_point` 定位且单元格匹配/链接复用缓存链接、只在单元格切片上换算；`clear_state` 清理全部缓存。实机（Windows，隔离 `SODAMD_CONFIG_DIR`，约 30fps 截帧）：File 菜单打开淡入经过 6 个过渡色约 127ms；菜单行 hover 经过 5 个过渡色约 117ms；设置 Autosave 开关滑块/轨道 3 帧过渡约 83ms（与 `motion.fast=0.08s` 一致）。
  - **验证**：四道门禁 `fmt=0 clippy=0 test=0 build=0`；workspace 测试 **656 passed / 6 ignored**（app 455、config 12、document 54、fs 60、markdown 55、conformance 3、theme 17）。

- **2026-12-26：审计缺陷修复（批次 1–4，19 条）。**
  - 只读审视全仓库确认 21 条缺陷（8 Medium + 13 Low），本次修复其中 15 条，分三个分支合并回 `develop`：
    - `fix/audit-batch1-safety`（P1 数据安全与交互）：① 删除文件夹逐个询问目录下所有未保存标签（`Shell::dirty_under`/`has_dirty_under` 统一 `prompted()`、树菜单与 `resolve_prompt` 的判定）；② 大纲页签下 `outline()` 不再无条件覆盖 `self.jump`（查找下一个/替换、文件夹搜索、撤销重做的跳转恢复，实机对照确认）；③ 自动保存失败的标签按 `(id, revision)` 记住，文本未变不再重试（不再每 2 秒重弹错误框，实机确认）；④ 崩溃恢复只在活动标签正是恢复条目所指文件时才写入，打开失败时落到新建未命名标签，不再覆盖无关标签。
    - `fix/audit-batch2-behavior`（P2 功能错误）：⑤ 打印先试 `print` 动词，失败回退 `open` 用默认阅读器打开（Edge/Chrome 的 PDF ProgID 没有 `print` 动词，注册表实证）；⑥ `TableEdit::RowBelow` 在表头行把新行插到分隔行之后；⑦ `toggle_line_prefix` 按列表"族"匹配（任意编号/项目符号/任务框/嵌套/引用层级），其他列表类型原地转换而不是叠加标记；⑧ 独立 HTML 导出的 raw HTML 净化改为引号感知找标签结尾，并在解码字符引用、去掉 ASCII 空白/控制字符后判协议（`javascript&colon;`、`java&#115;cript:` 等）。
    - `fix/audit-batch3-minor`（P3 小修）：⑫ `images()` 按配平括号找 alt 结尾（`![a [b](c)](d)` 取 `d`）；⑬ `toggle_task` 只翻转行首列表项的任务框；⑭ 标题命令把 setext 标题（`===`/`---`）重写为单行 ATX 或纯文本；⑮ 文件树重命名后清 `titled` 刷新窗口标题；⑯ `atomic_write` 只删自己创建的临时文件，临时名被占用时换下一个计数重试；⑲ 大纲 `strip_html_comments` 复用 `find_outside_code`，代码段内的 `<!--` 不再截断标题；㉑ 右键菜单的 Table 子菜单改用 `commands::in_table` 判定。
    - `fix/audit-batch4-view`（`editor/view.rs` 审计，P1）：只读/源码页上 `consume_tab` 不再跑（只读模式表格末格 Tab 不再追加行并标脏）；分段视图的查找跳转不再硬编码 `focus: true`（查找栏开着时键盘留在查询框，并把当前匹配标到分段）；进出分段视图交接光标与焦点（`store_page_cursor`、`focus_editor` 无选区时默认 `0..0`），离开分段时在 `invalidate` 之后重新加载状态，不再把旧 `GridState` 写回（epoch/active_range/selection 不再复活）。新增 4 个回归测试（627 passed / 0 failed / 6 ignored）。
  - 未纳入本次（见下方「已知限制」）：⑨ 大纲不收引用块/列表内标题、⑩ 列表项内表格删首列吃掉列表标记、⑪ `tables()` 与 GFM 表头前导管道规则差异；⑰ 旧编码保存不可表示字符写 `&#NNNN;`、⑱ 无 BOM 的 UTF-16 视为二进制（与原版一致）、⑳ 冲突对话框 Esc=保留我的。
  - **验证**：三个分支各自四道门禁 `fmt=0 clippy=0 test=0 build=0`，合并回 `develop` 后复跑同样全绿；workspace 测试 **623 passed / 0 failed / 6 ignored**（新增 15 个回归测试）；GFM 一致性断言不变（块树往返 672/672、HTML ≥ 664）。批次 1 的 ②③ 用 `%TEMP%\sodamd-work\gui-probe.ps1`（隔离 `SODAMD_CONFIG_DIR`）实机复核通过。

- **2026-12-26：CI 转绿、PR #263 与遗留清理。**
  - **Linux clippy**：推送 `develop` 后 `Clippy (ubuntu-latest)` 失败（[run 51820959992](https://github.com/TheQYQ/SodaMD/actions/runs/51820959992)，其余 15 个 job 通过）。`chrome.rs` 的 `HitZone` 与 `hit_test_zone`（`c744174` 引入）只在 `#[cfg(windows)]` 的 `mod win` 和测试里使用，Linux 的非测试构建里是 dead code，在 `-D warnings` 下成为错误；Windows 上 clippy 正常，本机也没装 Linux 目标。修复：两项加 `#[cfg(any(windows, test))]`（`850de6e`）。
  - **不稳定的测试**：`sodamd-fs` 的 `media::tests::quarantine_images_rolls_back_when_a_move_fails` 断言"回滚后 `.sodamd-trash` 已删除"，本机 20 次失败 2 次，而回滚的图片都已复原。失败路径上的两次 `remove_dir` 在生产代码里是尽力而为（`let _ =`），操作系统可能暂时拒绝，这条断言比生产代码的约定更严。加了临时诊断后 940 次运行（顺序、6 进程并发、随机文件负载）都没能复现，**真实的 `remove_dir` 错误码没有抓到**，"外部进程短暂占用句柄"只是推测。修复：改为断言"隔离区里不留下任何文件"（`holds_a_file`，`6a30bae`）；修复后本机 30 轮与 CI 均通过。另有两个原子写测试（`atomic_write_and_read`、`atomic_write_no_temp_left`）共用固定路径 `%TEMP%\sodamd-fs-test{,2}\test.md`，同一台机器上并行跑多个测试进程会互相删文件——不要并发跑 `sodamd-fs` 的测试。
  - **验证**：`develop@5e7997c` 四道门禁 `fmt=0 clippy=0 test=0 build=0`（608 / 0 / 6）；GitHub 上该提交的两次 CI（push 与 PR 事件，[run 51835012580](https://github.com/TheQYQ/SodaMD/actions/runs/51835012580)）17 个 job 全部通过，`CI gate` 转绿。
  - **PR**：[#263](https://github.com/TheQYQ/SodaMD/pull/263)（`develop@5e7997c → main`）已创建，`CI gate` 通过，**尚未合并**；合并后本地 `main` 需要与 `origin/main` 对齐（本地那几个 `merge: develop into main` 合并提交没有独有内容）。
  - **本机清理**：丢弃了旧 Electron 工程遗留的 stash（`b47e722`，`perf/g1-hot-paths` 的 batching 实验，涉及的 `.ts` 文件已不在仓库里；gc 前仍可用该 SHA 找回）；删除了 `dist/` 下三个旧品牌的 `ColaMD-0.2.0/0.3.0/0.3.1-setup.exe`（正式版本已在 GitHub Release 上）。

- **2026-12-26：文档对齐与实机基线复核。**
  - 自上次更新本文（`9c07b2c`）之后合入的 7 个提交此前没有入档，本次补记为下面四条；两份 README、`CONTRIBUTING.md`、`HANDOFF_PROMPT.md`、`CHANGELOG.md` 与 `AGENTS.md` 同步到当前代码：命令面板 75 条（原写 73）、CI 行覆盖率门槛 76%（原写 75%）、安装向导为英/简/繁三语（原写仅英文）、撤销/重做归属 egui `TextEdit`（原写在 `sodamd-document`）、workspace 版本 0.4.0（原写 0.3.1）。
  - **实机结论（Windows，debug 构建，`SODAMD_CONFIG_DIR` 指向临时目录）**：本机可以启动原生 `egui_glow` 窗口并完整渲染，12-25 记录的"无法启动"只适用于当时的 VM。窗口 `GWL_STYLE` 带 `WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX`；向窗口发送 `WM_NCHITTEST`，四边与角依次返回 `HTLEFT`/`HTRIGHT`/`HTTOP`/`HTBOTTOM`/`HTTOPLEFT`，菜单栏空白处返回 `HTCAPTION`，页面中央为 `HTCLIENT`，即原生缩放边框与标题栏已生效。拖到屏幕边缘的吸附过程与系统阴影未实测。
  - **验证**：`main@4067a4f` 上四道门禁 `fmt=0 clippy=0 test=0 build=0`，workspace 测试 **608 passed / 0 failed / 6 ignored**（app 415、config 12、document 50、fs 58、markdown 54、conformance 3、theme 16；6 项忽略均为手工 release 基准）。release 构建与二进制体积本次未测。文档合并到 `develop`（`c95531e`）后复跑：fmt / clippy / build 均为 0，test 首跑退出码 101（当时的不稳定测试，已修复，见上一条），重跑退出码 0，同样 608 / 0 / 6。
  - **分支保护**：GitHub 上的 `main` 拒绝直推（"Changes must be made through a pull request"，并要求 `CI gate`）；本地合并到 `main` 后需从 `develop` 向 `main` 开 PR，`develop` 可直推。
  - **行尾假阳性**：`core.autocrlf=true` 而 `.editorconfig` 要求 LF，被工具写成 LF 的文件会按"大小变化"被 `git status` 标成已修改，但 `git diff` 为空（`table_grid.rs` 即如此）；对该路径 `git add` 只刷新索引里的缓存大小，不暂存任何内容。

- **2026-12-26：代码块两处修复（`3d6d998`、`3d99303`）。**
  - 空的以及末尾带空行的围栏代码块在 spans 中保持连续，只画一个底板（`editor/markdown.rs`）。
  - 选区为空时插入的代码块用空行与相邻块隔开（`commands::insert_isolated_block`，空文档不留多余空行；菜单、命令面板与 `/` 斜杠菜单共用），有选区时仍包裹选区。
  - 代码块底板不再压到紧随其后的列表项。新增 4 项测试。

- **2026-12-26：窗口、斜杠菜单、front matter 与 IME 打磨（`c744174`）。**
  - **原生窗口行为**：`chrome.rs` 给无边框窗口装上 Win32 非客户区子类（`WM_NCHITTEST` / `WM_NCCALCSIZE`），四边与四角是原生缩放边框，菜单栏空白处是原生标题栏（可拖到屏幕边缘 Aero Snap），并启用 DWM 阴影与任务栏最小化/最大化动画；`chrome::hit_test_zone` 是带单测的纯函数。
  - **`/` 斜杠快捷插入**：行首输入 `/` 弹出"插入块"浮层（标题、列表、任务列表、引用、代码块、公式块、表格、分隔线、图片），可按中英文关键词过滤；围栏代码块与 YAML front matter 内不触发（`byte_in_code_or_front_matter`）。
  - **front matter 卡片**：文档开头的 YAML front matter 解析成结构化 spans（键、值、分隔符），画成单张卡片；光标不在其中时折叠定界符。
  - **光标高度**：光标所在的空行改用紧凑行高（`font_size × 1.25`，`CARET_BLANK_LINE_HEIGHT`）。
  - **IME**：组合输入守卫补齐微软拼音序列（方向键选候选 + Enter 提交、空预编辑下 Esc、连续整句提交），组合期间不弹选区工具栏与斜杠菜单；仍是自动化状态机测试。
  - **安装包**：`[InstallDelete]` 与 `[Registry]` 在升级时清理旧品牌的 `ColaMD.exe`、快捷方式与 `ColaMD.Markdown` 文件关联项。
  - 新增 10 项测试；11 个文件，+1771 / −147。

- **2026-12-25：Typora 式交互三批（`766fb77`、`a2b2a1d`、`b1df6a5`）。**
  - **右键菜单与标签页**：编辑器右键菜单（剪切/复制/粘贴/全选，"插入"与"格式"子菜单，表格增删行列与对齐）；标签页右键菜单（关闭、关闭其他、关闭已保存、复制路径，对应 `close_saved_tabs` / `close_other_tabs`）；标签页可拖动排序（`move_tab`）。
  - **阅读与导航**：可滚过文末（视口高度的 45%，至少 160 px）；悬停链接显示地址；光标离开视口时大纲高亮跟随滚动（`active_outline_line`）。
  - **状态栏可交互**：点击换行符徽章切换 LF/CRLF，点击缩放徽章恢复 100%。
  - **代码块与表格**：代码块右上角有可点击的语言标签（`rewrite_fence_language` 改写围栏语言）与悬停显示的复制按钮（`code_block_controls`）；表格工具栏可增删行列、设置列对齐（`TableToolbarAction`）。
  - **选区浮动格式条**：非空选区上方显示粗体/斜体/删除线/行内代码/行内公式/链接（`selection_toolbar`）。
  - **GFM 提示块**：`> [!NOTE]`、`[!TIP]`、`[!IMPORTANT]`、`[!WARNING]`、`[!CAUTION]` 引用画成提示底板（`AlertKind`）。
  - **智能包裹**：输入 `` ` ``、`*`、`~`、`$`、`"`、`[`、`(` 时包裹非空选区（`wrap_pair`；输入 `**` 保持内层选区）；在单行选区上粘贴网址生成链接（`paste_url_as_link`）。
  - 新增 9 项测试（2 + 4 + 3）。

- **2026-12-25：Ctrl+滚轮缩放与行内/空行对齐修复（`34e83c3`）。**
  - `wheel_zoom_steps` 直接读原始事件，把 Ctrl+滚轮与捏合换算成离散的 10% 步进，不再因 egui 的多帧滚轮平滑而一次滚动触发几十次分数缩放；行内代码胶囊不与相邻胶囊或上下行重叠。新增 3 项测试。

- **2026-12-25：内嵌中文字体扩充至 GBK 全集（F24）。**
  - `assets/fonts/gb2312-subset.txt` 升级为 `assets/fonts/gbk-subset.txt`（`scripts/fonts/gb2312-charset.py` 重命名为 `gbk-charset.py`），使用内置 `gbk` codec 与平假名/片假名区间（`U+3040–U+30FF`，含 `・` `U+30FB`）生成 **22,874 个码位 / 20,902 个汉字**（完整 `U+4E00–U+9FA5`，111 个区间），严格覆盖旧 GB2312 子集（`old=8,549, new=22,874, is_superset=True, lost=[]`）。
  - 重新生成双字重子集：`NotoSansSC-Regular.subset.ttf` `7,761,280 B`（`cmap=22,187`，SHA-256 `232acb4ef2c65957dcbe63ed3367ecae281871a22240a22a59dc93e6d0342566`），`NotoSansSC-Bold.subset.ttf` `7,754,064 B`（`cmap=22,187`，SHA-256 `7d982a7285d9553440be2a10b18249b744800104c740f0e2ad88bba0208fe215`）；`assets/fonts/README.md` 与 `fonts.rs` 注释同步更新。
  - **回归测试与验证**：`pdf_export.rs` 新增 `embedded_cjk_subsets_cover_non_gb2312_gbk_hanzi` 锁定非 GB2312 简体人名/繁体字/间隔号字形；`Check-Coverage.ps1` 覆盖率零缺失；六道门禁全绿（`fmt=0 clippy=0 test=0 build=0 doc=0 release=0`），workspace 测试 **582 passed / 0 failed / 6 ignored**；release 二进制 `17,524,224 → 28,074,496 B`（`26.77 MiB`，`+10,550,272 B` / `+10.06 MiB`，SHA-256 `52F7930C043253C8EFDCB3572C267F9189C7F36E2CF8C9D0C084843082CE2CE7`）。

- **2026-12-25：从 `main.rs` 拆分无状态控件到 `widgets.rs`（F27）。**
  - 将 25 个无状态 egui 控件/布局辅助函数（`vertical_rule`、`search_result_row`、`palette_row`、`button_row`、`modal_backdrop`、`overlay_title`、`overlay_header`、`overlay_dialog`、`dialog_footer`、`dialog_copy`、`text_input`、`choice_button`、`segmented_inner`/`segmented`/`segmented_compact`、`kbd`、`version_row`、`row_text`、`row_surface`、`page_width`、`page_column`、`document_tab`、`icon_button`、`window_buttons`、`tree_row`、`outline_row`）及 2 个辅助结构（`Chip`、`TextInputOptions`）原样迁入 `crates/app/src/bin/sodamd/widgets.rs`（**1,075 行**），零行为变更；`dialogs.rs` 同步改从 `super::widgets` 导入；`main.rs` 由 **7,131 → 6,105 行**（−1,026 行），并清理已无用的 import。
  - **验证与体积**：六道门禁全绿（`fmt=0 clippy=0 test=0 build=0 doc=0 release=0`），workspace 测试 **581 passed / 0 failed / 6 ignored**；release 二进制 `17,524,224 B`（`16.71 MiB`，SHA-256 `CF7915FC372763F0462980B254EFE97245A0FE5A8D566E99AD474CD2869ADF5D`）。

- **2026-12-25：键盘导航与 AccessKit 无障碍补齐（F23 剩余项）。**
  - **标签页切换**：新增 `Command::NextTab` / `Command::PrevTab` 与 `Ctrl+Tab` / `Ctrl+Shift+Tab` 循环切换（弹窗打开时屏蔽，命令面板扩至 75 条，快捷键表同步补齐）。
  - **下拉菜单键盘导航**：`crates/app/src/bin/sodamd/menus.rs` 采用持久化 `MenuNav` + 零尺寸焦点持有者（锁定垂直方向键避免 egui 0.29 双跳），支持 ↑/↓ 循环跳过禁用项、悬停同步以及 Enter/Space 原生触发，禁用行改为 `Sense::hover()`。
  - **AccessKit `widget_info` 与焦点描边**：补齐 `MenuRow`、`toggle_switch`、`choice_button`、`document_tab`（含关闭按钮 `"Close Tab: <name>"`）、`tree_row`、`outline_row`、`palette_row`。
  - **验证与体积**：新增 3 项回归测试（`Ctrl+Tab` 循环与弹窗拦截、菜单方向键跳过禁用项/回绕/Enter 激活、自定义控件 AccessKit 标签）；workspace 测试 **581 passed / 0 failed / 6 ignored**；release 二进制 `17,524,224 B`（`16.71 MiB`，SHA-256 `0554048267CD8C08EC853A9C1B57B519FEC7D1C7B53853D1181D884390172FE9`）。

- **2026-12-25：重操作移出 UI 线程（F16）与无头对话框回归验证。**
  - **异步后台线程**：跨文件搜索（`run_search`，带取消标志 `AtomicBool` 与代号 `generation` 丢弃过期结果）、未引用图片扫描（`request_asset_cleanup`，持有快照并按 `asset_scan_gen` 校验）、PDF 导出与打印渲染（`export_pdf` / `print_pdf`，`write_pdf` 移至后台，打印调用仍留在 UI 线程）、以及图片解码/缩放（`editor/images.rs` 新增单线程 `AsyncLoader` + `CachedEntry::Loading`，`Images::default()` 保持同步以便无头测试稳定，`Shell::set_repaint_wake` 启用异步）。
  - **状态反馈与双语词条**：`i18n.rs` 新增 `searching` / `exporting_pdf` / `scanning_assets`；`dialogs.rs::folder_search` 在搜索中显示“正在搜索…”。
  - **验证与体积**：新增 6 项测试（2 项异步图片解码 + 3 项后台任务/过期代号/PDF 状态测试 + 1 项无头 egui F23 对话框测试，验证 200% 缩放设置页滚动、快捷键表“导出 PDF”行与文件夹搜索状态切换）；workspace 测试 **578 passed / 0 failed / 6 ignored**；release 二进制 `17,414,144 B`（`16.61 MiB`，SHA-256 `4C680851063CCA2C56E81DFD706C7F0438028B8E30558C249798287BE5AAA4E0`）。

- **2026-12-25：三波代码审计修复（安全 / 性能 / 内存 / UI）与发布流程收口。**
  - **数据安全与稳定性**：修复 UTF-16LE/BE 保存损坏（F01）；`Pending::Delete` 改为先确认未保存改动再弹删除确认（F02）；`Pending::Close`/`Reload` 改按 `tab.id` 索引并在弹窗打开时屏蔽快捷键（F03）；多窗口崩溃恢复快照按进程隔离（F05）；Win32 `GetWindowLongW` 返回类型修正与 `atomic_write` 加固（F17）；修复 `JumpTop`/`JumpBottom` 反转、`move_lines` 换行丢失、`cells()` 空单元格、`apply_tree_edit` 路径穿越校验、文件夹重命名/删除前 `Tab::disarm()` 释放 Windows 目录监听句柄、多外部修改冲突队列与偏好值边界钳制（F20a/F20b）；`VirtualScroll` 修正帧数上限 12、CommonMark `closing_fence` 严格匹配与有序列表 `saturating_add`（F26）。
  - **安全**：HTML/PDF 导出及预览拦截 UNC/网络路径、导出符号链接、伪造图片魔数、超 32 MiB/解压炸弹与非 `http/https/mailto` PDF 链接（F04）；独立 HTML 导出注入 CSP 并清洗危险属性/协议，不影响 GFM 片段门禁（F12）；媒体导入前校验扩展名与大小并拒绝符号链接 `.assets`（F21）；精简 `pulldown-cmark`/`syntect` 默认 features，移除 7 个未使用 crate 及 `RUSTSEC-2024-0320`（F14+F25a）。
  - **性能与内存（Windows release 基准，中位数）**：`outline::strip_links` 线性迭代（`unmatched_backticks_20k` `56,852 → 81 µs`，~702×；`unmatched_brackets_20k` `58,550 → 342 µs`，~171×）；`link_hover_lookup` `252,461 → 77 µs`（~3,279×）；`decorations_code_heavy` `57,580 → 8,065 µs`（−86.0%）；`html_export_underscores_30kb` `268,096 → 539 µs`（~497×）；`table_decode_long_cell` `3,745 → 235 µs`（~15.9×）；`edit_menu_history_60_frames` `383,770 → 1 µs`；补齐标签关闭/epoch 记忆清理、图片纹理 LRU 上限（64 张 / 128 MiB / 512 负缓存）、文件监听唤醒与按需重绘、字符计数与查找缓存。
  - **UI / 主题**：修复暗/亮主题边框亮度与 `rgb()`/`#RRGGBBAA` 解析（F13）；新增 `danger_button`、修复快捷键表“导出 PDF”分组误判、设置页高 DPI 垂直滚动、文件夹搜索未搜索提示态、命令面板键盘滚动跟随与菜单长标签截断（F23）。
  - **验证与体积**：已通过 PR #258（audit waves 1–3）与 PR #259（PR #255 `softprops/action-gh-release` v2→v3）合入 `main`（`5ec0508`）；workspace 测试 **572 passed / 0 failed / 6 ignored**，GFM 块树往返 672/672、HTML 导出下限 664/672；release 二进制 `17,291,776 B`（`16.49 MiB`，SHA-256 `002DABB4386F4ADB6D140EB2CC8C8B0C7E69496D86F517EBDCBE00ECA4CF013B`）。
  - **未实测项**：本机（无 OpenGL 2.0+ GPU 驱动的 Windows 11 VM）无法启动原生 `egui_glow` 窗口（`Error: OpenGL(PainterError("egui_glow requires opengl 2.0+. "))`），因此实机 GUI 截图点验与真实微软拼音 IME 组合输入尚未在本机实测。

- **2026-12-25：发布产物瘦身，release 二进制 54.53 MB → 16.24 MB（−70.2%）。**
  - **release profile**（根 `Cargo.toml` 新增 `[profile.release]`）：`lto = "fat"`、`codegen-units = 1`、`strip = "debuginfo"`。
    不启用 `panic = "abort"`：unwind 表的体积可以忽略，崩溃回溯更值钱。全新 release 构建耗时 **6 分 27 秒**（CI 上限 60 min）。
  - **Noto Sans SC 子集化**：两个权重各 10.07 MB → **2.42 MB**。字符集是 GB2312 的 6763 常用字 + Latin/标点/符号区间 +
    应用源码里会画出的每个符号（数学算子、状态栏符号、界面文案），共 8549 个码位，清单入库在 `assets/fonts/gb2312-subset.txt`。
    上游完整字体保留在 `assets/fonts/upstream/`，**不再随二进制分发**；`fonts.rs`（编辑器）与 `pdf_export.rs`（PDF 导出）
    都改用子集，所以 PDF 的覆盖范围与屏幕一致。
  - **覆盖度审计**：`scripts/fonts/` 提供子集生成（`Subset-Fonts.ps1` / `subset-fonts.py` / `gb2312-charset.py`）与
    `Check-Coverage.ps1`（`check-coverage.py`）。审计读取三个内嵌字体的 cmap，要求仓库里能画出的每个字符都有覆盖；
    当前 **缺失 0**。字符集随源码自动扩充：新增一个数学符号，审计会指出，重跑生成脚本即可。
  - 体积实测（release，Windows）：基线 `57,181,696 B` → 加 profile `33,172,480 B` → 加子集 `17,029,120 B`（最终 SHA-256 `77355bf4…`）。
  - **已知限制**：GB2312 之外的汉字在屏幕与导出的 PDF 里都是缺字框。回退只需把 `fonts.rs` 与 `pdf_export.rs` 的文件名
    改回 `assets/fonts/upstream/`。
  - 顺带修正文档失真：`AGENTS.md` §3 与本文「Markdown」小节原先把 `document::Block` 块树说成编辑器的运行时模型，
    实际它只支撑 GFM 一致性语料（`crates/markdown/tests/conformance.rs` 是 `parse`/`serialize` 的唯一调用方）；
    编辑器运行时以 `Tab.text` + `editor::markdown::Span` 为准。

- **2026-12-25：应用壳拆分与重复逻辑收敛。**
  - `Shell::dialogs` 原是 638 行的单函数（`main.rs`），内部有 11 个顶层分支（未保存提示 / 错误 / 外部冲突 /
    关于 / 快捷键 / 设置 / 重命名 / 删除确认 / 清理未引用图片 / 版本历史 / 崩溃恢复）。现在拆成
    `crates/app/src/bin/sodamd/dialogs.rs` 里的 10 个渲染器 + 一个调度器；版本历史与文件夹搜索两个浮层窗口
    也一并迁入。`main.rs` **6875 → 5823 行**，无单函数超过 300 行。
  - 菜单与菜单控件（`MenuRow` / `menu_item` / `menu_frame` / `menu_separator` / `check_item`）迁到
    `crates/app/src/bin/sodamd/menus.rs`。
  - **`Command → TextCommand` 收敛到一处**：`Command::text_command()` 是唯一的映射，菜单、快捷键与命令面板
    共用它；此前菜单（`main.rs`）与命令面板（`run_command`）各写一份映射，改一处容易漏另一处。
    `TextCommand::TableCell` 不在 `Command` 枚举里（只有 Tab 键用），仍走 `apply_command`。
  - **表格边界判定统一到严格模型**：`commands::table_rows` 改用 `table_model::tables()`，与网格渲染同一套规则。
    行为因此**收紧**：列数与表头不匹配的行、围栏代码块里的管道表格不再算表格；表格上方有无关含 `|` 行时
    反而能正确识别。影响路径是 Tab 键的单元格导航与增删行列、列对齐。
  - **删除死代码** `table_model::replace_cell`（只被自己的测试调用；生产路径是 `table_grid::restore_cell`）。
  - 新增回归测试：命令映射一致性、每个命令恰好被处理一次、连续输入、IME 候选提交、命令改写后重排、
    **AccessKit 无障碍树**（编辑器正文确实进入了无障碍树）。测试数 528 → 534。
  - **覆盖率**：CI 运行时实测行覆盖率 **77.16%**（Windows 本地实测 76.93%，区域 77.99%，函数 81.15%），
    门槛从 75 提到 **76**（原 75 对 75.13 的余量只有 0.13pp，现在有 1.16pp）。
    **分支覆盖率没有纳入门禁**：`cargo-llvm-cov` 0.9.4 没有 `--fail-under-branches` 选项，
    它的 `--branch` 标注 unstable，需要 nightly 工具链与 `-Zbranch-coverage`；stable 上采集不到分支数据
    （`llvm-cov` 报告的 Branches 列全为 0）。要加分支门槛需要专门引入 nightly 覆盖率工具链。

- **2026-12-25：GitHub 仓库与本地目录改名 SodaMD。**
  - GitHub 仓库 `TheQYQ/ColaMD` 改名为 **`TheQYQ/SodaMD`**（旧地址由 GitHub 自动重定向，新地址可用）；仓库简介同步改为
    "SodaMD is a simple and refreshing Markdown editor."；本地 `origin` 指向 `git@github.com:TheQYQ/SodaMD.git`。
  - 仓库内**活链接**同步更新：`README.md` 的 CI 徽章、`SECURITY.md` 的安全报告地址、`.github/ISSUE_TEMPLATE/config.yml`
    的两个 contact link、`packaging/windows/SodaMD.iss` 的三个 URL（发布者/支持/更新）。
  - 本地工作目录由 `D:\owner\ColaMD` 改名为 `D:\owner\SodaMD`。
  - **历史记录不改写**：`CHANGELOG.md`、`docs/plans/`、`docs/benchmarks/` 中出现的 `ColaMD`/`colamd` 是当时的测量事实与
    计划原文，予以保留；`AGENTS.md` 中的 `%APPDATA%\colamd` 指原版 Electron 应用的真实目录，更不能改。

- **2026-12-24：SodaMD 品牌重塑与 UI 视觉升级（v0.4.0）。**
  - 全量改名为 **SodaMD**：workspace crate 改为 `sodamd-{app,config,document,fs,markdown,theme}`，二进制改为 `sodamd` / `SodaMD.exe`，
    配置目录改为 `%APPDATA%\sodamd`（环境变量 `SODAMD_CONFIG_DIR`），隔离目录改为 `.sodamd-trash`，恢复快照魔数改为 `SDMDREC1`，
    安装包脚本改为 `packaging/windows/SodaMD.iss`（`SodaMD-0.4.0-setup.exe`），CI/Release 与活跃文档同步更新。GitHub 仓库 URL 暂保留 `TheQYQ/ColaMD`（2026-12-25 已改名为 `TheQYQ/SodaMD`）。
  - 默认主题强调色切换为清爽冰蓝（浅色 `#1E78D6` / 深色 `#5BA4F5`，满足 WCAG AA 对比度与中性色守卫），错误红仅留给错误态；
    重绘原创 SodaMD 主图标（白纸圆角方 + 冰蓝渐变 `S` + 气泡）、`.md` 文件图标（折角白纸 + 冰蓝底条 `M↓`）与应用内 `brand_mark`。
  - 完成阶段 1–3 UI 美化：集中式 Design Tokens、顶部菜单/胶囊页签与居中短指示条、侧栏分段控件与空状态引导、融合式状态栏、
    Markdown 排版/块装饰/横线表格、统一 1.5px 线性矢量图标模块 `icons.rs` 与状态栏主题切换按钮。
- **2026-12-24：素材清理与分段预览收尾。**
  - 新增“清理未引用图片”：`sodamd-fs` 提供 `assets_dir`、`list_images` 与 `quarantine_images`；`editor/assets.rs` 汇总磁盘、
    打开标签与当前缓冲区，按文件名保守匹配引用，当前文档缓冲区优先于旧磁盘文本。文件菜单与命令面板均可触发，确认后把未引用图片
    移入 `<文档名>.assets/.sodamd-trash/quarantine-…/`，不直接删除；校验失败或移动失败会回滚并保留原文件，隔离目录可手动恢复。
    当前文档未保存时不开放清理；扫描工作区与当前文档所在目录内的 `.md` / `.markdown` / `.txt`，跳过隐藏目录、依赖目录、
    `.assets` 与符号链接目录；没有路径的未保存标签文本也会参与引用保护。
  - 修复含表格分段视图的预览回退：图片与公式块仅在真实编辑焦点下显示源码，失焦后不再沿用残留的 `TextEdit` 光标，
    恢复渲染预览。新增 2 个 app 回归测试。
  - 新增 12 个 app（`editor/assets.rs`，其中 2 个 Unix 专用）、12 个 fs 测试；Windows 下 workspace 524 项测试通过
    （app 344、config 12、document 48、fs 53、markdown 50、conformance 3、theme 14），四道门禁与 `cargo deny` 通过。
    实机验证了未引用图片清理、隔离落盘与图片失焦预览恢复。
- **2026-12-24：媒体写作闭环。**
  - 新增本地图片资产目录 `<文档名>.assets/`：菜单/命令面板插图、拖入图片与 Ctrl+V 图片剪贴板统一保存到文档同级目录，
    并以相对路径插入 Markdown；同名文件自动加数字后缀，未保存文档、路径穿越与非图片扩展名会被拒绝。拖入非图片文件
    仍按打开文件处理，拖放悬停时显示提示。
  - 图片粘贴在 Ctrl+V 的 V 键释放时识别：`egui-winit` 0.29 会吞掉粘贴键按下（仅当剪贴板有文本时才生成
    `Event::Paste`），纯图片剪贴板只剩 keyup。触发还要求正文编辑器拥有真实焦点（表格分段模式用 `has_text_focus`，
    不把单元格焦点当正文）。实机验证了普通页与含表格页的粘贴、资产落盘和相对引用保存。
  - HTML 导出把可读取的本地图片内联为 data URI（相对路径按文档目录解析，远程 URL 与 data URI 保持原样，
    缺失图片保留原链接并提示）；状态栏报告内嵌/缺失数量。PDF 仍走原有导出。
  - 新增 4 个 app、8 个 fs、8 个 markdown 测试；workspace 500 项测试通过（app 332、config 12、document 48、
    fs 41、markdown 50、conformance 3、theme 14），四道门禁全绿。
- **2026-12-24：视口虚拟化复核（R1 与 P1）。**
  - R1：`VirtualScroll` 的手动接管判定只认本帧新输入（非 repeat 的新按键、新指针按下、滚轮、文本、IME、触摸），不再把 `keys_down`、修饰键或按住的鼠标按钮当作新操作；查找栏 Enter 触发的跳转不会被仍按住的 Enter 提前取消。新增 3 个回归测试，覆盖按键保持、真正新按键取消、同键 repeat 不取消；workspace 480 项测试通过（app 328、config 12、document 48、fs 33、markdown 42、conformance 3、theme 14），四道门禁全绿。
  - P1：临时 release trace（n=2，5MB，探针未入库）启动后仅 6/12 帧，首帧 595.1/614.6 ms，其余每帧 14.4–16.8 ms，约 1.0–1.2 s 后进入零更新静置；关窗 93 ms、退出码 0。原有“每帧秒级重排 + 持续重绘”已由视口虚拟化消除；剩余轻量帧来自滚动条动画、viewport 指令和 egui 启动双帧，本轮不改。详见 [P1 复核](benchmarks/2026-12-24-p1-recheck.md)。
  - 非表格文档的段落级虚拟化本轮未启用：独立评估显示会破坏跨块方向键/拖选、Ctrl+A、撤销锚点与列表/引用 Enter 等编辑语义，需专门编辑模型设计；现有虚拟化仍只对含表格的非源码文档生效。
- **2026-12-24：含表格大文档的分段视口虚拟化（P0）。**
  - `editor/view.rs` 的 `segmented_view` 只为视口上下半屏内的段落/表格条目构建编辑器与单元格，离屏条目用估算高度占位；`VirtualCache` 按内容哈希与宽度、字号、主题缓存实测高度；`VirtualScroll` 在跳转后逐帧校正位置，并在显式选择、编辑、revision/epoch/pass 变化、鼠标滚轮、IME 或离开编辑器时失效。显式 pending 与真实 widget 焦点优先；未测量块采用保守可见性逻辑。只对含表格的非源码文档生效，无表格仍走原 `text_view`。
  - 最终 release（56,662,528 B，SHA-256 `fac1f6a3…`）官方 7 样本：5MB 启动中位数 3570.2 → 900.9 ms，settle 工作集 836.3 → 107.4 MiB，关闭 10470 → 102 ms；20 s 静置 A/B 中表格密集 5MB 文档关闭从 3/3 次 30 s 超时变为 113 ms 且 3/3 正常退出，混合 5MB 文档关闭 629 → 112 ms（n=3/组合）。口径、证据与残余限制见 [视口虚拟化报告](benchmarks/2026-12-24-viewport-virtualization.md)。
  - 新增 6 个回归测试，workspace 477 项测试通过（app 325、config 12、document 48、fs 33、markdown 42、conformance 3、theme 14），四道门禁与 release 构建通过。P1 启动重绘风暴的根因未在本期修改；编辑时全量哈希、估高/spacing 漂移与键盘保持状态取消 latch 等已记入报告残余风险，不能宣称连续键入/真实 IME 已实测。
- **2026-12-23：release 性能剖析与干净关闭快路径。**
  - release 基线与 debug 同一量级：5MB 文档启动中位数 3570.2 ms、稳定工作集 836.3 MiB、关闭 10.470 s（n=7）。临时 trace 显示 5MB 首帧 `update` 3.53 s，其中分段布局循环 2.54 s；之后 4 帧仍各 2.35–2.59 s，然后经启动重绘风暴才静止。工作集主体是 egui/eframe 0.29 全量 `Galley` 字形缓存（模型估算，未做堆剖析），不是解析器或撤销栈。详见 [release 性能报告](benchmarks/2026-12-23-release-profile.md)。
  - 干净关闭快路径：`update` 收到关闭请求且无脏标签时跳过 UI 构建，`on_exit` 照常收尾；有未保存改动仍走保存/放弃/取消提示。5MB 静置 20 s 后关窗同会话 A/B 中位数 2845 ms → 728 ms；但启动风暴未结束时关窗仍约 9 s，需视口虚拟化才能根治。
  - 下一步建议为分段/表格视口虚拟化（P0）与启动重绘治理（P1）；本次未实现虚拟化。新增测试 2 项（app 315，总 467）。
- **2026-12-23：首轮迭代（恢复可靠性、历史上限、默认外观与性能基线）。**
  - 崩溃恢复改为先原子写入单一 `recovery.snapshot`（带魔数与长度前缀，兼容旧 `recovery.txt`/分段文件）；写入失败保留旧快照，旧格式清理尽力而为；无未保存标签时备份会清空并移除恢复目录，避免每 5 秒重写空包。
  - 版本历史每文档仅保留最近 50 份快照（`DEFAULT_SNAPSHOT_LIMIT`），保存与恢复版本都走同一裁剪路径；整页撤销栈沿用 egui 默认每控件 100 步上界并用回归测试锁定。
  - 手写 Dark 的 `accent_soft`/`accent_soft_hover` 提高对浮层底色的对比度；ghost 与 secondary 按钮补齐悬停/按下三态；65 个生成主题未改，Light 不变。新构建实机切换 Light/Dark 正常。
  - 新增 debug 启动基线（Windows，0.3.1 / `2075f58`，每场景 7 个样本）：空编辑器启动中位数 256.7 ms、稳定工作集 72.3 MiB；5MB 文档 3802.4 ms、836.8 MiB；附带观测 5MB 正常关闭中位数 11.503 s。仅为 debug 单机基线，不是 release 门槛；测量脚本与完整口径见 [benchmarks/2026-12-23-baseline.md](benchmarks/2026-12-23-baseline.md) 和 [scripts/bench/README.md](../scripts/bench/README.md)。
  - QA 复核后补强：恢复快照损坏或不可读时显示错误并保留原快照，不再按“无恢复内容”覆盖或清理（备份循环与退出清理均跳过）；版本历史时间戳在系统时钟回拨时保持单调，避免新快照被挤出；基准报告修正绝对路径口径与峰值数据，两个基准脚本统一把启动失败、强制关闭、非零退出和错误记为无效样本。测试增至 465 项（app 313、config 12、document 48、fs 33、markdown 42、conformance 3、theme 14）。
  - 四道门禁全绿，测试 465 项。
- **2026-12-20：egui 外壳成为产品。** 外壳在 `crates/app/src/bin/sodamd/`（`cargo run --bin sodamd [文件夹] [文件…]`），
  iced 旧外壳已删除。设计 token 在 `crates/theme/src/lib.rs` 的 `Tokens`（亮暗两套，带对比度测试），字体全部内嵌在
  `assets/fonts/`（OFL）。纸张桌面式界面：菜单栏只留菜单，窗口按钮自绘在菜单栏右端，文档标签栏只占内容窗格，
  侧栏内自绘文件/大纲页签，居中纸页（上沿紧贴标签栏，仅下角圆角）；菜单栏/标签栏/侧栏/底栏同色，文档画布深一档，纸页最亮，层间 1px 分隔线；
  品牌红用于主动作与选中态，错误红只留给错误。窗口去掉系统边框（`with_decorations(false)`）：菜单栏空白处拖动、
  双击最大化、四边与四角拖动缩放（`ViewportCommand::StartDrag` / `BeginResize`），Win11 下用 DWM 属性补回圆角
  （`chrome.rs` 里唯一一处平台 `unsafe`，另用于系统 PDF 打印）；深色壁纸下系统阴影不可见，仍不能靠拖到屏幕边缘吸附。
  主题菜单已接入全部 65 个 CSS 生成预设（可切换、可记忆）。`main` 受保护，改动走 `develop` → PR → `main`。
- **2026-12-21：现代编辑器套件、数学公式与编辑体验补完。**
  - 外观与性能：石墨中性面 + 可乐红 `Tokens`（亮暗两套对比度守卫）；Markdown 语义分段按 `Tab::revision` 缓存。
  - 表格与导出：真正的表格 widget（`editor/table_grid.rs` + `commands/table_model.rs`），每个单元格是独立 TextEdit，
    Tab/Shift+Tab 跳格、末行 Tab 续行、失焦提交，只回写该单元格源码范围；查找替换、撤销、版本恢复、外部修改和关闭
    都不会丢表格数据。GFM HTML 导出补齐表格对齐与 thead/tbody、任务列表复选框、引用与 alert 转义、自动链接字面量
    与内联 HTML tagfilter。`pdf_export.rs`（printpdf 0.14）导出 A4 PDF，内嵌 Inter / Noto Sans SC / JetBrains Mono /
    Noto Emoji，中英文可选中可搜索，表格、代码、图片、页码齐备，原子写盘；“打印”把临时 PDF 交给系统 PDF 处理器。
  - 编辑：数学公式（`editor/math.rs`）渲染行内 `$…$` 与展示 `$$…$$`，源码始终留在缓冲区，光标行恢复原文，解析失败的
    公式保持源码可见；Enter 续写列表、任务列表与引用（嵌套标记、围栏代码、任务框重置、有序编号上限，表格与代码块内
    不误触）；格式菜单与命令面板新增“图片…”插入；命令面板扩至 72 条，补齐 Ctrl+Shift+M 数学块；编辑菜单接入
    撤销/重做，剪切进入撤销栈；列表/任务/引用续行悬挂缩进（`layout::hang`）；表格单元格支持行内 `$…$` 与 Ctrl+Click
    链接；大纲修正多行 Setext 标题、表格/HTML 边界与引用识别。
  - 稳健：分段视图在文本改写后用新 spans 重排；文件监听补外部原子替换与删除；原子写使用唯一临时名并清理失败残留；
    允许仅改大小写的重命名；配置加载剥 UTF-8 BOM 并安全处理空环境目录；版本历史失败时不留孤儿。
  - 许可改为 MITNC-1.0（MIT + NO CLAUDE 排除条款；`LICENSE` 与 Cargo 元数据同步）；新增独立 Markdown 文档图标，
    Windows 安装包可选注册文件关联。表格编辑、亮暗主题和 PDF 文本层已实机验证。
- **2026-12-22：补齐剩余编辑体验缺口**（`feat/remaining-gaps`，Lead 与多名子代理按不重叠写域并行完成，独立只读 QA 复核）。
  数学公式补齐矩阵族、`cases`、`aligned`/`gathered`/`split` 等环境、`&` 分列、`\\` 分行与 `\\[..]` 行距、
  `\newcommand`/`\renewcommand`/`\def` 宏（#1–#9，预算上限）、`\binom`、`\sqrt[n]{x}`、`\overline`/`\underline`
  与重音、字体命令与常用算子名（递归深度、宏展开字符数与行距均有上限，畸形/超限输入返回 `None` 保留源码）；
  表格单元格支持行内 `$…$`、单行 `$$…$$` 与环境；多行展示 `$$…$$`（含 `\\`、环境或 CRLF）按一个居中公式排版；
  悬挂缩进在窄窗口按剩余宽度重新折行（`layout::hang_fitted`，最多 4 次，保留 elided 与无溢出快路径）；IME 组合输入
  守卫（`main.rs` 的 `raw_input_hook`）；Enter 续写覆盖缩进分隔行、列表项内表格与引用，并按 pulldown-cmark 的 HTML
  块规则区分内联与块级 HTML。四道门禁全绿，当时测试 456 项（app 305、config 12、document 44、fs 33、markdown 42、
  conformance 3、theme 17）。
- **2026-12-22：清理废弃内容。** 删除未使用的 `crates/theme/src/css_parser.rs`（旧 CSS 解析器）、iced 时代遗留的
  `Theme` 手写构造器与 `Strings` 辅助方法、`Block::is_leaf`、`Images::new` 及 `table_model` 的旧 re-export；
  删除未引用的 `assets/icons/icon.icns`、旧 Electron 徽标 `assets/icons/logo-96px.png` 与未被 build.rs 收录的
  `assets/themes/codemirror/one-dark.css`；删除已完成的 `docs/superpowers/` 计划/规格、仓库内的 `.tmp_review` /
  `.zcode` / `.screenshots` 临时目录与 19 个已合并本地分支；修正 HANDOFF、AGENTS、README、字体说明等过期文档。
  四道门禁全绿，当时测试 451 项（app 304、config 12、document 44、fs 33、markdown 42、conformance 3、theme 13）。
- **2026-12-22：CI/CD 强化。** 主 CI 扩为 fmt / clippy / test / test-release / build / docs /
  MSRV 1.98 / unused-deps / workflow-lint / coverage / security / installer dry run / 聚合 `gate`
  共 13 个检查，所有解析依赖的 Cargo 命令加 `--locked`；新增每日 `audit.yml`、Dependabot、`deny.toml` 与
  `.cargo/audit.toml`。发布 tag 必须等于 workspace 版本且位于 `origin/main` 历史，先复用完整 CI，
  再产出附带 `SHA256SUMS.txt` 的安装包；`main` 的必需检查为 `CI gate`。覆盖率基线：行 75.13%
  （22532 行，覆盖 16929 行），CI 阈值 75%。MSRV 声明改为 1.98：CI 实测 1.91 在 `azul-css 0.0.24` 的
  `Option::map_or_default` 上失败（该 API 1.98 才稳定，而 crate 未声明 `rust-version`）。四道门禁全绿，当时测试 451 项。
- **2026-12-22：项目文档同步。** 按当前工作树复核交接文档、交接提示词与文档索引：测试基线统一为 452 项
  （app 305、config 12、document 44、fs 33、markdown 42、conformance 3、theme 13）；架构树移除已删除的 CSS 解析器，
  补上 `docs/plans/` 与 `assets/fonts/README.md`；安装包说明逐项对照 `packaging/windows/SodaMD.iss` 校正；
  交接提示词改用仓库根相对路径并补充分支/提交规范与 README 双语（中文默认）规则；`docs/README.md` 补全全部文档索引。
- **2026-12-23：全局界面缩放。** `Ctrl+滚轮`沿用 egui 的平滑缩放增量，与 `Ctrl+=`/`Ctrl+-`/`Ctrl+0`、视图菜单及命令面板
  共同缩放整个界面（50%–200%），不再改动编辑器字号。`preferences.json` 新增 `zoom_factor`，窗口逻辑尺寸随缩放同步记录，
  重启时保持窗口物理大小并恢复缩放比例。四道门禁全绿，测试 453 项（app 306、config 12、document 44、fs 33、
  markdown 42、conformance 3、theme 13）。
- **2026-12-23：README 改为中英文双文件。** 根目录拆分为 `README.md`（简体中文）与 `README.en.md`（English），
  两文件顶部通过可点击链接互相切换；移除“简体中文（默认）”文案与中文 README 内附带的英文全文，并同步更新
  AGENTS、CONTRIBUTING、交接提示词、文档索引与 PR 模板中的 README 规则。
- **2026-12-23：文档页签与纸页对齐。** 文档标签栏与居中纸页共用阅读列，页签从纸页左缘起排；纸页取消顶部留白，
  上沿紧贴标签栏并改为上直下圆，选中页签与纸页连成一体，不再在新建文档时露出错位的圆角与灰缝。

---

## 一、项目概况

原版 SodaMD 是 Typora 式 WYSIWYG Markdown 编辑器（Electron + Vue 3 + muya TS 引擎）。
本项目在仓库根目录用 Rust 完整重写（egui 0.29 + eframe），**无 Chromium、无 GPL**。

| 维度 | 原版 | Rust 重写 |
|---|---|---|
| 运行时 | Electron（Chromium + Node） | egui 0.29 + eframe |
| 编辑引擎 | muya（~30k 行 TS） | sodamd-app 的 egui 编辑器（Rust） |
| Markdown 解析 | forked marked | pulldown-cmark 0.13 |
| 主题 | 65 个主题 CSS | 65 个生成预设（build.rs 自动解析 CSS）+ 手写 Light/Dark 兜底 |
| 协议 | MIT | MITNC-1.0（MIT + NO CLAUDE 排除条款） |

---

## 二、构建与测试

```sh
# 构建
cargo build --workspace

# 运行（打开编辑器窗口）
cargo run --bin sodamd

# 四道门禁（CI 也跑这些）
cargo fmt --all -- --check    # 格式
cargo clippy --workspace --all-targets -- -D warnings  # lint
cargo test --workspace         # 测试
cargo build --workspace        # 编译
```

**测试**：`cargo test --workspace` 全绿（608 通过、6 忽略）

**CI**：`.github/workflows/ci.yml`（fmt；clippy / test / test-release / build 在 ubuntu + windows；
另有 docs、MSRV 1.98、unused-deps、actionlint、coverage（`--fail-under-lines 76`）、security
（cargo audit + cargo deny）、Windows 安装包干跑，以及聚合检查 `CI gate`——`main` 的必需状态检查）。
`.github/workflows/audit.yml` 每日跑依赖审计；`.github/dependabot.yml` 每周提 Cargo / Actions 升级 PR。
发布由 `.github/workflows/release.yml` 在完整 CI 通过后执行，tag 版本必须等于 workspace 版本且位于
`origin/main` 历史，产物附带 `SHA256SUMS.txt`。

**发布注意（截至 2026-12-26）**：`v0.4.0` 标签已存在；workspace 版本现为 `0.4.1`（本轮发布 `v0.4.1`）。
下一次发布前仍须先提升 workspace 版本并把 `CHANGELOG.md` 的 `[Unreleased]` 整理为正式版本标题，否则
`release.yml` 的 tag 与 workspace 版本一致性检查会阻止发布。

---

## 三、crate 架构

```
SodaMD/
├── Cargo.toml           # workspace（6 crate）
├── assets/
│   ├── fonts/           # 内嵌字体（OFL；清单与许可见 README.md）
│   ├── icons/           # 应用与 Markdown 文档图标（app.svg / icon.ico / icon.png / document.*）
│   └── themes/          # 65 个 *.theme.css（32 编辑器主题 + 31 Prism 语法主题 + 2 导出样式；build.rs 解析）
├── crates/
│   ├── app/             # 二进制 sodamd：egui 外壳 + 编辑器（菜单/侧栏/标签/设置/主题/PDF 导出）
│   ├── document/        # 块树模型（Block 枚举 + ListItem）
│   ├── markdown/        # pulldown-cmark 解析 + 序列化 + HTML 导出
│   ├── fs/              # 编码探测 + 原子写 + 文件监听
│   ├── theme/           # 设计 token Tokens + 主题模型 + build.rs 从主题 CSS 自动生成 65 个预设
│   └── config/          # 设置持久化
├── docs/                # README.md（索引）+ HANDOFF.md（本文件）+ HANDOFF_PROMPT.md + plans/（CI/CD 设计/实施计划）+ samples/
└── .github/             # CI、issue 表单、PR 模板
```

---

## 四、已完成功能

### 编辑内核（`crates/app/src/bin/sodamd/editor/`）
- ✅ 光标/选区/键盘/鼠标/滚动（egui TextEdit + 自绘装饰）
- ✅ IME 输入（中文）；组合输入守卫在 `main.rs` 的 `raw_input_hook`
- ✅ undo/redo（快照式，Ctrl+Z/Y；覆盖整页与表格单元格，剪切进入撤销栈；整页撤销沿用 egui 默认最多 100 步并带回归测试）
- ✅ 语法高亮（syntect，~200 语言，代码块彩色 token 与语言标签胶囊）
- ✅ 源码模式、专注模式、打字机模式

### Markdown（sodamd-markdown + sodamd-document）
- ✅ 块模型：Paragraph / Heading / CodeBlock / ThematicBreak / BlockQuote / List；表格与脚注定义等保留为 `Raw` 文本
- ✅ 解析 + 序列化往返；解析器启用 GFM 扩展（表格、删除线、任务列表、GFM 自动链接），表格以规范化的管道表格原文保留在块树里
- ✅ 块树往返一致性 672/672 = 100%（断言锁在 100%，只升不降）
- ℹ️ **块树不是编辑器的运行时模型**：它只支撑上面的一致性语料（`crates/markdown/tests/conformance.rs` 是 `parse`/`serialize` 的唯一调用方）。
  编辑器运行时以 `Tab.text` 为唯一真源，经 `editor::markdown::spans`（pulldown-cmark 的字节区间 + 样式标志）进入排版；app 侧只从 `document` 取 `history` 与 `outline`。
- ✅ GFM HTML 导出：表格对齐与 thead/tbody、任务列表复选框、引用与 alert 转义、自动链接字面量与内联 HTML tagfilter；
  一致性 664/672 = 98.81%（断言下限 664，只升不降）

### WYSIWYG 渲染与导出（`crates/app/src/bin/sodamd/editor/`）
- ✅ Markdown 语义着色与定界符隐藏（标题/列表/引用/代码块/表格/图片/脚注/front matter 排版；光标行恢复原文）
- ✅ 行内格式（粗体/斜体/代码/链接等）；数学公式 `$…$` / `$$…$$`（含多行与矩阵/`cases`/`aligned` 等环境）；
  分式横线与根号用画笔绘制，公式源码留在缓冲区，光标所在行/光标触及的公式恢复原文，解析失败保持源码可见
- ✅ 任务列表复选框可点击；列表、任务与引用的续行按标记宽度悬挂缩进（`layout::hang`，窄窗口用 `layout::hang_fitted` 重排）
- ✅ 表格 widget（`editor/table_grid.rs` + `commands/table_model.rs`）：列对齐、列线、Tab/Shift+Tab 跳格、末行 Tab 续行、
  增删行列、失焦提交；单元格内链接 Ctrl+Click；表格工具栏可增删行列、设置列对齐
- ✅ GFM 提示块（`> [!NOTE]` / `[!TIP]` / `[!IMPORTANT]` / `[!WARNING]` / `[!CAUTION]`）画成提示底板；
  YAML front matter 画成元数据卡片（键值高亮，光标不在其中时折叠定界符）
- ✅ 图片：行内与独占图片（`editor/images.rs` 缓存纹理）；菜单、Ctrl+V 与拖入的本地图片保存到同级
  `<文档名>.assets/` 并插入相对引用；HTML 导出可把本地图片内嵌为 data URI；文件菜单与命令面板提供
  “清理未引用图片”，把未被工作区文本引用的图片移入 `<文档名>.assets/.sodamd-trash/`，不直接删除
- ✅ 分段视图按文档修订号缓存语义分段（`Tab::revision` 失效），文本改写后用新 spans 重排；图片/公式块仅在真实编辑焦点下显示源码，失焦恢复预览
- ✅ PDF 导出/打印（`pdf_export.rs`，printpdf 0.14）：A4，内嵌 Inter / Noto Sans SC / JetBrains Mono / Noto Emoji，
  文本可选中可搜索，表格/代码/图片/页码齐备，原子写盘；“打印”把临时 PDF 交给系统处理器

### 文件操作（sodamd-fs）
- ✅ 编码探测（BOM + chardetng + UTF-8 回退）+ 编码保真写回
- ✅ 原子写（唯一临时名 + rename，失败清理残留）
- ✅ rfd 对话框（打开/保存/另存为/打开文件夹）
- ✅ notify 文件监听（外部变更/原子替换/删除自动重载 + 脏标记保护）

### UI（sodamd-app）
- ✅ 菜单栏（文件/编辑/段落/格式/视图/主题/帮助下拉，快捷键标注）
- ✅ 编辑器右键菜单（剪切/复制/粘贴/全选、插入与格式子菜单、表格增删行列与对齐）、选区上方的浮动格式条
  （粗体/斜体/删除线/行内代码/行内公式/链接）、行首 `/` 斜杠快捷插入块（标题/列表/任务/引用/代码块/公式块/表格/分隔线/图片）
- ✅ 标签页（多文件 + 切换 + 关闭 + 脏标记；关到空显示空状态）；可拖动排序，右键菜单提供关闭其他 / 关闭已保存 / 复制路径
- ✅ 侧栏文件树与大纲（整行可点；打开文件夹、点击打开文件、Open File 按钮）
- ✅ 命令面板（Ctrl+Shift+P，75 条命令）、查找替换（Ctrl+F / Ctrl+H）、跨文件搜索（Ctrl+Shift+F）、快捷键速查表
- ✅ 可点击状态栏（换行符徽章切换 LF/CRLF、缩放徽章恢复 100%）、链接悬停地址提示、光标离开视口时大纲高亮跟随滚动、可滚过文末
- ✅ 设置面板（Ctrl+,：语言/主题、字号、行高、页面宽度、侧边栏、自动保存；持久化到 `%APPDATA%\sodamd\preferences.json`）
- ✅ 全局界面缩放（Ctrl+滚轮 / Ctrl+= / Ctrl+- / Ctrl+0，50%–200%，重启保持）
- ✅ 主题系统（build.rs 解析 `assets/themes/**/*.theme.css` 生成 65 个预设，主题菜单可切换并记忆；手写 Light/Dark 兜底）
- ✅ 无边框窗口：自绘窗口按钮、拖动与缩放、Win11 原生圆角（DWM 属性；阴影由系统绘制）；Windows 上经 Win32 非客户区子类获得原生缩放边框、标题栏（Aero Snap）与 DWM 阴影（`chrome.rs`）；窗口大小与会话恢复
- ✅ 窗口图标 + Windows 可执行文件图标嵌入（winresource）；独立 Markdown 文档图标与安装包可选文件关联
- ✅ 版本历史（每文档保留最近 50 份快照）、外部修改保护、崩溃恢复（未保存缓冲区每 5 秒原子写入 `recovery/` 的单一快照，兼容旧格式；空备份清理目录；快照损坏或不可读时提示并保留原文件）、拖放打开、最近文件、编码与换行符保真、LF/CRLF 切换
- ✅ 中英双语界面（`i18n` 模块；设置面板切换并持久化）、关于对话框
- ✅ 复制 / 剪切 / 粘贴（Ctrl+C / X / V）；剪贴板图片粘贴（Ctrl+V，按键释放时触发）

---

## 五、已知限制

- **GFM HTML 导出**：664/672 = 98.81%（断言下限 664）。剩余 8 例为规范语料中非扩展章节与 GFM 扩展语义的
  口径差异（3 个 Autolinks 示例 #616/#619/#620、5 个 HTML blocks 示例 #140/#141/#142/#145/#147；
  启用扩展时同一管线可匹配 672/672），不是导出缺陷；
  块树往返 672/672 = 100%，两项断言下限均不可降低。
- **数学公式**：内嵌 TeX 子集，完整 LaTeX 宏包/环境不在范围内；嵌套环境、非法定界符与未知环境保留源码显示。
  表格单元格里的展示公式仅支持单行，跨行、图片/多行 TeX 或解析失败保留源码。
- **图片**：不支持 `Shift+Insert` 图片粘贴；撤销插入不会删除已写入 `.assets/` 的副本。
- **素材清理**：只扫描已打开标签、工作区与当前文档所在目录中的 `.md` / `.markdown` / `.txt` 引用，按归一化文件名保守匹配，
  不解析远程资源或复杂嵌入语法；当前文档未保存时不开放入口。未引用图片只移动到 `.sodamd-trash/quarantine-…/`，不会自动删除或清空隔离区。
- **悬挂缩进**：由排版层完成，表格单元格内部的续行缩进仍受独立 widget 限制；极窄窗口（可用宽度 `< 24px`
  或重排后小于该值）与单个字形宽于可用宽度时可能右溢出。
- **IME**：组合输入守卫已有自动化状态机测试（见 `main.rs` 末尾测试，含微软拼音的候选选择与整句提交序列 `ime_ms_pinyin_*`），尚未在真实微软拼音下完成实机回归。
- **Enter 续写**：仅在疑似表格时线性扫描前文，未在列表项内嵌 HTML 块等更罕见组合上建模。
- **大纲**：表格识别是近似模型（表体遇到不含 `|` 的行即结束，与 pulldown-cmark 对无管道表体行的处理不同）；引用块/列表项内的 ATX 标题（`> # 标题`、`- # 标题`）已识别，容器内的 Setext 标题尚未识别。
- **编码保存**：打开时保留原编码；保存前检查当前编码能否表示全部字符，不能表示时原路径保存被拒绝并提示使用“另存为”（标签保持未保存，不会静默写 `&#NNNN;`），另存为会把副本切换为 UTF-8；无 BOM 的 UTF-16 文件按二进制拒绝打开（与原版 Electron 一致）。
- **打印**：Ctrl+P 生成的 PDF 交给系统 shell：注册了 `print` 动词的 PDF 处理器（Acrobat、Foxit 等）直接打印；没有的（Edge、Chrome）回退为用默认阅读器打开。系统 PDF 关联本身损坏时两种动词都会失败并报错。
- **表格边界**：列表项内表格的表头单元格与编辑命令已保留容器前缀（删首列不再吃掉列表标记）；`tables()` 已拒绝标题行与段落后续的无前导管道表头，并校验列表项分隔行缩进；无管道表体行、列表项内 4 列以上缩进等仍按近似模型处理。
- **冲突对话框**：只能在 Reload / Keep mine 之间显式选择（Esc 与标题栏关闭按钮忽略）；自动保存开启时选择 Keep mine 后下一次保存会覆盖外部修改；重新加载失败时保留冲突并先展示错误对话框。
- **分段模式撤销**：分段文档的撤销/重做由 `GridState` 的文档级 delta 栈承载（Ctrl+Z/Y 与菜单共用，跨分段/单元格）；重新加载与恢复版本会清空历史（有意）。页面模式仍使用 egui `TextEdit` undoer。
- **分段视图其它已知项**：此前的性能项（查找高亮每帧 O(匹配数×全文)、非表格文档每帧全量解析图片与逐公式 TeX 排版、分段视图每帧重建 items/重扫 spans）已用按 revision 缓存与线性换算修复；可见单元格的 `cell_text` 仍每帧解析一次单元格内 Markdown spans（未做逐单元格缓存），其余批次 5 交互项已修复。
- **窗口**：Windows 上的原生缩放边框、标题栏（Aero Snap）与 DWM 阴影已由 `chrome.rs` 的 Win32 子类补上（`c744174`），并实测了 `WM_NCHITTEST` 命中结果；拖到屏幕边缘的吸附过程与阴影效果尚未实机点验。非 Windows 平台仍走 egui 自绘的拖动与缩放兜底。
- **性能与虚拟化范围**：视口虚拟化已把含表格 5MB 文档的官方 7 样本启动中位数降到 900.9 ms、settle 工作集降到 107.4 MiB、关闭降到 102 ms（单机 release，非跨机器门槛）；目前只对含表格的非源码文档生效，无表格大文档仍走整篇 `text_view`。启动首帧（5MB 约 0.6 s）是当前剩余主要启动成本；旧的 debug/release 基线仅作历史对照。详见 [视口虚拟化报告](benchmarks/2026-12-24-viewport-virtualization.md)、[P1 复核](benchmarks/2026-12-24-p1-recheck.md)、[debug 基线](benchmarks/2026-12-23-baseline.md) 与 [release 报告](benchmarks/2026-12-23-release-profile.md)。
- **版本历史**：每文档最多保留最近 50 份快照，超出部分会被删除，不能当作无限归档；需要长期保留时应另存或纳入备份。

---

## 六、关键约束

- **不打包 Chromium / Electron**（用户明确要求）：GUI 必须是纯 Rust（egui 0.29 + eframe，`crates/app/src/bin/sodamd/`）
- **不引入 GPL 依赖**（用户拒绝 GPL）：第三方依赖只用 `deny.toml` 允许的宽松许可（MIT、Apache-2.0、BSD、MPL-2.0、BSL-1.0 等）；项目自身许可为 MITNC-1.0（MIT + NO CLAUDE 排除条款）
- **GFM 一致性只升不降**：块树往返锁 672/672（100%）；GFM HTML 导出断言下限 664/672（98.81%）
- **四道门禁必须全绿**：fmt / clippy -D warnings / test / build

---

## 七、原版参考（别删）

> 原版 TypeScript 项目 2026-12-19 起收进 `SodaMD\acrhive\`，2026-12-20 再归档到仓库外的
> `D:\code\VibeCoding_Self\tmp\acrhive\`（不会删除，构建与测试都不依赖它）。
> 主题 CSS 与 GFM 语料已复制进本工程，构建不再依赖原版目录。

| 路径 | 用途 |
|---|---|
| `assets/themes/**/*.theme.css` | 65 个主题 CSS（32 个编辑器主题 + 31 个 Prism 语法主题 + 2 个导出样式；build.rs 解析生成 65 个预设；已从原版复制进来） |
| `crates/markdown/tests/fixtures/gfm-spec-0.29-gfm.json` | GFM 一致性语料（已从原版复制进来） |
| `D:\code\VibeCoding_Self\tmp\acrhive\packages\muya\test\spec\expected-failures.json` | 原版 muya 的回归锁清单 |
| `D:\code\VibeCoding_Self\tmp\acrhive\packages\desktop\static\` | 图标、locale、preference.json |
| `D:\code\VibeCoding_Self\tmp\acrhive\packages\muya\src\` | 原版 muya 引擎源码（行为参照） |

---

## 八、下一步建议

按优先级：

1. **继续提高 GFM HTML 一致性**：当前 664/672，剩余 8 例是规范语料中非扩展章节与 GFM 扩展语义的口径差异
   （3 个 Autolinks 示例 #616/#619/#620、5 个 HTML blocks 示例 #140/#141/#142/#145/#147；启用扩展时同一管线
   可匹配 672/672），不是导出缺陷。`cargo test -p sodamd-markdown --test conformance -- --nocapture` 会打印
   差异项；如要继续提升应先核对语料口径，断言下限不可降低。
2. **数学子集**：完整 LaTeX 宏包/环境不在内嵌 TeX 子集范围内；表格单元格的展示公式目前仅支持单行，
   更大的公式尺寸或跨行排版可复用 `editor/math.rs` 的布局结果继续扩展。修改时保持「解析不了就保留
   源码可见」的约定，并保留递归/宏/行距预算测试。
3. **编辑体验**：真实微软拼音下的组合/候选/提交建议做一次实机回归；表格单元格内部的悬挂缩进仍
   属于独立 widget 的排版限制；悬挂缩进的极窄窗口（可用宽度接近 24px）与单个超宽字形仍是边界。

**Windows 安装包**（`packaging/windows/SodaMD.iss` 是 Inno Setup 脚本）

- 应用名 `SodaMD`，图标 `assets/icons/icon.ico`，版本由 `/DAppVersion=x.y.z` 传入
- 输出 `dist/SodaMD-<version>-setup.exe`；`DefaultDirName={autopf}\SodaMD`，脚本未设 `PrivilegesRequired=lowest`，
  按 Inno Setup 默认需管理员权限，实际通常安装到 `Program Files\SodaMD`（不是 `%LOCALAPPDATA%\Programs\SodaMD`）
- `[Tasks]` 提供 `desktopicon`（桌面快捷方式）与 `markdownassociation`（`.md` / `.markdown` 文件关联），两项默认都不勾选
- `[Files]` 只向 `{app}` 复制 `target/release/sodamd.exe`（重命名为 `SodaMD.exe`）、`assets/icons/document.ico` 与
  `LICENSE`（不是整个 `assets/icons` 目录）
- 勾选文件关联时写注册表：`HKCU\Software\Classes\SodaMD.Markdown`（默认值、`DefaultIcon`、`shell\open\command`），
  在 `.md` / `.markdown` 的 `OpenWithProgids` 下登记 `SodaMD.Markdown`，并把这两个扩展名的默认值设为
  `SodaMD.Markdown`；Windows 的每用户 `UserChoice` 优先于这些键，用户仍可在“设置 > 应用”中切换默认程序
- `.github/workflows/release.yml`：推 `v*` 标签发布，或手动触发只上传 artifact；版本号必须是纯 `x.y.z`，
  tag 必须等于 workspace 版本且提交位于 `origin/main` 历史；先复用完整 CI，再编译 release 的
  `sodamd.exe` 并用 Inno Setup 打包，生成 `dist/SHA256SUMS.txt` 与安装包一起发布

---

## 九、技术备忘

- **`winresource` 的路径**要用 `canonicalize()` 且从 `CARGO_MANIFEST_DIR` 上跳两级到仓库根
- **build.rs 的 `env!("CARGO_MANIFEST_DIR")`** 在 `crates/theme/` 下，指向仓库根要上跳两级（`../../assets/themes`）
- **`encoding_rs` 锁在 `=0.8.35`**：0.8.40+ 的构建脚本依赖 `rustversion`，其
  `build_script_build.exe` 在 Windows 上会被卡巴斯基误报为 `HEUR:Trojan.Win32.Sdum.gen` 并阻止执行；
  升级前先用 `cargo tree -i rustversion` 确认 Windows 构建图里已没有它
