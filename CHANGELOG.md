# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Cargo workspace scaffolding with the `veltor-*` crates and the `veltor-cli`
  binary, wired to an acyclic dependency graph (Phase 0).
- `deny.toml` for license/advisory/source control via `cargo-deny`.
- CI matrix (Windows, Linux, macOS): fmt, clippy `-D warnings`, build, test.
- Security workflow: `cargo-audit` and `cargo-deny`.
- Governance files: README, dual license (MIT OR Apache-2.0), CONTRIBUTING,
  SECURITY, CODE_OF_CONDUCT.
- Initial Architecture Decision Records (ADRs): license, PTY/VT choice, project
  name, and the crate dependency graph.

### Changed
- Replaced the initial GPL-2.0 `LICENSE` with dual `LICENSE-MIT` /
  `LICENSE-APACHE`, per ADR 0001.
