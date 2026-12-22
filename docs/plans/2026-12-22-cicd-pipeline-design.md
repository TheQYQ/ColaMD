# ColaMD CI/CD 强化设计

- 日期：2026-12-22
- 状态：已实现并合并（PR #227，2026-12-22，merge commit `1f40be0`）；`main` 分支保护已要求严格 up-to-date 的必需检查 `CI gate`（已用 `gh api` 核实）；实现计划见 `docs/plans/2026-12-22-cicd-pipeline.md`
- 存档说明：本文保留为设计阶段的历史记录；流水线现状以仓库当前配置与 `docs/HANDOFF.md` 为准。
- 工作分支：`ci/stronger-pipeline`（基于 `develop` `6ec2a70`）
- 相关约束：`AGENTS.md` 的四道本地门禁（fmt / clippy / test / build）继续有效，本设计只增强自动化，不放宽任何现有门禁。

## 1. 目标

把 ColaMD 的 GitHub Actions 从"能跑通"升级为覆盖格式、编译、测试、文档、依赖安全、许可证、覆盖率、工作流自身和 Windows 打包的强制质量门禁；发布必须建立在同一套 CI 全绿之上。

成功标准：

1. 每个 PR 以及 push 到 `main` / `develop` 都运行完整 CI；聚合的 `gate` job（check-run 名称 `CI gate`）是 `main` 分支保护的必需状态检查，红灯不能合并。
2. 发布 tag 必须先通过完整 CI，且 tag 版本与 workspace 版本一致；安装包附带 SHA-256 校验文件。
3. 每日自动审计依赖；新增漏洞、yanked、许可证或来源违规会失败；现有基线例外必须在配置中写明原因。
4. 文档中的 MSRV 与实际 lockfile 一致（1.98），并由 CI 的 MSRV 任务持续验证。
5. 新流水线在本地和 GitHub 上都通过，且不改变产品行为、不新增产品依赖。

## 2. 现状与基线

- 现有 `.github/workflows/ci.yml` 只有 fmt、clippy、test、build 四个 job，没有 `--locked`，没有文档、MSRV、未使用依赖、工作流 lint、覆盖率、安全审计，也没有安装包干跑。
- 现有 `.github/workflows/release.yml` 的版本默认值写死 `0.2.0`；直接 `cargo build --release`，没有先跑完整 CI，也没有校验 tag 与 workspace 版本一致，没有校验 tag 是否来自 `main` 历史，没有校验和。
- 仓库是公开仓库，默认分支 `main`。当前 `main` 保护只要求 PR，没有必需状态检查；`develop` 无保护。本次会把聚合 `gate` job（check-run 名称 `CI gate`）设为 `main` 的必需检查并启用严格 up-to-date。
- 本地 Rust 1.100.1；`cargo metadata` 显示 516 个包、6 个 workspace 成员；最高依赖 `rust-version` 声明为 1.91（`notify-types 2.3.1`），README/CONTRIBUTING 当时写 1.85。实现阶段 MSRV job 实测 1.91 失败：`azul-css 0.0.24` 未声明 `rust-version`，却使用了 1.98 才稳定的 `Option::map_or_default`；因此最终 MSRV 定为 1.98 并同步全部文档。
- 基线检查结果：
  - `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked`：通过。
  - `cargo machete`：通过，无未使用依赖。
  - `cargo audit`：2 个真实漏洞，均为 Linux-only 依赖链上的 `quick-xml 0.30.0`（`RUSTSEC-2026-0194`、`RUSTSEC-2026-0195`，修复版本 0.41.0；`zbus_xml 4.0.0` 要求 `^0.30`，当前 egui 0.29/accesskit 依赖链无法升级）。另有 7 个 unmaintained 警告 ID：`RUSTSEC-2025-0141`、`RUSTSEC-2024-0436`、`RUSTSEC-2026-0192`、`RUSTSEC-2024-0320`、`RUSTSEC-2026-0371`、`RUSTSEC-2026-0370`、`RUSTSEC-2026-0372`。
  - 许可证：允许宽松许可证（含 `MPL-2.0` 的 `azul-simplecss`、`BSL-1.0` 的 `clipboard-win` / `error-code`、`CC0-1.0`、`Unicode-3.0` 等）；6 个 workspace crate 只有 `license-file = LICENSE`（MIT + NO CLAUDE License，`MITNC-1.0`），未标记 `publish = false`，许可证检查会把它们当作未授权。
  - 依赖图有 44 个同名多版本 crate，并且 workspace 内有 path 依赖通配符；直接按默认 `deny` 会失败，需要显式策略并记录基线。
  - 覆盖率基线：本机 `cargo llvm-cov --workspace --locked --all-targets --summary-only` 测得 TOTAL 行覆盖 75.13%（22532 行，覆盖 16929 行），区域 76.22%，函数 79.65%。CI 阈值先设 `--fail-under-lines 75`；若 ubuntu 首次实测与 Windows 基线有差异，以 ubuntu 实测向下取整校正并记录，之后只升不降。

## 3. 文件布局

| 文件 | 动作 | 用途 |
|---|---|---|
| `.github/workflows/ci.yml` | 重写 | 主 CI、可复用 `workflow_call`、安装包干跑、聚合 `gate` job（check-run 名称 `CI gate`） |
| `.github/workflows/audit.yml` | 新增 | 每日依赖安全审计 |
| `.github/workflows/release.yml` | 重写 | 发布前完整验证、版本/tag 校验、安装包与校验和发布 |
| `.github/dependabot.yml` | 新增 | Cargo 与 GitHub Actions 自动升级 PR |
| `deny.toml` | 新增 | cargo-deny：advisories / bans / licenses / sources |
| `.cargo/audit.toml` | 新增 | cargo-audit 的基线漏洞忽略项 |
| `docs/plans/2026-12-22-cicd-pipeline-design.md` | 新增 | 本设计 |
| `docs/plans/2026-12-22-cicd-pipeline.md` | 新增 | 实现计划（下一步） |
| `Cargo.toml`、`crates/*/Cargo.toml` | 修改 | 声明 `rust-version = "1.98"`、workspace crate `publish = false` |
| `README.md`、`CONTRIBUTING.md`、`AGENTS.md`、`docs/HANDOFF.md`、`CHANGELOG.md` | 修改 | 同步 MSRV、门禁与流水线说明 |

不恢复已删除的 `docs/superpowers/`。

## 4. 主 CI：`.github/workflows/ci.yml`

### 4.1 触发器、并发与权限

- `on`：`push`（`main`、`develop`）、`pull_request`（`main`、`develop`）、`workflow_dispatch`、`schedule`（每周一 UTC 03:17，用于发现上游依赖/工具链漂移）、`workflow_call`（供发布工作流复用）。
- 顶层 `permissions: contents: read`，各 job 只申请必要权限。
- `concurrency`：`ci-${{ github.workflow }}-${{ github.ref }}`，`cancel-in-progress: true`，避免旧提交占用 runner。
- 全局 `env`：`CARGO_TERM_COLOR: always`、`RUST_BACKTRACE: 1`、`CARGO_INCREMENTAL: 0`。
- 每个 job 设置合理的 `timeout-minutes`（5–60 分钟），避免挂死。
- 所有解析依赖的 Cargo 命令加 `--locked`，保证 lockfile 一致、CI 结果可复现（`fmt`、`machete` 不涉及解析依赖）。

### 4.2 Job 清单

| Job | Runner | 内容 |
|---|---|---|
| `fmt` | ubuntu-latest | `cargo fmt --all -- --check` |
| `lint` | ubuntu-latest + windows-latest | Ubuntu 安装 GTK/Wayland/X11 依赖；`cargo clippy --workspace --all-targets --locked -- -D warnings` |
| `test` | ubuntu-latest + windows-latest | `cargo test --workspace --locked --all-targets --no-fail-fast`；`cargo test --workspace --locked --doc --no-fail-fast` |
| `test-release` | ubuntu-latest + windows-latest | `cargo test --workspace --release --locked --all-targets --no-fail-fast`；`cargo build --workspace --release --locked` |
| `build` | ubuntu-latest + windows-latest | `cargo build --workspace --locked` |
| `docs` | ubuntu-latest | `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked` |
| `msrv` | ubuntu-latest | 工具链 1.98.0，`cargo test --workspace --locked --all-targets --no-fail-fast`（验证声明的 MSRV 真能编译并测试） |
| `unused-deps` | ubuntu-latest | `cargo machete` |
| `workflow-lint` | ubuntu-latest | `actionlint` 校验所有 workflow |
| `coverage` | ubuntu-latest | `cargo llvm-cov --workspace --locked --all-targets --fail-under-lines 75 --lcov --output-path coverage/lcov.info`；始终上传 `coverage-lcov` artifact |
| `security` | ubuntu-latest | `cargo audit`（读取 `.cargo/audit.toml` 的基线忽略项）+ `cargo deny check`（`deny.toml`） |
| `installer` | windows-latest | 干跑 Windows 安装包：`cargo build --release --locked -p colamd-app --bin colamd`，安装 Inno Setup，按 workspace 版本运行 `packaging\windows\ColaMD.iss`，生成 `dist/SHA256SUMS.txt`，上传 `ColaMD-windows-installer-dry-run` artifact（发布 workflow 的 artifact 仍为 `ColaMD-windows-installer`，避免同一次 workflow run 中重名）；不发布 |
| `gate` | ubuntu-latest | `needs` 上面全部 job，`if: always()`；用 `gh api` 或等价方式检查所有 `needs` 结果为 `success`，否则失败。check-run 名称 `CI gate`，它是分支保护的必需检查 |

Ubuntu GUI 构建依赖沿用现有 `lint` job 的列表：`libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libgl1-mesa-dev pkg-config`。

### 4.3 缓存与工具安装

- Rust 缓存使用 `Swatinem/rust-cache@v2`，key 包含 runner OS 与 Rust 版本（默认行为即可）。
- 工具安装优先使用 `taiki-e/install-action@v2`（预编译，速度快）安装 `cargo-audit`、`cargo-deny`、`cargo-llvm-cov`、`cargo-machete`；如果某工具不被支持，再退回 `cargo install --locked` 或官方 release 二进制。`actionlint` 不被 `taiki-e/install-action` 支持，改为下载官方 `v1.7.9` Linux 二进制。工具版本在 workflow 中显式固定。
- `rust-toolchain` 继续使用 `dtolnay/rust-toolchain@stable`；MSRV job 使用 `dtolnay/rust-toolchain@1.98.0`。

### 4.4 聚合门禁

`gate` job 是所有 job 的汇总点，使用 `needs.*.result` 判断；任一 job 失败、取消或被跳过（预期之外）都视为失败。分支保护只要求 `CI gate` 这一个状态检查，后续新增 job 只需更新 `gate` job 的 `needs`，不需要改分支保护。

## 5. 每日审计：`.github/workflows/audit.yml`

- 触发：`schedule` 每日 UTC 03:23、`workflow_dispatch`、以及 `push` 到 `main` 且改动 `Cargo.toml` / `Cargo.lock` / `deny.toml` / `.cargo/audit.toml` / 该 workflow 自身时。
- 权限 `contents: read`；ubuntu-latest；`timeout-minutes: 30`；缓存 Rust 构建缓存。
- 步骤：checkout → 稳定版 Rust → 安装 `cargo-audit` / `cargo-deny` → `cargo audit` → `cargo deny check`（读取仓库根配置）。失败时 GitHub 会向维护者发送 workflow 失败通知；不自动创建 issue。

## 6. 依赖与许可证策略

### 6.1 `deny.toml`

- `[advisories]`：使用默认 RustSec 数据库；`yanked = "deny"`；`unmaintained = "all"`、`unsound = "all"`（cargo-deny 默认只把直接依赖的 unmaintained 当错误，这里显式设为 `all` 以覆盖传递依赖）；`ignore` 共享 `.cargo/audit.toml` 的 2 个 quick-xml 漏洞 ID（`RUSTSEC-2026-0194`、`RUSTSEC-2026-0195`），再加 7 个 unmaintained ID，共 9 项（每个写注释说明来源与原因：quick-xml 经 `zbus_xml` 仅在 Linux 传递依赖；unmaintained ID 来自 egui 0.29 / syntect / accesskit / rfd 的传递依赖，无可用升级，后续随依赖升级移除）。`unused-ignored-advisory = "warn"`，依赖升级后若忽略项失效会提示清理。
- `[licenses]`：`allow` 列出：`MIT`、`Apache-2.0`、`Apache-2.0 WITH LLVM-exception`、`BSD-2-Clause`、`BSD-3-Clause`、`ISC`、`Zlib`、`0BSD`、`BSL-1.0`、`CC0-1.0`、`Unicode-3.0`、`Unlicense`、`MPL-2.0`。`[licenses.private] ignore = true`，配合 workspace crate 的 `publish = false` 排除私有包。
- `[bans]`：`multiple-versions = "warn"`（基线已有 36 个同名多版本告警，先告警不阻塞；新增重复项在日志可见），`wildcards = "allow"`（workspace 内 path 依赖使用通配符），不启用 workspace 依赖重复检查。
- `[sources]`：只允许 `crates.io`；`unknown-registry = "deny"`、`unknown-git = "deny"`。
- 目标：`cargo deny check` 在当前 lockfile 上通过，且能拦住新的漏洞、yanked、许可证/来源违规。

### 6.2 `.cargo/audit.toml`

- `[advisories] ignore = ["RUSTSEC-2026-0194", "RUSTSEC-2026-0195"]`，仅这两个 quick-xml 漏洞。
- unmaintained 警告保持可见（cargo-audit 默认不因 warning 失败）；不把 7 个 unmaintained ID 静默掉 cargo-audit 的输出。

### 6.3 后续升级

Dependabot 开 PR 后由 CI 全量门禁验证；如果升级 egui/accesskit 或 `zbus_xml` 后 quick-xml 可升级，必须同时删除 `.cargo/audit.toml` 与 `deny.toml` 中对应的忽略项，不能保留过期例外。

## 7. 自动升级：`.github/dependabot.yml`

- `version: 2`。
- Cargo，目录 `/`，每周一 04:00（Asia/Shanghai）；分组规则把 minor/patch 更新合并为一个 PR（major 单独），`open-pull-requests-limit: 5`，commit-message prefix `deps`，label `dependencies`。
- GitHub Actions，目录 `/`，每周一同一时间，commit-message prefix `ci`。

## 8. 发布：`.github/workflows/release.yml`

- 触发：`push` tags `v*`、`workflow_dispatch`（`version` 输入可选，默认取 workspace 版本）。
- 顶层权限 `contents: read`；发布 job 单独 `permissions: contents: write`。
- Job `preflight`（ubuntu-latest）：
  - `checkout` `fetch-depth: 0`；
  - 读取 workspace 版本（`cargo metadata --no-deps --format-version 1` 或等价方式）；校验 semver 格式；
  - tag 推送时：tag 名必须为 `v<semver>` 且等于 workspace 版本；`git fetch origin main` 后验证 `GITHUB_SHA` 是 `origin/main` 的祖先，否则失败；
  - 手动触发时：输入为空则使用 workspace 版本；提供输入时校验 semver；
  - 输出 `version` 供后续 job 使用。
- Job `verify`：`needs: preflight`，`uses: ./.github/workflows/ci.yml`（复用完整 CI；CI 的 `installer` job 同时干跑安装包）。
- Job `windows-installer`：`needs: [preflight, verify]`，windows-latest，`timeout-minutes: 60`：
  - 稳定版 Rust + 缓存；`cargo build --release --locked -p colamd-app --bin colamd`；
  - 安装 Inno Setup 并以 `preflight` 输出的版本运行 ISCC；校验 `dist/*.exe` 存在；
  - 生成 `dist/SHA256SUMS.txt`（`<sha256>  <exe name>`，小写十六进制）；
  - 上传 artifact `ColaMD-windows-installer`（exe + 校验和）；
  - 仅 tag 推送时用 `softprops/action-gh-release@v2` 创建/更新 release，附带 `dist/*.exe` 与 `dist/SHA256SUMS.txt`、`generate_release_notes: true`。
- 手动触发不发布 release，只走验证与安装包 artifact（和 CI 干跑一致）。

## 9. 分支保护

- 流水线首次在 PR 上跑绿后，把 `main` 的 `required_status_checks` 设为聚合检查名 `CI gate`（`gate` job 的 check-run 名称，以 `gh pr checks` 为准），`strict = true`（分支必须基于最新 `main`）。
- 保留 `enforce_admins`、`required_pull_request_reviews` 等现有设置；只补状态检查。
- `develop` 暂不加保护，合并流程仍遵循 `AGENTS.md`：分支 → `develop` → 验证 → `main`。

## 10. MSRV 与文档

- 根 `Cargo.toml` 的 `[workspace.package]` 增加 `rust-version = "1.98"`；各 crate 已继承 workspace 字段，检查并继承 `rust-version.workspace = true`。
- 各 workspace crate 增加 `publish = false`（可在 `[workspace.package]` 统一设置并在 crate 继承，或在各 crate 显式声明，以 Cargo 支持为准）。
- `README.md`、`CONTRIBUTING.md`：Rust 1.85 → 1.98；README 的 CI 说明补充新门禁。
- `AGENTS.md`：§4 CI 说明更新（新增的流水线任务与发布前置验证）；保留四道本地门禁为交付必需。
- `docs/HANDOFF.md`：更新 CI 描述与当前测试数/覆盖率基线；新增 2026-12-22 变更记录。
- `docs/HANDOFF_PROMPT.md`：如有旧 MSRV/CI 描述一并同步。
- `CHANGELOG.md` `[Unreleased]`：新增 CI/CD 强化条目。

## 11. 验证方案

1. 本地：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked --all-targets --no-fail-fast`、`cargo test --workspace --locked --doc --no-fail-fast`、`cargo build --workspace --locked`、`cargo test --workspace --release --locked --all-targets --no-fail-fast`、`cargo doc`（`-D warnings`）、`cargo machete`、`cargo audit`、`cargo deny check`、`cargo llvm-cov` 阈值、`actionlint`（本地不可用时由 CI 验证）。
2. 推送分支 `ci/stronger-pipeline`，创建 PR；等待 `fmt` / `lint` / `test` / `test-release` / `build` / `docs` / `msrv` / `unused-deps` / `workflow-lint` / `coverage` / `security` / `installer` / `gate` 全绿。
3. 验证 `gate` job 的 check-run 名称 `CI gate`，设置 `main` 必需状态检查，确认未通过的 PR 无法合并。
4. 按 `AGENTS.md` 合并到 `develop`，在 `develop` 上确认门禁；再经 PR 合并 `main`，在 `main` 上确认 CI 全绿。
5. 首个 Dependabot / 依赖升级 PR 会自然验证自动升级与审计配置；确认 `cargo deny` 与 `cargo audit` 的漏洞忽略项一致，unmaintained 忽略项只在 `deny.toml`。

## 12. 范围外与风险

- 不修复 quick-xml 的两个漏洞（需要升级 egui/accesskit，超出本次 CI/CD 范围）；通过配置明确记录并持续由审计提醒。
- 不引入 fuzzing、性能基准、覆盖率合并服务（Codecov/Coveralls）或 mutation testing；这些可以作为后续增强。
- 依赖 GitHub 托管 runner 的网络与第三方 action；通过固定 action 主版本/工具版本、`--locked` 和本地可复现命令降低风险。
- `cargo-deny` 默认从 GitHub 拉取 RustSec 数据库；若 CI 网络异常会导致 security job 失败（这是有意的红灯，不静默跳过）。
- 分支保护修改只影响 `main` 的必需检查；需要仓库管理员权限，已获用户授权。
