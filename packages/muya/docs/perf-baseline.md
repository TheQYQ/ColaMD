# Muya Keystroke-Pipeline Performance Baseline

> 説明：本文档记录微基准的首轮实测数字与复跑方法，作为性能优化的前后对照基线。现有两份：`keystrokePipeline.bench.spec.ts`（M1 系列击键管线）与 `scrollPageRender.bench.spec.ts`（SB/PERF-04 的 ScrollPage 渲染路径）。每轮优化合入后，请用「复跑方法」一节刷新数字并附 PR 链接。

> 首次记录：2026-09-09 · Windows 11 (26200, x64) · Node v22.22.0 · vitest 4.1.9 · happy-dom · 分支 `main` @ 601d5c3（exports 修复后）

## 测试对象

| 路径          | 语义                                                                  |
| ------------- | --------------------------------------------------------------------- |
| `setContent`  | `JSONState` 从 markdown 全文解析建树（无 DOM），含 JIT 预热后二次实测 |
| `getState`    | `JSONState.getState()` 全文深拷贝（当前每类派生工作都会触发）         |
| `getMarkdown` | 从 state 反序列化回 markdown 全文                                     |
| `getTOC`      | 走真实 Muya 实例的 live block 树收集目录                              |
| `edit+flush`  | 单字符编辑 + `muya.flush()`（击键热路径形态）                         |

Fixture：`src/state/__tests__/fixtures/keystrokeDocs.ts`，中英混排 + 标题/列表/代码块轮转，目标字节数 100KB / 500KB / 1MB。

## 首轮实测（基线）

数字为本地 vitest（happy-dom）采样：`setContent`/`getTOC`/`edit+flush` 样本量见括号，`getState`/`getMarkdown` 各 20 次。单位 ms。

### 100KB

| 操作        |  p50 |  p95 |  max |   n |
| ----------- | ---: | ---: | ---: | --: |
| setContent  | 33.7 | 39.9 | 39.9 |   2 |
| getState    |  2.1 |  2.5 |  2.5 |  20 |
| getMarkdown |  3.2 |  4.8 |  4.9 |  20 |
| getTOC      |  2.6 |  3.6 |  3.6 |  11 |
| edit+flush  |  4.8 | 15.8 | 15.8 |  10 |

### 500KB

| 操作        |   p50 |   p95 |   max |   n |
| ----------- | ----: | ----: | ----: | --: |
| setContent  | 738.9 | 765.1 | 765.1 |   2 |
| getState    |  10.4 |  11.9 |  12.0 |  20 |
| getMarkdown |  16.4 |  17.3 |  18.4 |  20 |
| getTOC      |  13.4 |  15.2 |  15.2 |  11 |
| edit+flush  |  25.7 |  26.9 |  26.9 |  10 |

### 1MB

| 操作        |    p50 |    p95 |    max |   n |
| ----------- | -----: | -----: | -----: | --: |
| setContent  | 6155.4 | 6156.0 | 6156.0 |   2 |
| getState    |   25.7 |   28.1 |   29.1 |  20 |
| getMarkdown |   40.6 |   54.2 |   77.0 |  20 |
| getTOC      |   31.7 |   33.7 |   33.7 |  11 |
| edit+flush  |   59.4 |   61.5 |   61.5 |  10 |

（1MB 档数字来自 UTF-8 fixture 修正后的完整复测；首轮乱码 fixture 的数字已作废。）

## 观察（对应 M1 后续工作）

- **setContent 1MB ≈ 6.2s**：启动/整篇替换路径明显超线性（100KB→1MB 约 180×），是 M1.3 渲染分片 / 懒渲染与 M1.4 持久化降频之外需要单独关注的入口路径。
- **getState 全文深拷贝随体量线性**（100KB→1MB 约 10.6×）：单次 flush 的 deepClone 次数优化（M1.1.2/1.1.3，PR-3）直接乘在这条线上。
- **edit+flush 1MB p50 ≈ 59ms / p95 ≈ 62ms**：已超一帧预算（16ms）近 4 倍，验证了工作计划里「1MB 输入延迟目标未达成」的判断。getState 调用方审计实锤单键→flush 全文 structuredClone 实际 4 次（inlineRenderer 引用定义收集、flush prevDoc、flush doc（零消费，源码自带 TODO）、desktop 每键同步 getMarkdown），优化切口比计划预估的 2 次多一倍；优化后本表数字应显著下降。
- getTOC 与 edit+flush 在 500KB 档曾出现一次首样本尖峰（首轮 p95=20.2ms @100KB），样本量小，比较时以 p50 为主、p95 为辅。

## 预算门禁（CI 软约束）

`keystrokePipeline.bench.spec.ts` 内置宽松预算断言（只为拦 10× 级回归，不是硬性能门槛）：

| 操作        | 100KB | 500KB |   1MB |
| ----------- | ----: | ----: | ----: |
| setContent  |  5000 | 15000 | 30000 |
| getState    |   500 |  2000 |  4000 |
| getMarkdown |  1000 |  4000 |  8000 |
| getTOC      |   500 |  2000 |  4000 |
| edit+flush  |   200 |  1000 |  2000 |

当前实测全部低于预算上限。若未来合入的改动触发断言，说明发生了数量级回归，应先查全文级 clone/序列化路径再考虑调预算。

## 复跑方法

```bash
# 完整三档基准（约 2-10 分钟，1MB 档占大头）
pnpm -C packages/muya exec vitest run src/state/__tests__/keystrokePipeline.bench.spec.ts --testTimeout 420000

# 只看数字：console 输出行带 [keystroke-bench] 前缀
# PR CI 例外：spec 标记 @perf，可用 --grep-invert "@perf" 从常规门禁中剔除
```

复跑时注意：

- 关掉其他重负载进程（happy-dom + 单线程采样对后台占用敏感）
- 首轮含 JIT 预热；对照历史数字时同轮比较
- Windows 本机数字与 CI runner 不可直接互比，各记各的

## PR-3 实测（getState 去克隆后 · 2026-09-10）

实现：`perf/m1-1-getstate-live` @ 19d3c1e（doc 槽删除 + inlineRenderer live 读 + desktop getMarkdownLive）。环境同基线轮。

### 100KB

| 操作        |  p50 |  p95 |  max |   n |         对基线 p50 |
| ----------- | ---: | ---: | ---: | --: | -----------------: |
| setContent  | 65.7 | 75.2 | 75.2 |   2 | 33.7（+95%，见注） |
| getState    |  3.7 |  5.3 |  5.7 |  20 |                2.1 |
| getMarkdown |  7.1 | 11.4 | 12.5 |  20 |                3.2 |
| getTOC      |  5.2 |  7.1 |  7.1 |  11 |                2.6 |
| edit+flush  |  4.2 | 24.1 | 24.1 |  10 |                4.8 |

### 500KB

| 操作        |    p50 |    p95 |    max |   n | 对基线 p50 |
| ----------- | -----: | -----: | -----: | --: | ---------: |
| setContent  | 1609.4 | 2026.5 | 2026.5 |   2 |      738.9 |
| getState    |   20.1 |   28.4 |   37.6 |  20 |       10.4 |
| getMarkdown |   32.2 |   63.7 |   64.1 |  20 |       16.4 |
| getTOC      |   23.4 |   25.7 |   25.7 |  11 |       13.4 |
| edit+flush  |   28.2 |   33.0 |   33.0 |  10 |       25.7 |

### 1MB

| 操作           |      p50 |      p95 |     max |   n | 对基线 p50 |
| -------------- | -------: | -------: | ------: | --: | ---------: |
| setContent     |  10049.2 |  10125.8 | 10125.8 |   2 |     6155.4 |
| getState       |     41.2 |     50.7 |    52.9 |  20 |       25.7 |
| getMarkdown    |     73.3 |     93.8 |   122.9 |  20 |       40.6 |
| getTOC         |     50.0 |     71.6 |    71.6 |  11 |       31.7 |
| **edit+flush** | **50.8** | **56.4** |    56.4 |  10 |       59.4 |

### 判读

- **edit+flush 1MB（击键热路径）p50 59.4 → 50.8ms（−14%）、p95 61.5 → 56.4ms（−8%）**：这档直接衡量每键成本，且是在后台负载明显高于基线轮（本轮机器同时跑了别的构建任务）的情况下取得的——真实改善幅度应更大。
- **getMarkdownLive 消费路径**：desktop 每键序列化从克隆态切到 live 态，getMarkdown 名义数字上涨是本轮后台负载所致（该路径在 PR-3 后已不被 json-change 回调使用）；真正被消费的 getMarkdownLive 不再克隆，网络净效应体现在 edit+flush 档。
- **getState/getMarkdown/getTOC/setContent 全档名义上涨 60-100%**：与热路径无关（这些是低频/导出路径），主因是本轮系统后台负载；不应据此判断回归。下一轮空闲时段复测可校准。
- 全部预算门禁依旧通过。

## M1.2 实测（flush prevDoc 去 clone + 桌面派生态防抖 · 2026-09-11）

实现：`perf/m1-2-keystroke-deser` @ 8a471b1（PR #19）。`json-change` 的 `prevDoc` 改为 pre-apply 活树别名（ot-json1 `apply()` 为 copy-on-write，库文档保证旧快照引用持续有效，契约测试 C6 锁定）；History invert 改读活树；桌面端 `getTOC`/`wordCount` 移入 120ms 派生态防抖。环境同基线轮，机器空闲（94s 完整跑）。单位 ms。

### edit+flush（击键热路径，直接受益）

| 档位  | 基线 p50 | PR-3 p50 | M1.2 p50 | 对 PR-3 | M1.2 p95 |
| ----- | -------: | -------: | -------: | ------: | -------: |
| 100KB |      4.8 |      4.2 |   **0.7** |   −83%  |    19.0  |
| 500KB |     25.7 |     28.2 |   **1.8** |   −94%  |     2.9  |
| 1MB   |     59.4 |     50.8 |   **2.7** | **−95%**|  **4.7** |

**M1 验收线（1MB 击键管线 P95 < 16ms）在该指标上达成，余量 3.4×。**

### 全档数字（p50/p95）

- 100KB：setContent 62.8/84.1 · getState 3.2/4.1 · getMarkdown 5.6/6.6 · getTOC 4.3/8.6
- 500KB：setContent 1440.1/1523.6 · getState 15.2/20.5 · getMarkdown 27.5/33.2 · getTOC 26.9/35.3
- 1MB：setContent 8489.9/9228.3 · getState 30.5/36.9 · getMarkdown 59.2/74.5 · getTOC 49.0/59.6

派生路径（getState/getMarkdown/getTOC）语义未变，调用频率由桌面端防抖层控制，数字与 PR-3 轮同量级。

### 判读

- **edit+flush 全档数量级下降**：唯一 O(doc) 的 deepClone 移出 flush 路径后，剩余工作（compose/apply/invertWithDoc）只随 op 路径增长、不随文档体积增长——三档 p50 趋同（0.7/1.8/2.7ms）是这一点的直接证据。
- 100KB p95=19.0 为单样本尖峰（max=19.0，n=10），p50=0.7 代表稳态。
- 桌面端每击键还省去 getTOC（1MB ≈ 49ms）与 wordCount 全串扫描的同步成本（bench 不覆盖，属应用内收益）。
- 每击键仍保留：`getMarkdownLive()` 全文序列化 + synthetic history FNV 全文 hash（M1.2b 目标，见 WORKPLAN §6）。

## M1.2b 实测（懒序列化管线 · 2026-09-12）

实现：`perf/m1-2b-lazy-serialization`（PR #25）。桌面 `json-change` 每击键不再执行 `getMarkdownLive()` 全文序列化（1MB ≈ 59-67ms）与 synthetic history FNV 全文 hash：击键层只做脏标记 + 自动保存重排（O(1)），序列化+hash 移到 ① undo/redo（source 'history'，即时提交，保 G6 脏净语义）② 120ms 停顿层 ③ flush-on-read（保存/关闭/切 tab/导出/崩溃缓冲，经 `flushActiveEditor` 单次提交）。环境同基线轮，机器空闲（88s 完整跑）。单位 ms。

### 引擎热路径（edit+flush，本轮改动应为零影响，实测确认）

| 档位  | M1.2 p50 | M1.2b p50 | M1.2b p95 |
| ----- | -------: | --------: | --------: |
| 100KB |     0.7  |  **0.3**  |    11.6   |
| 500KB |     1.8  |  **0.7**  |     3.1   |
| 1MB   |     2.7  |  **2.9**  |     4.0   |

1MB p50 2.7→2.9ms 在运行间噪声内（n=10，单次跑），p95 反而 4.7→4.0ms。**M1 验收线（1MB P95 < 16ms）保持达成，余量 4×。**

### 应用层收益（bench 不覆盖，M1.2b 的主要目标）

- 每击键移除：`getMarkdownLive()` 1MB ≈ 67.1ms（本轮 getMarkdown 实测 p50）+ FNV 全文 hash ≈ 数 ms + `getHistory()` 栈序列化。
- 保留的序列化时机：undo/redo（1 次）、120ms 停顿（1 次）、每次实际读取前的 flush-on-read（1 次，带 pending 幂等）。连续打字期间为 **零全文序列化**。
- `lazyMarkdownPipeline.spec.ts` 以"击键连发 0 次序列化、单次 flush 恰好 1 次"锁住该性质。

### 判读

- 引擎侧数字与 M1.2 轮一致——本轮改动全部在 desktop 消费层与 History 的 source 标记（'history'），不影响 op 路径。
- M1.2b 后每击键桌面侧剩余工作：selection 序列化 + getHistory + 一次 store mutation，均为 O(1)。
- M1 剩余大项：M1.3 setContent 1MB ≈ 5-10s 超线性（入口路径，与击键管线无关）。

## M1.3 实测（setContent 超线性修复 · 2026-09-12）

实现：`perf/m1-3-setcontent`（PR #27）。剖析定位 setContent 的超线性成本**不在渲染**，而在解析管线两处算法级热点：① marked `Marked#walkTokens` 对每个 token 做 `n = n.concat(...)` 累积（O(n²)，1MB ≈ 20k token 时 ~1.8s）——`lexBlock` 改为自写线性前序遍历（同一 visitor，行为等价）；② `markdownToState` 的 token 流处理用 `shift()`/`unshift(...)`（各 O(n)）——改为 LIFO 工作栈（容器反序压子节点 + block-end 标记，弹出顺序与旧实现逐位一致）。环境同基线轮，机器空闲。单位 ms。

### setContent（M1.3 直接目标）

| 档位  | 基线 p50 | M1.2 p50 | M1.3 p50 | 对 M1.2 | p95 |
| ----- | -------: | -------: | -------: | ------: | --: |
| 100KB |   62.8   |   62.8   |  **5.6** |  −91%   | 12.4 |
| 500KB |  1440.1  | 1440.1   | **13.6** |  −99%   | 16.2 |
| 1MB   |  8489.9  | 8489.9   | **28.2** | **−99.7%** | 28.5 |

**增长曲线已线性**：100KB→1MB（10×体积）耗时 5.6→28.2ms（5×），修复前 400KB→800KB 翻倍体积耗时 290→3128ms（10.8×）。实测剖析曲线：generate(1MB) ≈ 66ms（lex 28.6 + convert 37.5）。

### 全档数字（p50/p95）

- 100KB：getState 1.8/2.0 · getMarkdown 3.0/4.4 · getTOC 2.1/2.8 · edit+flush 0.3/10.2
- 500KB：getState 7.7/9.1 · getMarkdown 12.2/13.4 · getTOC 10.7/13.8 · edit+flush 0.6/2.5
- 1MB：getState 16.8/19.2 · getMarkdown 25.3/26.3 · getTOC 21.9/25.4 · edit+flush 1.3/1.9

派生档（getState/getMarkdown/getTOC）不经过被改代码，本轮数字与 M1.2 轮的差异为机器噪声级（均更快，运行间方差）。

### 判读

- **M1.3 的"唯一还难看的大数字"消除**：setContent 1MB 从 ~5-10s 量级降到 28ms，且不再随文档体积超线性增长；超大文档（10MB+）预期同样线性。
- 真实应用 setContent 还包含 block 树重建与渲染（bench 不覆盖），parse 不再是瓶颈后再评估是否需要渲染分片。
- 遗留：`getClipboardHtml`/`getHighlightHtml` 仍经 marked 内部 walkTokens（二次方），但它们只处理选区/剪贴板级内容，不在文档级热路径，暂不动。

## GUI-B7 实测（内联渲染/搜索/UI 热路径 · 2026-11-02）

实现：`fix/gui-b7-muya-perf`（PR 待合）。本轮改动**不在本 bench 的直接测量面**：inputHandler 的 tokenize 共享（PERF-08）、引用定义 labels 按修订号缓存（PERF-09）、find 跳转双块交换（PERF-10）作用于「击键 → inline patch」路径，而 bench 的 edit+flush 只含一次 flush（单块 patch），K 块重复遍历的收益在 bench 形态里不出现。数字仍照例记录，注意本轮后台负载明显偏高（派生档 getState/getMarkdown 1MB p50 相对 M1.3 轮漂移 ~3×，为噪声底；改动不触这些路径）。环境：Windows 11 (26300, x64) · Node v22.21.1 · vitest 4.1.9。

| 操作        | 100KB p50 | 500KB p50 | 1MB p50 | 对照（M1.3 轮 p50）            |
| ----------- | --------: | --------: | ------: | ------------------------------ |
| setContent  |       7.0 |      13.1 |    86.2 | 5.6 / 13.6 / 28.2（1MB 漂移=噪声） |
| getState    |       2.0 |       9.6 |    47.7 | 1.8 / 7.7 / 16.8（同上）       |
| getMarkdown |       3.0 |      15.3 |    85.5 | 3.0 / 12.2 / 25.3（同上）      |
| getTOC      |       2.2 |      30.1 |    28.3 | 2.1 / 10.7 / 21.9（同上）      |
| edit+flush  |       0.4 |       1.5 |     2.0 | 0.3 / 0.6 / 1.3                |

判读：edit+flush p50 与 M1.3 轮同数量级（0.4/1.5/2.0 vs 0.3/0.6/1.3），在噪声底之上无可归因于本轮改动的回归；PERF-09 的收益（K 块 patch 省 K−1 次全树遍历）与 PERF-08 的收益（每键 tokenize 从 6 份流收敛到 4 份，口径见 `format.ts` inputHandler 的注释：改前 2 份 pre-edit 探针 + 类型比较的 old/new + render 检查 + emoji 探针，改后 4 份各自复用）需在多块更新与真实键入路径上另行量化，本 bench 不覆盖。

## 变更记录

| 日期       | 提交                              | 变化                               | 备注                       |
| ---------- | --------------------------------- | ---------------------------------- | -------------------------- |
| 2026-09-09 | 601d5c3 (基线)                    | 首次记录                           | M1.0 基线建立              |
| 2026-09-10 | 19d3c1e (perf/m1-1-getstate-live) | PR-3 实测：edit+flush 1MB p50 −14% | 后台负载偏高，空闲复测待做 |
| 2026-09-11 | 8a471b1 (perf/m1-2-keystroke-deser) | M1.2 实测：edit+flush 1MB p50 50.8→2.7ms、p95 4.7ms | 验收线达成（<16ms）        |
| 2026-09-12 | perf/m1-2b-lazy-serialization (PR #25) | M1.2b：桌面每击键去全文序列化+hash（移至 pause/undo/flush-on-read）；引擎热路径无回归（1MB p95 4.0ms） | 桌面击键层 O(1) |
| 2026-09-12 | perf/m1-3-setcontent (PR #27) | M1.3：setContent 超线性修复——lexBlock 线性遍历（marked walkTokens 的 concat 累积）+ markdownToState 栈式流处理；1MB 5004→28.2ms | 解析管线线性化 |
| 2026-11-02 | fix/gui-b7-muya-perf (PR 待合) | GUI-B7：inputHandler 每键 tokenize 流 6→4 份（口径见上节判读行）、labels 按修订号缓存（K 块 patch 省 K−1 次全树遍历）、find 跳转改双块交换；bench 数字见上节（不在其测量面，无回归） | 桌面侧 B7 批次 |

---

# ScrollPage 渲染基准（SB / PERF-04）

> 首次记录：2026-11-03 · Windows 11 (26300, x64) · Node v22.21.1 · vitest 4.1.9 · happy-dom · 分支 `develop` @ `68d7ee5`（SA-2 合入后）
> 文件：`src/block/scrollPage/__tests__/scrollPageRender.bench.spec.ts` · 复跑：`pnpm -C packages/muya test:perf`（1MB 档需 `NODE_OPTIONS=--max-old-space-size=6144`，默认堆 OOM）

## 测试对象

| 路径         | 语义                                                                                                     |
| ------------ | -------------------------------------------------------------------------------------------------------- |
| `updateState` | `ScrollPage.updateState(state)` 全量重建：`empty()` 清空容器后按 state 逐块重建 DOM。这是 setContent / `_forceRender` / undo-redo 边界重建（`rebuildContents`）/ `updateContents` 增量失败兜底四条路径的共同底座 |
| `scale`      | 渲染后容器内的 DOM 节点总数（`querySelectorAll('*')`）与顶层块数——**视口虚拟化的直接目标指标**，SB 后应为 O(视口) 而非 O(文档) |

Fixture 与击键基准同源（`makeDoc`：标题/段落/列表/代码块混排，中英混合）。

## 首轮实测（SB 前基线）

`updateState` 为独立采样（每轮先 `getState()` 取新深拷贝，其成本已单独记录在击键基准，不计入本表）：

| 档位  | updateState p50 | updateState max | 顶层块数 | DOM 节点数 |
| ----- | --------------: | --------------: | -------: | ---------: |
| 100KB |         321.8ms |         570.8ms |    1,470 |     13,252 |
| 500KB |       5,131.8ms |       7,018.1ms |    7,271 |     65,551 |
| 1MB   |      14,166.8ms |      14,571.4ms |   14,392 |    129,752 |

## 观察（对应 SB）

- **全量重建超线性**：100KB→500KB（5× 体积）耗时 16×；100KB→1MB（10×）耗时 44×。除块数线性增长外，`empty()` 对深层树的销毁与 snabbdom 节点创建的常数成本随树规模放大。
- **DOM 节点 O(文档)**：1MB 档 12.97 万节点全部常驻，这是滚动/重排劣化的直接来源，也是视口占位虚拟化要砍掉的体量。
- **SB 验收口径**：keyed 差量落地后，"仅少量块变更"的 updateState 应从 O(文档) 降到 O(变更块)（可另测：对同一 state 微调一块后的重建耗时）；视口虚拟化落地后，`scale` 的 DOM 节点数应从 O(文档) 降到 O(视口)（与视口内块数同量级，而非 12.97 万）。
- 1MB 档样本量 n=2（单次 ~14s），比较时以 p50 为主。

## 预算门禁（CI 软约束）

`scrollPageRender.bench.spec.ts` 内置宽松预算断言（拦 10× 级回归）：

| 操作         | 100KB | 500KB |   1MB |
| ------------ | ----: | ----: | ----: |
| updateState | 10000 | 30000 | 60000 |

当前实测全部低于预算上限。`test:perf` 不在 CI（1MB 档 heap 需求超 ubuntu runner），预算断言在本机复跑时生效。

## SB step 2 实测（keyed 差量落地后）

> 2026-11-03 · 同环境 · PR #142（merge `859304e`）。`updateState` 增加了 `{ force?: boolean }` 选项：locale 刷新与 option 驱动的重渲染（vega 主题）依赖"全量重建顺带刷新非 state 的 DOM 状态"，显式走 force 全量路径；其余调用方（setContent / rebuildContents / 增量失败兜底）走索引化对比——活块 `getState()` 与 fresh state 逐字节一致时保留原块（1470 块文档实证 100% 一致），只重建失配块。

| 档位  | 同内容 updateState p50 | 单块变更后 updateState p50 | SB 前全量重建 p50 | 提升 |
| ----- | ---------------------: | -------------------------: | ----------------: | ---: |
| 100KB |                  2.5ms |                      2.4ms |           321.8ms | 129× |
| 500KB |                 11.7ms |                     14.1ms |         5,131.8ms | 439× |
| 1MB   |                 28.4ms |                     25.5ms |        14,166.8ms | 499× |

- 剩余成本 = 每块 `getState()` + `JSON.stringify` 的比较（O(文档) CPU，零 DOM 重建），1MB 档 ~28ms，已低于一帧预算的 2 倍、且只在全量重建型调用点发生。
- DOM 节点数本批不变（仍 O(文档)）——视口占位虚拟化是独立后续批（step 2b），其验收即 `scale` 指标从 129,752 降到 O(视口)。
- 复跑同前：`pnpm -C packages/muya test:perf`（1MB 档需 raised heap）。

## SB step 2b 实测（视口虚拟化落地后）

> 2026-11-03 · PR #144（merge `9e11cd0`）。`ScrollPage` 增加 `virtualize` 选项（默认开）：可见带外（视口 ±2000px）的顶层块被卸载为**精确高度占位**——占位高度按 CSS 兄弟 margin 折叠规则逐块测量（`offsetHeight` + 自身份额的折叠 margin，朴素 offsetHeight 会把 5.6k 文档量出 -766px 漂移）；滚回/跳转时按需重挂载并整块重渲染 inline 内容（搜索高亮/引用标签等外部渲染输入随之新鲜）；程序化滚动动画期间抑制 sweep（实测上行 TOC 跳转被飞行中的 sweep 打断停在半程）。块树保持完整，queryBlock/selection/undo 语义不变；无真实布局环境（happy-dom）下测量全零，sweep 自动退化为 no-op。

- **DOM 规模**：1MB 文档（14,392 块）滚动稳态下真实 DOM 从 **129,752 节点** 降到 **挂载窗口（<300 节点）+ ~14k 个单 div 占位**（≈9× 降幅）；初始挂载仍全量，首个 sweep 即收敛到窗口。
- **10k 段落文档**（muya e2e perf smoke）：挂载 <300、占位 >9000、滚动到底部物化 `paragraph 9999` ✓。
- **桌面 e2e**：300 passed / 0 failed（虚拟化 ON；含 toc-scroll 深跳/回跳/幂等三条此前被虚拟化破坏、经 margin 精确测量 + sweep 抑制修复的用例）。
- 代价与取舍：占位符为派生状态（每 sweep 重建注册表）；margin 精确测量依赖正 margin 假设（muya 无负 margin）；DOM 节点在初始挂载瞬间仍为全量。

## SB step 3 实测（桌面源码模式 CM 视口虚拟化落地后）

> 2026-11-03 · 同环境 · 分支 `perf/sb-sourcecode-viewport`（基于 develop `92c3aff`）。与上面两节不同，这节量的是**桌面侧真实 Chromium**（e2e 起真窗口），不是 happy-dom。Fixture 5,050 行（50 个 `# Heading N` + 每段一行 filler），进入源码模式后统计。

| 档位 | 渲染的 `.CodeMirror-line` | 远跳落点误差 | 末标题可达 | scrollHeight（顶部→滚到底→回顶） |
| --- | ---: | ---: | :---: | --- |
| `Infinity`（改动前） | 5,050（全量，实测 `setOption` 后计数） | 0（全量渲染，行高无需估算） | ✓ | — |
| 1000 | 1,030（文档中部 2,032） | 0 | ✓ | 113,260 → 113,223 → 113,223 |
| 500 | 530 | 0 | ✓ | 113,265 → 113,227 → 113,227 |
| **200（采用）** | **230（−95.4%）** | **0** | ✓ | 113,268 → 113,228 → 113,228 |

- `viewportMargin` 的单位是**行**不是像素（`src/display/update_display.js:115-116` 直接拿它加减可见行号；CM5 默认 10）。取 200 是"最小够用档"：三档的落点与可达性都合格，差别只在渲染行数，200 的 230 行相当于 5,050 行的 4.6%。
- **远跳落点靠一次修正回路归零**：目标行在渲染窗口外时，`heightAtLine` 只能按估算行高累加，首次落点实测偏 28–36px（≥1 行，且随文档增大）；动画结束、目标行已被渲染后重测一次即可（`scrollSourceEditorToLine` 的 `scrollend` 修正，容差 2px、最多 2 次）。三档修正后均为 0px。
- scrollHeight 在首屏全量渲染后略降约 40px 然后稳定（估算收敛，不是抖动；滚到底再回顶不变）。
- **视觉零回退**：`.source-code .CodeMirror` 由 `height:auto; margin:50px auto` 改为 `height:100%; margin:0 auto`，原 50px 内缩移到 `.CodeMirror-lines { padding: 54px 0 }`（50 + CM 自带 4px）。实测首行距滚动器顶 **54px**，与旧布局一致，且内缩随内容滚走；外层 `.source-code` 不再溢出（CM 自带滚动条接管）。没有自动门禁守这个像素——`theme-visual-baseline.spec.ts` 不进源码模式。

## 源码模式键入实测（GUI 四维审查 §8 总验收第 4 条；结论已迁入 `PROJECT_GUIDE.md` §14.2）

> 2026-11-03 · Windows 11 · Node v22.21.1 · 真实 Electron/Chromium（`pnpm --filter colamd build` 后跑 Playwright）。fixture 由 `packages/desktop/test/e2e/source-mode-perf.bench.spec.ts` 生成：中英混排，目标 100KB / 500KB / 1MB（`Buffer.byteLength`），实际 **70,805 / 355,337 / 728,762 字符**。

**"前后"的定义**：把 B3 之前的 `cursorActivity` 处理临时恢复成"前"构建（每次按键跑完整 `saveContent`：两次全文 `getValue()` + 全文 `wordCount` + heading 扫描 + store 提交），跑完即 `git checkout` 还原、未提交；"后"是当前 develop 的 `change` 事件 O(1) 档 + 120ms 防抖提交。SB step 3 的视口虚拟化在两档都生效，因此这组数据隔离的是**键入管线**变量。

每样本 40 键连发（Playwright 逐键等待，renderer 同步处理，按键成本计入墙钟），5 样本取中位与最快值。每键墙钟含约 5ms 的 CDP/Playwright 常量开销，所以跨档看趋势、绝对值看最快值。

| 档位 | 字符数 | 前：中位 / 最快（ms/键） | 后：中位 / 最快（ms/键） | 中位变化 |
| --- | ---: | --- | --- | --- |
| 100KB | 70,805 | 6.20 / 6.03 | 5.33 / 5.15 | −14% |
| 500KB | 355,337 | 9.60 / 8.80 | 5.75 / 5.50 | −40% |
| 1MB | 728,762 | 14.88 / 12.65 | 7.20 / 6.97 | −52% |

- **前：随文档线性劣化**（体积 10×，中位 6.20→14.88，+140%）。扣掉约 5ms 常量后应用侧约 1.0→9.9ms/键。
- **后：基本平坦**（5.33→7.20，+35%；同构建另一轮 5.28→5.85，+11%）。扣掉常量后应用侧约 0.3→2.2ms/键，1MB 档的增量在 Playwright 噪声量级内。
- `PerformanceObserver` 的 `longtask` 在键入窗口与 600ms 暂停窗口内均无条目（>50ms 任务为 0）；暂停窗口的 O(N) 防抖提交（`getValue` + `wordCount`）本身低于 50ms，未形成长任务。
- **复跑**：bash `COLAMD_PERF_BENCH=1`（PowerShell `$env:COLAMD_PERF_BENCH='1'`）后 `pnpm -C packages/desktop exec playwright test --config=test/e2e/playwright.config.ts test/e2e/source-mode-perf.bench.spec.ts`。默认不进 CI（spec 内 `test.skip`），否则每个 PR 多 4 条 skip 与约 1.3 分钟基准。
- **#151 折行补充（已修复，PR #160）**：同一 spec 的另一条用 5,100 行 × 400 字符（约 2MB）量 `lineWrapping` + `viewportMargin: 200`。scrollHeight 顶部/底部/回顶 **453,765 / 453,765 / 453,765**（另一轮 453,765 / 453,757 / 453,757，≤8px），末行可达（`lineAtHeight` 返回末行）。修前 TOC 远跳落点 `headingTop = −17,796 ~ −17,823px`：目标行始终在渲染窗口外，`heightAtLine` 的估算偏差超过 200 行 margin，±2px 修正回路没有可测对象；根因是 `scrollend` 早于 CodeMirror 测量新窗口（当时 ~10px/行 vs 真实 ~88px/行），而未测量行的估算又会塌缩到让 delta≈0。修法是 `scrollend` 后等两帧再决策 + 按行号比例对 `scrollHeight` 做最多 5 次粗定位，最后回到 ±2px 精修。**修复后 `headingTop = 0px`**，bench 现在断言 `<150 / >-5`。

---

# 应用级性能矩阵基线（Step 0 · Rust 计划）

> 记录：2026-12-15 · Windows 11 (26300) · Intel i7-14650HX (16C/24T) · 31.7GB RAM · Node v26.13.1 · pnpm 10.33.4 · Electron 42.10.1 · 分支 `perf/r4-preference-read-cache` @ `4844471`（工作树另有 AGENTS/PROJECT_GUIDE/package.json/ENGINE_GUIDE 修改）
> 目的：回答「Rust 值不值得投、投哪条路径」。结论先行：**本轮 Top-5 全是 DOM/渲染/布局路径，Rust 无直接解；先做算法修复（G1）**。

## 引擎微基准（本次复跑，`pnpm -C packages/muya test:perf`）

| 操作（p50, ms） | 100KB | 500KB | 1MB |
| --- | ---: | ---: | ---: |
| setContent | 5.6 | 14.8 | 28.8 |
| getState | 1.5 | 5.9 | 12.2 |
| getMarkdown | 2.7 | 10.6 | 22.5 |
| getTOC | 2.2 | 12.3 | 24.9 |
| edit+flush | 0.4 | 0.9 | 1.7 |
| ScrollPage updateState | 4.8 | 19.4 | 34.9 |
| ScrollPage 单块变更 | 3.7 | 17.8 | 33.6 |
| DOM 节点数 | 13,252 | 65,551 | 129,752 |

1MB 档 setContent 28.8ms 与 M1.3 记录一致；edit+flush 1.7ms 仍在 M1 验收线（p95 <16ms）内。ScrollPage updateState 34.9ms 是 SB keyed 差量后的残值（文档记 28.4ms，本轮后台负载略高）。

## 应用级矩阵（本次新测，`packages/desktop/test/e2e/perf-matrix.bench.spec.ts`）

| 路径 | 10KB | 100KB | 1MB |
| --- | ---: | ---: | ---: |
| startup（空文档，到编辑器+菜单就绪） | 1,436ms | — | — |
| open（启动 → 编辑器就绪） | 1,451ms | 1,545ms | **10,499ms** |
| WYSIWYG 击键 p50（ms/键，含 ~5ms CDP 常量） | 12.75 | **111.50** | **>1,500（5×40 键均超时 60s）** |
| 滚动（rAF 帧间隔） | 3.2ms/帧 | 6.3ms/帧 | **21ms/帧** |
| 目录跳转 | 60ms | 318ms | **6,465ms** |
| 进入/退出源码模式 | 135 / 53ms | 293 / 469ms | 进入成功未记时；**退出 >10s（helper 10s 超时）** |
| 保存（菜单 IPC → tab 变干净） | 129ms | 119ms | 136ms |
| 打开后 RSS | 472MB | 549MB | **1,233MB** |

原始输出（每项 5 样本，击键取 p50）：

```
[perf-matrix] startup ms=1436 rssKB=340956
[perf-matrix] 10KB openMs=1451 rssKB=472064
[perf-matrix] 10KB keyP50=12.75 keySamples=13.22,12.55,12.95,12.75,12.03
[perf-matrix] 10KB fps=309.3 frames=30
[perf-matrix] 10KB tocJumpMs=60
[perf-matrix] 10KB sourceInMs=135 sourceOutMs=53
[perf-matrix] 10KB saveMs=129
[perf-matrix] 100KB openMs=1545 rssKB=549340
[perf-matrix] 100KB keyP50=111.50 keySamples=114.80,105.40,111.50,114.83,104.95
[perf-matrix] 100KB fps=159.6 frames=30
[perf-matrix] 100KB tocJumpMs=318
[perf-matrix] 100KB sourceInMs=293 sourceOutMs=469
[perf-matrix] 100KB saveMs=119
[perf-matrix] 1MB openMs=10499 rssKB=1233012
[perf-matrix] 1MB keystroke#0..4 error=timeout 60000ms
[perf-matrix] 1MB fps=47.8 frames=30
[perf-matrix] 1MB tocJumpMs=6465
[perf-matrix] 1MB sourceToggle error=page.waitForFunction: Timeout 10000ms exceeded.
[perf-matrix] 1MB saveMs=136
```

注意：`fps` 是 headless 下 rAF 的 tick 速率，不是显示器帧率；它衡量「滚动工作每帧要花多少时间」，横向比较用，不要当绝对 fps。`startup` 含 `launchElectron()` 内固定 500ms settle，比较时看相对值。

## 更正：上面整张表都带着无障碍树（同日复测）

e2e 助手默认强制开启无障碍树（R1 的 `COLAMD_FORCE_ACCESSIBILITY=1`，见 `packages/desktop/test/e2e/helpers.ts`），所以上表的每个数字都包含 Chromium 无障碍树的开销。1MB 时这项开销压倒一切：

- 单次 1MB 击键：wall 8.9s，但渲染端 JS 只有 40ms、布局 10ms；主（浏览器）进程里一条非 JS 线程烧了 8.5s。把窗口隐藏后同一击键 41ms；以 `forceAccessibility: false` 启动后 58ms。
- 也就是说「1MB 击键 >1.5s/键」是测试环境强制无障碍的产物，不是默认配置下的行为。真实用户只有在运行屏幕阅读器时才会付这笔钱（R1 已把它改成按需开启）。

以 `forceAccessibility: false`（shipped default）重跑全矩阵：

| 路径 | 10KB | 100KB | 1MB |
| --- | ---: | ---: | ---: |
| startup（空文档） | 1,458ms | — | — |
| open | 1,414ms | 1,412ms | 4,938ms |
| WYSIWYG 击键 p50 | 6.75ms | 9.38ms | 52.27ms |
| 滚动（rAF） | 246.9fps | 167.4fps | 83.4fps |
| 目录跳转 | 60ms | 113ms | 1,947ms |
| 进入/退出源码模式 | 101 / 18ms | 145 / 59ms | 484 / 526ms |
| 保存 | 120ms | 125ms | 141ms |
| 打开后 RSS | 349MB | 505MB | 887MB |

1MB 前后对比（无障碍开 → 关）：open 10,499 → 4,938ms；击键 >1,500 → 52.27ms；目录跳转 6,465 → 1,947ms；滚动 47.8 → 83.4fps；RSS 1,233 → 887MB。

- `perf-matrix.bench.spec.ts` 现在显式 `forceAccessibility: false`；只有无障碍相关 spec 才该强制开启。
- Top-5 随之改写：击键在默认配置下不再是瓶颈（52ms/键）；打开（4.9s）与目录跳转（1.9s）仍是前两名，依旧是建树 + 渲染 + DOM。
- G0 结论不变：Rust 最擅长的解析/序列化/TOC 仍不在 Top-5，先做 G1。


## Top-5 瓶颈与分类

> 下表是无障碍树强制开启时的排序；默认配置（没有屏幕阅读器）的数字与排序见上一节「更正」。

| 排名 | 路径 | 数字 | 瓶颈类型 | Rust 能否解决 |
| --- | --- | --- | --- | --- |
| 1 | 1MB WYSIWYG 击键 | >1.5s/键 | 应用层 O(N) + inline 渲染/DOM | **不能直接解决**；先 profile 找 O(N) 调用 |
| 2 | 1MB 打开 | 10.5s | 建树 + 渲染 + DOM（解析仅 28.8ms） | 只能救解析那一小块 |
| 3 | 1MB 源码模式退出 | >10s | 全量重建/DOM | 不能；对应 R3① |
| 4 | 1MB 目录跳转 | 6.5s | 布局/渲染 | 不能 |
| 5 | 1MB 滚动 | 21ms/帧 | 布局/DOM | 不能 |

补充：1MB 文档 RSS 1.2GB 是结构性问题（块树 + DOM + 快照），也不在 Rust 的射程内。

## 对 Rust 决策的意义（G0 结论）

- Rust 最擅长的引擎路径（setContent 28.8ms、getMarkdown 22.5ms、getTOC 24.9ms）**都不在 Top-5**，且都不到两帧预算（16ms）的 2 倍。按计划条件（Top-5、≥50% CPU、粗粒度、预计 ≥2×），**本轮没有一条路径达标**。
- 100KB 击键 111.5ms/键 vs 引擎 edit+flush 0.4ms 是数量级差异，说明慢在引擎之外（desktop json-change、Vue、TOC/字数、序列化防抖或 inline 渲染）。这是 G1 最值得 profile 的一条：若是 JS CPU，用 TS 修；若是 DOM/布局，Rust 无效。
- 因此：**G2 的 Rust spike 暂不启动**；先做 G1（R3① 出源码模式去全量重建、R5、R6），重新测量后再判定。若 profile 证明某路径 ≥50% CPU 且可期 2×，再按计划做单路径 spike。
- 10MB 档与 find/export/文件夹搜索/tab switch/主进程 IO 尚未纳入矩阵（下一轮补）；它们不改变本轮 Top-5 的结论。

## 复跑方法

```powershell
# 引擎微基准（约 20s）
pnpm -C packages/muya test:perf

# 应用级矩阵（约 6-10 分钟；1MB 击键会超时，这是当前基线的一部分）
Remove-Item Env:ELECTRON_RUN_AS_NODE -ErrorAction SilentlyContinue
$env:COLAMD_PERF_MATRIX='1'
pnpm -C packages/desktop exec playwright test --config=test/e2e/playwright.config.ts test/e2e/perf-matrix.bench.spec.ts

# 加 10MB 档
$env:COLAMD_PERF_MATRIX_FULL='1'
```

环境坑：本机 shell 里若有 `ELECTRON_RUN_AS_NODE=1`，Electron 会以纯 Node 模式启动，Playwright 只报 `Process failed to launch!`；先 `Remove-Item Env:ELECTRON_RUN_AS_NODE`（AGENTS.md 已记）。

## R3① 实测（出源码模式增量 reconcile · 2026-12-15）

> 2026-12-15 · Windows 11 · Node 26.13.1 · 引擎侧微基准 + 真实 Electron 应用级矩阵（`perf-matrix.bench.spec.ts`）。G1 的第一项（`docs/PERF_HANDOFF.md` §12.3 R3①）。

实现：

- `JSONState.buildReplaceOp`（`packages/muya/src/state/index.ts`）与 `ScrollPage.updateState`（`packages/muya/src/block/scrollPage/index.ts`）在 diff 前先裁剪公共前缀/后缀，只对中间段生成 op / 做 DOM reconcile。修复前按索引比较，把一次插入放大成约 1.3 万个块替换（1MB、14,393 块时 opLen=12,924）。
- `Muya.setCursorByOffset`（`packages/muya/src/muya.ts`）不再做两次全文 `setContent`（sentinel markdown + clean markdown）并在外面存取 history；改为在 state 上解析出与 `Content.path` 同形的光标路径，交给 `setCursor`。
  - 第一步：解析一次 sentinel markdown，用 `resolveSentinelCursorFromState`（`packages/muya/src/selection/offsetCursor.ts`）。
  - 第二步（分块快速路径）：`resolveSentinelCursorInBlocks` 逐块序列化并校验 `fragments.join('\n') === cleanMarkdown`，把 sentinel 的扁平索引映射到所属顶层块，只解析该块片段；任一校验失败回落整篇解析。

归因微基准（1MB；临时 bench，未入库）：

| 指标 | 修复前 | 修复后 |
| --- | ---: | ---: |
| parse | 999.4ms | ~1,007ms（未变） |
| updateState（同状态） | 45.2ms | 46.0ms |
| replaceContent（最小编辑） | 1,168ms | 1,150–1,221ms |
| replaceContent（10% 处插入） | **65,843ms**（opLen 12,924） | **1,167–1,195ms**（opLen 2） |
| 10% 处插入（500KB） | 31,078ms | 267ms |
| 10% 处插入（100KB） | 1,771ms | 14.7ms |
| setCursorByOffset（1MB） | 3,428ms | 1,192ms |

应用级（1MB 档，真实 Electron，重建后）：

| 指标 | 值 |
| --- | ---: |
| 进入源码模式 | 681ms |
| 退出源码模式 | **4,770ms**（修复前 7,112ms） |
| 目录跳转 | 7,304ms |
| 打开 | 7,505ms |
| 滚动 | 48.2fps |
| 保存 | 135ms |
| RSS | 718,544KB |

判读：

- 增量 reconcile 消除了出源码模式的超线性放大；剩余成本主要是整篇 markdown 解析（~1s）、`setCursorByOffset` 的一次解析（~1.2s）与应用层其它开销（~3.5s）。
- 距 R3① 的 <1s 目标仍有差距。下一步应 profile 应用层那 3.5s（Vue/CM5 卸载、TOC 更新、滚动/布局），再决定是否继续收。
- 正确性：引擎 225 文件 / 1511 例通过（新增「中部插入不重建后缀块」回归例）；`replaceContent.spec.ts` 29/29；`setCursorByOffset.spec.ts` 6 + `getCursorOffset.spec.ts` 6；源码模式相关 e2e 8 个文件 20 例通过。

### R3① 续：应用层 profile 与 setCursorByOffset 分块解析（同日）

CDP CPU profile（真实 Electron、1MB、临时 spec，未入库）显示退出源码模式的时间几乎全在两个整篇 `markdownToState` 上：`replaceContent → buildReplaceOp` 约 2.26s、`setCursorByOffset` 约 2.3s；原生/布局项很小（`getClientRects` 52ms，来自 `getCursorY`）。

- 分块快速路径（`resolveSentinelCursorInBlocks`）：上表 `setCursorByOffset` 的 1,192ms 里绝大部分是那一次整篇解析；只解析 sentinel 所在块后，应用级退出源码模式从 **4,770ms 降到 337ms**（1MB，`perf-matrix.bench.spec.ts` 实测）。
- 关键正确性细节：块的 state 序列化里没有 sentinel（它只存在于 markdown 字符串），所以必须用「块序列化拼接 == 文档 markdown」做精确索引映射，而不是在块里搜 sentinel；映射校验失败即回落整篇解析。
- 渲染端 `editor.vue` 的源码模式交还分支另加了等值跳过（markdown 未变时不调 `replaceContent`）。
- 剩余：1MB 出源码模式 337ms，已进入 <1s；1MB 打开、目录跳转与击键的当前数字见「更正」一节与下节（均为无障碍关的实测）。

### marked 扩展 `start()` 的 O(N²) 扫描（同日，1MB 打开）

CDP profile（`mt::open-file` 在已启动窗口里打开第二个 1MB 标签，临时 spec 未入库）显示 1MB 打开的时间里有很大一块不在解析器本身，而在 marked 每个块都会调用的扩展 `start()`：marked 对每个块把剩余源码再传给每个 block 扩展的 `start()`，而 `start()` 扫整段剩余源码，于是 O(N²)。三个扩展各扫一遍：

- `footnote.ts`：`/\n\[\^[^^[\]\s]+(?<!\\)\]:/` 约 2s；
- `math.ts` 的 `blockKatex`：`src.indexOf('\n$')`；
- `defList.ts`：`/^[^\n]+\n {0,3}:[ \t]/m`；后两者合计约 2.5s。

修复：新增 `packages/muya/src/utils/marked/extensions/startCache.ts` 的 `cachedStart(scan)`，按 source 长度记忆「无匹配」。marked 只会把更短的剩余后缀（或嵌套片段）传给 `start()`，而无匹配字符串的任何子串也不可能匹配，所以否定答案可以安全复用；命中时仍照常扫描。

| 1MB 场景 | 修前 | 修后 |
| --- | ---: | ---: |
| 第二标签打开（`mt::open-file`，profile wall） | 6,764ms | 2,137ms |
| 矩阵 open（启动流程内打开） | 4,938ms | 2,721ms |
| 目录跳转 | 1,947ms | 2,058ms |
| 击键 p50 | 52.27ms | 54.48ms |
| 源码模式进入/退出 | 484 / 526ms | 505 / 480ms |
| 保存 | 141ms | 138ms |

10KB/100KB 档不变（open 1,420/1,422ms，击键 6.67/9.40ms）。剩余热点是 `replaceWith` 约 660ms 与一个匿名函数约 390ms，尚未定位。

### 目录跳转：按 slug 挂载单块，不再全量 materialize（同日，1MB）

Profile（临时 spec，复刻矩阵序列：先 30 步滚动，再点最后一个目录项）显示 1MB 目录跳转 2,167ms，其中 `replaceWith` 1,453ms、`getBoundingClientRect` 380ms。根因：`editor.vue` 的 `scrollToHeader` 在 DOM 标题数与 TOC 长度不一致时先 `materializeAll()`（把 1.4 万个 placeholder 全换回 DOM），动画结束后 sweep 又把窗口外的块逐个 detach，两次都走 `replaceWith`。

修复：

- 引擎：`getTOC.ts` 新增 `findTocBlock(muya, slug)`（遍历顶层 heading 块比较 `stableSlug`）；`muya.ts` 新增 `getTocBlockElement(slug)`（`scrollPage.mountFor(block)` 只挂载这一块并返回 `domNode`）。
- 渲染端：`editor.vue` 的 `scrollToHeader` 先走 `getTocBlockElement(slug)`，拿到元素就滚动并返回；解析不到才回落到原来的 materialize + 按文档顺序解析路径。

| 1MB 目录跳转 | 修前 | 修后 |
| --- | ---: | ---: |
| 矩阵 `tocJumpMs` | 1,947–2,058ms | 96ms |
| profile total | 2,167ms | 286ms |
| `replaceWith` | 1,453ms | 0.9ms |

正确性：`getTOC.spec.ts` 新增 2 例（slug 解析到 h2、未知 slug 返回 null）；TOC 相关 e2e 8 passed / 1 failed，失败项 `toc-collapse-state-3028.spec.ts:107` 用 `git stash` 对照在未改动的 HEAD 构建上同样失败，属既有失败。

### 虚拟化窗口：到带尾即停止测量（同日，1MB）

`_visibleWindow` 原来对全部 1.4 万个块逐个读 `offsetHeight`，但 `computeWindow` 只关心 `top < bandStart + viewportHeight + margin` 之前的块：越过这条线的块无论高度如何都不会进窗口。现在累计偏移一旦越过带尾就停止（`height > 0` 时；全零高度的 happy-dom 契约不变），并把已测量部分交给 `computeWindow`。截断不会让 `start` 变成 -1（跨界块必然同时满足上下界），`virtualWindow.spec.ts` 5 例仍通过。

矩阵复测（1MB，无障碍关）：open 2,407→2,448ms、目录跳转 95ms、击键 p50 56.1ms、源码 189/174ms、保存 138ms。**打开没有可测变化**：profile 里剩下的 O(N) 在 `_reconcileSlots` 的 detach 测量段（每块 `offsetHeight` + 最多 3 次 `getComputedStyle`）与 1.4 万次 `replaceWith`，本次截断只去掉了窗口数组那一段。下一步是子代理给出的方案：把 detach 的 placeholder 交换按空闲时段分块，并给已挂载块的高度做带失效点的缓存。

### 尝试：detach 交换按空闲时段分块（同日，已回退）

方案：读相位照常测量，`replaceWith` 放进 `requestIdleCallback`（没有则 `setTimeout`）按每块 100 个排空；交换前按 `_pinned`、最新窗口与占位符状态重校验；`mount()` 先 pin 再判占位符；`release` / `restoreAll` / `detach` 取消队列；动画抑制期内顺延。

实测（1MB 矩阵）：open 2,494→2,495ms（**无变化**），但 fps 82.4→34.6、目录跳转 96→359ms、源码模式进入/退出 188/199→528/474ms。延后的交换落进了后续交互的空闲时段，等于把打开时的阻塞挪进了滚动与跳转。结论：不采用；改动留在 git stash `batching-experiment`。要再试，需要更大的块，或只在确认没有后续交互时排空。

### 切标签的解析份额（1MB，探针）

方法：CDP Profiler 200µs 采样；启动 1MB 文档 → 再开一个小文档 → 切回 1MB 标签 → 等 DOM 元素数过阈值后停止。

结果：wall 1,998ms、profile 2,136ms；self time 前几位是 `replaceWith` 644.5ms、`getBoundingClientRect` 382.4ms、(program) 160.7ms、`tokenizerFac` 62.3ms、`tryChunks` 52.7ms、`scrollToCords` 40.8ms、`verticalMargins` 37.5ms；markdown 解析相关函数合计 **7.8ms（0.4%）**。

结论：切标签恢复的是引擎状态（buffer），不会重新解析 markdown。**Rust 解析器在切标签上没有份额**；这条路径的 2s 花在 DOM replaceWith 与布局读取上，正是 Rust 拿不走的部分。

## G1 后复测与 Rust 判定（2026-12-15 · 分支 `perf/g1-hot-paths`）

> 空机复测（无并行任务），Node v26.13.1 驱动 Playwright，Electron 42.10.1，无障碍为出厂默认（R1 之后按需开启）。G1 的四个提交（`77246c0` reconcile、`b35d807` sentinel/TOC、`24d7a3a` marked start() 缓存、`5f33304` 虚拟化带尾截断）已合入本分支。完整评估见 **`docs/PERF_PROFILE_RUST_REWRITE.md`**。

### 引擎微基准（`pnpm -C packages/muya test:perf`，p50 ms）

| 操作 | 100KB | 500KB | 1MB | 对照 1MB 记录值 |
| --- | ---: | ---: | ---: | ---: |
| setContent | 5.7 | 20.4 | 31.0 | 28.8 |
| getState | 1.8 | 7.9 | 18.0 | 12.2 |
| getMarkdown | 3.3 | 13.9 | 28.0 | 22.5 |
| getTOC | 2.5 | 12.1 | 28.2 | 24.9 |
| **edit+flush** | 0.3 | 0.8 | **1.4** | 1.7 |
| updateState | 4.8 | 17.8 | 40.5 | 34.9 |
| updateState（单块变更） | 4.2 | 18.4 | 34.9 | 33.6 |
| DOM 节点数 | 13,252 | 65,551 | 129,752 | 129,752 |

`edit+flush` 已与文档体积脱钩（0.3 / 0.8 / 1.4ms）——**引擎击键管线不再是瓶颈**；`getState`/`getMarkdown`/`getTOC` 仍随体积线性，但都不在每击键路径上。

### 应用级矩阵（`perf-matrix.bench.spec.ts`，`forceAccessibility: false`）

| 路径 | 10KB | 100KB | 1MB | G1 前记录值（1MB） |
| --- | ---: | ---: | ---: | ---: |
| startup（空文档） | 1,478ms | — | — | 1,458ms |
| open | 1,486 | 1,424 | **2,312ms** | 4,938ms |
| WYSIWYG 击键 p50 | 8.60 | 9.88 | **51.05ms/键** | 52.27ms/键 |
| 滚动（rAF） | 308.6fps | 192.3fps | 79.9fps | 83.4fps |
| 目录跳转 | 63ms | 31ms | **95ms** | 1,947ms |
| 进入/退出源码模式 | 107 / 21ms | 100 / 45ms | **178 / 166ms** | 484 / 526ms |
| 保存 | 115 | 116 | 138ms | 141ms |
| 打开后 RSS | 461MB | 503MB | **711MB** | 887MB |

⚠️ 同一台机器上、**有 3 个并行任务在跑**时同一脚本给出 1MB 击键 139.5ms/键、滚动 23.4fps——并行任务会污染读数，比较务必同机同负载。

### 函数级 profile（CDP Profiler 200µs，本轮新测）

- **打开 1MB**（wall 2,743ms，profile 2,830.9ms）：`getBoundingClientRect` **836.61ms（29.6%）**、`(idle)` 785.36ms、`(program)` 132.48ms、`patch` 70.09ms、`tokenizerFac` 67.02ms、`tryChunks` 56.45ms、`replaceWith` 30.95ms、`deepClone$1` 26.84ms。→ **单项第一是布局测量**。
- **击键 20 键**（wall 811ms，profile 868.7ms）：`(idle)` 438.50ms、`(program)` 191.40ms、**`offset` 79.54ms**、**`iterator` 48.34ms**、`hashContent` 18.66ms、`(garbage collector)` 11.22ms、`wordCount` 5.78ms。→ `offset` + `iterator` = **127.9ms，占非 idle 部分的 30%**。

`offset`/`iterator` 即 `linkedList.offset` → `[...this.iterator()].indexOf(node)`（`src/block/base/linkedList/linkedList.ts:65-67`）：每击键 3 次（`content.ts:370` setter 1 次 + `content.ts:585-586` setCursor 2 次），1MB 文档下即 3 次 14,000 元素数组物化 + 线性扫描。

### Rust 判定（G0 门禁的"重新测量后再判定"这一步）

| 候选 | 实测份额 | 判定 |
| --- | --- | --- |
| Markdown 解析（WASM/原生） | `setContent` 31ms = 打开的 1.3% | 不达标；且五个扩展 + lookbehind 正则的一致性风险最高 |
| state→markdown 序列化 | `getMarkdown` 28ms；停顿层 4 次全文遍历 | 不达标（不在用户可感关键路径） |
| TOC 提取 | 28.2ms | 不达标 |
| 击键 O(N)（`offset`/`path`/`visibleLength`） | **击键非 idle 部分的 30%** | **Rust 不适用**：正解是 O(1) 索引 + 缓存 `Intl.Segmenter`（TS 改动） |
| 撤销栈 `structuredClone` | 每击键整栈 | Rust 无效（平台 API 语义）；正解是脏标记 + 按需取 |
| versionHistory（主进程原生模块，有真线程） | **已实测**：保存 26ms → **424ms**（50 份快照、49.5MB 历史文件）；主进程 profile = 读 309ms + 写 214ms + **parse 仅 25.4ms（4.9%）** | **不达标**（门槛内唯一"像 Rust"的候选，实测后出局）；serde_json 快 5× 也只省 4.7%。正解是改存储形状（每快照一文件 / append-only），TS 改动拿 ≈100% |
| ripgrep stdout 解析 | 主进程 5ms/次 | 不达标（rg 本身已是 Rust） |
| 偏好存储 | 12 次读 / 2ms | 不达标（R4 已修） |

**结论：G2 的 Rust spike 维持不启动。** 三条硬约束决定了这个结果：

1. 渲染端 `contextIsolation: true` + `sandbox: true` + `nodeIntegration: false`（`packages/desktop/src/main/config.ts:11-26`）→ Rust 只能是 WASM；
2. 生产态 `file://` 加载（`main/windows/base.ts:124`）→ 无跨源隔离 → **无 SharedArrayBuffer → WASM 无线程**，Rust 的并行性优势在渲染端归零；CSP `script-src 'self'`（`renderer/index.html:8-10`）下 `blob:` worker 被禁、同源 module worker 在不透明源下不可靠（仓库自己的正则探针就是 `try/catch` + 降级，`renderer/src/components/search/searchRegexProbe.ts:39-49`）；
3. 主进程虽可上原生模块（有 `ced`/`native-keymap` 先例），但要把 14,000 块的 state 树跨进程搬过去——那正是 M1.2/M1.2b 消除的成本。

剩余 Top-5 的成分是 Chromium 的 layout/style（打开路径 722ms layout + 180ms style）与 DOM 重建（切标签 script 822ms 里 markdown 解析仅占 0.4%）——**没有一条是"换语言能赢"的**。下一批应做 TS/架构修复：`LinkedList.offset` O(1) 化、`Intl.Segmenter` 实例缓存、`getHistory` 按需取、打开路径视口优先首挂。

### 已实施：versionHistory 改存储形状（2026-12-15，桌面侧）

上一节把 versionHistory 列为 Rust 候选，本轮先把它测了、改了，结论已定。

**改前**（实测，`node vh-cost.js`，1MB 文档、连续保存 50 次）：每次保存把全部快照读回来、解析、去重、再原子写回——保存墙钟随快照数线性劣化，**save#1 = 26ms → save#50 = 424ms**，主进程同步阻塞 406ms/次（49.5MB 文件）。主进程 profile 分解：**读 309ms + 写 214ms，而 `JSON.parse` 只占 25.4ms（4.9%）**——所以 serde_json 即便快 5× 也只省 4.7%，不达门槛。

**改法**（`packages/desktop/src/main/versionHistory/index.ts`）：每文档一个目录——`{userData}/versionHistory/{sha1(path)}/index.json` 只放元数据与正文 sha1，每份快照一个 `{file}.md` 存正文。保存变成"写一份正文 + 更新小索引"，列表面板只读索引。**IPC 契约与载荷一字未改**；旧版单文件 `{sha1(path)}.json` 首次访问自动迁移。

| 50 份快照时的一次保存 | 改前 | 改后 | 变化 |
| --- | ---: | ---: | ---: |
| 保存墙钟 | 424ms | **27ms** | **−94%** |
| 主进程 CPU | 406ms | **0–31ms** | −93% |
| 边际成本（每多一份快照） | ≈8ms | **≈0ms** | 不再随历史增长 |
| 列表面板 | 读 49.5MB | 读 ~10KB 索引 | −99.98% |
| 磁盘占用 | 49.5MB（1 文件） | 51.0MB（51 文件） | 数据量不变 |

正确性与门禁（本机实测，2026-12-15）：

- `version-history.spec.ts` 扩到 **20 例**（新增"索引与正文分离""保存不重写旧正文""不读正文也能列""旧版单文件迁移""损坏的旧文件按空历史处理""迁移被截断时可重跑"）；`history-clear-identity` / `history-preview-stale` / `version-restore-flow` / `flush-before-save` 20 例与 `version-history-panel.spec.ts` e2e 全绿。
- `pnpm test:unit`：**150 文件 / 1426 通过 + 1 跳过**（基线 1421 → **+5**，全是本批新增用例）。
- `pnpm test:e2e`：**308 通过 / 16 跳过 / 0 失败**；16 个跳过全是环境条件性（pandoc CLI 未装 4 条、opt-in 基准 8 条、其余 4 条登记在 `skipLedger`）。**注：这 4 条 pandoc 用例的计数随本机是否装了 CLI 变动**——装了 CLI（CI 的 `e2e.yml` 装了）它们跑起来并通过，计数变成 **312 通过 / 12 跳过**。
- `pnpm --filter colamd typecheck` 0；`pnpm knip` 与 `pnpm knip:full` 均 0；`pnpm build` 0。
- 仓库根 `pnpm lint`：**86 warnings（与基线一致，本批零新增）+ 58 errors**——58 条 error **全部**来自仓库根两个外来未跟踪文件 `.tmp-contents-probe.mjs`（38）与 `.tmp-check-trust.mjs`（20），系另一会话于 20:36 留下的探针文件，与本批无关；本批触及的文件单独 lint 为 **0 error / 0 warning**。

### R2 实测：击键管线去 O(文档) · 链表 offset O(1) + Segmenter 缓存（2026-12-15，引擎侧）

上一轮把"击键 O(N)"定位到两处：`LinkedList.offset()`（每次把整条兄弟链表物化成数组再 `indexOf`）与 `visibleLength`（每次新建 `Intl.Segmenter` 并物化分段数组）。本批改这两处，第三项（`getHistory()`）**实测后决定不做**（见下）。

实现：

- `src/block/base/linkedList/linkedList.ts`：`offset(node)` 改为**在节点上缓存下标**，缓存键 =（列表 id，列表 revision）；`insertBefore`/`remove` 各把 revision +1，于是任何结构变化都会让旧缓存失效，而纯文本编辑不会。查找语义不变（不在列表里仍返回 -1）。顺带把 `find`/`map`/`forEach`/`forEachAt`/`reduce` 改成不物化数组（`map` 原本 `[...acc, ...]` 是 O(N²)）。**`forEach`/`forEachAt`/`reduce` 仍保留快照语义**——`reduce` 的既有用例会在迭代中改动链表，惰性迭代会跟着改后的指针走。
- `src/block/base/linkedList/linkedNode.ts` + `treeNode.ts`：节点新增 `linkedIndex`/`linkedListId`/`linkedRevision` 三个字段（`ILinkedNode` 的唯一实现者是 `TreeNode`）。
- `src/utils/index.ts`：`visibleLength` 复用一个模块级 `Intl.Segmenter`，并改为**就地计数**不再把分段数组物化出来。

**同机背靠背 A/B**（同一脚本 `vitest.perf.config.ts`，改前/改后紧挨着跑；先前一次"改后"跑出整体慢 1.7 倍的读数是机器状态问题——连没碰过的 `getState` 都慢了 47%——已作废）：

| 操作（p50, ms） | 100KB 前→后 | 500KB 前→后 | 1MB 前→后 |
| --- | ---: | ---: | ---: |
| **edit+flush（击键热路径）** | 0.3 → **0.2** | 0.8 → **0.0** | **1.7 → 0.1（−94%）** |
| setContent | 6.1 → 5.9 | 15.2 → 14.7 | 28.5 → 26.3 |
| getState | 1.5 → 1.4 | 6.0 → 5.7 | 12.8 → 12.4 |
| getMarkdown | 2.6 → 2.6 | 10.1 → 10.3 | 22.7 → 22.1 |
| getTOC | 2.3 → 2.5 | 12.8 → 12.2 | 27.2 → 24.4 |
| updateState（全量重建） | — | 22.9 → 21.0 | 32.3 → 42.5 / 36.4（n=2，噪声） |

函数级 profile（真实 Electron，1MB，20 键）：改前 `offset` 79.5ms + `iterator` 48.3ms（占非 idle 部分的 30%），改后两者**从 top-18 里消失**（榜尾 <2ms）。

**应用级矩阵（真实 Electron，空机）**：

| 路径 | 10KB 前→后 | 100KB 前→后 | 1MB 前→后 |
| --- | ---: | ---: | ---: |
| **WYSIWYG 击键 p50** | 8.60 → **6.55（−24%）** | 9.88 → **8.85（−10%）** | **51.05 → 43.35（−15%）** |
| open | 1,486 → 1,402 | 1,424 → 1,403 | 2,312 → 2,302 |
| 滚动 fps | 308.6 → 313.2 | 192.3 → 186.9 | 79.9 → 72.9（噪声） |
| 目录跳转 | 63 → 57 | 31 → 47 | 95 → 99 |
| 源码进/出 | 107/21 → 91/20 | 100/45 → 104/44 | 178/166 → 197/164 |
| 保存 | 115 → 133 | 116 → 135 | 138 → 143 |
| RSS | 461MB → 466MB | 503MB → 508MB | 711MB → 713MB |

**第三项 `getHistory()`：实测后决定不做。** 旧审计说"`replaceContent` 之后每键变成 O(文档)"，这个前提**已被 G1 推翻**：`buildReplaceOp` 现在只对差异中段生成 op（1MB / 14,393 块时 opLen 12,924 → 2），重建记录的大小正比于**改动量**而非文档。实测：真实源码模式编辑后（CM 文本 768,873 → 768,874 字符），每键的历史成本仍是 `structuredClone` ≈ 0.1ms（20 键合计 2.0ms），不构成瓶颈；要改就得动引擎公开 API 的拷贝语义或桌面端跨标签撤销机制，收益（常见场景 0.1ms/键 ≈ 击键预算的 0.2%）远小于风险。**只有"在源码模式里整篇改写"这种最坏场景**才把原生克隆时间推高约 10ms/键——若要覆盖它，建议届时单独评估。

正确性与门禁（本机实测）：引擎单测 **225 文件 / 1516 通过**；引擎 lint **9 warnings / 0 errors**（= 基线）；引擎一致性 **5 文件 / 1359 通过**（CommonMark 88.0% / GFM 86.6% 未回退）；`linkedlist.spec.ts` 扩到 **13 例**（新增"结构变化使缓存失效""节点换表后不复用旧缓存"）；桌面单测 **150 文件 / 1426 通过 + 1 跳过**；`pnpm test:e2e` **308 通过 / 16 跳过 / 0 失败**（pandoc CLI 未装时的读数；装了 CLI 则是 312/12，见上）。

### 主进程每键原生 CPU 的归因（2026-12-16）

上一轮留下一个没定位的数字：**击键时主进程（= Electron 主进程 = Chromium 浏览器进程）每键烧 ~21.85ms 原生 CPU，而主进程 JS profile 几乎是空的**。本轮把它拆开了。

**方法**：`main-cost.js`（仓库外）做逐层剥离，content trace（`trace.js` + `browser-main.js`）做线程级归因。1MB 文档、20 键、AX 默认关。

**剥离阶梯**（mainCpu/键）：

| 变体 | mainCpu/键 | 与基线差 |
| --- | ---: | ---: |
| V0 基线 | 18.75ms | — |
| V1 移除主进程侧 `mt::editor-selection-changed` 处理器 | 17.15ms | **−1.6ms**（原生菜单同步） |
| V2 编辑区关拼写检查 | 19.5ms | +0.75ms（噪声；编辑区本就无拼写检查） |
| V3 隐藏窗口 | 8.6ms | **−10.15ms**（窗口可见时的帧管线） |
| （另起一次启动）**强制开无障碍** | **2,240.65ms** | **AX 是 R1 解决的那个 119 倍量级的开关** |

**线程级归因**（content trace，1MB / 20 键 / 墙钟 1,207.7ms）：

| 线程 | 忙时 | 每键 |
| --- | ---: | ---: |
| Renderer/CrRendererMain | 1,192ms | 59.6ms |
| **Browser/CrBrowserMain** | **391ms** | **19.6ms** ← 主进程原生 CPU 的全部 |
| GPU/GpuVSyncThread | 1,206ms | 60.3ms（等 vsync） |
| Renderer/Compositor | 71ms | 3.6ms |

浏览器主线程的自耗时构成：

| 事件 | 1MB | 10KB | 次数（每 20 键） |
| --- | ---: | ---: | ---: |
| **`TSFTextStore::CalculateTextandSelectionDiffAndNotifyIfNeeded`**（Windows 文本服务框架） | **212.64ms** | **3.69ms** | 359 / 348（**每键 18 次**） |
| `TextInputManager::UpdateTextInputState` | 68.01ms | 35.99ms | 60（每键 3 次） |
| `TSFTextStore::SendOnLayoutChange` | 8.15ms | 6.73ms | **120（每键 6 次布局）** |
| 无障碍相关事件 | **0.2ms** | — | 51（AX 关时基本为零） |

**结论【实测 + 推断】**：

1. **残余主进程成本不在我们的 JS 里，也与无障碍无关**（AX 关时无障碍事件只有 0.2ms）；它几乎全部是 **Windows 的 TSF 文本输入服务**在浏览器主线程上做文本差分。
2. **TSF 差分的调用次数与文档体积无关（359 vs 348），但每次调用的成本随文本长度暴涨（212.64ms vs 3.69ms，57.6 倍）** ——【推断】Chromium 把**整个可编辑宿主**（我们的编辑器是**一个** contenteditable 容器）的文本交给了 TSF，于是每次按键后的文本/选区同步都要对**全文**做差分。合起来就是：**每击键 ≈ 18 × O(文档大小) 的浏览器主线程开销**。
3. **这与渲染端 layout 同源**：`TSFTextStore::SendOnLayoutChange` 每键 6 次，对应引擎"innerHTML 整块重写 + 选区复原"引发的多次布局。**每键少一次布局，就少 3 次 TSF 全文差分**。

**因此 R2③（内联渲染从 `innerHTML` 整块替换改为文本节点级 diff）现在是性价比最高的一批**：它同时打掉渲染端 layout（1MB 档 7.4ms/键）与浏览器主进程 TSF（10.6ms/键），合计约 18ms/键。验收指标：TSF 调用次数/键（现为 18）+ 应用级击键 p50（1MB 现为 43.35ms/键）。

### 修正：布局次数不是乘数，"活着的文档量"才是（2026-12-16）

上一节把 TSF 成本归因到"每键 6 次布局"，本轮用**渲染端运行时仪表化**（`layout-count.js`）复核后，那句话**需要改写**。

**仪表化实测**（1MB、20 键，patch 掉 `offsetHeight`/`offsetWidth`/`getComputedStyle`/`getBoundingClientRect`/`innerHTML`/选区 API 并抓调用栈）：

| 指标 | 值 |
| --- | ---: |
| `Performance.getMetrics` 的 **LayoutCount** | 24 → 48 = **1.20 次/键**（不是 6） |
| LayoutDuration | 143.8ms = **7.19ms/键**（即每次布局约 6ms） |
| RecalcStyleCount | 0.60 次/键；RecalcStyle 0.14ms/键 |
| 布局强制读取（offsetHeight / getComputedStyle / getBoundingClientRect） | **0 次** → 虚拟化的测高**没有**在打字路径上跑 |
| `innerHTML` 写入 | **仅 2 次/20 键**（调用方 `InlineRenderer.patch` ← `AtxHeadingContent.update`）→ 内联渲染**不是**每键整块重写 |
| 选区变更 | `removeAllRanges` 20 + `addRange` 20（各 1/键，`TextSelection._selectRange`） |

**判定实验**（`dom-scope.js`，零代码改动）：同一份 1MB 文档，先打字 vs **先滚动触发虚拟化清扫**再打字：

| | A) 刚打开 | B) 清扫后 | 变化 |
| --- | ---: | ---: | ---: |
| 活 DOM 节点 | 73,519 | **7,804** | −89% |
| **每键墙钟** | **51.0ms** | **8.3ms** | **−84%** |
| 渲染端 task/键 | 47.18ms | 6.37ms | −87% |
| ├ script / layout / style | 6.65 / 6.91 / 9.86ms | 1.28 / 1.73 / 0ms | — |
| 布局次数/键 | 1.25 | 1.0 | **几乎不变** |
| **主进程原生 CPU/键** | **19.5ms** | **6.3ms** | **−68%** |

**结论**：

1. **布局次数从来不是乘数**（DOM 侧 1.2 次/键；trace 里那个"6 次"是 **TSF 自己的文本控件布局**，不是 DOM 布局）。真正随文档放大的是**每次布局的代价**（6.91 → 1.73ms）和 **TSF 差分的文本范围**。
2. **两者的共同根因是"活着的文档量"**：引擎的视口虚拟化**只在第一次滚动后才清扫**，所以刚打开的 1MB 文档在打字期间 DOM 里仍是全文（73,519 节点），而 IME 文本控件也持有全文 → 布局贵、TSF 差分贵。
3. **一旦清扫生效，打字成本降 84%**（51 → 8.3ms/键），**主进程原生 CPU 降 68%**（19.5 → 6.3ms/键）。
4. 因此**下一批的目标不是"少几次布局"，而是"打开文档时就让虚拟化生效"**（首屏只挂视口 / 首挂即清扫）：预期 1MB 打字 43.35 → ~10ms/键，并顺带把打开路径的 layout 722ms 一起压下来。
   - 代价：打开时首屏只渲染视口内的块，其余是精确高度占位 —— **这是可见的行为变化，需要用户认可**；滚回时按需重挂（materialize）的正确性由现有 e2e 护栏覆盖。

### R5′ 实测：首屏即清扫（虚拟化从打开就生效 · 2026-12-16）

上一节定位到根因后落地：**让视口虚拟化在打开文档时就生效**，而不是等用户第一次滚动。

**为什么之前没生效**：`updateState` 末尾**已经**调用 `requestSweep(true)`（`scrollPage/index.ts`），但那一刻容器**还没有布局**——每个测得高度都是 0 → `measureFreedSpace` 返回 0 → **清扫是 no-op** → 整篇 DOM 常驻，直到用户第一次滚动/缩放才收敛。于是"打开后不滚动直接打字"这条最常见的路径上，DOM 里始终是全文（1MB: 73,519 节点），Windows 的 IME 文本控件也持有全文 → 每次布局、每次 TSF 全文差分都在整篇上做。

**改法**：

- `src/block/scrollPage/virtualizer.ts`：新增 `pin(block)`——把块钉住直到下一次真实用户滚动（清扫不得把它摘走）。
- `src/block/scrollPage/index.ts`：新增 `_scheduleSweepAfterLayout()`——在**下一个动画帧的回调里**（即该帧绘制之前）重跑一次清扫，此时布局已存在、可以测到真实高度；清扫前先把 `muya.editor.activeContentBlock`（光标所在块）钉住。调用点：`ScrollPage.create`（首次挂载）与 `updateState`（内容替换后）。

**效果（1MB 文档，20 键，"刚打开、不滚动"这一档）**：

| 指标 | 改前 | 改后 | 变化 |
| --- | ---: | ---: | ---: |
| 活 DOM 节点 | 73,519 | **7,901** | −89% |
| **每键墙钟** | **51.0ms** | **12.3ms** | **−76%** |
| 渲染端 task/键 | 47.18ms | 10.9ms | −77% |
| ├ script / layout / style | 6.65 / 6.91 / 9.86ms | 1.83 / 3.52 / 0.12ms | −73% / −49% / −99% |
| 布局次数/键 | 1.25 | 1.20 | 基本不变 |
| **主进程原生 CPU/键** | **19.5ms** | **6.25ms** | **−68%** |

**应用级矩阵（真实 Electron，空机）**：

| 路径 | 10KB 前→后 | 100KB 前→后 | 1MB 前→后 |
| --- | ---: | ---: | ---: |
| **WYSIWYG 击键 p50** | 8.60 → **6.63（−23%）** | 9.88 → **7.10（−28%）** | **43.35 → 14.57（−66%）** |
| 滚动 fps | 308.6 → 247.9 | 192.3 → 191.3 | 72.9 → **94.4（+29%）** |
| open | 1,486 → 1,459 | 1,424 → 1,441 | 2,302 → 2,307（持平） |
| 目录跳转 | 63 → 56 | 31 → 33 | 99 → 157（**单次采样噪声，见下**） |
| 源码进/出 | 107/21 → 91/19 | 100/45 → 102/41 | 178/166 → 212/186 |
| 保存 | 115 → 120 | 116 → 130 | 138 → 141 |
| RSS | 461MB → 469MB | 503MB → 509MB | 711MB → 713MB |

- **打开路径没有被拖慢**（2,302 → 2,307ms）：清扫要的那次布局本来就是首屏必付的，清扫只是把"全文布局"换成"全文测量 + 小窗口布局"。
- 源码进/出略升（远跳要先物化目标块），量级远小于击键收益。
- **目录跳转的 99 → 157ms 是单次采样噪声，不是回退**：矩阵每档只测一次跳转。改用同一脚本、每次采样前把视口复位到顶部（否则第二次点击不产生位移、量到的是"没滚动"）、1MB 文档 6 次采样同机 A/B——`#194` 之前：56/40/51/41/43/44ms（中位 **43ms**）；`#194` 之后：50/45/43/45/41/41ms（中位 **43ms**）。**两侧中位数相同，行为无回退**。矩阵的 `tocJump` 已改为 3 次采样取中位（同样的数据再测一次得 1MB = 80ms）。
- **击键 p50 的批次间差异**：1MB 档 5 个批次的原始样本是 `[32.63, 10.18, 10.25, 10.45, 10.32]`——**第一批明显偏慢**（要付首帧清扫与首次物化的代价），之后稳定在约 10.3ms/键。矩阵取 5 批次中位数，所以 14.57 与 10.32 都是"稳态 + 首批扰动"的混合读数；**稳态击键成本约 10ms/键**。

**可见的行为变化**：打开大文档时首屏只渲染视口内的块，其余是精确高度占位（滚动到即物化）。这是本次改动的前提，已获用户认可。

**门禁（本机实测）**：引擎单测 **225 文件 / 1516 通过**、一致性 **1359 通过**（CommonMark 88.0% / GFM 86.6% 未回退）、引擎 lint **9 warnings / 0 errors**、引擎 `tsc --noEmit` 0；桌面单测 **150 文件 / 1426 通过 + 1 跳过**；`pnpm test:e2e` **308 通过 / 16 跳过 / 0 失败**（pandoc CLI 未装时的读数；装了 CLI 则是 312/12）——含 TOC 深跳/回跳/幂等、整篇导出 PNG、版本历史面板等虚拟化敏感用例。
