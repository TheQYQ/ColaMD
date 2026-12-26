# Documentation

| Document | Purpose |
|---|---|
| [HANDOFF.md](HANDOFF.md) | Project status, known limitations, and technical notes for whoever picks up the work |
| [DOMAIN.md](DOMAIN.md) | Domain language, ownership boundaries, offset conventions, and core invariants (DDD-lite reference) |
| [HANDOFF_PROMPT.md](HANDOFF_PROMPT.md) | Prompt for handing the project to a new agent |
| [plans/2026-12-22-cicd-pipeline-design.md](plans/2026-12-22-cicd-pipeline-design.md) | CI/CD pipeline design (2026-12-22; completed and merged in PR #227) |
| [plans/2026-12-22-cicd-pipeline.md](plans/2026-12-22-cicd-pipeline.md) | CI/CD pipeline implementation plan (2026-12-22; completed and merged in PR #227) |
| [samples/sample_conflict.md](samples/sample_conflict.md) | Sample document for exercising external-change/conflict handling |
| [benchmarks/README.md](benchmarks/README.md) | Performance baseline index and measurement conventions |
| [benchmarks/2026-12-23-baseline.md](benchmarks/2026-12-23-baseline.md) | First Windows startup/memory baseline (0.3.1 / `2075f58`, debug) |
| [benchmarks/2026-12-23-release-profile.md](benchmarks/2026-12-23-release-profile.md) | Release startup profile, 5 MB memory/close root cause, and clean-close fast path |
| [benchmarks/2026-12-24-viewport-virtualization.md](benchmarks/2026-12-24-viewport-virtualization.md) | Segmented viewport virtualization: 5 MB startup, memory, clean-close A/B, and residual risks |
| [benchmarks/2026-12-24-p1-recheck.md](benchmarks/2026-12-24-p1-recheck.md) | Post-virtualization P1 frame trace recheck and remaining frame causes |
| [../scripts/bench/README.md](../scripts/bench/README.md) | Corpus generator, startup measurement scripts, and safety boundaries |

## Project entry points

- [../README.md](../README.md) (Simplified Chinese) and [../README.en.md](../README.en.md) (English) - the project README in two files, each with a clickable language switcher at the top. Keep both versions in sync.
- [../AGENTS.md](../AGENTS.md) - repository-wide instructions and conventions for contributors and coding agents
- [../CONTRIBUTING.md](../CONTRIBUTING.md) - development setup and pull-request process
- [../SECURITY.md](../SECURITY.md) - security policy and reporting
- [../CODE_OF_CONDUCT.md](../CODE_OF_CONDUCT.md) - community code of conduct
- [../CHANGELOG.md](../CHANGELOG.md) - notable changes
- [../assets/fonts/README.md](../assets/fonts/README.md) - embedded font inventory and licenses
