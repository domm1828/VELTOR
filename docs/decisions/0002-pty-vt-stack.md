# 0002 — PTY and VT-parser stack

- Status: Proposed (to be confirmed by the Phase 0 spike, issue #2)
- Date: 2026-12-05

## Context

Terminal emulation is the highest technical risk (master plan §15). VELTOR must
run a real interactive terminal — ANSI sequences, colors, cursor, resize — that
behaves correctly with `vim` and `htop`, on Windows, Linux and macOS. This
needs a cross-platform PTY abstraction and a VT parser, plus a way to render the
terminal grid inside Ratatui.

## Decision (provisional)

- **PTY:** `portable-pty` as the single abstraction (ConPTY on Windows ≥ 10
  build 1809; Unix PTY on Linux/macOS).
- **VT parser:** start with `vte` / `vt100`; evaluate `alacritty_terminal` for
  maturity, weighing its size and API stability.
- **Render:** a pseudoterminal widget (`tui-term`) over the parser grid, or a
  custom renderer if the widget proves limiting.

Windows support requires build 1809 (ConPTY); this is documented in the README.

## Consequences

- Phase 0 ships a spike that must prove `vim` and `htop` work on all three OSes
  before we commit to these crates (acceptance criteria of issue #2).
- If the spike finds `vte`/`vt100` insufficient, this ADR is superseded by a
  new one selecting `alacritty_terminal` or a custom parser.
- Output from (especially remote) sessions is untrusted: escape-sequence
  sanitization and OSC 52 policy are handled in `veltor-terminal` (see
  `docs/security.md`).
