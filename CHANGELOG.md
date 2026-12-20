# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- Restructured the repository to an enterprise-style open-source layout: the
  Rust workspace now lives at the repository root (previously `colamd-rs/`),
  handoff documents moved to `docs/`, and CI plus contribution templates were
  added under `.github/`.

### Added

- `LICENSE`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`,
  `CHANGELOG.md`, and `.editorconfig` at the repository root.
- GitHub Actions CI running the four quality gates (fmt, clippy, test, build)
  on Windows and Linux.
