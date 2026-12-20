# 交接提示词

> 将以下内容直接发给新 agent，即可继续 Rust 重写工作。

---

你接手一个用纯 Rust 重写 Markdown 编辑器的项目。项目位于 `D:\code\VibeCoding_Self\ColaMD\`（仓库根目录就是 Cargo workspace）。

**先做这件事**：读 `HANDOFF.md`（同目录），里面有完整的项目状态、已完成功能、已知问题清单和技术备忘。

**然后按这个顺序干活**：

1. 跑一遍 `cargo build --workspace` 和 `cargo test --workspace` 确认基线（测试全过、编译零错误）
2. 修 `HANDOFF.md` 第五节的 🔴 高优先级问题（下拉菜单布局、编辑器背景色跟随主题、行内格式对齐）
3. 修完跑四道门禁：`cargo fmt --all -- --check` + `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` + `cargo build --workspace`

**技术栈**：Rust + iced 0.14 + cosmic-text + pulldown-cmark + syntect。7 个 crate 在 `crates/` 下。

**硬约束**（不能违反）：
- 不引入 Chromium（纯 Rust GUI，用 iced）
- 不引入 GPL 依赖（只用 MIT/Apache）
- GFM 一致性 ≥85%（只升不降）
- 四道门禁必须全绿才能交付

**改代码的规矩**：
- 改完必须跑四道门禁，有 warning 就修
- `cargo clippy --fix` 可以自动修大部分风格问题
- 遇到 iced 的 trait bound 或布局问题，查 `HANDOFF.md` 第九节"技术备忘"，有 5 条踩坑记录
- 原版代码在仓库外的 `D:\code\VibeCoding_Self\tmp\acrhive\packages\` 下（别删），行为不确定时对照原版

**环境**：
- Windows，Rust 1.100.1，cargo 在 `D:\develop\rust-tool\cargo\bin\`（PATH 可能没配，需要 `export PATH="/d/develop/rust-tool/cargo/bin:$PATH"`）
- bash 的 `ls`/`grep`/`head`/`tail` 不在 PATH 上，要用 `/usr/bin/ls` 等绝对路径
- 编辑文件用编辑工具，不要用 PowerShell 的 `Set-Content`（会写 BOM）
