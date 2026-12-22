# ColaMD

[![CI](https://github.com/TheQYQ/ColaMD/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/TheQYQ/ColaMD/actions/workflows/ci.yml)
[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)

**简体中文（默认）** | [English](#colamd-english)

ColaMD 是一款 Typora 风格的桌面所见即所得 Markdown 编辑器，完全使用 Rust 编写。
界面基于 [egui](https://github.com/emilk/egui) 0.29 + eframe（`crates/app/src/bin/colamd/`），
不包含 Chromium 或 Electron，也不引入 GPL 依赖。

## 功能特性

- **所见即所得 Markdown 编辑**：隐藏行内标记、语法着色代码块、表格网格编辑、
  可点击的任务列表复选框、图片预览，以及支持行内与展示公式的 TeX 子集排版
  （包含矩阵、`cases`、`aligned` 等环境）。
- **专注写作**：源码模式、专注模式、打字机模式与只读模式；撤销/重做、查找替换，
  以及列表、任务和引用的 Enter 续写与悬挂缩进。
- **工作区与导航**：多标签页、多窗口、文件树、文档大纲、命令面板（72 条命令）、
  跨文件搜索、版本历史、最近文件与拖放打开。
- **导出与打印**：GFM HTML 导出；A4 PDF 导出（内嵌 Inter、Noto Sans SC、
  JetBrains Mono 与 Noto Emoji，文本可选中、可搜索）；在 Windows 上还可交给系统打印。
- **可靠的本地编辑**：BOM / chardetng / UTF-8 编码探测与编码保真写回、LF/CRLF 切换、
  原子写、文件监听与外部修改检测、未保存更改提示、可选自动保存与崩溃恢复。
- **外观与语言**：65 个自动生成的 CSS 配色预设，另有 Light / Dark 基础外观；
  支持 Ctrl+滚轮或快捷键缩放整个界面（50%–200%），界面支持中文/英文切换并记住选择。
  全部字体随应用内嵌（OFL）。
- **Windows 安装包**：使用 Inno Setup 打包，可创建桌面快捷方式，并可选注册
  `.md` / `.markdown` 文件关联。

## 环境要求

- Rust stable（2024 edition，最低 Rust 1.98）
- 运行 GUI 需要桌面会话；Windows 是主要开发平台，CI 同时在 Ubuntu 与 Windows 上构建和测试

## 构建与运行

```sh
cargo build --workspace
cargo run --bin colamd                # 启动空编辑器
cargo run --bin colamd -- README.md    # 启动时打开文件
cargo run --bin colamd -- docs/        # 启动时打开文件夹作为工作区
```

## Windows 安装包

应用通过 [Inno Setup](https://jrsoftware.org/isinfo.php)（`packaging/windows/ColaMD.iss`）打包。
`.github/workflows/release.yml` 在完整 CI 通过后构建 `target/release/colamd.exe`，
生成 `ColaMD-<version>-setup.exe` 与 `SHA256SUMS.txt`：

- 推送 `v*` 标签会发布 GitHub Release，并附上安装包与校验和；标签版本必须等于
  workspace 版本，且对应提交位于 `origin/main` 历史中。
- 手动触发 workflow 只上传名为 `ColaMD-windows-installer` 的构建产物，不创建 Release。

安装脚本默认安装到 `{autopf}\ColaMD`（Inno Setup 的标准管理员安装），
桌面快捷方式与 Markdown 文件关联均为可选项；文件关联写入当前用户注册表（`HKCU`）。
安装包面向 x64 兼容架构的 Windows，安装向导为英文。

## 质量门禁

每次改动都必须在本地与 CI（`.github/workflows/ci.yml`）通过同样的四道门禁：

| 门禁 | 命令 |
|---|---|
| 格式 | `cargo fmt --all -- --check` |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| 测试 | `cargo test --workspace` |
| 构建 | `cargo build --workspace` |

CI 还会运行 `--locked` 的 release 模式测试、以警告为错误的 rustdoc（`-D warnings`）、
MSRV 1.98 检查、未使用依赖检查（cargo-machete）、workflow 自检（actionlint）、
行覆盖率（≥ 75%）、`cargo audit` / `cargo deny` 依赖审计与许可检查，以及
Windows 安装包试构建。聚合检查 `CI gate` 是 `main` 的必需状态检查，并要求分支保持最新；
发布只会在同一套 CI 通过后执行。Dependabot 每周提依赖更新 PR，
`.github/workflows/audit.yml` 每日运行 RustSec 审计。

GFM 一致性由测试锁定：块树往返 672/672（100%），GFM HTML 导出通过 664/672（98.81%），
HTML 导出的断言下限为 664；两项都只升不降。

## 工作区

仓库根目录是单一的 Cargo workspace，`crates/` 下有六个 crate：

| Crate | 职责 |
|---|---|
| `colamd-app` | 应用壳与 egui 编辑器：窗口、菜单、标签页、侧边栏、快捷键、主题接入、中英界面与 PDF 导出 |
| `colamd-document` | 块树模型、撤销/重做、大纲、版本历史 |
| `colamd-markdown` | pulldown-cmark 解析/序列化、HTML 导出、GFM 一致性测试 |
| `colamd-fs` | 编码探测、原子写、文件监听与目录操作 |
| `colamd-theme` | 设计 token `Tokens` 与 build.rs 自动生成的主题预设 |
| `colamd-config` | 设置持久化 |

依赖保持单向：`app` → 其余全部；`markdown` → `document`；
`fs` / `config` 尽量只依赖 std 与 serde。

## 项目布局

```text
.
├── assets/        # 内嵌字体（OFL 许可证与校验和）、图标、65 个主题样式
├── crates/        # Cargo workspace 的六个成员
├── docs/          # 交接文档、文档索引、设计/实施计划与示例
├── packaging/     # Windows 安装包的 Inno Setup 脚本
├── .github/       # CI、发布与审计工作流，Dependabot、issue/PR 模板
├── AGENTS.md      # 面向贡献者与编码代理的工作规范
├── CONTRIBUTING.md / SECURITY.md / CODE_OF_CONDUCT.md
├── CHANGELOG.md   # 变更记录
├── deny.toml / .cargo/ # 依赖审计与许可证策略
└── Cargo.toml     # workspace 定义
```

## 文档

- [docs/README.md](docs/README.md) — 文档总索引
- [docs/HANDOFF.md](docs/HANDOFF.md) — 项目状态、近期变更、已知限制与技术备忘
- [docs/HANDOFF_PROMPT.md](docs/HANDOFF_PROMPT.md) — 交接给新代理的提示词
- [CI/CD 强化设计](docs/plans/2026-12-22-cicd-pipeline-design.md) / [实施计划](docs/plans/2026-12-22-cicd-pipeline.md) — 已完成的流水线设计与实施记录
- [AGENTS.md](AGENTS.md) — 仓库约定，人类与 AI 代理均适用
- [CONTRIBUTING.md](CONTRIBUTING.md) — 开发环境与 Pull Request 流程
- [SECURITY.md](SECURITY.md) / [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) — 安全报告与行为准则
- [CHANGELOG.md](CHANGELOG.md) — 版本变更记录
- [assets/fonts/README.md](assets/fonts/README.md) — 内嵌字体来源、许可与 SHA-256 校验和

## 许可

ColaMD 自身的代码与原创项目资产采用 MITNC-1.0（`LicenseRef-MITNC-1.0`），
详见 [LICENSE](LICENSE)。由于第二部分定义了排除对象，该许可并非 OSI 认可的开源许可；
既往版本已经授予的 MIT 条款继续有效。以 [LICENSE](LICENSE) 原文为准。
第三方依赖保留各自原许可；内嵌字体采用 SIL Open Font License 1.1，
见 [assets/fonts/](assets/fonts/)。

---

# ColaMD (English)

[简体中文（默认）](#colamd) | **English**

ColaMD is a Typora-style, what-you-see-is-what-you-get Markdown editor for the
desktop, written entirely in Rust. The GUI is built with
[egui](https://github.com/emilk/egui) 0.29 + eframe
(`crates/app/src/bin/colamd/`). It ships no Chromium or Electron and pulls in
no GPL dependencies.

## Features

- **WYSIWYG Markdown editing**: hidden inline markers, syntax-colored code
  blocks, grid-based table editing, clickable task-list checkboxes, inline
  image previews, and typeset math for inline and display formulas with a TeX
  subset (including matrices, `cases`, `aligned`, and similar environments).
- **Focused writing**: source, focus, typewriter, and read-only modes; undo and
  redo, find and replace, and Enter continuation with hanging indents for
  lists, tasks, and blockquotes.
- **Workspaces and navigation**: multiple tabs and windows, a file tree, a
  document outline, command palette (72 commands), folder search, version
  history, recent files, and drag-and-drop opening.
- **Export and printing**: GFM HTML export; A4 PDF export with embedded Inter,
  Noto Sans SC, JetBrains Mono, and Noto Emoji (selectable, searchable text);
  on Windows, it can also print through the system PDF handler.
- **Dependable local editing**: BOM / chardetng / UTF-8 encoding detection with
  encoding-preserving writes, LF/CRLF switching, atomic saves, file watching
  with external-change detection, unsaved-changes prompts, optional autosave,
  and crash recovery.
- **Themes and language**: 65 generated CSS color presets plus Light and Dark
  base appearances; zoom the whole interface to 50%–200% with Ctrl+wheel or
  keyboard shortcuts, and switch the UI between English and Chinese with the
  choice remembered. Every font is embedded with the app (OFL).
- **Windows installer**: packaged with Inno Setup, with an optional desktop
  shortcut and optional `.md` / `.markdown` file associations.

## Requirements

- Rust stable (2024 edition, requires Rust 1.98 or newer)
- A desktop session for running the GUI; Windows is the primary development
  platform, and CI builds and tests on both Ubuntu and Windows

## Build and run

```sh
cargo build --workspace
cargo run --bin colamd                # empty editor
cargo run --bin colamd -- README.md    # open a file at startup
cargo run --bin colamd -- docs/        # open a folder as the workspace
```

## Windows installer

The app is packaged with [Inno Setup](https://jrsoftware.org/isinfo.php)
(`packaging/windows/ColaMD.iss`). After the full CI passes,
`.github/workflows/release.yml` builds `target/release/colamd.exe` and produces
`ColaMD-<version>-setup.exe` together with `SHA256SUMS.txt`:

- Pushing a `v*` tag publishes a GitHub Release with the installer and its
  checksum. The tag version must equal the workspace version, and its commit
  must be in `origin/main` history.
- Manually running the workflow only uploads the build artifacts under the
  name `ColaMD-windows-installer`; it does not create a Release.

The installer script defaults to `{autopf}\ColaMD` (Inno Setup's standard
administrator installation). The desktop shortcut and Markdown file
associations are opt-in; associations are written to the current user's
registry (`HKCU`). The installer targets x64-compatible Windows and uses an
English-only wizard.

## Quality gates

Every change must pass the same four gates locally and in CI
(`.github/workflows/ci.yml`):

| Gate | Command |
|---|---|
| Format | `cargo fmt --all -- --check` |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| Test | `cargo test --workspace` |
| Build | `cargo build --workspace` |

CI additionally runs `--locked` release-mode tests, rustdoc with warnings
denied (`-D warnings`), the MSRV 1.98 check, unused-dependency checking with
cargo-machete, workflow linting with actionlint, line coverage (≥ 75%),
`cargo audit` / `cargo deny` dependency and license checks, and a Windows
installer dry run. The aggregate `CI gate` check is required on `main` and
requires the branch to be up to date; releases only publish after the same CI
passes. Dependabot opens weekly dependency-update pull requests, and
`.github/workflows/audit.yml` runs a RustSec audit every day.

GFM conformance is locked down by tests: block-tree round-trip is 672/672
(100%), and GFM HTML export passes 664/672 (98.81%) with an assertion floor
of 664. Neither baseline may decrease.

## Workspace

The repository root is a single Cargo workspace with six crates under
`crates/`:

| Crate | Role |
|---|---|
| `colamd-app` | Application shell and egui editor: windows, menus, tabs, sidebar, shortcuts, theme wiring, Chinese/English UI, PDF export |
| `colamd-document` | Block-tree model, undo/redo, outline, version history |
| `colamd-markdown` | pulldown-cmark parsing/serialization, HTML export, GFM conformance |
| `colamd-fs` | Encoding detection, atomic writes, file watching, directory operations |
| `colamd-theme` | Design-token `Tokens` and build.rs-generated theme presets |
| `colamd-config` | Settings persistence |

Dependencies flow one way: `app` → everything; `markdown` → `document`;
`fs` and `config` stay as close as possible to `std` and `serde`.

## Project layout

```text
.
├── assets/        # embedded fonts (OFL licenses + checksums), icons, 65 themes
├── crates/        # the six Cargo workspace members
├── docs/          # handoff notes, docs index, design/implementation plans, samples
├── packaging/     # Inno Setup script for the Windows installer
├── .github/       # CI, release and audit workflows, Dependabot, issue/PR templates
├── AGENTS.md      # working instructions for contributors and coding agents
├── CONTRIBUTING.md / SECURITY.md / CODE_OF_CONDUCT.md
├── CHANGELOG.md   # release history
├── deny.toml / .cargo/ # dependency audit and license policy
└── Cargo.toml     # workspace definition
```

## Documentation

- [docs/README.md](docs/README.md) — documentation index
- [docs/HANDOFF.md](docs/HANDOFF.md) — project status, recent changes, known limitations, technical notes
- [docs/HANDOFF_PROMPT.md](docs/HANDOFF_PROMPT.md) — handoff prompt for a new agent
- [CI/CD strengthening design](docs/plans/2026-12-22-cicd-pipeline-design.md) / [implementation plan](docs/plans/2026-12-22-cicd-pipeline.md) — completed pipeline design and implementation record
- [AGENTS.md](AGENTS.md) — repository conventions for humans and AI agents
- [CONTRIBUTING.md](CONTRIBUTING.md) — development setup and pull-request process
- [SECURITY.md](SECURITY.md) / [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) — security reporting and code of conduct
- [CHANGELOG.md](CHANGELOG.md) — notable changes
- [assets/fonts/README.md](assets/fonts/README.md) — embedded-font sources, licenses, and SHA-256 checksums

## License

ColaMD's own code and original project assets are licensed under MITNC-1.0
(`LicenseRef-MITNC-1.0`) — see [LICENSE](LICENSE). This is not an OSI
open-source license because it excludes the parties defined in Section 2.
MIT terms already granted for earlier releases remain in effect. The
[LICENSE](LICENSE) text is authoritative. Third-party dependencies remain under
their original licenses, and the bundled fonts are licensed under the SIL Open
Font License 1.1; see [assets/fonts/](assets/fonts/).
