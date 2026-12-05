# 0001 — Dual license MIT OR Apache-2.0

- Status: Accepted
- Date: 2026-12-05

## Context

VELTOR is an open-source Rust project intended for broad adoption, including in
commercial contexts, with a possible future Pro edition. The repository was
initialized with a GPL-2.0 `LICENSE`, which is incompatible with that intent:
GPL's copyleft would constrain downstream use and a future Pro edition, and it
is not the ecosystem norm for libraries/tools meant to be embedded or packaged
widely.

## Decision

License the project under **MIT OR Apache-2.0** (user's choice), the de-facto
standard dual license in the Rust ecosystem. Contributions are accepted under a
**Developer Certificate of Origin (DCO)**, sign-off required.

Concretely: remove the GPL-2.0 `LICENSE` file and add `LICENSE-MIT` and
`LICENSE-APACHE`; set `license = "MIT OR Apache-2.0"` in the workspace package
metadata; `cargo-deny` allows only compatible permissive licenses for
dependencies.

## Consequences

- Maximum compatibility with the Rust ecosystem and with downstream users.
- The Apache-2.0 half provides an explicit patent grant.
- A future Pro edition does not force a license change on the open core
  (addresses the risk in the master plan, §15).
- Contributors must sign off commits (`git commit -s`).
