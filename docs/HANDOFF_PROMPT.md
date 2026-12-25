# 交接提示词

> 将以下内容直接发给新 agent，即可继续 Rust 重写工作。

---

你接手一个用纯 Rust 重写 Markdown 编辑器的项目。仓库根目录就是 Cargo workspace。

**先做这件事**：从仓库根阅读 `AGENTS.md`（贡献者与编码代理的动手须知、硬约束和分支流程）与
`docs/HANDOFF.md`（完整的项目状态、已完成功能、已知限制、原版参考和技术备忘）。

**然后按这个顺序干活**：

1. 依次跑四道门禁确认基线（`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`cargo build --workspace`；当前 608 项测试通过、6 项忽略，编译零错误；6 项忽略都是手工 release 基准）
2. 读 `docs/HANDOFF.md` 第八节的下一步建议，挑一项开工
3. 改完跑四道门禁：`cargo fmt --all -- --check` + `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` + `cargo build --workspace`

**分支与提交**（详见 `AGENTS.md` 第 9 节）：
- 开工前 `git fetch origin`，从最新 `origin/develop` 创建分支（如 `git switch -c <type>/<short-name> origin/develop`），不要在 `main`/`develop` 上直接开发
- 改动和提交留在分支；完成后合并回 `develop`，在 `develop` 上确认合并无误并通过四道门禁，之后才能合并回 `main`
- GitHub 上的 `main` 受分支保护，直推会被拒绝：本地合并到 `main` 后，需从 `develop` 向 `main` 开 PR 并等必需检查 `CI gate` 通过再合并；`develop` 可直推
- 只 `git add` 明确路径，禁止 `git add -A` / `git add .`；禁止 `git reset --hard`、`git checkout .`、`git clean -fd`、`git stash`、force push 与 `git commit --no-verify`

**文档**：
- 根 `README.md`（简体中文）与 `README.en.md`（English）是两版 README，顶部通过可点击链接互相切换；改版时两版同步，不设“默认语言”文案，也不在同一文件正文追加另一语言全文
- `docs/README.md` 是文档索引；行为或状态变化时同步更新 `docs/HANDOFF.md` 等文档，并自行复核文档中的路径与行号

**技术栈**：Rust（2024 edition，MSRV 1.98）+ egui 0.29 + eframe + pulldown-cmark + syntect。6 个 crate 在 `crates/` 下。

**硬约束**（不能违反）：
- 不引入 Chromium / Electron（纯 Rust GUI，用 egui）
- 不引入 GPL 依赖（第三方依赖许可必须在 `deny.toml` 允许列表内）
- GFM 一致性只升不降：块树往返锁 672/672（100%），GFM HTML 导出断言下限 664/672（98.81%）
- 四道门禁必须全绿才能交付

**改代码的规矩**：
- 改完必须跑四道门禁，有 warning 就修；不要用 `cargo clippy --fix` 顺手改无关代码
- 遇到主题/构建脚本问题，查 `docs/HANDOFF.md` 第九节"技术备忘"
- 原版代码在仓库外的 `D:\code\VibeCoding_Self\tmp\acrhive\packages\` 下（只读、别删），行为不确定时对照原版（见 `docs/HANDOFF.md` 第七节）

**环境**：
- Windows，Rust 1.100.1，cargo 在 `D:\develop\rust-tool\cargo\bin\`（PATH 可能没配，需要 `export PATH="/d/develop/rust-tool/cargo/bin:$PATH"`）
- bash 的 `ls`/`grep`/`head`/`tail` 不在 PATH 上，要用 `/usr/bin/ls` 等绝对路径
- 编辑文件用编辑工具，不要用 PowerShell 的 `Set-Content`（会写 BOM）
- `git status` 可能因行尾把没改过的文件标成已修改（`core.autocrlf=true`，而文件被写成了 LF）：先看 `git diff`，为空就不是真改动
- 本机能启动原生窗口（2026-12-26 实测），涉及界面的改动可以实机点验；启动时把 `SODAMD_CONFIG_DIR` 指向临时目录，免得改动真实的偏好设置
