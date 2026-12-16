# 性能剖析与 Rust 重写可行性评估

> **口径**：2026-12-15 本机实测。分支 `perf/g1-hot-paths`（G1 已合入：`77246c0` reconcile、`b35d807` sentinel/TOC、`24d7a3a` marked start() 缓存、`5f33304` 虚拟化带尾截断）。
>
> **工具链**：Node v26.13.1（`D:\develop\node26`）、pnpm 10.33.4、Electron 42.10.1、Vitest 4.1.9、Playwright 1.61。
>
> **与既有文档的关系**：本文是 `docs/PERF_HANDOFF.md`（§12 最终方案 R1–R6）与 `packages/muya/docs/perf-baseline.md`（Step 0 Rust 计划 / G0 结论）的**后续**——G1 已落地，按 G0 的约定"重新测量后再判定"是否启动 G2（Rust spike）。
>
> **信任层级**：【实测】= 本轮跑出来的数字；【审计】= 逐行读代码得出的结构事实（带 `路径:行号`）；【推断】= 由前两者推出、未经单独验证。

---

## 0. 三十秒结论

**G1 已兑现的收益（1MB 档，无障碍默认关）**：打开 **4,938 → 2,312ms（−53%）**、目录跳转 **1,947 → 95ms（−95%）**、退出源码模式 **526 → 166ms（−68%）**、RSS **887 → 711MB（−20%）**。击键（51ms/键）与滚动（79.9fps）**没有改善**——它们本来就不是 G1 的目标。

**Rust 重写：本轮没有一条路径达标（G2 维持不启动）。** 三条独立理由：

1. **结构性**：渲染端是沙箱 + `file://` 加载 → Rust 只能是 WASM，而 WASM 在本项目里**没有线程、没有 SharedArrayBuffer、worker 不可靠** → Rust 唯一的"并行性优势"在渲染端**归零**；主进程能上原生模块（有真线程），但要把 14,000 块的 state 树跨进程搬过去——那正是 M1.2/M1.2b 费力消除的成本。
2. **份额**：Rust 最擅长的三条路径（解析 31ms / 序列化 28ms / TOC 28ms）合计只占 1MB 打开的 **3.9%**，且**都不在 Top-5**。
3. **剩余 Top-5 的成分**：函数级 profile 显示打开路径第一单项是 **`getBoundingClientRect` 836ms（30%，布局测量）**，击键路径第一大项是 **`offset`/`iterator` 127.9ms（链表 O(N)）**——前者 Rust 无解，后者是**一个 O(1) 索引化改动**就能砍掉的事（TS 即可）。

**真正该做的下一批**（比 Rust 划算一个数量级，见 §5）：~~versionHistory 改存储形状~~ **✅ 已做（424ms→27ms）**、~~`LinkedList.offset` O(1) 化~~ **✅ 已做（击键 1MB 51.05→43.35ms/键）**、~~`Intl.Segmenter` 实例缓存~~ **✅ 已做**、~~`getHistory` 按需取~~ **实测后不做**（G1 已让其前提失效，常见场景仅 0.1ms/键）、~~首屏只挂视口 / 首挂即清扫~~ **✅ 已做（击键 1MB 43.35→14.57ms/键，−66%）**、~~R2③ 内联渲染文本级 diff~~ **实测后降级**（20 键只 2 次 innerHTML 写入）、源码模式标题索引增量化。

---

## 1. 实测数据

### 1.1 引擎微基准【实测】

`pnpm -C packages/muya test:perf`（happy-dom；驱动用 Node v24.22.1，与基线轮不同机/不同 node，横向比较以本轮内部为准）。

| 操作（p50, ms）                      |  100KB |  500KB |      1MB | 记录基线 1MB | 变化                   |
| ------------------------------------ | -----: | -----: | -------: | -----------: | ---------------------- |
| `setContent`（解析）                 |    5.7 |   20.4 | **31.0** |         28.8 | +8%（噪声级）          |
| `getState`（全文深拷贝）             |    1.8 |    7.9 |     18.0 |         12.2 | +48%（本轮后台有负载） |
| `getMarkdown`（序列化）              |    3.3 |   13.9 |     28.0 |         22.5 | +24%                   |
| `getTOC`                             |    2.5 |   12.1 |     28.2 |         24.9 | +13%                   |
| `edit+flush`（击键热路径）           |    0.3 |    0.8 |  **1.4** |          1.7 | 更快                   |
| `ScrollPage.updateState`（全量重建） |    4.8 |   17.8 |     40.5 |         34.9 | +16%                   |
| `updateState`（单块变更）            |    4.2 |   18.4 |     34.9 |         33.6 | +4%                    |
| DOM 节点数                           | 13,252 | 65,551 |  129,752 |      129,752 | 不变                   |

**读法**：`edit+flush`（每击键的引擎侧成本）**已经与文档体积脱钩**（0.3 / 0.8 / 1.4ms）——引擎的击键管线不再是瓶颈。反过来，`getState`/`getMarkdown`/`getTOC` 仍随体积线性，**但都不在每击键路径上**（已在 M1.2b 移到 120ms 停顿层与 flush-on-read）。

### 1.2 应用级性能矩阵【实测】

`COLAMD_PERF_MATRIX=1 pnpm -C packages/desktop exec playwright test --config=test/e2e/playwright.config.ts test/e2e/perf-matrix.bench.spec.ts`
（Node v26.13.1 驱动；**空机**复测；无障碍为出厂默认——R1 之后默认不再强制开）

| 路径                                  |     10KB |    100KB |             1MB | G1 前记录基线（1MB） | G1 带来的变化 |
| ------------------------------------- | -------: | -------: | --------------: | -------------------: | ------------- |
| startup（空文档 → 编辑器+菜单就绪）   |  1,478ms |        — |               — |              1,458ms | 持平          |
| open（启动 → 编辑器就绪）             |    1,486 |    1,424 |     **2,312ms** |              4,938ms | **−53%**      |
| WYSIWYG 击键 p50（含约 5ms CDP 常量） |     8.60 |     9.88 |  **51.05ms/键** |           52.27ms/键 | 持平          |
| 滚动（rAF 帧间隔）                    | 308.6fps | 192.3fps |     **79.9fps** |              83.4fps | 持平          |
| 目录跳转                              |     63ms |     31ms |        **95ms** |              1,947ms | **−95%**      |
| 进入 / 退出源码模式                   | 107 / 21 | 100 / 45 | **178 / 166ms** |          484 / 526ms | −63% / −68%   |
| 保存（菜单 IPC → tab 变干净）         |      115 |      116 |           138ms |                141ms | 持平          |
| 打开后 RSS（全部进程合计）            |    461MB |    503MB |       **711MB** |                887MB | **−20%**      |

> ⚠️ **同一指标换脚本就换档位**（PERF_HANDOFF §8 踩过的坑）：本轮另一次**被并行任务污染**的矩阵跑出 1MB 击键 139.5ms/键、滚动 23.4fps——那是机器有 3 个审计代理在跑时的读数。**只信空机那一轮**，且前后对比必须用同一脚本同一参数。
>
> ⚠️ "G1 带来的变化"一列是**对照 2026-12-15 记录基线**（`packages/muya/docs/perf-baseline.md`，分支 `perf/r4-preference-read-cache` @ `4844471`，即 G1 落地前）得出的**推断**：两轮驱动 node 相同（v26.13.1）、同日同机，但 G1 的四个提交（`77246c0`/`b35d807`/`24d7a3a`/`5f33304`）恰好解释了这些差值的方向与量级；严格的前后对照应把基线那一轮在同一台机器上用同一脚本重跑。

### 1.3 逐操作归因（1MB）【实测】

`node ops.js 100,1000`（仓库外的测量脚本，2026-12-16 已清理；下面这些是当时记录的读数，脚本本身不在仓库内）
单位：wall=ms；renderer task/script/layout/style=ms；mainCpu=ms；长任务=个数(最大)。

| 操作                     |      wall |  task |  script | layout | style | mainCpu | 长任务      |
| ------------------------ | --------: | ----: | ------: | -----: | ----: | ------: | ----------- |
| typing-baseline（40 键） |       231 |   330 |      85 |     39 |     4 |      46 | 1 (73)      |
| undo                     |        62 |   106 |       0 |      6 |     2 |      63 | 0           |
| search-open              |        14 |    30 |       0 |      1 |     1 |      31 | 0           |
| search-query-9keys       |        66 |   836 |     306 |     87 |    89 |      47 | 2 (440, 64) |
| search-close             |   **512** |   520 |     308 |     66 |    51 |      47 | 2 (421, 86) |
| open-during-run          |   **611** |   631 |       1 |      1 |    11 |      31 | 1 (593)     |
| tab-switch               | **1,250** | 1,284 | **822** |    187 |   230 |      16 | 1 (1,204)   |
| source-mode-enter        |       175 |   184 |       7 |     70 |    32 |       0 | 1 (116)     |
| source-mode-exit         |        83 |   113 |       2 |      2 |    23 |       0 | 1 (77)      |
| paste-32KB               |       166 |   226 |      86 |     14 |    10 |       0 | 1 (111)     |
| save                     |        70 |    22 |       0 |      0 |     1 |      16 | 0           |
| toc-open                 |       334 |   453 |       0 |    121 |    24 |      16 | 1 (322)     |
| toc-jump                 |        69 |   208 |      88 |      1 |     1 |      31 | 0           |
| scroll-10wheel           |       355 |   135 |      38 |     11 |     8 |       0 | 0           |

**同步文件读（本轮会话共 13 次 / 2ms）**：`preferences.json` × 12（2ms）、`recently-used-documents.json` × 1。调用栈：
`Preference.getItem → getPreferredEol → EditorWindow.openTabs → openTab`（即每个打开批次 2 次偏好读），
以及 `AppMenu.addRecentlyUsedDocument → getRecentlyUsedDocuments`（每打开一个文件一次）。

> R4 已把旧版的 5–12k 次同步读降到 12 次——**剩余成本 2ms，已不值得为它引入 Rust**。

### 1.4 击键深挖（1MB，40 键 × 3 轮）【实测】

`node typing.js 1000`（`KEYS=40`）

| 指标              | 数值                                                                                           |
| ----------------- | ---------------------------------------------------------------------------------------------- |
| 每键墙钟          | **77.3ms**（keyDown ack p50 61.7ms，keyUp 均值 13.9ms）                                        |
| 渲染端 task       | 3.08s / 40 键 = 77ms/键（**script 26.7ms/键、layout 12.75ms/键、style 0.2ms/键**）             |
| 主进程 CPU        | 874ms = **21.85ms/键**（全进程含所有线程）                                                     |
| 主进程 JS profile | 几乎为空（`post@node:inspector` 357µs、GC 99µs）→ **这 21.85ms 全在原生代码里，不在主进程 JS** |
| IPC               | 击键期间 **0 进 0 出**；同步文件读 0 次                                                        |
| 长任务            | **40 个**（每个键一个，最大 81ms）                                                             |
| 停顿提交层        | wall 1,139ms，其中渲染端 task 仅 72ms（script 33ms）                                           |
| 光标左移 ×40      | task 2.18s（script 963ms、layout 262ms），主进程 689ms = 17.2ms/键                             |

**渲染端 CPU profile（自耗时前几名）**：

|      自耗时 | 函数                           | 位置                                                    |
| ----------: | ------------------------------ | ------------------------------------------------------- |
|    19,147µs | `(program)`                    | —                                                       |
|     7,543µs | `addRange`                     | Chromium 选区 API                                       |
|     4,208µs | `removeAllRanges`              | Chromium 选区 API                                       |
| **1,301µs** | **`get path`**                 | `muya-*.js:21168` ← 引擎 `path` getter，**O(顶层块数)** |
|   **548µs** | **`iterator`**                 | `muya-*.js:6161` ← 链表迭代器，**每次物化成数组**       |
|       134µs | `_collectReferenceDefinitions` | `muya-*.js:62752`                                       |
|        75µs | `lowerPriority`                | 选区 API                                                |
|        74µs | `patch`                        | `muya-*.js:62713`                                       |
|        59µs | `wordCount`                    | `muya-*.js:6029`                                        |
|    **51µs** | **`visibleLength`**            | `muya-*.js:6048` ← **每次调用新建 `Intl.Segmenter`**    |
|        30µs | `tokenizer`                    | `muya-*.js:8843`                                        |
|        28µs | `tryChunks`                    | `muya-*.js:8284`                                        |

**这张表是本轮最重要的发现**：击键热路径里排第 4、第 5 的两个引擎函数（`get path` / `iterator`）**正是逐行审计预测的那两条 O(N) 链表操作**——`path` getter → `parent.offset(this)` → `[...this.iterator()].indexOf(node)`（`packages/muya/src/block/base/linkedList/linkedList.ts:65-67`），一次击键触发 **3 次**（setter 1 次 + `setCursor` 2 次），1MB 文档下就是 **3 次 14,000 元素数组物化 + 线性扫描**。

### 1.5 启动与打开路径的归因（1MB）【实测】

`typing.js` 同一轮的启动段：`navStart=617ms`、`visible=692ms`、`content=2,505ms`、`domNodes=73,469`；从 attach 起累计：

| 指标             | 值                   |
| ---------------- | -------------------- |
| 渲染端 task 合计 | **1,770ms**          |
| 其中 script      | **65.9ms（3.7%）**   |
| 其中 **layout**  | **722.2ms（40.8%）** |
| 其中 **style**   | **179.6ms（10.1%）** |
| LayoutCount      | 4                    |

**这是 Rust 判定的决定性证据**：1MB 打开路径 2,312ms 里，**script 只占 65.9ms（2.9%）**，四成是 layout、近一成是 style。Rust（WASM 或原生）只能碰那 2.9%。

### 1.6 函数级 profile（打开 / 击键）【实测】

`node profile-window.js`（仓库外脚本，CDP `Profiler`，200µs 采样；自耗时 = 该函数自身占用，含 idle 与 program）

**打开 1MB（wall 2,743ms，profile 合计 2,830.9ms）**

|                自耗时 | 函数                        | 位置              | 性质                    |
| --------------------: | --------------------------- | ----------------- | ----------------------- |
| **836.61ms（29.6%）** | **`getBoundingClientRect`** | Chromium DOM API  | **布局测量**——Rust 无解 |
|     785.36ms（27.8%） | `(idle)`                    | —                 | 等待（非 CPU）          |
|              132.48ms | `(program)`                 | —                 | V8 运行时               |
|               70.09ms | `patch`                     | `muya-*.js:62713` | 内联渲染 patch          |
|               67.02ms | `tokenizerFac`              | `muya-*.js:8804`  | 行内词法                |
|               56.45ms | `tryChunks`                 | `muya-*.js:8284`  | 行内词法                |
|               34.83ms | `tokenizer`                 | `muya-*.js:8843`  | 行内词法                |
|               34.34ms | `lowerPriority`             | `muya-*.js:8011`  | 选区                    |
|               30.95ms | `replaceWith`               | Chromium DOM API  | DOM 替换                |
|               30.69ms | `tryStrongEm`               | `muya-*.js:8239`  | 行内词法                |
|               26.84ms | `deepClone$1`               | `muya-*.js:5994`  | `structuredClone`       |
|               23.49ms | `loadComponent`             | `muya-*.js:17222` | 块加载                  |
|               21.53ms | `setAttribute`              | Chromium DOM API  | DOM                     |
|               19.14ms | `scrollToCords`             | `app-*.js:12986`  | 渲染端滚动              |
|               18.05ms | `tryLink`                   | `muya-*.js:8448`  | 行内词法                |

→ **单项第一名是 `getBoundingClientRect`（836ms，占打开路径 30%）**——纯布局测量，与语言无关。第二名 `(idle)` 785ms 是等待。**JS 侧词法合计（tokenizerFac + tryChunks + tokenizer + tryStrongEm + tryLink ≈ 207ms）才是"换语言能碰"的部分，而且它也不是最大项。**

**击键 20 键（wall 811ms，profile 合计 868.7ms）**

|              自耗时 | 函数                  | 位置              | 性质                         |
| ------------------: | --------------------- | ----------------- | ---------------------------- |
|   438.50ms（50.5%） | `(idle)`              | —                 | 等待（输入节流 / rAF）       |
|   191.40ms（22.0%） | `(program)`           | —                 | V8 运行时                    |
| **79.54ms（9.2%）** | **`offset`**          | `muya-*.js:6204`  | **链表 O(N) 偏移**           |
| **48.34ms（5.6%）** | **`iterator`**        | `muya-*.js:6161`  | **链表迭代器（物化成数组）** |
|             18.66ms | `hashContent`         | `app-*.js:13482`  | 桌面端 FNV 全文哈希          |
|             11.22ms | `(garbage collector)` | —                 | GC                           |
|              5.78ms | `wordCount`           | `muya-*.js:6029`  | 字数统计                     |
|              4.29ms | `removeAllRanges`     | Chromium DOM API  | 选区                         |
|              4.15ms | `tryChunks`           | `muya-*.js:8284`  | 行内词法                     |
|              3.49ms | `mul32x32`            | `app-*.js:13471`  | 哈希辅助                     |
|              2.60ms | `getTOC`              | `muya-*.js:20811` | 目录                         |

→ **`offset` + `iterator` = 127.9ms，占非 idle 部分（约 430ms）的 30%**——正是逐行审计预测的 `LinkedList.offset` → `[...this.iterator()].indexOf`（`packages/muya/src/block/base/linkedList/linkedList.ts:65-67`）。**这是一个 O(1) 索引化改动，不是 Rust 能解决的问题。**

### 1.7 versionHistory：50 份快照下的真实保存成本（补测，本轮新增）

> 这一项在上一版评估里是"待测"（测试 user-data 目录没有历史快照）。本轮**造出了真实的快照历史**再测，结论因此改写。

**方法**（`vh-cost.js` / `vh-profile.js`，仓库外脚本）：固定 user-data 目录 + 固定文档路径，连续保存 50 次（每次保存产生一份全文快照），再用主进程 CPU profile（CDP `Profiler`，250µs 采样）测第 51 次保存。

|        快照数 |  保存墙钟 | 主进程 CPU（user+sys） | 版本历史文件 |
| ------------: | --------: | ---------------------: | -----------: |
|   0（save#1） |      26ms |                   31ms |          0MB |
| 31（save#32） |     279ms |                  266ms |       31.7MB |
| 49（save#50） | **424ms** |              **406ms** |   **49.5MB** |

**边际成本 ≈ 8ms/快照**（墙钟）——保存耗时**随快照数线性劣化**，16 倍于新建 profile 的用户。

**主进程 profile 的自耗时分解（第 51 次保存所在窗口）**：

| 分组                                                                                   |      自耗时 |                       占保存成本 |
| -------------------------------------------------------------------------------------- | ----------: | -------------------------------: |
| 读路径（`readFileSync` 104.9 + `readFileUtf8` 97.3 + `_readFile` 50.6 + `lstat` 56.5） | **309.4ms** |                              59% |
| 写路径（`_writeFile` 85.7 + `writeSync` 67.9 + `writeString` 42.7 + `fsync` 9.5）      | **213.6ms** |                              41% |
| **`JSON.parse`**                                                                       |  **25.4ms** |                         **4.9%** |
| **`JSON.stringify`**                                                                   |   **1.2ms** |                             0.2% |
| 原生菜单（`addRecentlyUsedDocument` 等）                                               |      45.3ms | 每打开一个文件一次，不在保存路径 |
| `(idle)`                                                                               |   6,365.6ms |                                — |

**这张表改写了 Rust 判定**：versionHistory 是全部候选里**唯一有 Rust 形状**的一条（主进程原生模块 + serde_json + 真线程），但**解析只占 4.9%**——即使 serde_json 比 V8 快 5 倍，也只省下 20ms/次保存（**4.7%**），远低于 20% 门槛。**成本的主体是"每次保存把 49.5MB 读回来、再写回去"**，而文件格式、原子写契约（fsync + rename）都不能变——Rust 无从下手。

**正解是改存储形状，不是换语言**：每次保存只追加一份新快照（每快照一个文件 / append-only JSONL + 目录索引），成本从 O(50 × 1MB) 降到 O(1MB)。这是 TS 层的改动，收益 ≈ 100%。

**已实施（2026-12-15，同日）**：主进程 `main/versionHistory/index.ts` 改为**每文档一个目录**——`{userData}/versionHistory/{sha1(path)}/index.json`（只放元数据 + 正文 sha1）+ 每份快照一个 `{file}.md`（正文）。IPC 契约与载荷**一字未改**；旧版单文件 `{sha1(path)}.json` 在首次访问时自动迁移。

| 50 份快照时的一次保存    |               改前 |                改后 | 变化               |
| ------------------------ | -----------------: | ------------------: | ------------------ |
| 保存墙钟                 |              424ms |            **27ms** | **−94%**           |
| 主进程 CPU               |              406ms |          **0–31ms** | −93%               |
| 边际成本（每多一份快照） |               ≈8ms |            **≈0ms** | 成本不再随历史增长 |
| 列表面板                 |          读 49.5MB |        读 10KB 索引 | −99.98%            |
| 磁盘占用                 | 49.5MB（1 个文件） | 51.0MB（51 个文件） | 数据量不变         |

**实测口径**：`node vh-cost.js`（仓库外脚本，同一脚本前后对比，1MB 文档、连续保存 50 次）。

**门禁（本机实测）**：`pnpm test:unit` 150 文件 / **1426 通过 + 1 跳过**（基线 1421，+5 全是本批新用例）；`pnpm test:e2e` **308 通过 / 16 跳过 / 0 失败**（16 个跳过全是环境条件性）；`typecheck` / `knip` / `knip:full` / `build` 均 0；仓库根 lint **86 warnings = 基线**（本批零新增），58 条 error 全部来自仓库根两个外来未跟踪文件 `.tmp-*.mjs`（另一会话 20:36 留下的探针，与本批无关）。

---

## 2. 瓶颈清单（按 1MB 实测排序）

| 排名 | 路径               |                               数字 | 归因                                                                                                                                                  | Rust 能否解决                                                            |
| ---- | ------------------ | ---------------------------------: | ----------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ |
| 1    | 1MB 打开           |                            2,312ms | **layout 722ms + style 180ms + script 66ms**；函数级：**`getBoundingClientRect` 836ms（30%）** + `(idle)` 785ms + 行内词法 ≈207ms                     | **不能**（Chromium 的布局与样式）；Rust 只能碰约 7%（词法部分）          |
| 2    | 1MB 击键           | 51.05ms/键（77.3ms/键 含工具常量） | script 26.7 + layout 12.75 + 主进程原生 21.85；函数级：**`offset` 79.5ms + `iterator` 48.3ms（占非 idle 的 30%）**、`(idle)` 438ms、`(program)` 191ms | **部分**：链表两函数是纯数据，改 O(1) 索引即可（**TS 改动，不需 Rust**） |
| 3    | 1MB 切标签         |                            1,250ms | **script 822ms**（其中 markdown 解析实测仅 **0.4%**）+ layout 187 + style 230                                                                         | **不能**（822ms 里 99.6% 是 DOM/布局）                                   |
| 4    | 1MB 搜索关闭       |                              512ms | script 308ms（重建高亮 → DOM）+ layout 66 + style 51                                                                                                  | **不能**（DOM 重建）                                                     |
| 5    | 1MB 滚动           |                            79.9fps | 每帧 layout 11ms + script 38ms                                                                                                                        | **不能**（虚拟化的 detach 测量与 replaceWith）                           |
| 6    | 1MB 打开第二个标签 |                              611ms | 长任务 593ms，但 script 仅 1ms → **不在 JS 里**                                                                                                       | **不能**（DOM 卸载/挂载 + 布局）                                         |
| 7    | 1MB 目录面板打开   |                              334ms | layout 121ms + style 24ms                                                                                                                             | **不能**                                                                 |
| 8    | 1MB 粘贴 32KB      |                              166ms | script 86ms（引擎块插入）                                                                                                                             | **部分**（但只占 8% 的粘贴路径）                                         |
| 9    | 1MB 保存           |                              138ms | 主进程 16ms，IPC 载荷 **793KB**                                                                                                                       | **不能**（边界成本）                                                     |
| 10   | 1MB 退出源码模式   |                              166ms | script 2ms + layout 2ms + style 23ms                                                                                                                  | **不能**                                                                 |
| —    | 1MB 目录跳转       |                               95ms | script 88ms（单块挂载 + 滚动）                                                                                                                        | 部分（已从 1,947ms 降下来）                                              |
| —    | startup（空文档）  |                            1,478ms | 主进程模块加载 + Electron 初始化 + 4.5MB 脚本解析                                                                                                     | **不能**                                                                 |

---

## 3. 逐行审计：三层热代码的结构事实

> 本节由三份只读审计（引擎数据层 / 渲染端 / 主进程）汇总，全部以实际代码为准，每条带 `路径:行号`。【审计】

### 3.1 引擎数据层

**唯一在每击键路径上的 O(文档) 项**：

| 位置                                                            | 事实                                                                                                         | 复杂度                    |
| --------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------ | ------------------------- |
| `packages/muya/src/block/base/linkedList/linkedList.ts:65-67`   | `offset(node)` = `[...this.iterator()].indexOf(node)`——**每次物化整个兄弟链表成数组**                        | O(N) 时间 + O(N) 空间     |
| `packages/muya/src/block/base/linkedList/linkedList.ts:111-115` | `map()` 内部 `[...acc, ...]` 追加                                                                            | **O(N²)**（不在击键路径） |
| `packages/muya/src/block/commonMark/paragraph/index.ts:24-29`   | `path` getter → `parent.offset(this)`                                                                        | O(顶层块数)               |
| `packages/muya/src/block/base/content.ts:370`                   | `set text` 里取 `this.path`                                                                                  | O(顶层块数)               |
| `packages/muya/src/block/base/content.ts:585-586`               | `setCursor` 里取 **两次** `this.path`                                                                        | O(顶层块数) ×2            |
| `packages/muya/src/utils/index.ts:198-199`                      | `visibleLength` = `[...new Intl.Segmenter().segment(str)].length`——**每次调用新建 Segmenter 并物化分段数组** | O(块文本) + 分配          |

→ 每击键合计 **3 次 14,000 元素数组物化** + 1 次 Segmenter 分配。profile 已证实（§1.4）。

**已确认的 O(N²)（不在击键路径）**：

| 位置                                                        | 事实                                                                                                                                                                                                |
| ----------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `packages/muya/src/state/index.ts:129-202` `buildReplaceOp` | `:143-144` 对每块 `JSON.stringify`（O(全文字节)×2）；`:196-197` 逐个 `json1.type.compose` → **O(组件数²)**。G1 已把它的调用面收窄（`77246c0` 只对差异中段生成 op）                                  |
| `packages/muya/src/state/index.ts:254` `getState()`         | 全文 `structuredClone`（`utils/index.ts:134`）→ 1MB ≈ 18ms                                                                                                                                          |
| `packages/muya/src/history/index.ts:205-235` `getHistory()` | 遍历整栈（maxStack 100）逐条 `structuredClone`；栈里含 `recordRebuild` 整档逆操作时是 **O(全文)**。桌面端**每击键调用一次**（`renderer/src/components/editorWithTabs/lazyMarkdownPipeline.ts:134`） |
| `packages/muya/src/inlineRenderer/lexer.ts:840-898`         | 逐字符跑 17 个处理器、约 21 次 `^` 锚定正则；每击键 4 份 token 流（`:643/668/672/690`）                                                                                                             |

**纯数据、可移植性最好的几处**（Rust 候选的原料）：`state/index.ts`（JSONState 全部）、`state/stateToMarkdown.ts`（652 行，纯字符串拼接）、`state/getTOC.ts`、`utils/index.ts` 的 `wordCount`/`escapeHTML`/`diffToTextOp`、`utils/slug.ts`、`selection/offsetCursor.ts`（486 行，纯字符串+纯数据）。

### 3.2 渲染端

| 位置                                                                 | 事实                                                                              | 每击键                           |
| -------------------------------------------------------------------- | --------------------------------------------------------------------------------- | -------------------------------- |
| `renderer/src/components/editorWithTabs/lazyMarkdownPipeline.ts:134` | `engine.getHistory()` → 整栈 `structuredClone`                                    | **是**（含 rebuild 条目时 O(D)） |
| `renderer/src/components/editorWithTabs/sourceCode.vue:370`          | `cursorActivity` → `findActiveHeadingIndex` → `markdown.split('\n')` **全文分配** | **是**（源码模式）               |
| `renderer/src/util/sourceModeToc.ts:213-236`                         | `scanHeadings` 每行最多 7 次正则                                                  | 是（源码模式）                   |
| `renderer/src/components/editorWithTabs/syntheticHistory.ts:79-97`   | FNV-1a 全文哈希，**每字符分配一个 `[hi,lo]` 数组**                                | 否（停顿层/保存）                |
| `renderer/src/store/bufferedState.ts:56-89`                          | 崩溃缓冲：全部 tab 全文经 `invoke('update-buffer-state')` 送出                    | 否（5s/30s 防抖）                |
| `renderer/src/store/fileSave.ts:37-64`                               | 保存：`flushActiveEditor()`（全文序列化）+ **全文 1MB IPC**                       | 否                               |
| `renderer/src/store/editor.ts:905-928`                               | 版本快照：再送一份全文 IPC                                                        | 否                               |
| `renderer/src/components/editorWithTabs/editor.vue:924-959`          | `scrollToHeader` 正常路径 O(1)（G1 后单块挂载），回退路径 O(B)                    | 否                               |

**IPC 是全文级成本的主要来源**（保存 793KB/1MB、崩溃缓冲 1MB+、版本快照 1MB），但它属于 Electron 通道——**WASM 改不了**，能改的是"少发几次 / 发 delta"。

### 3.3 主进程

| 位置                                  | 事实                                                                                                   | 触发                                                                     |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------ |
| `main/preferences/index.ts:165-167`   | `getItem` = 每次 `readFileSync` + `JSON.parse` + ajv 校验，**无缓存**（conf 实现无读缓存）             | 启动 15–20 次；本轮实测全会话 12 次 / 2ms                                |
| `main/versionHistory/index.ts:79-107` | **每次保存**同步读入并解析最多 50 份全文快照（50 × 1MB = 50MB）+ 同步 `writeFileAtomic.sync`           | 每次保存/自动保存/关标签。**本轮 user-data 无历史快照 → 该成本未观测到** |
| `main/filesystem/watcher.ts:42-78`    | `shouldIgnoreTreePath` = O(路径数 × pattern 数)，`minimatch` 每次调用重新编译 pattern                  | 每个被监视路径                                                           |
| `main/ipc/ripgrep.ts:163-339`         | 逐行 `JSON.parse` rg 的 `--json` 输出；`startFileSearch` **每文件一次 IPC**                            | 每次搜索                                                                 |
| `main/security/pathScope.ts:159-178`  | `assertPathInScope` = 异步 realpath（≥1 次 syscall）+ O(根数) 比较                                     | 每次写/删/搜索/上传                                                      |
| `main/utils/recentDocuments.ts:13-28` | 读最近文档 = 1 次同步读 + **12–24 次同步 lstat**；写是**非原子** `writeFileSync`（正确性缺陷，非性能） | 每打开一个文件                                                           |
| `main/menu/index.ts:251-283`          | 每窗口重建菜单 = **2 次偏好文件读** + 全量菜单构建                                                     | 主题/语言变更、**每打开一个文件**                                        |

---

## 4. Rust 重写可行性评估

### 4.1 三条硬约束（架构事实，决定了 Rust 能拿到什么）

| #   | 约束                       | 证据                                                                                                                                                               | 后果                                                                                                                      |
| --- | -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------- |
| C1  | 渲染端**不能加载原生模块** | `packages/desktop/src/main/config.ts:11-26`：`contextIsolation: true` + `sandbox: true` + `nodeIntegration: false`                                                 | 渲染端的 Rust **只能是 WASM**                                                                                             |
| C2  | WASM **没有线程**          | 生产态通过 `file://` 加载（`main/windows/base.ts:124`）→ 无跨源隔离 → **无 SharedArrayBuffer**                                                                     | rayon 类并行不可用；**Rust 的"并行性潜力"在渲染端归零**                                                                   |
| C3  | Worker 不可靠              | CSP `script-src 'self'`（`renderer/index.html:8-10`），`worker-src` 回落到 `script-src` → `blob:` worker 被禁；`file://` 是不透明源，同源 module worker 不保证可用 | 仓库自己的正则探针就是 `try/catch` + 降级（`renderer/src/components/search/searchRegexProbe.ts:39-49`）——**作者自己踩过** |

**主进程侧**：Node 全权，已有原生模块先例（`ced`、`native-keymap`）与 `electron-rebuild` 工具链 → **Rust 原生模块可行，且有真线程**。但要把引擎工作搬过去，14,000 块的 state 树必须跨进程传（structured clone 量级 ≈ 已被 M1.2/M1.2b 消除的那份 clone），且引擎与 DOM 强耦合——块树必须活在渲染端。**架构代价大于收益。**

### 4.2 评估门槛

沿用仓库 G0 的门禁（`packages/muya/docs/perf-baseline.md` §"对 Rust 决策的意义"）＋本轮用户给的 **≥20% 执行时间** 口径：

- 必须落在 **Top-5** 瓶颈；
- 该路径 **≥50% 的时间**可归因于可被换语言覆盖的 CPU 工作；
- **粗粒度**（不是零碎调用点）；
- 预期收益 **≥2×（G0）/ ≥20% 执行时间（本轮）**；
- **行为必须逐位一致**：CommonMark **88.0%** / GFM **86.6%** 不得回退；`ot-json1` 的 op 语义、JSON 键序、Unicode 边界不得漂移。

### 4.3 逐候选打分

| #   | 候选                                             | 代码位置                                                                | 复杂度 / 数据量     | 并行潜力                                                                     | 实测份额                                                                                                           | 预期收益                                                                        | **判定**                                                                                                                    |
| --- | ------------------------------------------------ | ----------------------------------------------------------------------- | ------------------- | ---------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| C1  | Markdown 解析（marked → state）                  | `muya/src/state/markdownToState.ts`、`utils/marked/**`                  | O(N)，1MB 全文      | WASM 线程不可用（C2）                                                        | `setContent` 31ms = 打开的 **1.3%**                                                                                | <20%                                                                            | **不达标**（份额太小 + 一致性风险最高：math/footnote/defList/frontmatter/taskList 五个扩展 + lookbehind 正则）              |
| C2  | state → markdown 序列化                          | `muya/src/state/stateToMarkdown.ts`（652 行）                           | O(节点数)，1MB      | 同上                                                                         | `getMarkdown` 28ms；停顿层 4 次全文遍历 ≈ 100ms                                                                    | <20% 且不在可感路径                                                             | **不达标**                                                                                                                  |
| C3  | TOC 提取                                         | `muya/src/state/getTOC.ts`                                              | O(标题数)           | 同上                                                                         | 28.2ms                                                                                                             | <20%                                                                            | **不达标**                                                                                                                  |
| C4  | 全文哈希（FNV）+ wordCount                       | `renderer/.../syntheticHistory.ts:79-97`、`muya/src/utils/index.ts:175` | O(D)，1MB           | 同上                                                                         | profile 里 59µs + 51µs（全会话累计）                                                                               | 个位数 ms                                                                       | **不达标**；正解是 TS（缓存 Segmenter、零分配哈希）——**更便宜**                                                             |
| C5  | 引擎每击键 O(N)：`offset`/`path`/`visibleLength` | `linkedList.ts:65`、`content.ts:370,585`、`utils/index.ts:199`          | 同上                | **函数级实测：`offset` 79.5ms + `iterator` 48.3ms = 击键非 idle 部分的 30%** | 大                                                                                                                 | **Rust 不适用**——正解是 O(1) 索引 + 缓存 Segmenter（TS 改动，收益大一个数量级） |
| C6  | 撤销栈 `structuredClone`                         | `muya/src/history/index.ts:205` + `lazyMarkdownPipeline.ts:134`         | O(栈) / O(D)        | —                                                                            | 每击键一次                                                                                                         | —                                                                               | **Rust 无效**（平台 API 语义）；正解是架构改（脏标记 + 按需取）                                                             |
| C7  | versionHistory（50×1MB 同步解析写）              | `main/versionHistory/index.ts:79-107,178-199`                           | O(50MB)，每次保存   | **主进程原生模块 → 有真线程** ✅                                             | **已实测**：保存 26ms → **424ms**（50 快照时）；主进程 profile = 读 309ms + 写 214ms + **parse 仅 25.4ms（4.9%）** | serde_json 即使快 5× 也只省 20ms/次保存（**4.7%**）                             | **不达标**——门槛内唯一"像 Rust"的候选，实测后出局；**正解是改存储形状**（每快照一文件 / append-only），TS 改动拿 ≈100% 收益 |
| C8  | ripgrep stdout 解析                              | `main/ipc/ripgrep.ts:163-339`                                           | O(结果集)           | 原生模块可批处理                                                             | mainCpu 47ms / 9 次查询 ≈ **5ms/次**                                                                               | 极小                                                                            | **不达标**（且 ripgrep 本身就是 Rust 写的）                                                                                 |
| C9  | 偏好存储                                         | `main/preferences/index.ts:165`                                         | O(1) 但每次同步读盘 | —                                                                            | 实测 **12 次读 / 2ms**                                                                                             | 极小                                                                            | **不达标**（R4 已修，剩 2ms）                                                                                               |
| C10 | **1MB 打开 2,312ms（Top-1）**                    | —                                                                       | —                   | —                                                                            | **layout 722ms + style 180ms + script 66ms**                                                                       | Rust 只能碰 2.9%                                                                | **不达标**（Chromium 的布局与样式）                                                                                         |
| C11 | **切标签 1,250ms**                               | —                                                                       | —                   | —                                                                            | script 822ms，但**markdown 解析仅占 0.4%**（实测 7.8ms），其余是 `replaceWith` + 布局读取                          | Rust 只能碰 0.4%                                                                | **不达标**                                                                                                                  |
| C12 | 搜索关闭 512ms / 目录面板 334ms                  | —                                                                       | —                   | —                                                                            | 重建高亮/树的 DOM 成本                                                                                             | —                                                                               | **不达标**                                                                                                                  |

### 4.4 结论

**按本轮门槛，没有一条路径达标 → G2（Rust spike）维持不启动。**

- **渲染端 Rust（WASM）**：C1–C6 全部落在"Rust 最擅长的纯计算"区间，但**实测份额都不在 Top-5**，且 C2 的 WASM 线程约束把并行性优势也抹平了；跨 JS↔WASM 拷贝 1MB 文本的成本会吃掉大部分理论收益。
- **主进程 Rust（原生模块）**：唯一有真线程的场景是 **C7 versionHistory**，本轮已实测：保存从 26ms 劣化到 **424ms**（50 份快照），主进程同步阻塞 406ms；但 profile 分解显示 **读 309ms + 写 214ms，而 parse 只占 25.4ms（4.9%）**——serde_json 即使快 5× 也只省 4.7%，不达门槛。**真正的问题是"每次保存把 49.5MB 读回来再写回去"**，正解是改存储形状（每快照一文件 / append-only），这是 TS 层的改动，收益 ≈ 100%。C8/C9 份额太小。
- **Top-5 的实际成分**是 Chromium 的 layout/style（≈50%）、DOM 重建（≈35%）、平台 API（`structuredClone`）与已修完的重复 IO——**没有一条是"换语言能赢"的**。

**什么情况下 Rust 会变得值得**（可作为将来重启 G2 的触发条件）：

1. 文档规模上到 **4MB / 10MB**：解析份额随体积线性涨（1MB 解析 31ms → 10MB ≈ 310ms），占打开路径的份额从 1.3% 升到 ~10%+，届时 WASM 解析器（pulldown-cmark/comrak）才可能跨过 20% 的门槛——**前提是先有 CommonMark/GFM 一致性基线护栏**。
2. 架构改成"**引擎核心在主进程（Rust）、渲染端只留 DOM 壳**"：解析/序列化/OT 全部原生且有真线程——但要接受 state 树跨进程传输成本与约 2.5k 行引擎重写。**风险远大于收益，不建议现在做**。
3. 出现**新的 CPU 密集型纯数据任务**（例如批量导出/格式转换/索引构建），且数据量在 10MB 以上、可并行。

---

## 5. 比 Rust 划算得多的下一批（按预期收益排序）

| 序  | 改动                                                                                                                                                                                            | 位置                                                                         | 为什么比 Rust 划算                                                                                                       | 预期                                                                                                           |
| --- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------- |
| 1   | ~~**versionHistory 改存储形状**~~ **✅ 已做（2026-12-15）**：每文档一目录（`index.json` + 每快照一个正文文件），保存从"重写全部快照"变成"追加一份"                                              | `main/versionHistory/index.ts`                                               | **实测保存 26ms → 424ms 线性劣化**；主进程同步阻塞 406ms/次，主体是 49.5MB 读 + 49.5MB 写（parse 只占 4.9%）             | **已达成：424ms → 27ms（−94%），边际成本 ≈0ms/快照**                                                           |
| 2   | ~~**`LinkedList.offset` → O(1)**~~ **✅ 已做（2026-12-15）**：下标缓存在节点上，缓存键 =（列表 id，列表 revision）；`insertBefore`/`remove` 各 +1 revision → 结构变化自动失效，纯文本编辑不失效 | `muya/src/block/base/linkedList/linkedList.ts`                               | 纯数据结构改动；函数级 profile 实测 `offset` 79.5ms + `iterator` 48.3ms = **击键非 idle 部分的 30%**                     | **已达成：两函数从 profile top-18 消失；引擎 `edit+flush` 1MB 1.7→0.1ms；应用级击键 51.05→43.35ms/键（−15%）** |
| 3   | ~~**`visibleLength` 缓存 `Intl.Segmenter` 实例**~~ **✅ 已做（2026-12-15）**：模块级复用一个 Segmenter，并改为就地计数不再物化分段数组                                                          | `muya/src/utils/index.ts`                                                    | 一行级改动，消掉每次调用新建 Segmenter + 物化分段数组                                                                    | 已达成（击键 + 停顿层的小头）                                                                                  |
| 4   | ~~**`getHistory()` 每击键整栈 `structuredClone` → 脏标记 + 按需取**~~ **❌ 实测后不做**：G1 已让"重建 op 覆盖整篇"的前提失效（opLen 12,924 → 2），真实源码模式编辑后每键历史成本仍 ≈0.1ms       | `renderer/.../lazyMarkdownPipeline.ts:134` + `muya/src/history/index.ts:205` | 平台 API 语义，Rust 无解；改它要动引擎公开 API 的拷贝语义或桌面端跨标签撤销机制                                          | **不做**：常见场景 0.1ms/键 ≈ 击键预算 0.2%，风险大于收益；只有"源码模式整篇改写"最坏场景约 10ms/键            |
| 5   | ~~**打开路径视口优先首挂 / 首屏只挂视口**~~ **✅ 已做（2026-12-16）**：让虚拟化在打开文档时就生效——在首帧绘制前（rAF 回调）重跑一次清扫，并把光标所在块钉住                                     | `muya/src/block/scrollPage/index.ts`、`virtualizer.ts`                       | 判定实验：清扫一旦生效，1MB 打字 51 → 8.3ms/键、主进程 19.5 → 6.3ms/键——因为 DOM 与 IME 文本控件里"活着的文档量"同时变小 | **已达成：击键 p50 43.35 → 14.57ms/键（−66%）、主进程 −68%、滚动 fps +29%，打开路径持平**                      |
| 5b  | ~~**内联渲染 `innerHTML` 整块替换 → 文本节点级 diff**~~ **实测后降级**：20 键只发生 2 次 `innerHTML` 写入（`InlineRenderer.patch`），不是每键整块重写                                           | `muya/src/inlineRenderer/index.ts`、`block/base/content.ts`、`format.ts`     | 每击键 6 次布局 → 6 次 `TSFTextStore::SendOnLayoutChange` → 18 次**全文**差分（Windows TSF，浏览器主线程）               | **降级**：真实收益远小于预期；R5′ 把"活着的文档量"降下来后，这条的剩余空间很小                                 |
| 6   | **源码模式标题索引增量化**（消掉每击键 `split('\n')`）                                                                                                                                          | `renderer/src/util/sourceModeToc.ts:213-277`                                 | 纯字符串扫描，线性化即可                                                                                                 | 源码模式击键                                                                                                   |
| 7   | 主进程偏好内存缓存（写穿失效）                                                                                                                                                                  | `main/preferences/index.ts:165`                                              | 剩余 2ms，收益低但顺手                                                                                                   | 低                                                                                                             |

**注意**：1–3 项会动到引擎核心数据结构与历史栈，回归面大——按仓库规矩需同时过 `pnpm -C packages/muya test:spec`（88.0%/86.6% 不得降）、`pnpm -C packages/muya lint`（9w/0e）、`pnpm check`（86w/0e）、`pnpm test:unit`（150 文件/1421+1），并**先更新 `packages/muya/docs/perf-baseline.md`**（AGENTS.md 规矩：性能类改动必须先更新基线文档）。

---

## 6. 未验证与风险

1. **本轮所有应用级数字来自 headless/无障碍关闭的测试环境**，与真实用户（可能开着屏幕阅读器）不同；R1 之后无障碍按需开启，但"检测到辅助技术"这条路径**从未在真实读屏环境验证过**（见 `docs/NVDA_MANUAL_CHECKLIST.md`）。
2. **1MB 击键的 21.85ms/键主进程 CPU 去向未定位**：主进程 JS profile 几乎为空，说明时间在**浏览器进程原生代码**里（AX 树？spellcheck？未分离）。本轮"spellcheck 关"对照**无效**（该轮 `spellcheck` 属性为 null，即没找到可关的节点）。
3. **versionHistory 的 50MB 成本已补测**（§1.7）：保存 26ms → 424ms，主进程同步阻塞 406ms；主体是读+写，parse 仅 4.9%。**原"C7 待测"的判断作废**，改为实测不达标。
4. **`ops.js` 的 renderer task 口径在个别操作上不可靠**（例如 search-query-9keys wall 66ms 却记 task 836ms，窗口包含了上一操作的尾巴）——表里以 **wall + 长任务 + 长任务内 script** 三列交叉读，不单看 task。
5. **函数级 profile 采样 200µs**，短函数的归属有误差；`get path`/`iterator` 的排名稳健（数量级差 2–3 倍于噪声）。
6. **本轮未测**：4MB/10MB 档、输入法合成输入、真·冷启动、文件夹全文搜索面板（当前无 UI）、撤销/重做的引擎侧成本分布。
7. 引擎微基准用 Node v24.22.1 驱动（应用级矩阵用 v26.13.1 驱动 Playwright），**两轮驱动 node 不同**，与基线轮的绝对值不可直接互比。
8. **§1.6 的"打开"profile 量的是"运行中打开第二个标签"**（墙钟 2,743ms，与矩阵里"启动即打开"的 2,312ms 不是一个场景；前者不含冷启动、且引擎已热身）。两者的 `getBoundingClientRect` 占比结论一致，但绝对值不可混用。
9. **profile 采样 200µs**，`(idle)` 与 `(program)` 两项占掉 35–50%，真实"应用代码"占比需按剩余部分折算；本轮的关键结论（`getBoundingClientRect` 与 `offset`/`iterator` 是两个最大的**具名**成本）在不同采样率下都稳定复现。
10. `profile-window.js` 第一次运行因 **pathScope 拒绝未授权目录**而超时——这本身验证了路径安全域在生产态生效（未打开过的目录不会被授权）；修正方式是先打开同目录的小文件。

---

## 7. 复现清单

```powershell
# 环境
$env:PATH = 'D:\develop\node26;' + $env:PATH
$env:ELECTRON_RUN_AS_NODE = $null
$env:ELECTRON_FORCE_IS_PACKAGED = $null

# 0) 重建（含 G1 的引擎改动；out/ 必须是新的）
pnpm --filter colamd build

# 1) 引擎微基准（约 20–40s）
$env:NODE_OPTIONS = '--max-old-space-size=6144'
pnpm -C packages/muya exec vitest run --config vitest.perf.config.ts

# 2) 应用级矩阵（约 30–60s）
$env:COLAMD_PERF_MATRIX = '1'
pnpm -C packages/desktop exec playwright test --config=test/e2e/playwright.config.ts test/e2e/perf-matrix.bench.spec.ts

# 3) 逐操作归因 + 击键深挖 + 函数级 profile
#    这三个脚本（ops.js / typing.js / profile-window.js）是仓库外的探针，
#    2026-12-16 已随其它测量工具一并清理，本仓库不保留它们。
#    上面 1) 与 2) 是仓库内的等价物；要做逐操作归因与函数级 profile，
#    需要自己写探针（Playwright 的 CDP session 已可用）。
```

**环境坑**：本机 shell 若有 `ELECTRON_RUN_AS_NODE=1`，Electron 以纯 Node 模式启动，Playwright 只报 `Process failed to launch!`；若有 `ELECTRON_FORCE_IS_PACKAGED=true`，静态资源解析到 `resources/` 而非 `packages/desktop/static`，整轮 0 passed（AGENTS.md 已记）。

**测量纪律**：① 空机测（并行任务会污染读数——本轮实测同一脚本在有 3 个代理并行时 1MB 击键 139.5ms/键 vs 空机 51.05ms/键）；② 前后对比必须同脚本同参数（换脚本就换档位）；③ 性能类改动**先更新 `packages/muya/docs/perf-baseline.md`**。
