# 0004 — Crate dependency graph (acyclic)

- Status: Accepted
- Date: 2026-12-05

## Context

The master plan (§7) lists allowed dependencies between crates and requires
"no cycles, verified in CI". As written, the table also says `veltor-storage`,
`veltor-security` and `veltor-i18n` depend on `veltor-core` ("shared types
only") while `veltor-core` depends on those three — which is a dependency
cycle and cannot compile under Cargo.

## Decision

Resolve the contradiction by making the shared-foundation crates **leaves**:

- `veltor-events`, `veltor-platform`, `veltor-storage`, `veltor-security`,
  `veltor-i18n` have **no internal dependencies**. Any shared types they need
  live in themselves (or later in `veltor-events`), not in `veltor-core`.
- `veltor-core` depends on `events`, `storage`, `security`, `i18n`.

The resulting allowed graph (a DAG):

| Crate | May depend on |
|---|---|
| `veltor-events` | — |
| `veltor-platform` | — |
| `veltor-storage` | — |
| `veltor-security` | — |
| `veltor-i18n` | — |
| `veltor-core` | events, storage, security, i18n |
| `veltor-ui` | core, events |
| `veltor-files` | core, events |
| `veltor-git` | core, events |
| `veltor-terminal` | core, events, platform |
| `veltor-monitor` | core, events, platform |
| `veltor-editor` | core, events, files |
| `veltor-ssh` | core, events, security, files |
| `veltor-context` | core, git, files, security |
| `veltor-mcp` | core, events, security |
| `veltor-ai` | core, events, security, context |
| `veltor-cli` (app) | any veltor crate — it is the composition root |

The binary in `apps/` is the composition root: it wires modules together and
is therefore allowed to depend on any `veltor-*` crate. The allowed-edge rule
(and `scripts/check-crate-deps.sh`) applies only to the library crates in
`crates/`. Cargo still rejects cycles everywhere.

## Consequences

- The graph is acyclic and compiles. CI verifies there are no cycles and that
  no edge outside this table is introduced without a new ADR.
- `veltor-ui` depends only on `core` and `events` — it never reaches into
  `ssh`, `git`, `ai` or `terminal`; it receives state and emits commands via
  the core/event bus.
- This ADR supersedes the literal reading of the §7 table where they conflict.
