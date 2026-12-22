# Contributing to ColaMD

Thanks for taking the time to contribute. This document covers the practical
process; [AGENTS.md](AGENTS.md) holds the repository conventions in detail and
applies to humans and AI agents alike.

## Development setup

- Rust stable (2024 edition, 1.98 or newer)
- A desktop session (Windows or Linux) for running the GUI

```sh
cargo build --workspace
cargo run --bin colamd
```

## Before you open a pull request

1. Search existing issues and pull requests first. Small fixes can go straight
   to a pull request; larger changes should start with an issue.
2. Branch from the latest `develop`, never from `main`:

   ```sh
   git fetch origin
   git switch -c feat/short-name origin/develop
   ```

3. Keep the change focused. Prefer deleting or replacing code over adding new
   abstractions (see AGENTS.md, section 2).
4. Run all four gates:

   ```sh
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   cargo build --workspace
   ```

   CI (`.github/workflows/ci.yml`) runs fmt on Ubuntu and clippy / test /
   build on Ubuntu and Windows with `--locked`, and adds release-mode tests
   plus a release build, rustdoc with `-D warnings`, MSRV 1.98.0, unused
   dependency detection (`cargo machete`), workflow linting (actionlint), line
   coverage (`--fail-under-lines 75`), `cargo audit` + `cargo deny check`, and
   a Windows installer dry run; the aggregated `CI gate` job is the required
   check. The scheduled `Security audit` workflow repeats the dependency audit
   daily. See README.md for details.

5. Add a `CHANGELOG.md` entry under `[Unreleased]` when behavior changes.
6. Use a conventional commit message: `feat(app): ...`, `fix(markdown): ...`,
   `docs: ...`, `chore: ...`.

## Documentation

- `README.md` is a single bilingual file: the full Simplified Chinese version
  comes first (the default view), followed by a `---` divider and the full
  English version. Update both versions together whenever features, build
  steps, gates, workspace contents, project layout, or the documentation index
  change, and keep the language-switch anchors working.
- Add a `CHANGELOG.md` entry under `[Unreleased]` when behavior changes.
- Check documentation against the current code and versions before editing
  (workspace `0.3.0`, MSRV `1.98`, commands, paths, and counts).
- `docs/README.md` is the documentation index; `docs/HANDOFF.md` holds project
  status and technical notes; `docs/plans/` archives design and implementation
  plans. `AGENTS.md` lists the repository conventions.

## Branch and merge flow

- `develop` is the integration branch; `main` only receives verified merges.
- Work happens on short-lived branches (`feat/...`, `fix/...`, `docs/...`,
  `chore/...`) and merges back into `develop` first.
- `develop` is merged into `main` only after the four gates pass on `develop`.

## Code conventions

- `cargo fmt` is the only formatter; `clippy -D warnings` is the only linter.
- UI strings go through `crates/app/src/i18n.rs` (English and Chinese pairs).
- Colors, font sizes, spacing, and radii come from `colamd_theme::Tokens`.
- No new dependencies without a reason and a license check; third-party
  licenses must be allowed by `deny.toml` (MIT, Apache-2.0, BSD, MPL-2.0,
  BSL-1.0 and similar; no GPL).
- Tests live next to the code (`#[cfg(test)]`) or in `tests/` for integration
  tests.

## Reporting bugs and requesting features

Use the issue forms in this repository. For security problems, follow
[SECURITY.md](SECURITY.md) instead of opening a public issue.

## License

By contributing you agree that your contributions may be distributed under the
project's current MITNC-1.0 license (`LicenseRef-MITNC-1.0`), unless a separate
written agreement with the project owner says otherwise. See [LICENSE](LICENSE).
This change does not revoke the MIT license already granted for earlier releases.
