# ColaMD CI/CD 强化实现计划

> **状态：** 已完成并合并（PR #227，2026-12-22，merge commit `1f40be0`）；以下为实施存档。

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 把 ColaMD 的 GitHub Actions 从四道基础门禁升级为覆盖 release 测试、文档、MSRV、未使用依赖、workflow 自检、覆盖率、依赖安全/许可证和 Windows 安装包干跑的完整流水线，并让发布、分支保护和自动升级都建立在这套门禁上。

**Architecture:** 全部实现落在 GitHub Actions、Cargo 元数据和仓库策略文件上，不改产品代码：`ci.yml` 是唯一可复用的主流水线并输出聚合 `CI gate`；`release.yml` 复用 `ci.yml`，在版本/tag/main 历史校验后打包并发布；`audit.yml` 每日审计；Dependabot 每周提升级 PR；`deny.toml` 与 `.cargo/audit.toml` 记录并约束依赖基线。

**Tech Stack:** GitHub Actions、Cargo workspace、`cargo-audit` 0.23.0、`cargo-deny` 0.22.3、`cargo-llvm-cov` 0.9.4、`cargo-machete` 0.10.1、actionlint 1.7.9、Dependabot、Inno Setup 6。

**Spec:** `docs/plans/2026-12-22-cicd-pipeline-design.md`

## Global Constraints

- 不引入 Chromium / Electron；不引入 GPL 依赖；不新增产品依赖。
- 不改变产品行为；四道本地门禁（`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`cargo build --workspace`）继续有效，不放宽任何现有门禁。
- GFM 一致性只升不降：块树往返 672/672，GFM HTML 导出断言下限 664/672。
- 所有 Cargo 命令在 CI 中加 `--locked`；`Cargo.lock` 不得因本计划改变。
- 工作分支：`ci/stronger-pipeline`（基于 `origin/develop` `6ec2a70`，当前 HEAD `6eb77c1` 仅含设计文档）。禁止在 `main`/`develop` 上直接开发。
- 只提交本计划改动的文件；禁止 `git add -A`/`git add .`、`git reset --hard`、`git checkout .`、`git clean -fd`、`git stash`、force push。
- 不恢复已删除的 `docs/superpowers/`；设计/计划放在 `docs/plans/`。
- 当前环境：Windows，Rust 1.100.1，cargo 在 `D:\develop\rust-tool\cargo\bin\`；PowerShell 7；`gh` 已登录 `TheQYQ`；本地 RustSec 数据库在 `%TEMP%\rustsec-advisory-db`。
- 分支保护：`main` 当前 `enforce_admins=true`、PR review 数 0、`required_status_checks=null`；`develop` 无保护。本次只给 `main` 增加必需检查 `CI gate` 和 `strict=true`，保留现有设置。
- 用户已确认设计（2026-12-22），要求实现“更强大完善的 CI/CD，尽可能多的自动化测试流水线，不放过每一个纠错环节”。

---

## 文件结构

| 文件 | 动作 | 职责 |
|---|---|---|
| `Cargo.toml`、`crates/{app,config,document,fs,markdown,theme}/Cargo.toml` | 修改 | 声明 `rust-version = "1.98"` 与私有包 `publish = false` |
| `deny.toml` | 新增 | cargo-deny：advisories / bans / licenses / sources 策略与基线例外 |
| `.cargo/audit.toml` | 新增 | cargo-audit 的两个 quick-xml 漏洞忽略项 |
| `.github/workflows/ci.yml` | 重写 | 主 CI、`workflow_call`、安装包干跑、聚合 `gate` |
| `.github/workflows/audit.yml` | 新增 | 每日依赖安全审计 |
| `.github/dependabot.yml` | 新增 | Cargo 与 GitHub Actions 每周升级 PR |
| `.github/workflows/release.yml` | 重写 | 发布前完整验证、版本/tag/main 校验、安装包与 SHA-256 发布 |
| `README.md`、`CONTRIBUTING.md`、`AGENTS.md`、`docs/HANDOFF.md`、`CHANGELOG.md` | 修改 | 同步 MSRV、CI/CD、覆盖率与发布说明 |
| `docs/plans/2026-12-22-cicd-pipeline-design.md` | 修改 | 修正设计中与实现不一致的细节（artifact 名、actionlint 安装、cargo-deny 忽略基线） |

---

### Task 1: 声明 MSRV 1.98 与私有 workspace crate

**Files:**
- Modify: `Cargo.toml:5-8`
- Modify: `crates/app/Cargo.toml:1-5`
- Modify: `crates/config/Cargo.toml:1-5`
- Modify: `crates/document/Cargo.toml:1-5`
- Modify: `crates/fs/Cargo.toml:1-5`
- Modify: `crates/markdown/Cargo.toml:1-5`
- Modify: `crates/theme/Cargo.toml:1-5`

**Interfaces:**
- Consumes: 当前 `[workspace.package]` 与六个 crate 的 `*.workspace = true` 继承写法。
- Produces: 所有 workspace crate 的 `rust_version = "1.98"`、`publish = []`（`cargo metadata` 可见）；后续 `deny.toml` 的 `[licenses.private] ignore = true` 依赖它把 6 个 crate 视为私有包。

- [x] **Step 1: 修改根 `Cargo.toml`**

把 `[workspace.package]` 改为：

```toml
[workspace.package]
version = "0.2.0"
edition = "2024"
rust-version = "1.98"
license-file = "LICENSE"
publish = false
```

- [x] **Step 2: 修改六个 crate 的 `[package]`**

每个 crate 在 `license-file.workspace = true` 后加两行，例如 `crates/app/Cargo.toml` 变为：

```toml
[package]
name = "colamd-app"
version.workspace = true
edition.workspace = true
license-file.workspace = true
rust-version.workspace = true
publish.workspace = true
```

其余五个 crate 同样只加这两行（`name` 保持各自原名）。

- [x] **Step 3: 验证元数据与 lockfile 不变**

Run:

```powershell
cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json |
  Select-Object -ExpandProperty packages |
  Select-Object name, rust_version, publish
git diff --exit-code -- Cargo.lock
```

Expected: 6 个包都显示 `rust_version : 1.98`、`publish : {}`（空数组）；`git diff --exit-code -- Cargo.lock` 退出码 0（无输出）。

- [x] **Step 4: 提交**

```powershell
git add Cargo.toml crates/app/Cargo.toml crates/config/Cargo.toml crates/document/Cargo.toml crates/fs/Cargo.toml crates/markdown/Cargo.toml crates/theme/Cargo.toml
git commit -m "chore(ci): declare MSRV 1.98 and mark workspace crates private"
```

---

### Task 2: 添加依赖审计与许可证策略

**Files:**
- Create: `deny.toml`
- Create: `.cargo/audit.toml`

**Interfaces:**
- Consumes: Task 1 的 `publish = false`（让 `[licenses.private] ignore = true` 生效）。
- Produces: `cargo audit` 读取 `.cargo/audit.toml` 后通过；`cargo deny check` 读取 `deny.toml` 后四个检查全部 ok（bans 有 44 个同名多版本 warning，退出码 0）。

- [x] **Step 1: 写入 `deny.toml`**

```toml
# cargo-deny configuration: run with `cargo deny check`.

[graph]
# Check every target platform, not only the host: Linux-only crates are part
# of the dependency policy even though the Windows build does not compile them.
targets = []

[advisories]
db-urls = ["https://github.com/rustsec/advisory-db"]
yanked = "deny"
# Fail on unmaintained/unsound crates anywhere in the graph, not just direct deps.
unmaintained = "all"
unsound = "all"
unused-ignored-advisory = "warn"
# Baseline exceptions. Keep this list in sync with .cargo/audit.toml.
# Remove an entry as soon as its dependency chain can move to a fixed release.
ignore = [
  # quick-xml 0.30.0 is reached only on Linux via zbus_xml 4.0.0, which pins
  # quick-xml ^0.30; egui 0.29/accesskit cannot move to the fixed 0.41 yet.
  { id = "RUSTSEC-2026-0194", reason = "quick-xml 0.30.0 via zbus_xml 4.0.0 (Linux-only); fixed 0.41 needs an egui/accesskit upgrade" },
  { id = "RUSTSEC-2026-0195", reason = "quick-xml 0.30.0 via zbus_xml 4.0.0 (Linux-only); fixed 0.41 needs an egui/accesskit upgrade" },
  # Unmaintained transitive crates from egui 0.29 / syntect 5 / printpdf-era deps.
  { id = "RUSTSEC-2025-0141", reason = "bincode 1.3.3 via syntect 5.3.0" },
  { id = "RUSTSEC-2024-0436", reason = "paste 1.0.15 via accesskit_windows 0.23.2" },
  { id = "RUSTSEC-2026-0192", reason = "ttf-parser 0.25.1 via ab_glyph/epaint 0.29.1" },
  { id = "RUSTSEC-2024-0320", reason = "yaml-rust 0.4.5 via syntect 5.3.0" },
  { id = "RUSTSEC-2026-0371", reason = "zbus_names via accesskit_unix / rfd 0.15 (Linux)" },
  { id = "RUSTSEC-2026-0370", reason = "zvariant via accesskit_unix / rfd 0.15 (Linux)" },
  { id = "RUSTSEC-2026-0372", reason = "zvariant_derive via accesskit_unix / rfd 0.15 (Linux)" },
]

[licenses]
allow = [
  "0BSD",
  "Apache-2.0",
  "Apache-2.0 WITH LLVM-exception",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "BSL-1.0",
  "CC0-1.0",
  "ISC",
  "MIT",
  "MPL-2.0",
  "Unicode-3.0",
  "Unlicense",
  "Zlib",
]
confidence-threshold = 0.8

[licenses.private]
ignore = true

[bans]
multiple-versions = "warn"
wildcards = "allow"

[sources]
unknown-registry = "deny"
unknown-git = "deny"
allow-registry = ["https://github.com/rust-lang/crates.io-index"]
allow-git = []
```

- [x] **Step 2: 写入 `.cargo/audit.toml`**

```toml
# cargo-audit configuration. Keep the vulnerability ignores in sync with
# deny.toml; remove them when the dependency chain is upgraded.
[advisories]
ignore = [
  "RUSTSEC-2026-0194",
  "RUSTSEC-2026-0195",
]
```

- [x] **Step 3: 本地验证 cargo-audit**

Run:

```powershell
cargo audit --no-fetch --db "$env:TEMP\rustsec-advisory-db"
```

Expected: exit 0；输出 `2 vulnerabilities` 被忽略、10 条 unmaintained 警告作为 allowed warnings 显示，不因警告失败。

- [x] **Step 4: 本地验证 cargo-deny（临时配置指向本地数据库）**

Run:

```powershell
$db = (Join-Path $env:TEMP 'rustsec-advisory-db') -replace '\\','/'
$local = Join-Path $env:TEMP 'colamd-deny-local.toml'
$text = Get-Content deny.toml -Raw
$text = $text -replace 'db-urls = \["https://github\.com/rustsec/advisory-db"\]', "db-urls = []`ndb-path = `"$db`""
Set-Content -LiteralPath $local -Value $text -Encoding utf8
cargo deny --config $local check
```

Expected: exit 0；末尾包含 `advisories ok, bans ok, licenses ok, sources ok`；bans 打印 44 个同名多版本 warning，但仅 warning 不失败。若出现未列入基线的 error，按输出补原因或修正策略，不能直接忽略未知 ID。

- [x] **Step 5: 提交**

```powershell
git add deny.toml .cargo/audit.toml
git commit -m "ci(repo): add dependency audit and license policy"
```

---

### Task 3: 重写主 CI 并加入聚合门禁

**Files:**
- Modify: `.github/workflows/ci.yml`（整文件替换）

**Interfaces:**
- Consumes: 无（独立 workflow）。
- Produces: 可复用 workflow `./.github/workflows/ci.yml`（无 inputs/secrets）；check-run 名称 `CI gate` 供分支保护使用；安装包干跑 artifact 名 `ColaMD-windows-installer-dry-run`。

- [x] **Step 1: 写入 `.github/workflows/ci.yml`**

```yaml
name: CI

on:
  push:
    branches: [main, develop]
  pull_request:
    branches: [main, develop]
  workflow_dispatch:
  schedule:
    - cron: "17 3 * * 1"
  workflow_call:

# Read-only token: CI only needs the checked-out source.
permissions:
  contents: read

concurrency:
  group: ci-${{ github.workflow }}-${{ github.ref }}
  cancel-in-progress: true

env:
  CARGO_TERM_COLOR: always
  RUST_BACKTRACE: 1
  CARGO_INCREMENTAL: 0

jobs:
  fmt:
    name: Format
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: rustfmt
      - run: cargo fmt --all -- --check

  lint:
    name: Clippy (${{ matrix.os }})
    runs-on: ${{ matrix.os }}
    timeout-minutes: 40
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-latest, windows-latest]
    steps:
      - uses: actions/checkout@v4
      - name: Install Linux GUI dependencies
        if: runner.os == 'Linux'
        run: |
          sudo apt-get update
          sudo apt-get install -y --no-install-recommends \
            libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
            libxrandr-dev libxi-dev libgl1-mesa-dev pkg-config
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: clippy
      - uses: Swatinem/rust-cache@v2
      - run: cargo clippy --workspace --all-targets --locked -- -D warnings

  test:
    name: Test (${{ matrix.os }})
    runs-on: ${{ matrix.os }}
    timeout-minutes: 40
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-latest, windows-latest]
    steps:
      - uses: actions/checkout@v4
      - name: Install Linux GUI dependencies
        if: runner.os == 'Linux'
        run: |
          sudo apt-get update
          sudo apt-get install -y --no-install-recommends \
            libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
            libxrandr-dev libxi-dev libgl1-mesa-dev pkg-config
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - name: Run tests
        run: cargo test --workspace --locked --all-targets --no-fail-fast
      - name: Run documentation tests
        run: cargo test --workspace --locked --doc --no-fail-fast

  test-release:
    name: Release tests (${{ matrix.os }})
    runs-on: ${{ matrix.os }}
    timeout-minutes: 60
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-latest, windows-latest]
    steps:
      - uses: actions/checkout@v4
      - name: Install Linux GUI dependencies
        if: runner.os == 'Linux'
        run: |
          sudo apt-get update
          sudo apt-get install -y --no-install-recommends \
            libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
            libxrandr-dev libxi-dev libgl1-mesa-dev pkg-config
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - name: Run release tests
        run: cargo test --workspace --release --locked --all-targets --no-fail-fast
      - name: Build release workspace
        run: cargo build --workspace --release --locked

  build:
    name: Build (${{ matrix.os }})
    runs-on: ${{ matrix.os }}
    timeout-minutes: 40
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-latest, windows-latest]
    steps:
      - uses: actions/checkout@v4
      - name: Install Linux GUI dependencies
        if: runner.os == 'Linux'
        run: |
          sudo apt-get update
          sudo apt-get install -y --no-install-recommends \
            libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
            libxrandr-dev libxi-dev libgl1-mesa-dev pkg-config
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - run: cargo build --workspace --locked

  docs:
    name: Docs
    runs-on: ubuntu-latest
    timeout-minutes: 30
    steps:
      - uses: actions/checkout@v4
      - name: Install Linux GUI dependencies
        run: |
          sudo apt-get update
          sudo apt-get install -y --no-install-recommends \
            libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
            libxrandr-dev libxi-dev libgl1-mesa-dev pkg-config
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - name: Build documentation
        env:
          RUSTDOCFLAGS: -D warnings
        run: cargo doc --workspace --no-deps --locked

  msrv:
    name: MSRV 1.98.0
    runs-on: ubuntu-latest
    timeout-minutes: 40
    steps:
      - uses: actions/checkout@v4
      - name: Install Linux GUI dependencies
        run: |
          sudo apt-get update
          sudo apt-get install -y --no-install-recommends \
            libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
            libxrandr-dev libxi-dev libgl1-mesa-dev pkg-config
      - uses: dtolnay/rust-toolchain@1.98.0
      - uses: Swatinem/rust-cache@v2
      - run: cargo test --workspace --locked --all-targets --no-fail-fast

  unused-deps:
    name: Unused dependencies
    runs-on: ubuntu-latest
    timeout-minutes: 15
    steps:
      - uses: actions/checkout@v4
      - uses: taiki-e/install-action@v2
        with:
          tool: cargo-machete@0.10.1
      - run: cargo machete

  workflow-lint:
    name: Workflow lint
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v4
      - name: Install actionlint
        run: |
          curl -fsSL -o /tmp/actionlint.tar.gz \
            https://github.com/rhysd/actionlint/releases/download/v1.7.9/actionlint_1.7.9_linux_amd64.tar.gz
          tar -xzf /tmp/actionlint.tar.gz -C /tmp actionlint
          /tmp/actionlint -version
      - name: Lint workflows
        run: /tmp/actionlint -color

  coverage:
    name: Coverage
    runs-on: ubuntu-latest
    timeout-minutes: 40
    steps:
      - uses: actions/checkout@v4
      - name: Install Linux GUI dependencies
        run: |
          sudo apt-get update
          sudo apt-get install -y --no-install-recommends \
            libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
            libxrandr-dev libxi-dev libgl1-mesa-dev pkg-config
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: llvm-tools-preview
      - uses: Swatinem/rust-cache@v2
      - uses: taiki-e/install-action@v2
        with:
          tool: cargo-llvm-cov@0.9.4
      - name: Measure line coverage
        run: cargo llvm-cov --workspace --locked --all-targets --fail-under-lines 75 --lcov --output-path coverage/lcov.info
      - uses: actions/upload-artifact@v4
        if: always()
        with:
          name: coverage-lcov
          path: coverage/lcov.info
          if-no-files-found: warn

  security:
    name: Security audit
    runs-on: ubuntu-latest
    timeout-minutes: 20
    steps:
      - uses: actions/checkout@v4
      - uses: taiki-e/install-action@v2
        with:
          tool: cargo-audit@0.23.0,cargo-deny@0.22.3
      - name: Audit RustSec advisories
        run: cargo audit
      - name: Check licenses, bans and sources
        run: cargo deny check

  installer:
    name: Installer dry run
    runs-on: windows-latest
    timeout-minutes: 60
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - name: Build the egui shell (release)
        run: cargo build --release --locked -p colamd-app --bin colamd
      - name: Read workspace version
        id: version
        shell: pwsh
        run: |
          $metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
          $version = ($metadata.packages | Where-Object { $_.name -eq 'colamd-app' }).version
          if ($version -notmatch '^\d+\.\d+\.\d+$') {
            throw "Workspace version '$version' is not a plain x.y.z number"
          }
          "version=$version" >> $env:GITHUB_OUTPUT
      - name: Install Inno Setup
        run: choco install innosetup --no-progress -y
      - name: Package the installer
        shell: pwsh
        env:
          APP_VERSION: ${{ steps.version.outputs.version }}
        run: |
          $iscc = Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"
          & $iscc "/DAppVersion=$env:APP_VERSION" "packaging\windows\ColaMD.iss"
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
          $exe = Get-ChildItem dist -Filter 'ColaMD-*-setup.exe' | Select-Object -First 1
          if (-not $exe) { throw "Installer was not produced in dist" }
          $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe.FullName).Hash.ToLowerInvariant()
          "$hash  $($exe.Name)" | Set-Content -LiteralPath 'dist\SHA256SUMS.txt' -Encoding ascii
          Get-Content dist\SHA256SUMS.txt
      - uses: actions/upload-artifact@v4
        with:
          name: ColaMD-windows-installer-dry-run
          path: |
            dist/*.exe
            dist/SHA256SUMS.txt
          if-no-files-found: error

  gate:
    name: CI gate
    if: always()
    needs:
      - fmt
      - lint
      - test
      - test-release
      - build
      - docs
      - msrv
      - unused-deps
      - workflow-lint
      - coverage
      - security
      - installer
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - name: Require every job to succeed
        env:
          NEEDS: ${{ toJSON(needs) }}
        run: |
          echo "$NEEDS" | jq -r 'to_entries[] | "\(.key): \(.value.result)"'
          bad=$(echo "$NEEDS" | jq -r 'to_entries[] | select(.value.result != "success") | "\(.key): \(.value.result)"')
          if [ -n "$bad" ]; then
            echo "::error::CI jobs did not succeed: $bad"
            exit 1
          fi
```

- [x] **Step 2: 本地下载 actionlint 并校验 workflow**

Run:

```powershell
$zip = Join-Path $env:TEMP 'actionlint_1.7.9_windows_amd64.zip'
Invoke-WebRequest -Uri 'https://github.com/rhysd/actionlint/releases/download/v1.7.9/actionlint_1.7.9_windows_amd64.zip' -OutFile $zip
$dir = Join-Path $env:TEMP 'actionlint-1.7.9'
Expand-Archive -LiteralPath $zip -DestinationPath $dir -Force
& (Join-Path $dir 'actionlint.exe')
```

Expected: 退出码 0，无输出或只列文件。若 actionlint 报告 `needs`、表达式或 YAML 语法错误，修正后再继续。

- [x] **Step 3: 提交**

```powershell
git add .github/workflows/ci.yml
git commit -m "ci: expand quality pipeline and aggregate gate"
```

---

### Task 4: 新增每日审计与 Dependabot

**Files:**
- Create: `.github/workflows/audit.yml`
- Create: `.github/dependabot.yml`

**Interfaces:**
- Consumes: Task 2 的 `deny.toml` 与 `.cargo/audit.toml`；Task 3 的工具版本约定。
- Produces: 每日 UTC 03:23 的 `Security audit` workflow；每周一的 Cargo / GitHub Actions 升级 PR。

- [x] **Step 1: 写入 `.github/workflows/audit.yml`**

```yaml
name: Security audit

on:
  schedule:
    - cron: "23 3 * * *"
  workflow_dispatch:
  push:
    branches: [main]
    paths:
      - Cargo.toml
      - Cargo.lock
      - deny.toml
      - .cargo/audit.toml
      - .github/workflows/audit.yml

permissions:
  contents: read

env:
  CARGO_TERM_COLOR: always

jobs:
  audit:
    name: Dependency audit
    runs-on: ubuntu-latest
    timeout-minutes: 30
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - uses: taiki-e/install-action@v2
        with:
          tool: cargo-audit@0.23.0,cargo-deny@0.22.3
      - name: Audit RustSec advisories
        run: cargo audit
      - name: Check licenses, bans and sources
        run: cargo deny check
```

- [x] **Step 2: 写入 `.github/dependabot.yml`**

```yaml
version: 2
updates:
  - package-ecosystem: cargo
    directory: "/"
    schedule:
      interval: weekly
      day: monday
      time: "04:00"
      timezone: Asia/Shanghai
    open-pull-requests-limit: 5
    groups:
      cargo-minor-patch:
        patterns: ["*"]
        update-types: ["minor", "patch"]
    commit-message:
      prefix: deps
    labels: ["dependencies"]

  - package-ecosystem: github-actions
    directory: "/"
    schedule:
      interval: weekly
      day: monday
      time: "04:00"
      timezone: Asia/Shanghai
    commit-message:
      prefix: ci
    labels: ["dependencies"]
```

- [x] **Step 3: 用 actionlint 校验**

Run:

```powershell
& (Join-Path (Join-Path $env:TEMP 'actionlint-1.7.9') 'actionlint.exe')
```

Expected: 退出码 0。Dependabot 不是 Actions workflow，不在 actionlint 范围；其 YAML 用 `python -c "import yaml; yaml.safe_load(open('.github/dependabot.yml', encoding='utf-8'))"` 或编辑器解析检查无语法错误。

- [x] **Step 4: 提交**

```powershell
git add .github/workflows/audit.yml .github/dependabot.yml
git commit -m "ci: add scheduled dependency audit and Dependabot"
```

---

### Task 5: 重写发布流水线（完整 CI 前置、版本/tag/main 校验、校验和）

**Files:**
- Modify: `.github/workflows/release.yml`（整文件替换）

**Interfaces:**
- Consumes: Task 3 的可复用 `./.github/workflows/ci.yml`；Task 1 的 workspace 版本与 `publish` 元数据。
- Produces: tag `vX.Y.Z` 在完整 CI 通过后发布 `ColaMD-X.Y.Z-setup.exe` + `SHA256SUMS.txt`；手动触发只上传 `ColaMD-windows-installer` artifact，不创建 release。

- [x] **Step 1: 写入 `.github/workflows/release.yml`**

```yaml
name: Release

# A `v*` tag publishes a GitHub Release after the full CI passes. A manual run
# validates the same pipeline and uploads the installer as an artifact without
# creating a release.
on:
  push:
    tags: ["v*"]
  workflow_dispatch:
    inputs:
      version:
        description: Version to package (x.y.z); defaults to the workspace version
        required: false
        default: ""
        type: string

permissions:
  contents: read

env:
  CARGO_TERM_COLOR: always
  CARGO_INCREMENTAL: 0

jobs:
  preflight:
    name: Release preflight
    runs-on: ubuntu-latest
    timeout-minutes: 10
    outputs:
      version: ${{ steps.version.outputs.version }}
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - uses: dtolnay/rust-toolchain@stable
      - name: Resolve and validate the release version
        id: version
        shell: bash
        env:
          INPUT_VERSION: ${{ inputs.version }}
        run: |
          set -euo pipefail
          workspace_version=$(cargo metadata --locked --no-deps --format-version 1 \
            | jq -r '.packages[] | select(.name == "colamd-app") | .version')
          if [[ ! "$workspace_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
            echo "::error::Workspace version '$workspace_version' is not a plain x.y.z number"
            exit 1
          fi
          if [[ "$GITHUB_REF" == refs/tags/v* ]]; then
            version="${GITHUB_REF#refs/tags/v}"
            if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
              echo "::error::Tag '$GITHUB_REF' is not of the form vX.Y.Z"
              exit 1
            fi
            if [[ "$version" != "$workspace_version" ]]; then
              echo "::error::Tag version v$version does not match workspace version $workspace_version"
              exit 1
            fi
            git fetch --no-tags origin main
            if ! git merge-base --is-ancestor "$GITHUB_SHA" origin/main; then
              echo "::error::Release commit $GITHUB_SHA is not on origin/main"
              exit 1
            fi
          else
            version="${INPUT_VERSION:-$workspace_version}"
            if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
              echo "::error::Input version '$version' is not a plain x.y.z number"
              exit 1
            fi
          fi
          echo "version=$version" >> "$GITHUB_OUTPUT"
          echo "Release version: $version (workspace: $workspace_version)"

  verify:
    name: Verify
    needs: preflight
    uses: ./.github/workflows/ci.yml

  windows-installer:
    name: Windows installer
    needs: [preflight, verify]
    runs-on: windows-latest
    timeout-minutes: 60
    permissions:
      contents: write
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - name: Build the egui shell (release)
        run: cargo build --release --locked -p colamd-app --bin colamd
      - name: Install Inno Setup
        run: choco install innosetup --no-progress -y
      - name: Package the installer
        shell: pwsh
        env:
          APP_VERSION: ${{ needs.preflight.outputs.version }}
        run: |
          $iscc = Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"
          & $iscc "/DAppVersion=$env:APP_VERSION" "packaging\windows\ColaMD.iss"
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
          $exe = Get-ChildItem dist -Filter 'ColaMD-*-setup.exe' | Select-Object -First 1
          if (-not $exe) { throw "Installer was not produced in dist" }
          $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe.FullName).Hash.ToLowerInvariant()
          "$hash  $($exe.Name)" | Set-Content -LiteralPath 'dist\SHA256SUMS.txt' -Encoding ascii
          Get-Content dist\SHA256SUMS.txt
      - uses: actions/upload-artifact@v4
        with:
          name: ColaMD-windows-installer
          path: |
            dist/*.exe
            dist/SHA256SUMS.txt
          if-no-files-found: error
      - name: Publish the release
        if: startsWith(github.ref, 'refs/tags/v')
        uses: softprops/action-gh-release@v2
        with:
          files: |
            dist/*.exe
            dist/SHA256SUMS.txt
          generate_release_notes: true
```

- [x] **Step 2: 用 actionlint 校验**

Run:

```powershell
& (Join-Path (Join-Path $env:TEMP 'actionlint-1.7.9') 'actionlint.exe')
```

Expected: 退出码 0；actionlint 能解析本地复用 workflow `./.github/workflows/ci.yml`。

- [x] **Step 3: 本地验证版本解析脚本**

Run:

```powershell
$metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
($metadata.packages | Where-Object { $_.name -eq 'colamd-app' }).version
```

Expected: `0.2.0`。再人工核对：`$GITHUB_REF` 为 tag 时 `${GITHUB_REF#refs/tags/v}` 得到不带 `v` 的版本；非 tag 时 `INPUT_VERSION` 为空则回退 workspace 版本。

- [x] **Step 4: 提交**

```powershell
git add .github/workflows/release.yml
git commit -m "ci: gate releases on full CI and verify artifacts"
```

---

### Task 6: 同步文档与设计规格

**Files:**
- Modify: `README.md:24` 及 Quality gates 之后
- Modify: `CONTRIBUTING.md:9` 及四道门禁说明
- Modify: `AGENTS.md:91` 附近
- Modify: `docs/HANDOFF.md`（近期变更、§二、§九发布说明）
- Modify: `CHANGELOG.md`（`[Unreleased]` 的 `### Added`）
- Modify: `docs/plans/2026-12-22-cicd-pipeline-design.md`（状态、artifact 名、actionlint 安装、cargo-deny 忽略基线）

**Interfaces:**
- Consumes: Task 1–5 的实际实现（命令、版本、artifact 名、忽略 ID 必须逐字一致）。
- Produces: 文档中的 MSRV=1.98、CI job 列表、覆盖率阈值 75%、`CI gate`、发布前置校验与实现一致。

- [x] **Step 1: 更新 `README.md`**

把 Requirements 第 1 条改为：

```markdown
- Rust stable (2024 edition, requires Rust 1.98 or newer)
```

在 Quality gates 表格后增加：

```markdown
CI (`.github/workflows/ci.yml`) additionally runs `--locked` checks,
release-mode tests, rustdoc with warnings denied, MSRV 1.98, unused-dependency
and workflow linting, line coverage (≥ 75%), dependency audit / `cargo deny`,
and a Windows installer dry run. The aggregate `CI gate` check is required on
`main`; releases only publish after the same CI passes. Dependabot proposes
weekly dependency updates, and `.github/workflows/audit.yml` audits RustSec
advisories daily.
```

在 Windows installer 段末尾补一句：

```markdown
The release also publishes `SHA256SUMS.txt` next to the installer.
```

- [x] **Step 2: 更新 `CONTRIBUTING.md`**

把 Development setup 第 1 条改为：

```markdown
- Rust stable (2024 edition, 1.98 or newer)
```

在四道门禁代码块后增加：

```markdown
CI also runs release-mode tests, rustdoc, MSRV 1.98, coverage, dependency
audit, actionlint and a Windows installer dry run; see README.md for details.
```

- [x] **Step 3: 更新 `AGENTS.md` §4**

把现有 CI 说明行替换为：

```markdown
- CI（`.github/workflows/ci.yml`）在 ubuntu 与 windows 上跑四道门禁，并额外运行 `--locked` 的 release 测试、rustdoc（`-D warnings`）、MSRV 1.98、未使用依赖、actionlint、行覆盖率（≥75%）、依赖审计/许可证检查与 Windows 安装包干跑；`main` 的必需检查是聚合的 `CI gate`。CI 红与本地门禁红同等对待。
- 依赖审计基线在 `deny.toml` 与 `.cargo/audit.toml`；新增忽略项必须写明原因并同步两处。
```

- [x] **Step 4: 更新 `docs/HANDOFF.md`**

在“近期变更”第一条（2026-12-22 清理废弃内容）之后追加：

```markdown
- **2026-12-22：CI/CD 强化。** 主 CI 扩为 fmt / clippy / test / test-release / build / docs /
  MSRV 1.98 / unused-deps / workflow-lint / coverage / security / installer dry run / 聚合 `gate`
  共 13 个检查，全部 Cargo 命令加 `--locked`；新增每日 `audit.yml`、Dependabot、`deny.toml` 与
  `.cargo/audit.toml`。发布 tag 必须等于 workspace 版本且位于 `origin/main` 历史，先复用完整 CI，
  再产出附带 `SHA256SUMS.txt` 的安装包；`main` 的必需检查为 `CI gate`。覆盖率基线：行 75.13%
  （22532 行，覆盖 16929 行），CI 阈值 75%。MSRV 声明改为 1.98。四道门禁全绿，测试 451 项。
```

把 §二 的 CI 说明替换为：

```markdown
**CI**：`.github/workflows/ci.yml`（fmt；clippy / test / test-release / build 在 ubuntu + windows；
另有 docs、MSRV 1.98、unused-deps、actionlint、coverage（`--fail-under-lines 75`）、security
（cargo audit + cargo deny）、Windows 安装包干跑，以及聚合检查 `CI gate`——`main` 的必需状态检查）。
`.github/workflows/audit.yml` 每日跑依赖审计；`.github/dependabot.yml` 每周提 Cargo / Actions 升级 PR。
发布由 `.github/workflows/release.yml` 在完整 CI 通过后执行，tag 版本必须等于 workspace 版本且位于
`origin/main` 历史，产物附带 `SHA256SUMS.txt`。
```

把 §九 的 release.yml 说明替换为：

```markdown
- `.github/workflows/release.yml`：推 `v*` 标签发布，或手动触发只上传 artifact；版本号必须是纯 `x.y.z`，
  tag 必须等于 workspace 版本且提交位于 `origin/main` 历史；先复用完整 CI，再编译 release 的
  `colamd.exe` 并用 Inno Setup 打包，生成 `dist/SHA256SUMS.txt` 与安装包一起发布
```

- [x] **Step 5: 更新 `CHANGELOG.md`**

在 `## [Unreleased]` 的 `### Added` 列表开头加：

```markdown
- Stronger CI/CD: `--locked` CI with release-mode tests, rustdoc warnings,
  MSRV 1.98, unused-dependency and workflow linting, line coverage threshold
  (75%), daily RustSec / cargo-deny audits, Dependabot, and a gated release
  workflow that verifies tags and publishes `SHA256SUMS.txt`.
```

- [x] **Step 6: 修正设计规格中的三处实现差异**

在 `docs/plans/2026-12-22-cicd-pipeline-design.md` 中：

1. 状态行改为：

```markdown
- 状态：设计已获用户确认；实现计划见 `docs/plans/2026-12-22-cicd-pipeline.md`
```

2. §4.2 `installer` 行与 §4.3 改为：干跑上传 artifact 名为 `ColaMD-windows-installer-dry-run`（发布 workflow 的 artifact 仍为 `ColaMD-windows-installer`，避免同一次 workflow run 中重名）；`actionlint` 不被 `taiki-e/install-action` 支持，改为下载官方 `v1.7.9` Linux 二进制。

3. §6.1 `[advisories]` 的 `ignore` 说明改为：与 `.cargo/audit.toml` 保持同一基线——2 个 quick-xml 漏洞 ID（`RUSTSEC-2026-0194`、`RUSTSEC-2026-0195`）加 7 个 unmaintained ID，共 9 项；§6.3 改为 quick-xml 可升级时必须同时删除 `.cargo/audit.toml` 与 `deny.toml` 中对应的忽略项。

- [x] **Step 7: 文档一致性检查**

Run:

```powershell
git grep -n "1\.85" -- README.md CONTRIBUTING.md AGENTS.md docs/HANDOFF.md docs/HANDOFF_PROMPT.md
git grep -n "ColaMD-windows-installer" -- .github docs README.md
git diff --check
```

Expected: `1.85` 无命中；artifact 名在 ci.yml 为 `ColaMD-windows-installer-dry-run`、release.yml 为 `ColaMD-windows-installer`；`git diff --check` 退出码 0。

- [x] **Step 8: 提交**

```powershell
git add README.md CONTRIBUTING.md AGENTS.md docs/HANDOFF.md CHANGELOG.md docs/plans/2026-12-22-cicd-pipeline-design.md
git commit -m "docs: document the strengthened CI/CD pipeline"
```

---

### Task 7: 本地全量验证、推送与远端交付

**Files:**
- 不修改文件（若验证发现问题，回到对应 Task 修正并单独提交）。

**Interfaces:**
- Consumes: Task 1–6 的提交。
- Produces: 本地全部门禁与策略检查通过；`ci/stronger-pipeline` 推送；PR 在 GitHub 上全绿；`main` 分支保护要求 `CI gate`；合并到 `develop` 和 `main` 并同步本地。

- [x] **Step 1: 本地全量验证**

Run（在仓库根目录）：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --all-targets --no-fail-fast
cargo test --workspace --locked --doc --no-fail-fast
cargo build --workspace --locked
cargo test --workspace --release --locked --all-targets --no-fail-fast
$env:RUSTDOCFLAGS = '-D warnings'; cargo doc --workspace --no-deps --locked; Remove-Item Env:RUSTDOCFLAGS
cargo machete
cargo audit --no-fetch --db "$env:TEMP\rustsec-advisory-db"
cargo deny --config "$env:TEMP\colamd-deny-local.toml" check
& (Join-Path (Join-Path $env:TEMP 'actionlint-1.7.9') 'actionlint.exe')
```

Expected: 全部退出码 0。再运行一次覆盖率阈值：

```powershell
cargo llvm-cov --workspace --locked --all-targets --fail-under-lines 75 --summary-only
```

Expected: exit 0，行覆盖率约 75.13%（不低于 75）。若 Linux CI 实测低于 75，按设计 §2 的约定以 Ubuntu 实测向下取整校正阈值并记录到 HANDOFF 与本计划，而不是静默删除 coverage 检查。

- [x] **Step 2: 推送分支并创建到 `develop` 的 PR**

```powershell
git status --short --branch
git push -u origin ci/stronger-pipeline
gh pr create --base develop --head ci/stronger-pipeline --title "ci: strengthen CI/CD pipeline" --body "Implements docs/plans/2026-12-22-cicd-pipeline-design.md: reusable main CI with aggregate gate, release tests/docs/MSRV/coverage/security/actionlint/installer dry run, daily audit, Dependabot, gated release with checksums, and MSRV 1.98 docs."
```

Expected: PR 创建成功；等待 `gh pr checks --watch` 所有 check（含 matrix 子项）通过。若 `coverage` 因 Ubuntu 实测低于 75 失败，读取其 summary，按实测向下取整调整 `--fail-under-lines` 与文档后推送新提交并等待全绿；其他失败按日志修复，不跳过检查。

- [x] **Step 3: 合并到 `develop` 并验证**

```powershell
gh pr merge --merge --delete-branch=false
git fetch origin
git switch develop
git merge --ff-only origin/develop
git push origin develop
```

Expected: 合并后 `develop` 的 push CI 全绿（`gh run list --branch develop --limit 3` 查看）。若 PR 合并采用 merge commit，本地 `develop` 需 `git reset --hard origin/develop` 禁止——应使用 `git merge origin/develop` 快进或 `git pull --ff-only`；当前 `develop` 是 `origin/develop` 的祖先，`--ff-only` 应成功。

- [x] **Step 4: 验证 `CI gate` check-run 名称并设置 `main` 分支保护**

```powershell
gh pr list --state open --base main
# 创建 develop → main 的 PR 后查看 check 名称
gh pr checks <PR-number>
gh api repos/TheQYQ/ColaMD/branches/main/protection
```

确认 check-run 名称为 `CI gate` 后：

```powershell
$body = '{"strict":true,"checks":[{"context":"CI gate"}]}'
$body | gh api -X PATCH repos/TheQYQ/ColaMD/branches/main/protection/required_status_checks --input -
```

Expected: API 返回 `strict: true`、`checks: [{"context":"CI gate",...}]`；`enforce_admins` 与 `required_pull_request_reviews` 等原设置不变。若 API 要求 `contexts` 旧字段，同时传 `"contexts":["CI gate"]`。

- [x] **Step 5: 合并到 `main` 并同步本地**

```powershell
gh pr create --base main --head develop --title "ci: strengthen CI/CD pipeline" --body "Promotes the verified develop pipeline to main. Adds aggregate CI gate, release gating, audit workflow, Dependabot and MSRV 1.98."
gh pr checks <PR-number> --watch
gh pr merge <PR-number> --merge --delete-branch=false
git fetch origin
git switch main
git merge --ff-only origin/main
git push origin main
```

Expected: `main` 上 push CI 全绿；本地 `main`、`develop` 与 origin 同步；`git status --short --branch` 干净。若 `main` 合并被保护规则拒绝，确认是 `CI gate` 未通过还是 `strict` 要求更新分支，按提示解决而不是绕过保护。

- [x] **Step 6: 最终核对**

```powershell
git log --oneline --graph --decorate -8
gh pr checks <PR-number> --watch
gh api repos/TheQYQ/ColaMD/branches/main/protection --jq '.required_status_checks'
```

Expected: PR 已合并、CI 全绿、`required_status_checks.checks` 含 `CI gate` 且 `strict=true`；交付报告列出改动文件、每个本地门禁退出码、GitHub Actions 结果和分支保护配置。
