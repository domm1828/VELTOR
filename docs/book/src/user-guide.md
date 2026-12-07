# User guide

## Install

Download a release for your platform from the
[Releases page](https://github.com/domm1828/VELTOR/releases), or build from
source:

```bash
git clone https://github.com/domm1828/VELTOR.git
cd VELTOR
cargo build --release -p veltor-cli
cargo run -p veltor-cli
```

A stable Rust toolchain is required to build (see `rust-toolchain.toml`).

## Commands

```text
veltor [COMMAND]

tui            Launch the interactive terminal (default)
doctor         Diagnose the environment (PTY, Git, keyring, SSH, agents)
agents         List supported CLI agents and whether each is installed
agent run <id> Launch a CLI agent (claude-code | codex | gemini) and interact
ai providers   List model API providers and whether a key is stored
ai login <p>   Store a provider's API key in the OS keyring
ai ask <p> <model> <prompt>   Stream a completion from a provider
context preview <files...>    Preview AI context (tokens) and scan for secrets
mcp tools <command> [args...] Start a declared MCP server and list its tools
monitor [--sort cpu|mem] [--top N]   Show local system metrics
docker         List running containers (only if Docker is installed)

-h, --help     Print help
-V, --version  Print the version
```

## Keys in the TUI

Press **Ctrl+G** for the command prefix, then:

| Key | Action |
|---|---|
| `p` | command palette |
| `e` | file explorer |
| `g` | Git panel |
| `a` | AI agents panel + approval queue |
| `i` | MCP servers panel |
| `m` | system monitor panel |
| `k` | tasks panel |
| `c` | new tab (default shell) |
| `p` → "New tab (choose shell…)" | new tab with a chosen shell profile |
| `n` / `b` | next / previous tab |
| `x` | close tab |
| `q` | quit |
| PgUp / PgDn | scroll |

Open the command palette (`p`) for more: "Theme: choose…" opens a theme
picker that previews each theme live and saves your choice for next time.

In the file explorer, `e` opens the selected file in the editor, `o` in
`$EDITOR`, and `y` copies its path. In the editor, `Ctrl+S` saves, `Ctrl+F`
finds, `Ctrl+Z`/`Ctrl+Y` undo/redo, and `Ctrl+C`/`Ctrl+V` copy the current line
and paste. Every other key goes to the shell.

## Mouse

VELTOR captures the mouse so you can drive it without memorizing keys:

- **Click a tab** to focus it; **middle-click a tab** to close it; **click the
  `+`** to open the new-tab shell picker.
- **Click a row** in the command palette (runs it) or in an overlay list
  (explorer, git, tasks, theme and shell pickers) to select it.
- **Wheel** scrolls the terminal scrollback when no overlay is open, and the
  selection in long overlay lists otherwise.

While the mouse is captured, full-screen programs running inside a tab (vim,
htop, …) do not receive mouse events, and your terminal's native click-drag
selection may be intercepted — hold **Shift** while selecting to bypass capture
and copy text the usual way (supported by most terminals).

## Themed shell prompt (opt-in)

The colorful prompt with git status you may know from starship, oh-my-posh or
oh-my-zsh is drawn by your **shell**, not by VELTOR. VELTOR does not redraw your
prompt, but it can help you turn one on for the sessions it launches — always
opt-in, and it never installs anything or edits your shell config.

1. **Install a prompt tool** yourself (VELTOR only detects it, never installs):
   [starship](https://starship.rs) (`winget install Starship.Starship`, `brew
   install starship`, …) or [oh-my-posh](https://ohmyposh.dev).
2. Open the command palette (`p`) → **"Shell prompt…"** and pick the detected
   tool (or "Off"). The choice is saved. It applies to tabs VELTOR opens from
   then on, by setting `VELTOR_PROMPT` in their environment.
3. Add a **one-time snippet** to your shell's startup file so that variable
   activates the prompt (you add this yourself — VELTOR never edits it), e.g.:

   ```bash
   # ~/.bashrc  (bash)
   [ -n "$VELTOR_PROMPT" ] && eval "$(starship init bash)"
   ```
   ```powershell
   # $PROFILE  (PowerShell)
   if ($env:VELTOR_PROMPT) { Invoke-Expression (&starship init powershell) }
   ```

Shells you open outside VELTOR, and VELTOR sessions when the option is "Off", are
unchanged.

## Language

VELTOR's interface is available in **English** (default) and **Spanish**. Set
the language with the `VELTOR_LANG` environment variable (`en` or `es`) or the
`language` key in the config file.
