# 0005 — Accept BSL-1.0 for the Windows clipboard dependencies

- Status: Accepted
- Date: 2026-12-06

## Context

The master plan mandates a local user clipboard via `arboard` (plan
§"Portapapeles local"). `arboard` is the ecosystem-standard, cross-platform
clipboard crate, and on Windows its backend pulls in `clipboard-win` and its
helper `error-code`, both licensed under **BSL-1.0** (the Boost Software
License 1.0).

Our `cargo-deny` allow-list (established in [0001](0001-license.md)) only
permits a fixed set of permissive licenses, and its comment requires an ADR to
widen it. BSL-1.0 is not currently on that list, so the `arboard` dependency
tree fails the license check on Windows targets.

BSL-1.0 is a well-known, OSI-approved and FSF-approved permissive license. It
is GPL-compatible, imposes no copyleft, and — like MIT — does not require
attribution in binary distributions. It is fully compatible with VELTOR's
`MIT OR Apache-2.0` licensing intent.

There is no practical way to use `arboard` on Windows without `clipboard-win`;
it is the standard Win32 clipboard binding.

## Decision

Accept BSL-1.0, but **narrowly**: rather than add BSL-1.0 to the blanket
`allow` list (which would permit it for any future dependency), add scoped
`cargo-deny` **exceptions** for exactly the two crates that require it:

- `clipboard-win` (BSL-1.0) — Windows backend of `arboard`.
- `error-code` (BSL-1.0) — its dependency.

Any other crate introducing BSL-1.0 would still fail the check and force a
conscious decision.

## Consequences

- The `arboard`-based local clipboard (issue #57) builds and passes
  `cargo-deny` on all platforms.
- The license posture stays conservative: BSL-1.0 is allowed only where it is
  unavoidable and audited, not opened globally.
- If `arboard` later changes its Windows backend, these exceptions should be
  revisited and removed if no longer needed.
