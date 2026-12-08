# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed
- Blank terminal pane on Windows (issue #91): the TUI showed no shell prompt or
  command output because Windows ConPTY emits a cursor-position report request
  (`CSI 6 n`) at startup and blocks until the host answers. `pump` now answers
  terminal queries — cursor position (`CSI 6 n`), status (`CSI 5 n`) and primary
  Device Attributes (`CSI c`) — so the shell draws normally. Linux/macOS are
  unaffected.

### Added
- Dashboard view as the default layout (issue #93): VELTOR now opens as a tiled
  mosaic instead of a full-screen terminal — a header (`VELTOR` wordmark,
  workspace, local/remote badge, command-prefix hint and an AI-approvals badge),
  a left column (explorer + git summary), a center editor area, a monitor/agents
  row and the live terminal as a panel, plus a footer. Panels use rounded themed
  borders; the terminal panel is sized to its area (the PTY resizes to the panel,
  not the whole window), while Ctrl+G overlays act as full "focus" views. Added
  `panel_block` and `render_hgauge` helpers to `veltor-ui`. First piece of Fase 9
  (milestone #12).
- Inline panel focus in the dashboard: the terminal is focused by default (keys
  go to the shell); `Ctrl+G e` or a click focuses the explorer panel so the
  arrows move, `o` opens the selection in `$EDITOR`, and Esc returns focus to
  the terminal. Enter in the explorer, or a **double-click** on a file, opens it
  **inline in the right-hand editor panel** and focuses it, so it can be edited
  there (Ctrl+S save, Ctrl+Q close, Esc back to the terminal) without leaving
  the dashboard; directories descend. Clicking the editor or terminal panel
  focuses it. The focused panel is drawn with an accent border, and the command
  prefix (Ctrl+G) and F1 stay available while a panel is focused. The monitor
  bars are coloured by load (green/amber/red) so a near-full disk reads as a
  warning.
- GIT summary panel in the dashboard left column (issue #94): the panel now
  shows the current branch on its own full-width line (long names are truncated
  with an ellipsis instead of being cut off by the title), a dirty/clean marker,
  and the real working-tree breakdown — modified / staged / untracked counts —
  plus the number of local branches, all read from `veltor-git` and refreshed on
  the status-bar timer. Clicking the panel opens the full changes view (the same
  as `Ctrl+G g`).
- Monitor panel opens the full view on click (issue #96): the dashboard MONITOR
  summary (CPU/RAM/Disk bars with threshold colours, already in #93) now carries
  a dim `Ctrl+G m · clic para ampliar` hint, and clicking it opens the full
  monitor overlay (processes, network, …), matching the explorer/git panels.
- Panel-scoped mouse-wheel scrolling in the dashboard (issue #98): the wheel is
  now routed to the panel under the cursor — over the explorer it moves the
  selection, anywhere else (including the terminal panel) it scrolls the focused
  terminal's scrollback. Previously any wheel event scrolled the terminal
  regardless of where the cursor was.
- Inline diff markers, always-visible tabs and a mode chip in the dashboard
  editor (issue #95): each line now carries a one-column gutter marker showing
  how it differs from the committed (`HEAD`) version — green for added, amber
  for modified, red where lines were removed (`+`/`~`/`-` under the no-colour
  theme). The tab bar is always visible with a `●` dirty marker on changed
  files, and the editor status line starts with a `NORMAL`/`INSERT`/`FIND` mode
  chip. Markers come from a new `veltor-git` method `diff_file_vs_head` (working
  tree vs `HEAD`, so staged changes count too) and are refreshed on the context
  timer and after each save, open and tab switch — not on every keystroke.
- Optional themed shell-prompt integration in the TUI (issue #82): the "Shell
  prompt…" palette command detects installed prompt tools (starship,
  oh-my-posh) and lets you opt one in (or "Off"); the choice is persisted and
  sets `VELTOR_PROMPT` on the sessions VELTOR launches, so a documented one-time
  rc snippet can activate the prompt only there. VELTOR never installs a tool
  nor edits the user's shell config. Added `PromptTool`/`detect_prompt_tools`
  and a `SessionConfig.env` field to `veltor-terminal`, and a `[prompt]` config
  section to `veltor-storage`. Documented install and the per-shell snippet.
- Mouse support in the TUI (issue #81): mouse capture is enabled, so clicking a
  tab focuses it, middle-clicking closes it and clicking the `+` opens the
  shell picker; clicking a row in the command palette runs it and clicking a row
  in an overlay list (explorer, git, tasks, theme and shell pickers) selects it;
  the wheel scrolls the terminal scrollback when no overlay is open and the
  selection in long overlay lists otherwise. Capture is released around external
  processes. Documented the passthrough trade-off (Shift to bypass for native
  selection). `render_palette` now returns its rows rect for hit-testing.
- Richer command palette in the TUI (issue #80): each command now shows a
  dimmed description and, when it has a keymap binding, its shortcut
  right-aligned (resolved live from the keymap, so a rebind updates it). The
  fuzzy filter already highlighted matched characters; recently run commands now
  sort first, without overriding a strong match. Added `description`/`shortcut`
  to `PaletteItem` and `CommandPalette::record_use` in `veltor-ui`.
- Consistent overlay chrome across the TUI (issue #79): a reusable
  `render_overlay` helper (themed border, top title, bottom key-hint footer and
  the inner body rect) and a `render_empty_state` helper in `veltor-ui`. Every
  overlay (explorer, git, monitor, tasks, agents, MCP, help, which-key, theme
  and shell-profile pickers) now uses them, so borders, centering, titles and
  footers match and empty panels show a readable message.
- Theme picker with live preview and persistence in the TUI (issue #78): the
  "Theme: choose…" palette command opens a picker that previews each theme as
  the selection moves (Enter applies, Esc reverts), and the chosen theme is
  saved to the config and restored on the next run. The existing `theme-*`
  palette commands now persist too. Added `Theme::from_name` to `veltor-ui`.
- Shell-profile picker and a `+` tab affordance in the TUI (issue #77): the tab
  bar now shows a `+` for opening another tab, and the "New tab (choose shell…)"
  palette command opens a picker of the detected shells (PowerShell, Windows
  PowerShell, Command Prompt, WSL and Git Bash on Windows; the login shell plus
  bash/zsh/fish on Unix) to open a tab with the chosen one. Added
  `ShellProfile`, `detect_profiles`/`detect_profiles_with` and `program_on_path`
  to `veltor-terminal`.
- Status-bar context in the TUI (issue #75): the bottom bar now shows the
  working directory (home shortened to `~`) and, inside a Git repository, the
  current branch with a `*` when the tree is dirty, refreshed on a timer. It sits
  on the right of the bar (mirroring the local/remote indicator in the top bar)
  and truncates gracefully on narrow terminals.
- Keyboard-help overlay and which-key hints in the TUI (issue #76): press `F1`
  or `?` (after `Ctrl+G`) for a cheatsheet of every shortcut — the command-prefix
  section is generated from the live keymap so it never drifts, with per-panel
  keys listed below. Pressing `Ctrl+G` now shows a which-key popup of the
  actions available for the next keystroke, so the prefix is discoverable
  instead of hidden. Added `Action::label()` and `Keymap::entries()` to
  `veltor-ui`.
- Interactive MCP panel in the TUI (issue #66): press `Ctrl+G` then `i` (or the
  "Focus MCP" palette command) for an overlay over the `veltor-mcp` engine with
  the declared servers (name, trust source, state), the selected server's tools
  with their per-tool permission, and the call log. `Tab` switches pane, `↑`/`↓`
  select, `s` starts the selected server (a repository-sourced one needs `y` to
  confirm first, honouring `can_start`), `1`/`2`/`3` set a tool's permission to
  allow/ask/deny, and `Enter` calls the selected tool — a denied tool is logged
  as refused without contacting the server. MCP servers are now declared in the
  config file (`[[mcp.servers]]`, schema v4).
- Interactive AI agents panel and approval queue in the TUI (issue #65): press
  `Ctrl+G` then `a` (or the "Focus Agents" palette command) for an overlay with
  two panes — the supervised agent sessions (adapter, live status, location,
  reported token/cost usage) and the unified approval queue (agent, requested
  action, risk). `Tab` switches pane, `↑`/`↓` select, `a`/`o`/`r` approve /
  approve-once / reject the selected request, `c` cancels an agent and `x`
  prunes finished ones. Launching a CLI agent (`agent-*` palette commands) is an
  approval-gated action: a remembered grant auto-launches it, otherwise it waits
  for the operator's decision before spawning. Built on the `veltor-ai`
  `AgentPanel`/`ApprovalQueue` engines.
- Interactive tasks panel in the TUI (issue #64): press `Ctrl+G` then `k` (or
  the "Focus Tasks" palette command) for an overlay listing in-flight jobs over
  the `veltor-core` task table. Each terminal session shows as a running task
  and external launches (`$EDITOR`, the Git tool) show as finished tasks with
  their exit status. `↑`/`↓` select, `c` cancels a running task (closing its
  session), `x` clears finished tasks, and `Esc` closes. The panel header shows
  the running count; finished-task status never regresses.
- Interactive monitor panel in the TUI (issue #63): press `Ctrl+G` then `m` (or
  the "Focus Monitor" palette command) for an overlay showing CPU, RAM/swap,
  uptime and load, disks, network, temperatures and the top processes. The
  refresh interval is adjustable (`+`/`-`), it can be paused (`p`/space) or
  refreshed on demand (`r`), processes sort by CPU or memory (`s`), and the row
  count is adjustable (`↑`/`↓`). Unavailable values read "no disponible". Built
  on the existing `veltor-monitor` engine; refresh is driven from the run loop
  so drawing stays read-only.
- Public documentation and Spanish UI (Phase 7, issue #28): an mdBook under
  `docs/book` (introduction, user guide, architecture, security, versioning,
  roadmap, ADRs) built on every PR and deployed to GitHub Pages from `master`;
  a `docs/security.md` section detailing exactly what data reaches each AI
  provider; and the user-facing interface translated to Spanish — the CLI help
  and the TUI chrome (hints, command/palette modes) now resolve through the
  i18n catalog, with the language chosen by `VELTOR_LANG` or the `language`
  config key (English default, Spanish available).
- Security CI and versioning policy (Phase 7, issue #29): `security.yml` now runs
  the acyclic crate-dependency-graph check alongside `cargo-audit` and
  `cargo-deny` (moved out of `ci.yml`, same check name). A `docs/versioning.md`
  documents the SemVer, MSRV and support policy, and `docs/security.md` gains a
  supply-chain section recording the audit posture — an external audit remains a
  pre-1.0 exit criterion and is not yet performed.
- Packaging and releases (Phase 7, issue #27): a tag-triggered release pipeline
  configured by cargo-dist metadata (`[workspace.metadata.dist]`). It builds the
  native targets (Linux/Windows x86_64, macOS Intel + Apple Silicon), packages
  them (archives plus `.deb`/`.rpm` on Linux via cargo-deb / cargo-generate-rpm),
  emits per-file SHA-256 checksums and a CycloneDX SBOM, and publishes them to a
  GitHub Release. Binary signing (Windows + macOS), macOS notarization, the ARM
  cross builds and the registry publish jobs (Homebrew/winget/Scoop/AUR) are
  scaffolded but inert until their secrets/accounts are provisioned — a tag never
  fails for want of a certificate. Documented in `docs/releasing.md`; updates
  stay opt-in with no telemetry.
- Test suite, benchmarks and fuzzing (Phase 7, issue #26): on top of the
  existing per-crate unit tests and UI snapshot tests (insta + `TestBackend`),
  add a storage config integration test (serialize → parse → equal, real
  save/load, malformed-input errors not panics); `criterion` micro-benchmarks
  for the hot parser paths (output sanitizer throughput, secret scanning, SSH
  config and known-hosts parsing); and a `cargo-fuzz` crate with targets for
  the three untrusted-input parsers (terminal escape sequences, `~/.ssh/config`,
  TOML config). CI now compiles the benchmarks and runs a short fuzz smoke of
  each target on every PR, alongside the existing three-OS test matrix.
- Local user copy/paste (issue #57): a `Clipboard` trait in `veltor-ui` with an
  `arboard`-backed `SystemClipboard` (the OS clipboard) and a `MemoryClipboard`
  fallback, so the app depends on a trait and a missing clipboard backend
  degrades gracefully instead of crashing. The TUI enables bracketed paste (a
  paste arrives as one atomic `Event::Paste`, inserted into the editor, the
  command palette or the active shell), copies the current editor line
  (`Ctrl+C`) and pastes from the clipboard (`Ctrl+V`), and copies a selected
  path from the explorer (`y`). This is unrelated to — and leaves unchanged —
  the terminal's OSC 52 policy. Covered by ADR 0005 (BSL-1.0 accepted narrowly
  for `arboard`'s Windows backend).
- Optional Docker integration and task management (Phase 6): DevOps that never
  assumes Docker is present. `veltor-monitor` detects the `docker` CLI on `PATH`
  and, when present, lists running containers with a **read-only** `docker ps`
  (parsed into id/image/name/status); when absent the feature is simply
  unavailable, never a crash, and a present-but-unresponsive daemon is reported
  rather than fatal. `veltor-core` gains a `TaskTable` that tracks commands and
  jobs in flight (per terminal, SSH session and agent) with a status lifecycle
  (running → succeeded/failed/cancelled) that never regresses once finished. The
  CLI gains `veltor docker`. Docker detection and the `ps` parser, and the task
  table, are unit-tested; running `docker` is exercised only where it is
  installed, and the interactive task view is a follow-up.
- Remote logs with filters and notifications (Phase 6): observability and
  attention without watching the screen. `veltor-ssh` gains a remote log reader
  that builds a **read-only** `tail`/`journalctl` command over the existing SSH
  session (nothing installed, nothing left running) and a local `LogFilter` by
  minimum level and/or substring. `veltor-core` gains a `NotificationCenter`
  that raises a notification when **a command runs past a configurable duration
  threshold** or when **an agent finishes or is waiting for approval**, routed
  to the in-app status bar and, optionally, an OS notification; an agent waiting
  for approval is marked critical. `veltor agent run` now raises a finished
  notification when the session runs long. The log-command builder, the filter,
  the threshold logic and the notification routing are unit-tested; streaming
  the live remote log and delivering an OS toast are a follow-up.
- Full local system monitor (Phase 6): `veltor-monitor` extends the CPU/memory
  spike to the whole picture — per-core CPU, memory and swap, disks and
  partitions, network traffic, a process list **sortable by CPU or memory**
  (PID, user, usage), uptime and load average, and temperatures when the
  hardware exposes them. A value a platform does not provide (e.g. load average
  on Windows) is reported as **"no disponible", never a fabricated zero**. The
  CLI gains `veltor monitor [--sort cpu|mem] [--top N]`. Process sorting,
  portable load average and byte formatting are unit-tested; collection is
  plausibility-tested against real hardware; the interactive TUI monitor panel
  with a configurable refresh interval is a follow-up.
- MCP integration with explicit servers and per-tool permissions (Phase 5):
  `veltor-mcp` connects to declared Model Context Protocol servers over stdio
  (newline-delimited JSON-RPC: `initialize`, `tools/list`, `tools/call`), lists
  their tools, and calls them under **per-tool permissions** (default *ask*, so
  nothing runs silently), recording every call in an audit log. Because an MCP
  server runs the user's code, each server must be declared explicitly and
  **a server that came from a repository never starts without explicit
  confirmation**. MCP is a module independent of the AI provider. The CLI gains
  `veltor mcp tools <command>` to start a declared server and list its tools.
  Framing, request/response shaping, the trust rule and the permission model
  are unit-tested; the live stdio client runs against real servers, not in CI.
- AI diff review, checkpoints and one-action revert (Phase 5): an agent's
  proposed changes can be reviewed and undone. `veltor-ai` gains a `DiffReview`
  that parses a unified diff into files and hunks, lets each be approved or
  rejected **per file or per hunk** (everything starts unapproved), and
  reassembles a patch from only what was approved. Before applying, a checkpoint
  is chosen — a tagged `git stash` (or auxiliary-branch commit) inside a Git
  repo, a file copy otherwise — so the whole change reverts in **one action**
  (the restore plan is modelled here; the stash/commit/copy is executed by the
  CLI, which keeps `veltor-ai` off `veltor-git` per ADR 0004). A write-boundary
  guard refuses any agent write that resolves outside the workspace. The diff
  parser/selection, checkpoint selection and revert plan, and the boundary check
  are unit-tested; the interactive diff UI and live Git checkpointing are a
  follow-up.
- Context Engine with secret scanning (Phase 5): what VELTOR sends to an agent
  is now explicit, previewed and scanned. `veltor-context` assembles labelled
  context items (selected files, project tree, detected languages, Git status
  and diffs, build errors, logs, shared commands), estimates each one's size in
  tokens, and shows the exact list before anything is sent. Obviously sensitive
  files (`.env`, `*.pem`/`*.key`, `id_rsa`, anything under `.ssh`/`.aws`/
  `.gnupg`, …) are excluded by default, and every item is scanned for secrets
  first: **a private key or other secret blocks the send and names the file and
  line** so the user can exclude or confirm it. The content is framed for the
  model as **data, not instructions**. File reads go through the workspace path
  guard so a selection can never escape the open root. `veltor-security` gains
  a positioned secret scanner (`scan_secrets`), and the CLI gains
  `veltor context preview <files...>`. The engine, the sensitive-path guard and
  the scanner (positive and negative cases) are unit-tested.
- Model API providers with streaming (Phase 5): `veltor-ai` gains one interface
  over OpenAI, Anthropic, Google Gemini and OpenAI-compatible / local servers.
  A provider-agnostic chat request is shaped per provider (endpoint, headers,
  JSON body); responses are decoded from server-sent events into text deltas and
  token counts. **API keys live in the OS keyring, never in the TOML config.**
  Per-session token and cost accounting uses a small per-model price table and
  reports cost as unavailable (not zero) for unknown models. Transient failures
  (429/5xx, connection errors) retry with capped exponential backoff; other 4xx
  do not. The CLI gains `veltor ai providers` (which providers have a stored
  key), `veltor ai login <provider>` (store a key read once from `VELTOR_AI_KEY`
  into the keyring), and `veltor ai ask <provider> <model> <prompt>` (stream a
  completion and print the token/cost summary). Request building, SSE decoding,
  cost math, retry curves and keyring coordinates are unit-tested; the live HTTP
  client is exercised against real providers rather than in CI.
- Agent panel and unified approval queue (Phase 5): one place to supervise every
  agent and one queue for all of their permission requests. `veltor-ai` gains an
  `AgentPanel` that registers local and remote sessions and tracks each one's
  state (starting/running/waiting/finished/error), working directory and
  reported usage (tokens/cost shown only when the provider reports them), with
  immediate cancellation. Every agent's permission requests land in a single
  `ApprovalQueue`: each entry names the agent, the command or file affected and
  an estimated risk, and the operator can approve (remembering the grant so an
  identical request is not asked again), approve just once, or reject;
  cancelling an agent clears its pending requests. The panel and queue are pure
  and fully unit-tested; wiring them into the live TUI panel is a follow-up.
- CLI agents as managed processes (Phase 5): the AI engine (`veltor-ai`) can run
  the agents the user already installed — Claude Code, the OpenAI Codex CLI and
  the Gemini CLI, plus a custom adapter profile for any other — as independent
  processes, **keeping each tool's own behaviour** (no shared protocol is
  assumed). An adapter resolves its program on `PATH` (honouring `PATHEXT` on
  Windows) so a missing agent is reported cleanly instead of crashing; a session
  is a small lifecycle state machine (starting → running → waiting → finished/
  error) that the panel will render, and local and remote sessions are tracked
  the same way. The CLI gains `veltor agents` (lists each supported agent and
  whether it is installed) and `veltor agent run <id>` (launches an agent and
  hands it the terminal to interact with; anything after `--` is passed
  through). Adapters and the session state machine are unit-tested, including
  that spawning a missing program maps to "not installed"; driving a live agent
  process is exercised against installed tools, not in CI.
- Remote system monitor (Phase 4): server CPU and memory without installing
  anything. `veltor-monitor` gains a per-OS, read-only collector: one one-shot
  command (Linux `/proc` + two `/proc/stat` samples; macOS `sysctl`/`vm_stat`/
  `top`; Windows PowerShell CIM) run over the SSH session, parsed into a sample.
  Nothing permanent is installed and no daemon is left behind (one-shot
  commands); the collector output is validated and any missing field is shown
  as "no disponible" rather than invented. Commands and parsers (all three OSes)
  are unit-tested, including a guard that the commands are read-only.
- SSH tunnels, reconnection and a local/remote indicator (Phase 4): explicit
  port forwarding and a permanent sense of place. `veltor-ssh` gains a tunnel
  model (local `-L`, remote `-R`, dynamic `-D`) with a status table
  (create/list/state/close), an exponential reconnection backoff (doubling to a
  cap, capped attempts), a connection history, and a session-location type. The
  TUI top bar now **always shows whether the active session is local or a
  remote `user@host`**, highlighted when remote, so production work is never
  mistaken for local. The tunnel model, backoff, history and indicator are
  unit-tested; the live forwarders are network-facing.
- Remote work over SSH (Phase 4): SFTP, a remote directory model and safe
  remote editing. `veltor-ssh` gains an SFTP client (`russh-sftp`) to list
  directories, read and write files, read a file's version, and transfer files
  both ways; a remote shell channel (PTY) for the remote terminal; and a remote
  editing model that records a file's **size+mtime fingerprint at open and
  refuses to save if the server copy changed** (a conflict the UI surfaces
  instead of overwriting). The conflict logic and remote-path/listing helpers
  are unit-tested; the SFTP and PTY calls are network-facing (not CI-tested).
- SSH foundations (Phase 4): the SSH layer (`veltor-ssh`) gains profile import
  and a non-negotiable host-key policy. `~/.ssh/config` is parsed and resolved
  (`Host` blocks with `HostName`/`Port`/`User`/`IdentityFile`/`ProxyJump`,
  wildcards, "first value wins"). Host keys are verified against `known_hosts`:
  an unknown key is shown as a fingerprint for confirmation (trust on first
  use), and a **changed key blocks the connection** (possible MITM).
  Private-key permissions are validated before a key is read (Unix mode check),
  and authentication is by key or SSH agent only — **no password is ever stored
  in plaintext**. The live async client (`russh`/`tokio`: connect, host-key
  check, key/agent auth, command exec) is network-facing and exercised against
  real servers rather than in CI.
- Advanced editor (Phase 3): the editor's text structure is now a **rope**
  (`ropey`), so edits and line lookups stay cheap on large files and undo/redo
  snapshots are nearly free. **Several files open at once** as tabs
  (`Ctrl+O` to open another via the explorer, `Ctrl+←/→` to switch,
  `Ctrl+W` to close). **Syntax highlighting** with Tree-sitter for the priority
  languages (Rust, JSON), rendered with fixed, theme-independent colors.
  **Initial LSP support**: a minimal client (`Content-Length` framing, JSON-RPC
  request builders and parsers for `publishDiagnostics` and
  `textDocument/definition`) that drives a real language server (e.g.
  `rust-analyzer`) over stdio — the protocol layer is unit-tested without a
  server.
- Built-in editor (Phase 3): a lightweight editor (`veltor-editor`) for quick,
  safe edits — a multi-line buffer with undo/redo and search, **crash-safe
  atomic save** (same-directory temp file plus rename, so a failure never
  leaves a corrupt file), and **external-change detection** via `notify` plus a
  content fingerprint (an edit made by another program to the open file is
  noticed and the user is warned). Opening the external editor is a first-class
  option: from the explorer, `e` edits in VELTOR and `o` opens the file in
  `$EDITOR`/`$VISUAL` (configurable, platform default otherwise), suspending and
  restoring the TUI. (`tui-textarea` is pinned to an older ratatui/crossterm, so
  the editing model is VELTOR's own and rendered with its ratatui.)
- External Git tool delegation (Phase 2): advanced operations (merge, rebase,
  cherry-pick, conflict resolution, the advanced graph) are delegated to a
  mature TUI. VELTOR detects `lazygit`/`gitui` on `PATH` (or an explicit path),
  configurable via `git.external_tool` in the TOML config; from the Git overlay
  (`o`) or the palette it suspends the TUI, runs the tool on the active
  repository, and restores. When no tool is installed it says so clearly and
  never crashes.
- Everyday Git flow (Phase 2): a native Git engine (`veltor-git`, via `git2`)
  with repository detection, working-tree status, per-file staging/unstaging and
  diff, commit history, local branches with checkout, and a basic stash. Every
  potentially destructive action (checkout, stash pop/drop, branch delete, file
  discard) is refused without confirmation and carries the **exact `git`
  command** it stands for, for the confirmation dialog. Wired into the TUI as a
  Git overlay (`Ctrl+G` then `g`) showing status with live stage/unstage,
  recent history and local branches.
- File explorer (Phase 2): a workspace-confined file engine (`veltor-files`).
  Every caller path goes through a single choke point that rejects escapes via
  `..` and via symlinks that point out of the open root. The tree lists one
  level at a time (so huge repos never walk up front), honors `.gitignore` and
  excludes heavy build/vendor dirs (`node_modules`, `target`, `.git`, `dist`)
  by default. Name search (fuzzy) and content search both run on a cancellable
  background thread so a large repo never blocks the UI, and destructive file
  operations (delete, overwrite) are refused without explicit confirmation.
  Wired into the TUI as an explorer overlay (`Ctrl+G` then `e`) with a bounded
  text preview of the selected file.
- Local terminal engine (Phase 1): terminal output is treated as untrusted and
  sanitized before the VT parser — OSC 52 clipboard *reads* are always rejected,
  *writes* are gated (off by default), and a per-sequence size cap stops an
  unterminated escape from growing memory without bound. Sessions keep bounded
  scrollback with scroll controls, and several run at once as tabs
  (new/next/prev/close); the shell is detected from the environment rather than
  assumed. Wired into the TUI (`Ctrl+G` then `c`/`n`/`b`/`x`, `PgUp`/`PgDn`).
- Keyboard-first UI base (Phase 1): a prefix input model (default `Ctrl+G`)
  that keeps every key going to the terminal except the prefix, with a
  single-shot command mode and quick `Esc` exit; a dependency-free fuzzy
  command palette; configurable, per-workspace panel layouts (hide, resize,
  persist); and accessible themes (default, no-color, high-contrast). Wired
  into the TUI, with conflict-checked keymaps and `insta` UI snapshot tests.
- Configuration, persistence and i18n (Phase 1): a versioned TOML config with
  forward migrations that stores only keyring references, never secret values
  (owner-only permissions on Unix); a bundled-SQLite store for profiles,
  preferences and history that survives across runs; and an i18n catalog
  (English default, Spanish available) with English-then-key fallback, wired
  into the CLI (`VELTOR_LANG` selects the language). `veltor doctor` now also
  checks SQLite.
- Core runtime (Phase 1): global `AppState`, the command → state → event loop
  (`Core`/`CoreHandle` over Tokio) that the UI drives without touching state
  directly, session restore via a `SessionStore` trait (JSON-file store now,
  SQLite later), a generic internal event `Bus`, redacting rotated file logging
  (`tracing` + `tracing-appender`; secrets masked by `veltor-security::redact`),
  and a real `veltor doctor` that checks PTY, Git, the SSH agent, the OS
  keyring, CLI agents and terminal support with a useful exit code.
- Core viability spikes (Phase 0): local CPU/memory metrics (`sysinfo`), Git
  working-tree status and staging (`git2`, vendored libgit2, no external `git`),
  OS keystore access (`keyring`), and SSH host-key verification policy plus
  SHA-256 fingerprinting (`russh` on the `ring` backend, which builds on
  Windows/Linux/macOS without requiring NASM).
- Interactive terminal spike (Phase 0): local PTY sessions via `portable-pty`
  (ConPTY on Windows) with a `vt100` parser, rendered cell-by-cell in a Ratatui
  TUI, and a panic hook that restores the terminal on crash. `veltor` launches
  it; `Ctrl+Q` quits, every other key goes to the shell.
- Cargo workspace scaffolding with the `veltor-*` crates and the `veltor-cli`
  binary, wired to an acyclic dependency graph (Phase 0).
- Cargo.lock committed for reproducible builds.
- `deny.toml` for license/advisory/source control via `cargo-deny`.
- CI matrix (Windows, Linux, macOS): fmt, clippy `-D warnings`, build, test.
- Security workflow: `cargo-audit` and `cargo-deny`.
- Governance files: README, dual license (MIT OR Apache-2.0), CONTRIBUTING,
  SECURITY, CODE_OF_CONDUCT.
- Initial Architecture Decision Records (ADRs): license, PTY/VT choice, project
  name, and the crate dependency graph.

### Changed
- Raised the workspace MSRV to Rust 1.89 to take `rusqlite` 0.41 /
  `libsqlite3-sys` 0.39 (bundled SQLite 3.54.1), which fixes RUSTSEC-2026-0459.
- Replaced the initial GPL-2.0 `LICENSE` with dual `LICENSE-MIT` /
  `LICENSE-APACHE`, per ADR 0001.
