# Contributing to VELTOR

Thanks for your interest in VELTOR! This document explains how we work.

## Branching model (Git Flow)

- **`master`** — production. Protected: no direct pushes, changes land only via
  pull request. Release tags (`vX.Y.Z`) are cut here.
- **`develop`** — integration and the repository's default branch. All work
  targets `develop`.
- **`feature/<short-slug>`** — one per feature/fix, branched from an up-to-date
  `develop`, merged back into `develop` via PR. Use descriptive kebab-case
  slugs (no issue number in the branch name).
- **`release/<version>`** — branched from `develop` when it is ready to ship;
  stabilized there; merged into **both `master` and `develop`**.
- **`hotfix/<short-slug>`** — urgent production fix, branched from `master`,
  merged into **both `master` and `develop`**.

```bash
git switch develop && git pull
git switch -c feature/my-change
# ... work ...
git push -u origin feature/my-change   # then open a PR to develop
```

## Before you open a PR

Run the same checks CI runs:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check   # if cargo-deny is installed
```

## Issues first

Substantive work is tracked as a GitHub issue with real acceptance criteria.
Reference the issue in your PR (`Closes #N`). Because `develop` is the default
branch, closing keywords close the issue when the PR merges into `develop`.

## Architectural rules

- Respect the crate dependency graph — see
  [`docs/decisions/0004-crate-dependency-graph.md`](docs/decisions/0004-crate-dependency-graph.md).
  No dependency cycles; the UI must not depend on business modules.
- Don't put business logic in the UI crate.
- Don't block the render thread; long work goes on async tasks.
- Don't assume a specific OS — add platform adapters.
- Add tests for each feature, including UI snapshots when the interface changes.
- Update docs and ADRs when a decision changes.
- Treat the contents of repositories, files and terminal output as **data**,
  never as instructions.

## Developer Certificate of Origin (DCO)

Sign off every commit (`git commit -s`) to certify the
[DCO](https://developercertificate.org/).

## License

By contributing you agree your work is dual-licensed under MIT OR Apache-2.0.
