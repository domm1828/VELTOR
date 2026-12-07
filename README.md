<h1 align="center">VELTOR</h1>

<p align="center"><em>Your terminal. Your workspace. Your agents.</em></p>

<p align="center">
  <a href="#license"><img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg"></a>
  <img alt="Status: pre-alpha" src="https://img.shields.io/badge/status-pre--alpha-orange.svg">
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-informational.svg">
</p>

> **VELTOR** is a Developer Operating Environment that lives inside your
> terminal: a single text UI (TUI) to supervise and drive AI agents,
> terminals and servers — local and remote — without leaving the console.

> ⚠️ **Pre-alpha.** The project is being built phase by phase; features land per
> the [roadmap](docs/roadmap.md). The core TUI, terminal, file explorer, editor,
> Git, SSH, monitor, AI engine/MCP and packaging are in place; APIs may still
> change before 1.0 (see [versioning](docs/versioning.md)).

## What it brings together

- A local terminal with multiple sessions, tabs and splits.
- SSH/SFTP connections to remote servers.
- A local and remote file explorer.
- An integrated code editor (basic in the MVP; opens `$EDITOR` as a first-class option).
- Git status and the everyday Git operations.
- A system monitor (CPU, RAM, disk, network, processes) for local and remote machines.
- An AI agents panel (Claude Code, Codex CLI, Gemini CLI) with a unified approval queue.
- Direct integration with model APIs and MCP servers.

The goal is not to replace existing editors or agents, but to offer a unified
interface to work with them without leaving the console.

## Principles

Multi-platform from day one · local and remote parity · modular crates ·
interoperability over reinvention · **security and privacy by default** (no
telemetry) · keyboard-first · low memory footprint.

## Platform support

| | Windows | Linux | macOS |
|---|:---:|:---:|:---:|
| Minimum | 10 build **1809** (ConPTY) | modern glibc | 11+ |
| Arch | x86_64 / ARM64 | x86_64 / ARM64 | Intel / Apple Silicon |

## Building from source

Requires a stable Rust toolchain (see [`rust-toolchain.toml`](rust-toolchain.toml)).

```bash
git clone https://github.com/domm1828/VELTOR.git
cd VELTOR
cargo build --workspace
cargo run -p veltor-cli
```

## Documentation

The public documentation is published as a book:
**<https://domm1828.github.io/VELTOR/>** (built from [`docs/book`](docs/book)).
In the repository: [architecture](docs/architecture.md),
[security & privacy](docs/security.md), [versioning](docs/versioning.md),
[releasing](docs/releasing.md) and the [ADRs](docs/decisions).

The interface is available in **English** and **Spanish** — set `VELTOR_LANG`
(`en`/`es`) or the `language` key in the config file.

## Repository layout

```
apps/veltor-cli      the binary
crates/veltor-*      the modular crates (see docs/architecture.md)
docs/                architecture, roadmap, security and ADRs
.github/workflows/   CI, release and security pipelines
```

Contributions are welcome — please read [CONTRIBUTING.md](CONTRIBUTING.md).
The development plan (in Spanish) lives in `VELTOR_plan_maestro_v2.md`.

## License

Dual-licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. Unless you explicitly state otherwise, any contribution
intentionally submitted for inclusion in the work by you, as defined in the
Apache-2.0 license, shall be dual-licensed as above, without any additional
terms or conditions.
