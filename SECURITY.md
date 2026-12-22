# Security policy

## Supported versions

ColaMD is pre-1.0 and moves fast: only the latest commit on `main` is supported.
Please reproduce issues against the newest code before reporting.

## Reporting a vulnerability

Do **not** open a public issue for an undisclosed vulnerability.

Use GitHub's private vulnerability reporting on this repository
(`Security` tab → `Report a vulnerability`, or
<https://github.com/TheQYQ/ColaMD/security/advisories/new>). Please include:

- the affected version or commit,
- a description of the issue and its impact,
- steps to reproduce (a minimal file or test case helps),
- any suggested fix or mitigation.

You will get an acknowledgement on a best-effort basis (this project is
volunteer maintained), and the report is handled confidentially until a fix is
available. Credit is given in the advisory unless you prefer otherwise.

## Scope

ColaMD is a local desktop editor. Relevant classes of issues include unsafe
parsing of untrusted Markdown or files, path traversal in file operations,
memory-safety problems, and dependency vulnerabilities. Issues that require an
attacker to already control the user's machine or account are out of scope.

## Dependency audits

CI runs `cargo audit` and `cargo deny check` on every pull request
(`.github/workflows/ci.yml`), and the scheduled `Security audit` workflow
repeats the audit daily. Accepted advisories are pinned with reasons in
`deny.toml` and `.cargo/audit.toml`; report anything missing from that
baseline through the private channel above.
