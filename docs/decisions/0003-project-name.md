# 0003 — Project name: VELTOR

- Status: Accepted
- Date: 2026-12-05

## Context

The project was originally named **KAIRO**, but that name is taken on crates.io:
a `kairo` crate (MIT) exists, and `kairo-core` / `kairo-cli` are published by
another author (Apache-2.0) for a link-routing tool — exactly the crate names
the original plan intended to use.

## Decision

Name the project **VELTOR**, with internal crates prefixed `veltor-`. VELTOR had
no collisions in searches for terminal/TUI tools or crates. Names to avoid in
the same space: `Termy`, `Kiro` (AWS IDE), `Klyro`.

## Consequences

- Before the first public publish, verify and (where possible) reserve:
  1. `veltor` and `veltor-*` on crates.io,
  2. the GitHub org/repo name,
  3. the domain and social handles,
  4. a trademark search (INPI Argentina and USPTO if distributed internationally).
- This ADR is updated if any blocking collision appears during that
  verification.
