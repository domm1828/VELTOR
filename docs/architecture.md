# VELTOR — Architecture

VELTOR is a Rust workspace of small, decoupled crates. Business modules depend
on interfaces exposed by the core; they do not depend on each other freely. The
UI never reaches into business modules directly — it receives state and emits
commands through the core and the event bus.

## Crates

| Crate | Responsibility |
|---|---|
| `veltor-events` | Internal event types and the event-bus contract. No internal deps. |
| `veltor-platform` | OS adapters (Windows / Unix / common). No internal deps. |
| `veltor-storage` | Persistence (SQLite), config schema + migrations. Shared types. |
| `veltor-security` | Keyring access, redaction, secret scanning, path guards. Shared types. |
| `veltor-i18n` | Translation catalog and locale handling. Shared types. |
| `veltor-core` | Global state, module lifecycle, task coordination, error handling. |
| `veltor-ui` | Ratatui views, layout, command palette, input modes. |
| `veltor-terminal` | Local PTY sessions, VT parsing, scrollback, output sanitization. |
| `veltor-files` | Local/remote file tree, search, safe file operations. |
| `veltor-editor` | Text editing (MVP: `tui-textarea`), external editor launch. |
| `veltor-git` | Git status/diff/staging/history via `git2`; external-tool delegation. |
| `veltor-monitor` | Local and remote system metrics. |
| `veltor-ssh` | SSH/SFTP: profiles, host keys, tunnels, remote sessions. |
| `veltor-context` | Builds explicit, secret-scanned context for AI agents. |
| `veltor-mcp` | Model Context Protocol client and permissioning. |
| `veltor-ai` | CLI-agent management and model-API providers, approvals, checkpoints. |
| `veltor-cli` (app) | The binary: wires crates together and owns `main`. |

## Dependency graph

The allowed dependencies between crates are fixed and enforced in CI. See
[decisions/0004-crate-dependency-graph.md](decisions/0004-crate-dependency-graph.md)
for the exact table and the acyclicity rule. Key invariants:

- `veltor-core` depends on `events`, `storage`, `security`, `i18n` — and on no
  business module.
- `veltor-ui` depends only on `core` and `events` (never on `ssh`, `git`,
  `ai` or `terminal`).
- No cycles. A cross-crate dependency not in the table requires an ADR.

## Execution model

Tokio drives async work. Each SSH session, terminal and agent runs as an
independent task. Results flow back to the UI through the event bus; the UI
render loop is frequency-limited and only redraws on change. Large outputs are
bounded (scrollback and log size policies) and support backpressure.

## Robustness

A panic hook restores the terminal (raw mode, alternate screen, cursor) before
printing the error, so a crash never leaves the user's terminal broken.
`tracing` writes rotated logs with automatic redaction of tokens, passwords and
keys. `veltor doctor` diagnoses PTY/ConPTY, Git, the SSH agent, the keyring,
installed CLI agents and terminal support.
