<p align="center">
  <img src="docs/assets/logo-small.png" alt="ColaMD" width="96" height="96">
</p>

<h1 align="center">ColaMD</h1>

<p align="center">
  <sub><a href="README.en.md">English</a> · <strong>简体中文</strong></sub>
</p>

<p align="center">
  <b>所见即所得的 Markdown 编辑器</b><br>
  <sub>输入即排版，不见标记 · Windows / macOS / Linux · 引擎自研，仓库内闭环</sub>
</p>

<p align="center">
  <a href="https://github.com/TheQYQ/ColaMD/releases/latest"><img src="https://img.shields.io/github/v/release/TheQYQ/ColaMD?label=release" alt="release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/TheQYQ/ColaMD" alt="license"></a>
  <a href="https://github.com/TheQYQ/ColaMD/actions"><img src="https://img.shields.io/github/actions/workflow/status/TheQYQ/ColaMD/lint.yml?branch=develop&label=CI" alt="ci"></a>
  <img src="https://img.shields.io/badge/Electron-42-47848F" alt="electron">
</p>

<br>

ColaMD 是一个把 Markdown **当成排版结果**来编辑的桌面编辑器：屏幕上没有 `##`、`**` 这类标记的光标只有文字本身。用户在 Typora 那一类工具里养成的习惯——写完即所得、所见即所得——是它的默认状态，而不是需要切换的模式。

它与同类工具的差别在于**引擎自研**：解析、排版、内联渲染、撤销栈、视口虚拟化全部在同一个仓库里实现，而不是套一层现成的富文本编辑器再翻译成 Markdown。这带来两个直接结果：往返一致性能被逐条测量并公开（CommonMark **88.0%** / GFM **86.6%**），以及大文档的交互成本是被自己控制、可以压到实测数字的。

<br>

## 它是怎么搭起来的

```
        ┌──────────────────────────── Electron ────────────────────────────┐
        │                                                                    │
        │   主进程 (Node)                preload                渲染进程       │
        │  ┌───────────────────┐      ┌──────────┐      ┌─────────────────┐  │
        │  │ 文件 / 窗口 / 菜单 │      │ 11 个    │      │  Vue 3 + Pinia  │  │
        │  │ 偏好 / 搜索 / 更新 │◀────▶│ 受限 API │◀────▶│  界面与状态     │  │
        │  │ 路径安全域        │  IPC  │ 桥接     │  IPC │                 │  │
        │  └───────────────────┘      └──────────┘      └────────┬────────┘  │
        │                                                             │           │
        │                        ┌────────────────────────────────▼──────┐    │
        │                        │  @muyajs/core（本仓库自带）               │    │
        │                        │  Markdown 解析 · 内联渲染 · 撤销栈       │    │
        │                        │  文档块树 · 视口虚拟化                  │    │
        │                        └───────────────────────────────────────┘    │
        └────────────────────────────────────────────────────────────────────┘
```

三条边界决定了它的形态：

- **系统能力全部留在主进程**。文件读写、原子保存、菜单、窗口、搜索子进程、自动更新、路径安全域都在 Node 侧；渲染进程拿不到 Node。
- **渲染进程是沙箱**。`contextIsolation` + `sandbox` + `nodeIntegration: false` 三件套齐备，跨进程只能走类型化 IPC 契约（`packages/desktop/src/shared/types/ipc.ts` 是唯一事实来源）。
- **引擎与界面同仓**。`packages/muya` 既是 `@muyajs/core` 这个 npm 包，也是桌面端直接依赖的工作区包。

<br>

## 实测性能

下面这些数字不是宣传语，是仓库自带基准在 **1MB 文档**上的实测值（Windows 11 / Electron 42）：

| 场景         |             数字 | 怎么测的                              |
| ------------ | ---------------: | ------------------------------------- |
| 持续输入     | **约 15ms / 键** | WYSIWYG 模式连打 5 批 × 40 键，取中位 |
| 打开大文档   |         **2.3s** | 启动 → 正文可见                       |
| 滚动         |       **94 fps** | 连续 30 帧的 rAF 间隔                 |
| 保存         |        **141ms** | 菜单 IPC → 标签页变干净               |
| 版本历史写入 |         **27ms** | 第 50 次保存（快照存满上限）          |
| 内存         |        **713MB** | 打开 1MB 文档后全部进程合计           |

输入那一行的中位数里混着"第一批要付首帧物化代价"的扰动：去掉它之后稳态约 **10ms/键**。

同一份基准在优化前是：输入 **43ms/键**、滚动 **73fps**、版本历史写入 **424ms**。带来变化的改动有两个——把链表的兄弟下标从每次全表扫描改成节点缓存（引擎 `edit+flush` 1.7ms → 0.1ms），以及让视口虚拟化从"第一次滚动"提前到"第一帧"（1MB 文档的活 DOM 节点 73,519 → 7,901）。后者是主因：主进程每键的原生 CPU 从 19.5ms 降到 6.25ms。

> 结论、方法与全部原始数据见 [`packages/muya/docs/perf-baseline.md`](packages/muya/docs/perf-baseline.md)；为什么**没有**把引擎换成 Rust，见 [`docs/PERF_PROFILE_RUST_REWRITE.md`](docs/PERF_PROFILE_RUST_REWRITE.md)。

<br>

## 写作

- **所见即所得**：光标停在文字上，标记隐形；块级与行内样式随打随排。
- **扩展语法**：KaTeX 数学公式、Mermaid / Flowchart / Vega / PlantUML 图表、YAML front matter、emoji。
- **三种模式**：源码模式、打字机模式（`Ctrl+Shift+G`）、专注模式（`Ctrl+Shift+J`）。
- **无障碍按需开启**：默认不构建无障碍树，只有检测到屏幕阅读器或在设置里显式打开时才建立。开着它，浏览器进程的 AX 更新会跟着文档规模一起涨。

## 找东西与改东西

- **侧栏三面板**：文件树、文档大纲、版本历史（每份文档最多 50 个快照，可预览与回滚）。
- **命令面板** `Ctrl+Shift+P`、**快速打开** `Ctrl+P`。
- **键盘优先**：段落与行内样式有专门快捷键，鼠标只是可选。

## 导出

菜单里有 8 个导出入口，覆盖 10 种输出格式：

| 格式                      | 依赖                                     |
| ------------------------- | ---------------------------------------- |
| HTML（带样式的 HTML）     | —                                        |
| PDF                       | —                                        |
| Word (`.docx`)            | —（内置转换，不依赖 Word）               |
| 长图 PNG / JPEG           | —                                        |
| EPUB / LaTeX / RTF / OPML | 需本机安装 [Pandoc](https://pandoc.org/) |

## 外观

- **33 套主题**（32 份主题 CSS 加上内建的 `light`），支持导入自定义主题；另有"跟随系统深浅色"的独立开关。
- **11 种界面语言**：简中、繁中、英、德、西、法、日、韩、荷、葡、土。

<br>

## 下载

所有安装包在 [release 页面](https://github.com/TheQYQ/ColaMD/releases/latest)。

| 平台    | 产物                                          | 说明                                 |
| ------- | --------------------------------------------- | ------------------------------------ |
| Windows | `colamd-win-(x64\|arm64)-<version>-setup.exe` | NSIS 安装包；同版本另有 `.zip`       |
| macOS   | `colamd-mac-(arm64\|x64)-<version>.dmg`       | 按架构选；未提供 Universal 包        |
| Linux   | `colamd-linux-<version>.<ext>`                | AppImage / deb / rpm / snap / tar.gz |

<br>

## 自己构建

```bash
git clone git@github.com:TheQYQ/ColaMD.git
cd ColaMD
pnpm install     # 下载 Electron、打补丁、rebuild 原生模块（Windows 需 VS Build Tools）、压缩 locale
pnpm dev         # 开发模式
```

仓库是 pnpm workspace，主线两个包，引擎另带两个：

| 包                       | 内容                                                 |
| ------------------------ | ---------------------------------------------------- |
| `packages/desktop`       | Electron 应用（主进程 / preload / 渲染端）与全部测试 |
| `packages/muya`          | 编辑引擎 `@muyajs/core`，自带工具链                  |
| `packages/muya/e2e`      | 引擎的 Playwright 真浏览器套件                       |
| `packages/muya/examples` | 引擎的 Vite 示例应用                                 |

常用命令：

```bash
pnpm check              # lint + typecheck
pnpm test:unit          # 单元测试
pnpm test:e2e           # 端到端（真窗口）
pnpm build              # 构建校验
pnpm build:win          # 打包 Windows
pnpm -C packages/muya test:spec   # 引擎的 CommonMark / GFM 一致性套件
pnpm --filter muya-e2e e2e:chromium  # 引擎的浏览器套件
```

提交门禁的当前基线：`pnpm lint` 86 warnings / 0 errors，单元测试 150 文件 / 1426 通过（1 跳过），端到端 312 通过 / 12 跳过 / 0 失败，引擎单测 225 文件 / 1516 通过，引擎一致性 5 文件 / 1359 通过。

<br>

## 读代码从这里开始

| 文档                                                      | 内容                                         |
| --------------------------------------------------------- | -------------------------------------------- |
| [代码库速览](docs/CODEBASE_ORIENTATION.md)                | 架构、核心流程、接口面、数据模型、配置与部署 |
| [项目指南](docs/PROJECT_GUIDE.md)                         | 模块地图、功能→代码定位表、实测基线          |
| [AGENTS.md](AGENTS.md)                                    | 环境坑、门禁基线、代码约定、协作流程         |
| [引擎指南](packages/muya/ENGINE_GUIDE.md)                 | 块树、状态机、插件机制、排版契约             |
| [性能基线](packages/muya/docs/perf-baseline.md)           | 每一轮优化的前后数据与方法                   |
| [性能剖析与 Rust 评估](docs/PERF_PROFILE_RUST_REWRITE.md) | 主进程每键成本的归因与 12 个 Rust 候选的打分 |
| [贡献指南](.github/CONTRIBUTING.md)                       | 分支、提交、评审约定                         |

<br>

## 致谢与许可

本项目源自 [MarkText](https://github.com/marktext/marktext) 的 fork，其版权声明按 MIT 许可要求保留在 [LICENSE](LICENSE) 中。

**MIT** · Copyright (c) 2019-present The ColaMD Authors
