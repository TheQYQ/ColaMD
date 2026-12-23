# ColaMD 性能基线脚本（`scripts/bench`）

本目录只包含本地性能基线工具，不参与产品构建，也不被任何 crate 依赖。脚本不会调用 `cargo build`、不会修改产品源码或用户配置目录；默认把语料和测量输出写到 `%TEMP%\colamd-bench\`，不会在仓库留下大文件。仓库内只提交脚本、方法文档和体积很小的 CSV/JSON 证据。

## 文件

| 文件 | 作用 |
|---|---|
| [New-BenchCorpus.ps1](New-BenchCorpus.ps1) | 确定性生成 100KB/1MB/2.5MB/5MB Markdown 文件和 1000 文件目录，写 `manifest.csv`（大小 + SHA-256）。 |
| [Measure-ColamdStartup.ps1](Measure-ColamdStartup.ps1) | 在 Windows 上实测新进程到首个可见 ColaMD 主窗口的耗时与工作集内存；只关闭/清理自己启动的子进程。 |
| [Summarize-Bench.py](Summarize-Bench.py) | 只用标准库读取原始 CSV，输出各场景中位数/最小/最大和机器可读 JSON。 |

首次基线报告见 [../../docs/benchmarks/2026-12-23-baseline.md](../../docs/benchmarks/2026-12-23-baseline.md)，原始数据在 [../../docs/benchmarks/data/2026-12-23-startup-samples.csv](../../docs/benchmarks/data/2026-12-23-startup-samples.csv)。

## 环境与安全边界

- 实测环境：Windows 11 专业版（10.0.26300）、Windows PowerShell 5.1.26100.10068、Python 3.9.25（仅摘要脚本使用标准库）。
- 测量需要一个可交互桌面会话：窗口必须真实可见，且启动过程会短暂抢占前台。不要同时进行 GUI 自动化、重编译或其他重负载任务，否则读数会受干扰。
- 被测二进制必须先由其他人/流程独立构建好。先复制到临时目录并记录大小、SHA-256、构建 profile 与源码版本，再开始测量；之后重建 `target/` 不会影响副本。
- 脚本检测到其他 `colamd` 进程时只打印警告，**不会关闭或杀死任何非本脚本启动的进程**。为获得较干净的环境，运行前请自行关闭无关的 ColaMD/GUI 任务。
- 每次子进程使用独立的临时 `COLAMD_CONFIG_DIR`，不读写用户的 `%APPDATA%\colamd-rs`，也不恢复上次会话，因此不会混入历史标签页状态。临时配置目录在每次运行结束后删除。
- `New-BenchCorpus.ps1` 含中文字面量，文件为 **UTF-8 with BOM**；这是 Windows PowerShell 5.1 正确解析它的必要条件。编辑/格式化后若丢失 BOM，请恢复（文件头字节 `EF BB BF`）再运行。

## 复现步骤

以下在仓库根目录执行；`New-BenchCorpus.ps1` 拒绝把输出目录设为仓库内或盘符根目录。

```powershell
$root = Join-Path $env:TEMP 'colamd-bench-20261223'
New-Item -ItemType Directory -Force (Join-Path $root 'bin') | Out-Null

# 1. 复制已构建的 debug 二进制并录制指纹（不运行 cargo）
Copy-Item -LiteralPath 'D:\code\VibeCoding_Self\ColaMD\target\debug\colamd.exe' -Destination (Join-Path $root 'bin\colamd.exe')
Get-Item (Join-Path $root 'bin\colamd.exe') | Select-Object FullName, Length, LastWriteTimeUtc
Get-FileHash (Join-Path $root 'bin\colamd.exe') -Algorithm SHA256

# 2. 生成语料到临时目录
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/bench/New-BenchCorpus.ps1 -OutputDir "$root\corpus"

# 3. 测量（7 个有效样本/场景，1 次预热丢弃，窗口出现后等 1000 ms 再采样内存）
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/bench/Measure-ColamdStartup.ps1 `
  -ExePath "$root\bin\colamd.exe" -CorpusDir "$root\corpus" -ResultsDir "$root\results" `
  -Samples 7 -Warmup 1 -SettleMs 1000 -TimeoutMs 30000 -CloseTimeoutMs 20000 `
  -ExpectedSha256 '6960000a7cd9a9eb6b95c405e88c07fa76e578bb6834c6338279350c177153ed'

# 4. 汇总（写 JSON/Markdown 可选；同时向标准输出打印 Markdown 表）
python scripts/bench/Summarize-Bench.py "$root\results\startup-samples.csv" `
  --json "$root\results\summary.json" --markdown "$root\results\summary.md"
```

以上完整命令是本次基线所用的等价流程；本次实际运行把 `-ExePath`/`-CorpusDir`/`-ResultsDir` 指向 `%TEMP%\colamd-bench-20261223` 下对应的 `bin`/`corpus`/`results`。`-ExpectedSha256` 可选，但比较基线时建议传入，以免误测了被覆盖的二进制。

### 生成器参数

| 参数 | 默认值 | 说明 |
|---|---|---|
| `-OutputDir` | `%TEMP%\colamd-bench\corpus` | 输出根目录；不能是仓库内路径或盘符根。 |
| `-Seed` | `20261223` | 决定章节数值/文本变体；同一 seed 输出逐字节确定。 |
| `-WorkspaceFiles` | `1000` | `workspace-1000/note-*.md` 的数量；测量脚本要求恰为 1000 个。 |

生成器写出 `files/bench-100kb.md`、`files/bench-1mb.md`、`files/bench-2.5mb.md`、`files/bench-5mb.md`、`workspace-1000/note-0001.md`…`note-1000.md` 与 `manifest.csv`（1004 行数据，不包含 manifest 自身）。它按固定模板生成中英文标题、段落、列表、任务列表、每 4 节一个 GFM 表格、围栏 `rust`/`json` 代码块、公式、引用和链接，最后用 ASCII 附录补齐，并在写盘后重新读取校验字节数。固定 seed 下重复生成应得到相同 SHA-256；修改模板或 seed 会改变基线语料，不能与本次数字直接比较。更换 `-WorkspaceFiles` 或 seed 时建议使用新的输出目录，避免旧编号文件残留。

### 测量脚本参数与输出

| 参数 | 默认值 | 说明 |
|---|---|---|
| `-ExePath`（必填） | — | 被测 `colamd.exe`；不会被修改。 |
| `-CorpusDir` | `%TEMP%\colamd-bench\corpus` | 由生成器产生的语料目录；脚本先校验四个文件的大小和 1000 个 note 文件数量。 |
| `-ResultsDir` | `%TEMP%\colamd-bench\results` | 输出 `startup-samples.csv` 的目录。 |
| `-Samples` | `7` | 每个场景保留的有效样本数。 |
| `-Warmup` | `1` | 每个场景开始时丢弃的预热进程数（不写入 CSV）。 |
| `-TimeoutMs` | `30000` | 等待主窗口可见的超时。超时的样本会标记 `startup_ok=false`。 |
| `-SettleMs` | `1000` | 主窗口出现后等待多久再取“稳定”内存和最终窗口标题。 |
| `-CloseTimeoutMs` | `20000` | 发送 `WM_CLOSE` 后等待自行退出的上限；超时才强制结束**本脚本创建的子进程**。 |
| `-ExpectedSha256` | 空 | 可选二进制 SHA-256 固定值；不匹配立即失败且不启动程序。 |

退出码：`0` 表示所有被测样本有效且脚本正常结束。有效样本必须 `startup_ok=true`、`error` 为空、`exit_code=0`，且关闭方式不是 `force-killed*`（正常路径应为 `WM_CLOSE`）；`2` 表示至少一个被测样本无效（CSV 仍会写出）；其他非零表示前置检查/脚本异常。汇总脚本 `Summarize-Bench.py` 使用同一有效口径，遇到无效样本返回 `2` 并把原因写入 `failures`。CSV 位于 `%ResultsDir%\startup-samples.csv`，每行是一个被测样本，列含义：

- `run_id`、`timestamp`、`phase`（`measured`）、`scenario`、`sample`、`arguments`；
- `startup_ms`：从调用 `Process.Start` 前到首次观察到属于该子进程 PID、可见且标题含 `ColaMD` 的顶层窗口；`startup_ok` 只表示启动阶段是否有效，完整样本有效性还需结合 `close_mode`、`exit_code`、`error`；
- `window_title`（首次可见瞬间捕获）与 `window_title_settled`（settle 后）；文件场景 settle 后应出现 `<文件名> - ColaMD`，这是输入参数确实被打开的证据；
- `ready_ws_bytes`、`ready_peak_ws_bytes`、`ready_pagefile_bytes`：窗口首次可见后立即读取的 Working Set、生命周期峰值 Working Set、Pagefile 用量（字节）；
- `settled_ws_bytes`、`settled_peak_ws_bytes`、`settled_pagefile_bytes`：等待 `SettleMs` 后读取的对应值（字节）；
- `exited_during_settle`、`close_mode`、`close_ms`、`exit_code`、`error`。

摘要脚本退出码：`0` 所有被测行有效；`2` 成功写出摘要但存在无效行；`1` 输入缺失/缺列/没有 `phase=measured` 行。`ready/settled/peak` 的三列都在摘要中换算成 MiB（除以 1048576）。

## 场景与指标定义

六个场景按固定顺序依次执行（全部使用新进程，不复用进程）：

| 场景 | 命令行参数 | 含义 |
|---|---|---|
| `empty` | 无 | 空编辑器；隔离配置目录中没有可恢复会话。 |
| `file-100kb` | `files/bench-100kb.md` | 启动即打开 100KB 合成文档。 |
| `file-1mb` | `files/bench-1mb.md` | 1MB 文档。 |
| `file-2.5mb` | `files/bench-2.5mb.md` | 2.5MB 文档。 |
| `file-5mb` | `files/bench-5mb.md` | 5MB 文档。 |
| `dir-1000` | `workspace-1000/` | 以 1000 个 `.md` 文件的目录作为工作区启动（只列目录树；不逐个打开文件）。 |

- **启动耗时**：新进程冷启动到主窗口首次可见的 wall-clock。窗口可见由 `EnumWindows` 轮询检测（请求 1 ms 定时器分辨率并 `Thread.Sleep(1)`，分辨率约 1–2 ms）；`Process.Start` 前的 `Stopwatch` 起算包含进程创建开销。源码注释称窗口在首帧后才显示，因此“首次可见”是首帧完成的近似代理，**不是**已证明首帧绘制完成或输入/编辑就绪的精确时刻。
- **内存**：通过 `psapi!GetProcessMemoryInfo` 读取当前进程的 `PROCESS_MEMORY_COUNTERS`；`WorkingSetSize`/`PeakWorkingSetSize` 是工作集/生命周期峰值工作集，`PagefileUsage` 是提交的私有字节数（不是物理内存）。`ready` 在首次可见后立即读取，`settled` 在再加 `SettleMs` 后读取，`peak` 是到 `settled` 采样时为止 OS 记录的峰值工作集。没有清空 OS 文件缓存，也不包含 GPU 驱动/子进程内存，只是单个进程口径。
- **关闭**：向捕获到的窗口 `PostMessage(WM_CLOSE)`，等待自然退出；超时才用本脚本持有的 `Process` 对象 `Kill()` 并 `WaitForExit`。`close_ms` 是关闭耗时（非启动指标，容易被 debug 大文档的长关闭时间放大）；`close_mode` 记录 `WM_CLOSE` / `force-killed-own*` / `already-exited`。

## 不要把本基线误读为

- 它不是 release 性能，也不是磁盘完全冷缓存下的启动：被测二进制是 debug profile；预热进程已让 OS 文件缓存变热，且未重启/清空 standby list。
- 它没有进程内埋点，无法把耗时拆分到读文件、编码检测、解析、语法高亮、排版、首帧绘制或关闭释放；也不能给出编辑输入延迟、滚动帧率或 1000 文件全部打开/索引的耗时。
- 它只在一台机器、一个桌面会话、固定 7 个顺序样本上测得；桌面调度、电源状态、GPU/驱动与同时运行的其他进程都会带来噪声。详细限制和待补埋点以基线报告为准。
