//! VELTOR command-line entry point.
//!
//! Phase 0 spike (issues #1, #2): wires the workspace together and launches a
//! minimal interactive TUI that runs the local shell in a PTY, rendered with
//! Ratatui. Also exposes `--version`, `--help` and `doctor`.
//!
//! Phase 1 (issue #4): `doctor` now runs real checks by assembling probes from
//! each crate (this binary is the composition root, so it may depend on them),
//! and the TUI initialises redacting file logging.
//!
//! Phase 2 (issue #8): the TUI gains a file-explorer overlay (`Ctrl+G` then
//! `e`) backed by `veltor-files` — a workspace-confined directory tree that
//! honors `.gitignore`, with a bounded text preview of the selected file.
//!
//! Phase 2 (issue #9): a Git overlay (`Ctrl+G` then `g`) backed by `veltor-git`
//! — working-tree status with per-file stage/unstage, recent history and local
//! branches.
//!
//! Phase 2 (issue #10): advanced Git is delegated to an external tool. The Git
//! overlay's `o` key (and the "Open external Git tool" palette command) suspend
//! the TUI and launch `lazygit`/`gitui` (configurable via `git.external_tool`)
//! on the active repository, reporting clearly when none is installed.
//!
//! Phase 3 (issue #11): a built-in editor backed by `veltor-editor`. From the
//! explorer, `e` opens the selected file in VELTOR's editor (edit, search,
//! undo/redo, atomic save, with an external-change warning via `notify`), and
//! `o` opens it in `$EDITOR`, suspending and restoring the TUI.

use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use ratatui::layout::{Alignment, Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use veltor_editor::{
    editor_command, resolve_editor, Document, FileWatcher, HighlightKind, HighlightSpan, Language,
    RopeBuffer, SyntaxHighlighter,
};
use veltor_files::{list_dir, preview_text, Entry, TextPreview, TreeConfig, Workspace};
use veltor_git::{BranchInfo, CommitInfo, Repo, ToolSearch};
use veltor_i18n::{I18n, Lang};
use veltor_ssh::SessionLocation;
use veltor_terminal::{PtySession, SessionConfig, SessionManager};
use veltor_ui::input::Action;
use veltor_ui::{
    Clipboard, CommandPalette, InputMode, InputRouter, MemoryClipboard, PaletteItem, Routed,
    SystemClipboard, Theme,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Build a translator, resolving the language from the `VELTOR_LANG`
/// environment variable first, then the `language` key in the config file,
/// then defaulting to English.
fn i18n() -> I18n {
    let code = std::env::var("VELTOR_LANG")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            veltor_storage::Config::default_path()
                .and_then(|p| veltor_storage::Config::load(&p))
                .ok()
                .map(|c| c.language)
        })
        .unwrap_or_default();
    I18n::new(Lang::from_code(&code))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            println!("veltor {VERSION}");
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") => {
            print_help();
            ExitCode::SUCCESS
        }
        Some("doctor") => doctor(),
        Some("agents") => agents_list(),
        Some("agent") => agent_run(&args[1..]),
        Some("ai") => ai_cmd(&args[1..]),
        Some("context") => context_cmd(&args[1..]),
        Some("mcp") => mcp_cmd(&args[1..]),
        Some("monitor") => monitor_cmd(&args[1..]),
        Some("docker") => docker_cmd(),
        Some("tui") | None => match run_tui() {
            Ok(code) => code,
            Err(err) => {
                eprintln!("veltor: {err:#}");
                ExitCode::FAILURE
            }
        },
        Some(other) => {
            eprintln!("veltor: unknown command '{other}'\n");
            print_help();
            ExitCode::from(2)
        }
    }
}

fn print_help() {
    let tr = i18n();
    println!("VELTOR {VERSION} — {}", tr.t("app.tagline"));
    println!();
    println!("{}", tr.t("help.usage_h"));
    println!("{}", tr.t("help.usage"));
    println!();
    println!("{}", tr.t("help.commands_h"));
    for key in [
        "help.cmd.tui",
        "help.cmd.doctor",
        "help.cmd.agents",
        "help.cmd.agent_run",
        "help.cmd.ai_providers",
        "help.cmd.ai_login",
        "help.cmd.ai_ask",
        "help.cmd.context",
        "help.cmd.mcp",
        "help.cmd.monitor",
        "help.cmd.docker",
    ] {
        println!("{}", tr.t(key));
    }
    println!();
    println!("{}", tr.t("help.options_h"));
    println!("{}", tr.t("help.opt.help"));
    println!("{}", tr.t("help.opt.version"));
    println!();
    println!("{}", tr.t("help.tui"));
}

/// Run the environment diagnostics. Exit code is 0 unless a check fails.
fn doctor() -> ExitCode {
    use veltor_core::doctor::{self, CheckResult, CheckStatus, Report};
    use veltor_security::KeyringStatus;

    let mut report = Report::new();

    // PTY / ConPTY — required for the terminal panel.
    report.push(match veltor_terminal::probe_pty() {
        Ok(()) => CheckResult::ok("pty", "a pseudo-terminal can be allocated"),
        Err(err) => CheckResult::fail("pty", format!("cannot allocate a PTY: {err}")),
    });

    // Git — vendored libgit2, always present.
    report.push(CheckResult::ok(
        "git",
        format!("libgit2 {}", veltor_git::libgit2_version()),
    ));

    // SSH agent (env-based check lives in core).
    report.push(doctor::check_ssh_agent());

    // Keyring — absent on headless machines, so a miss is a warning, not a fail.
    report.push(match veltor_security::probe_keyring() {
        KeyringStatus::Available => CheckResult::ok("keyring", "OS keystore reachable"),
        KeyringStatus::Unavailable(why) => {
            CheckResult::warn("keyring", format!("keystore not reachable: {why}"))
        }
    });

    // Storage — can a (bundled) SQLite database be opened?
    report.push(match veltor_storage::Db::open_in_memory() {
        Ok(_) => CheckResult::ok("storage", "SQLite available (bundled)"),
        Err(err) => CheckResult::fail("storage", format!("SQLite unavailable: {err}")),
    });

    report.push(doctor::check_cli_agents());
    report.push(doctor::check_terminal());

    let tr = i18n();
    println!("veltor doctor — {}", tr.t("doctor.title"));
    println!();
    for result in &report.results {
        println!(
            "  [{:>4}] {:<11} {}",
            result.status.label(),
            result.name,
            result.detail
        );
    }
    println!();
    match report.worst() {
        CheckStatus::Ok => println!("{}", tr.t("doctor.all_passed")),
        CheckStatus::Warn => println!("{}", tr.t("doctor.warnings")),
        CheckStatus::Fail => println!("{}", tr.t("doctor.failed")),
    }

    ExitCode::from(report.exit_code() as u8)
}

/// List the supported CLI agents and whether each one is installed. A missing
/// agent is reported plainly, never a crash (issue #17).
fn agents_list() -> ExitCode {
    use veltor_ai::AgentAdapter;

    println!("VELTOR {VERSION} — CLI agents");
    println!();
    for adapter in AgentAdapter::builtins() {
        let (mark, state) = if adapter.is_installed() {
            ("[ ok ]", "installed")
        } else {
            ("[ -- ]", "not installed")
        };
        println!(
            "  {mark} {:<12} {:<13} ({})",
            adapter.kind.id(),
            state,
            adapter.program
        );
    }
    println!();
    println!("Launch one with:  veltor agent run <id> [-- agent args...]");
    ExitCode::SUCCESS
}

/// Launch a CLI agent and hand it the terminal so the user interacts with it
/// directly (issue #17). The agent keeps its own behaviour; VELTOR only starts
/// it in the current directory and reports cleanly if it is not installed.
fn agent_run(rest: &[String]) -> ExitCode {
    use std::process::Command;

    use veltor_ai::AgentAdapter;

    // Expect: run <id> [-- extra args...]
    if rest.first().map(String::as_str) != Some("run") || rest.len() < 2 {
        eprintln!("usage: veltor agent run <claude-code|codex|gemini> [-- args...]");
        return ExitCode::from(2);
    }
    let id = rest[1].as_str();
    let adapter = match id {
        "claude-code" | "claude" => AgentAdapter::claude_code(),
        "codex" => AgentAdapter::codex(),
        "gemini" => AgentAdapter::gemini(),
        other => {
            eprintln!("veltor: unknown agent '{other}' (expected claude-code, codex or gemini)");
            return ExitCode::from(2);
        }
    };

    // Everything after a literal `--` is passed through to the agent untouched.
    let extra: Vec<String> = match rest.iter().position(|a| a == "--") {
        Some(sep) => rest[sep + 1..].to_vec(),
        None => Vec::new(),
    };

    if !adapter.is_installed() {
        eprintln!(
            "veltor: {} is not installed (program '{}' not found on PATH)",
            adapter.name, adapter.program
        );
        return ExitCode::from(1);
    }

    // Inherit the terminal's stdio so the agent is fully interactive. Time the
    // run so a long session raises a "finished" notification (issue #24).
    let started = std::time::Instant::now();
    match Command::new(&adapter.program)
        .args(adapter.args_for(&extra))
        .status()
    {
        Ok(status) => {
            notify_if_long(&format!("agent {}", adapter.name), started.elapsed());
            ExitCode::from(status.code().unwrap_or(1) as u8)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("veltor: {} is not installed", adapter.name);
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!("veltor: could not start {}: {e}", adapter.name);
            ExitCode::FAILURE
        }
    }
}

/// Raise a status-bar notification if a command ran past the notifier's
/// threshold (issue #24). In the non-interactive CLI the status bar is stderr.
fn notify_if_long(command: &str, elapsed: std::time::Duration) {
    use veltor_core::NotificationCenter;
    let mut center = NotificationCenter::new();
    if let Some(n) = center.on_command_finished(command, elapsed) {
        eprintln!("\n🔔 {} — {}", n.title, n.body);
    }
}

/// Map a provider argument to its kind, accepting the common aliases.
fn provider_kind(arg: &str) -> Option<veltor_ai::ProviderKind> {
    use veltor_ai::ProviderKind;
    match arg {
        "openai" => Some(ProviderKind::OpenAi),
        "anthropic" | "claude" => Some(ProviderKind::Anthropic),
        "gemini" | "google" => Some(ProviderKind::Gemini),
        "local" => Some(ProviderKind::Local),
        "compatible" | "openai-compatible" => Some(ProviderKind::OpenAiCompatible),
        _ => None,
    }
}

/// `veltor ai ...` — model API providers (issue #19).
fn ai_cmd(rest: &[String]) -> ExitCode {
    use veltor_ai::ProviderKind;

    match rest.first().map(String::as_str) {
        Some("providers") => {
            println!("VELTOR {VERSION} — model API providers");
            println!();
            for kind in [
                ProviderKind::OpenAi,
                ProviderKind::Anthropic,
                ProviderKind::Gemini,
            ] {
                let mark = if veltor_ai::has_api_key(kind) {
                    "[ key ]"
                } else {
                    "[  -  ]"
                };
                println!("  {mark} {}", kind.id());
            }
            println!();
            println!("Store a key with:  VELTOR_AI_KEY=... veltor ai login <provider>");
            ExitCode::SUCCESS
        }
        Some("login") => {
            let Some(kind) = rest.get(1).and_then(|p| provider_kind(p)) else {
                eprintln!("usage: VELTOR_AI_KEY=... veltor ai login <openai|anthropic|gemini>");
                return ExitCode::from(2);
            };
            let key = match env::var("VELTOR_AI_KEY") {
                Ok(k) if !k.trim().is_empty() => k,
                _ => {
                    eprintln!(
                        "veltor: set the key in the VELTOR_AI_KEY environment variable first \
                         (it is read once and stored in the OS keyring, never printed or logged)"
                    );
                    return ExitCode::from(2);
                }
            };
            match veltor_ai::store_api_key(kind, &key) {
                Ok(()) => {
                    println!("Stored a key for {} in the OS keyring.", kind.id());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("veltor: could not store the key: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("ask") => ai_ask(&rest[1..]),
        _ => {
            eprintln!("usage: veltor ai <providers|login|ask>");
            ExitCode::from(2)
        }
    }
}

/// `veltor ai ask <provider> <model> <prompt...>` — stream one completion.
/// Network-facing: needs a stored key and connectivity (issue #19).
fn ai_ask(args: &[String]) -> ExitCode {
    use std::io::Write as _;

    use veltor_ai::{ApiClient, ChatMessage, ChatRequest, ProviderConfig};

    if args.len() < 3 {
        eprintln!("usage: veltor ai ask <provider> <model> <prompt...>");
        return ExitCode::from(2);
    }
    let Some(kind) = provider_kind(&args[0]) else {
        eprintln!("veltor: unknown provider '{}'", args[0]);
        return ExitCode::from(2);
    };
    let model = args[1].clone();
    let prompt = args[2..].join(" ");

    let key = match veltor_ai::api_key(kind) {
        Ok(k) => k,
        Err(_) => {
            eprintln!(
                "veltor: no key stored for {}. Run: VELTOR_AI_KEY=... veltor ai login {}",
                kind.id(),
                kind.id()
            );
            return ExitCode::from(1);
        }
    };

    let Some(config) = ProviderConfig::with_defaults(kind, model) else {
        eprintln!(
            "veltor: {} needs an explicit base URL (not supported from the CLI)",
            kind.id()
        );
        return ExitCode::from(2);
    };
    let request = ChatRequest::new(vec![ChatMessage::user(prompt)]);

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("veltor: could not start async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };

    let result = runtime.block_on(async {
        let client = ApiClient::new()?;
        let usage = client
            .stream_chat(&config, &request, &key, |delta| {
                print!("{delta}");
                let _ = std::io::stdout().flush();
            })
            .await?;
        Ok::<_, veltor_ai::AgentError>(usage)
    });

    println!();
    match result {
        Ok(usage) => {
            eprintln!("— {}", usage.summary());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("veltor: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `veltor context preview <files...>` — gather selected files from the current
/// workspace, show the exact list and token estimate, and scan for secrets,
/// refusing (with file and line) if any are found (issue #20).
fn context_cmd(rest: &[String]) -> ExitCode {
    use veltor_context::{gather_file, ContextSet};
    use veltor_files::Workspace;

    if rest.first().map(String::as_str) != Some("preview") || rest.len() < 2 {
        eprintln!("usage: veltor context preview <file> [file...]");
        return ExitCode::from(2);
    }

    let cwd = match env::current_dir() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("veltor: cannot read current directory: {e}");
            return ExitCode::FAILURE;
        }
    };
    let ws = match Workspace::new(&cwd) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("veltor: {e}");
            return ExitCode::FAILURE;
        }
    };

    let mut items = Vec::new();
    for rel in &rest[1..] {
        match gather_file(&ws, rel) {
            Ok(item) => items.push(item),
            Err(e) => {
                eprintln!("veltor: cannot read '{rel}': {e}");
                return ExitCode::from(1);
            }
        }
    }

    match ContextSet::build(items) {
        Ok(set) => {
            let preview = set.preview();
            println!("Context preview — {} item(s):", preview.files.len());
            for f in &preview.files {
                println!("  {:>6} tok  {}", f.tokens, f.label);
            }
            println!("  {:>6} tok  TOTAL", preview.total_tokens);
            println!("\nNo secrets found; safe to send.");
            ExitCode::SUCCESS
        }
        Err(blocked) => {
            eprint!("{blocked}");
            eprintln!("\nSend blocked. Exclude the file(s) above or confirm explicitly.");
            ExitCode::from(1)
        }
    }
}

/// Shorten a path for the status bar: replace the home directory with `~`.
fn shorten_path(p: &std::path::Path) -> String {
    let full = p.display().to_string();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    if let Some(home) = home {
        let home = home.to_string_lossy();
        if !home.is_empty() {
            if let Some(rest) = full.strip_prefix(home.as_ref()) {
                return format!("~{rest}");
            }
        }
    }
    full
}

/// Read the git branch and dirty state for a directory. Best-effort: not a repo
/// (or any error) yields `(None, false)`.
/// A compact working-tree summary for the dashboard GIT panel and the
/// status-bar context: the current branch, staged / modified / untracked
/// counts, and the number of local branches. Outside a repository every field
/// is empty (`branch` is `None`).
#[derive(Debug, Clone, Default)]
struct GitSummary {
    branch: Option<String>,
    staged: usize,
    modified: usize,
    untracked: usize,
    branches: usize,
}

impl GitSummary {
    /// Whether the working tree has any staged, modified or untracked change.
    fn is_dirty(&self) -> bool {
        self.staged > 0 || self.modified > 0 || self.untracked > 0
    }
}

/// Read a [`GitSummary`] for the repository containing `cwd`. Best-effort: a
/// missing repository or any libgit2 error yields the default (empty) summary.
fn read_git_summary(cwd: &std::path::Path) -> GitSummary {
    let Ok(repo) = veltor_git::Repo::discover(cwd) else {
        return GitSummary::default();
    };
    let Ok(st) = repo.status() else {
        return GitSummary::default();
    };
    let branches = repo.local_branches().map(|b| b.len()).unwrap_or(0);
    GitSummary {
        branch: st.branch,
        staged: st.staged.len(),
        modified: st.modified.len(),
        untracked: st.untracked.len(),
        branches,
    }
}

/// Read declared MCP servers from the user config, converting each to a runtime
/// [`veltor_mcp::ServerConfig`]. Best-effort: a missing or unreadable config
/// yields none. An unknown or empty source is treated as the most restrictive
/// (`repository`), so it needs explicit confirmation to start.
fn load_mcp_servers() -> Vec<veltor_mcp::ServerConfig> {
    use veltor_mcp::{ServerConfig, ServerSource};

    let config = match veltor_storage::Config::default_path()
        .and_then(|p| veltor_storage::Config::load(&p))
    {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    config
        .mcp
        .servers
        .iter()
        .map(|s| {
            let source = match s.source.as_str() {
                "user" => ServerSource::UserConfig,
                "workspace" => ServerSource::Workspace,
                _ => ServerSource::Repository,
            };
            ServerConfig::new(s.name.clone(), s.command.clone(), s.args.clone(), source)
        })
        .collect()
}

/// `veltor mcp tools <command> [args...]` — start a user-declared stdio MCP
/// server, run the initialize handshake and list its tools (issue #22).
/// Network/process-facing: needs a real MCP server installed.
fn mcp_cmd(rest: &[String]) -> ExitCode {
    use veltor_mcp::{McpClient, ServerConfig, ServerSource};

    if rest.first().map(String::as_str) != Some("tools") || rest.len() < 2 {
        eprintln!("usage: veltor mcp tools <command> [args...]");
        return ExitCode::from(2);
    }
    let command = rest[1].clone();
    let args: Vec<String> = rest[2..].to_vec();

    // A server the user launched by hand is a user declaration: trusted.
    let config = ServerConfig::new("cli", command, args, ServerSource::UserConfig);

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("veltor: could not start async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };

    let result = runtime.block_on(async {
        // The user invoked this directly, so confirmation is implied.
        let mut client = McpClient::start(&config, true)?;
        client.initialize().await?;
        let tools = client.list_tools().await?;
        let _ = client.stop().await;
        Ok::<_, veltor_mcp::McpError>(tools)
    });

    match result {
        Ok(tools) => {
            println!("MCP server exposes {} tool(s):", tools.len());
            for t in &tools {
                if t.description.is_empty() {
                    println!("  {}", t.name);
                } else {
                    println!("  {:<24} {}", t.name, t.description);
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("veltor: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `veltor monitor [--sort cpu|mem] [--top N]` — one-shot local system monitor
/// (issue #23): CPU (global + per core), RAM/swap, disks, network, a process
/// list sortable by CPU or memory, uptime/load and temperatures. Unavailable
/// values are shown as such, never as a fabricated zero.
fn monitor_cmd(rest: &[String]) -> ExitCode {
    use veltor_monitor::{collect_local, format_bytes, sort_processes, ProcessSort};

    let mut sort = ProcessSort::Cpu;
    let mut top = 10usize;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--sort" => {
                i += 1;
                match rest.get(i).map(String::as_str) {
                    Some("cpu") => sort = ProcessSort::Cpu,
                    Some("mem" | "memory") => sort = ProcessSort::Memory,
                    _ => {
                        eprintln!("usage: veltor monitor [--sort cpu|mem] [--top N]");
                        return ExitCode::from(2);
                    }
                }
            }
            "--top" => {
                i += 1;
                match rest.get(i).and_then(|n| n.parse::<usize>().ok()) {
                    Some(n) if n > 0 => top = n,
                    _ => {
                        eprintln!("veltor: --top needs a positive number");
                        return ExitCode::from(2);
                    }
                }
            }
            other => {
                eprintln!("veltor: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let fmt_opt_pct = |v: Option<f32>| match v {
        Some(p) => format!("{p:.1}%"),
        None => "no disponible".to_owned(),
    };

    let mut report = collect_local();
    println!("veltor monitor — local system\n");

    println!(
        "CPU: {}  ({} cores)",
        fmt_opt_pct(report.cpu.global_percent),
        report.cpu.per_core_percent.len()
    );
    let m = &report.memory;
    println!(
        "RAM: {} / {} used ({} available)",
        format_bytes(m.used_bytes),
        format_bytes(m.total_bytes),
        format_bytes(m.available_bytes)
    );
    if m.swap_total_bytes > 0 {
        println!(
            "Swap: {} / {} used",
            format_bytes(m.swap_used_bytes),
            format_bytes(m.swap_total_bytes)
        );
    } else {
        println!("Swap: no disponible");
    }

    let load = &report.load;
    let fmt_load = |v: Option<f64>| match v {
        Some(x) => format!("{x:.2}"),
        None => "no disponible".to_owned(),
    };
    println!(
        "Uptime: {}s   Load: {} / {} / {}",
        load.uptime_secs,
        fmt_load(load.load_one),
        fmt_load(load.load_five),
        fmt_load(load.load_fifteen)
    );

    if report.disks.is_empty() {
        println!("\nDisks: no disponible");
    } else {
        println!("\nDisks:");
        for d in &report.disks {
            println!(
                "  {:<16} {} free of {} ({})",
                d.mount_point,
                format_bytes(d.available_bytes),
                format_bytes(d.total_bytes),
                d.file_system
            );
        }
    }

    if !report.networks.is_empty() {
        println!("\nNetwork (since boot):");
        for n in &report.networks {
            println!(
                "  {:<16} ↓ {}  ↑ {}",
                n.interface,
                format_bytes(n.total_received_bytes),
                format_bytes(n.total_transmitted_bytes)
            );
        }
    }

    if !report.temperatures.is_empty() {
        println!("\nTemperatures:");
        for t in &report.temperatures {
            match t.celsius {
                Some(c) => println!("  {:<24} {c:.1} °C", t.label),
                None => println!("  {:<24} no disponible", t.label),
            }
        }
    }

    let sort_label = match sort {
        ProcessSort::Cpu => "CPU",
        ProcessSort::Memory => "memory",
    };
    sort_processes(&mut report.processes, sort);
    println!("\nTop {top} processes by {sort_label}:");
    println!("      PID    CPU%         MEM  USER         NAME");
    for p in report.processes.iter().take(top) {
        println!(
            "  {:>7}  {:>5.1}  {:>10}  {:<12} {}",
            p.pid,
            p.cpu_percent,
            format_bytes(p.memory_bytes),
            p.user.as_deref().unwrap_or("?"),
            p.name
        );
    }

    ExitCode::SUCCESS
}

/// `veltor docker` — list running containers if Docker is installed; otherwise
/// say so plainly without failing hard (issue #25). Docker is never assumed.
fn docker_cmd() -> ExitCode {
    use std::process::Command;

    use veltor_monitor::{docker_available, parse_ps, ps_command};

    if !docker_available() {
        println!("Docker is not installed — the Docker view is unavailable.");
        return ExitCode::SUCCESS;
    }

    let (program, args) = ps_command();
    match Command::new(program).args(&args).output() {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            let containers = parse_ps(&text);
            if containers.is_empty() {
                println!("Docker is running; no containers are up.");
            } else {
                println!("Running containers ({}):", containers.len());
                println!("  {:<14} {:<28} {:<16} STATUS", "ID", "IMAGE", "NAME");
                for c in &containers {
                    let short_id: String = c.id.chars().take(12).collect();
                    println!(
                        "  {short_id:<14} {:<28} {:<16} {}",
                        c.image, c.name, c.status
                    );
                }
            }
            ExitCode::SUCCESS
        }
        Ok(out) => {
            // Docker CLI present but the daemon is unreachable: report, don't crash.
            let err = String::from_utf8_lossy(&out.stderr);
            eprintln!(
                "veltor: docker is installed but not responding: {}",
                err.trim()
            );
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!("veltor: could not run docker: {e}");
            ExitCode::from(1)
        }
    }
}

/// Open the OS clipboard, falling back to an in-memory one when there is no
/// backend (e.g. a headless session) so copy/paste never crashes the TUI.
fn open_clipboard() -> Box<dyn Clipboard> {
    match SystemClipboard::new() {
        Ok(cb) => Box::new(cb),
        Err(_) => Box::new(MemoryClipboard::new()),
    }
}

/// Set up the terminal, run the event loop, and restore on exit.
fn run_tui() -> Result<ExitCode> {
    // Best-effort redacting file logging; failure must not block the TUI.
    let _log_guard = veltor_core::logging::default_log_dir()
        .and_then(veltor_core::logging::init_file_logging)
        .ok();
    tracing::info!("veltor {VERSION} starting TUI");

    veltor_ui::install_panic_hook();
    let mut terminal = ratatui::init();
    // Bracketed paste: a terminal paste arrives as one Event::Paste, not as a
    // storm of keystrokes, so it inserts atomically (issue #57). Best-effort.
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste);
    // Mouse capture: clicks select tabs/overlay rows and the wheel scrolls the
    // scrollback and long lists (issue #81). While captured, inner TUI apps do
    // not receive mouse events; most terminals still allow native selection with
    // Shift held. Best-effort.
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::EnableMouseCapture);
    let result = App::new(&terminal).and_then(|app| app.run(&mut terminal));
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableMouseCapture);
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableBracketedPaste);
    ratatui::restore();
    tracing::info!("veltor TUI stopped");
    result?;
    Ok(ExitCode::SUCCESS)
}

/// What a click on the tab bar landed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabHit {
    Tab(usize),
    Plus,
}

/// Which dashboard panel currently has the keyboard, when no overlay is open.
/// The terminal is the default; focusing the explorer lets the arrows/Enter
/// drive it inline instead of going to the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DashFocus {
    Terminal,
    Explorer,
    Editor,
}

/// What, if anything, is overlaid on top of the panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overlay {
    None,
    Palette,
    Explorer,
    Git,
    Editor,
    Monitor,
    Tasks,
    Agents,
    Mcp,
    Help,
    Profiles,
    Theme,
    Prompt,
}

/// Which pane of the agents overlay has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AgentsPane {
    Sessions,
    Approvals,
}

/// Which pane of the MCP overlay has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum McpPane {
    Servers,
    Tools,
}

/// The interactive TUI: terminal sessions shown as tabs, plus VELTOR's
/// keyboard-first chrome — the prefix input model, command palette and
/// accessible themes (issue #5), over the local terminal engine with
/// sanitized output, bounded scrollback and multiple sessions (issue #6).
struct App {
    sessions: SessionManager,
    router: InputRouter,
    palette: CommandPalette,
    theme: Theme,
    overlay: Overlay,
    /// The file-explorer state, present while the explorer overlay is open.
    explorer: Option<Explorer>,
    /// The Git panel state, present while the Git overlay is open.
    git: Option<GitPanel>,
    /// The editor state, present while the editor overlay is open.
    editor: Option<Editor>,
    /// The system-monitor state, present while the monitor overlay is open.
    monitor: Option<MonitorPanel>,
    /// In-flight jobs: terminal sessions (running) and external launches.
    tasks: veltor_core::TaskTable,
    /// Selected row in the tasks panel.
    task_sel: usize,
    /// Supervised AI agent sessions.
    agents: veltor_ai::AgentPanel,
    /// The unified approval queue across all agents.
    approvals: veltor_ai::ApprovalQueue,
    /// Agent-launch commands held until their approval request is decided, keyed
    /// by the stable per-adapter approval id and carrying the panel session id.
    held_agent_cmds:
        std::collections::HashMap<veltor_ai::SessionId, (veltor_ai::SessionId, String, Command)>,
    /// An approved agent launch waiting for the run loop to suspend the TUI.
    pending_agent_launch: Option<(veltor_ai::SessionId, String, Command)>,
    /// Selections and focused pane in the agents overlay.
    agent_sel: usize,
    approval_sel: usize,
    agents_pane: AgentsPane,
    /// Declared MCP servers (from config) and their live state.
    mcp_servers: Vec<veltor_mcp::ServerConfig>,
    /// Per-server tool permissions, keyed by server name.
    mcp_perms: std::collections::HashMap<String, veltor_mcp::ToolPermissions>,
    /// Tools discovered for a server after a successful start (name, description).
    mcp_tools: std::collections::HashMap<String, Vec<(String, String)>>,
    /// The audit log of tool calls.
    mcp_log: veltor_mcp::CallLog,
    /// Servers the operator confirmed to start (for repository-sourced ones).
    mcp_confirmed: std::collections::HashSet<String>,
    mcp_server_sel: usize,
    mcp_tool_sel: usize,
    mcp_pane: McpPane,
    /// Status-bar context: VELTOR's working directory (shortened) and the git
    /// branch/dirty state of that directory, refreshed on a timer.
    ctx_cwd: String,
    ctx_branch: Option<String>,
    ctx_dirty: bool,
    ctx_last_refresh: std::time::Instant,
    /// Working-tree counts for the dashboard GIT panel (staged / modified /
    /// untracked / local branches), refreshed on the same timer as the context.
    ctx_git: GitSummary,
    /// Detected shell profiles and selection, for the new-tab profile picker.
    profiles: Vec<veltor_terminal::ShellProfile>,
    profile_sel: usize,
    /// Opt-in themed prompt: the chosen tool program (empty = off), the detected
    /// tools and the picker selection.
    prompt_tool: String,
    prompt_tools: Vec<veltor_terminal::PromptTool>,
    prompt_sel: usize,
    /// Theme picker: selection index and the theme to restore on cancel.
    theme_sel: usize,
    theme_original: Theme,
    /// Mouse geometry recorded during draw: the tab bar rect and the active
    /// overlay's clickable list rows (item `i` at `y + i`). Updated each frame.
    tabs_geom: std::cell::Cell<Option<Rect>>,
    click_body: std::cell::Cell<Option<Rect>>,
    /// A periodic local metrics snapshot for the dashboard monitor panel.
    dash_monitor: Option<veltor_monitor::LocalReport>,
    dash_monitor_at: std::time::Instant,
    /// The terminal panel's inner screen size (cols, rows) from the last frame,
    /// so the PTY can be resized to the panel rather than the whole window.
    term_screen: std::cell::Cell<Option<(u16, u16)>>,
    /// Which dashboard panel has the keyboard (terminal by default).
    dash_focus: DashFocus,
    /// Dashboard click geometry from the last frame: the explorer panel, its
    /// inner list (row `i` at `y + i`), and the terminal panel.
    ex_panel_geom: std::cell::Cell<Option<Rect>>,
    ex_list_geom: std::cell::Cell<Option<Rect>>,
    term_panel_geom: std::cell::Cell<Option<Rect>>,
    editor_panel_geom: std::cell::Cell<Option<Rect>>,
    git_panel_geom: std::cell::Cell<Option<Rect>>,
    monitor_panel_geom: std::cell::Cell<Option<Rect>>,
    /// Editor gutter diff markers (0-based new-file line → mark) for the active
    /// tab, and the path they were computed for. Refreshed on the context timer
    /// and after a save, so the gutter tracks changes against `HEAD`.
    editor_diff: std::collections::BTreeMap<usize, DiffMark>,
    editor_diff_path: Option<std::path::PathBuf>,
    /// The last left click (col, row, time), to detect double-clicks.
    last_click: Option<(u16, u16, std::time::Instant)>,
    /// Configured external Git tool (empty = auto-detect), from the TOML config.
    git_tool_pref: String,
    /// A pending request to suspend the TUI and run a process (name + command).
    pending_launch: Option<(String, Command)>,
    /// Where the active session runs (local, or a remote host): shown
    /// permanently in the top bar so remote work is never mistaken for local.
    session_location: SessionLocation,
    hint: String,
    /// Last known terminal body size (cols, rows), excluding tab/status bars.
    size: (u16, u16),
    /// Counter for labeling new tabs.
    next_tab: usize,
    /// The local clipboard for user copy/paste (OS-backed when available, else
    /// an in-memory fallback so the feature never crashes).
    clipboard: Box<dyn Clipboard>,
    /// The translator for user-facing chrome (English or Spanish).
    tr: I18n,
    should_quit: bool,
}

impl App {
    fn new(terminal: &DefaultTerminal) -> Result<App> {
        let size = terminal.size()?;
        let cols = size.width.max(1);
        // Reserve the top line for tabs and the bottom line for the status bar.
        let rows = size.height.saturating_sub(2).max(1);
        // Best-effort: read the configured external Git tool from the config.
        let git_tool_pref = veltor_storage::Config::default_path()
            .and_then(|p| veltor_storage::Config::load(&p))
            .map(|c| c.git.external_tool)
            .unwrap_or_default();
        // Best-effort: restore the saved theme and opt-in prompt tool.
        let saved = veltor_storage::Config::default_path()
            .and_then(|p| veltor_storage::Config::load(&p))
            .ok();
        let theme = saved
            .as_ref()
            .and_then(|c| Theme::from_name(&c.theme))
            .unwrap_or_default();
        let prompt_tool = saved.map(|c| c.prompt.tool).unwrap_or_default();
        let mcp_servers = load_mcp_servers();
        let cwd = std::env::current_dir().ok();
        let ctx_cwd = cwd.as_deref().map(shorten_path).unwrap_or_default();
        let ctx_git = cwd.as_deref().map(read_git_summary).unwrap_or_default();
        let ctx_branch = ctx_git.branch.clone();
        let ctx_dirty = ctx_git.is_dirty();

        let env = prompt_env(&prompt_tool);
        let mut sessions = SessionManager::new();
        sessions.open(PtySession::spawn_with(SessionConfig {
            rows,
            cols,
            label: "shell".to_owned(),
            env,
            ..SessionConfig::default()
        })?);
        let tr = i18n();
        let router = InputRouter::default();
        let palette = CommandPalette::new(palette_items(router.keymap()));
        Ok(App {
            sessions,
            router,
            palette,
            theme,
            overlay: Overlay::None,
            // Opened once so the dashboard's explorer panel has a tree to show.
            explorer: Explorer::open().ok(),
            git: None,
            editor: None,
            monitor: None,
            tasks: veltor_core::TaskTable::new(),
            task_sel: 0,
            agents: veltor_ai::AgentPanel::new(),
            approvals: veltor_ai::ApprovalQueue::new(),
            held_agent_cmds: std::collections::HashMap::new(),
            pending_agent_launch: None,
            agent_sel: 0,
            approval_sel: 0,
            agents_pane: AgentsPane::Approvals,
            mcp_servers,
            mcp_perms: std::collections::HashMap::new(),
            mcp_tools: std::collections::HashMap::new(),
            mcp_log: veltor_mcp::CallLog::new(),
            mcp_confirmed: std::collections::HashSet::new(),
            mcp_server_sel: 0,
            mcp_tool_sel: 0,
            mcp_pane: McpPane::Servers,
            ctx_cwd,
            ctx_branch,
            ctx_dirty,
            ctx_last_refresh: std::time::Instant::now(),
            ctx_git,
            profiles: Vec::new(),
            profile_sel: 0,
            prompt_tool,
            prompt_tools: Vec::new(),
            prompt_sel: 0,
            theme_sel: 0,
            theme_original: theme,
            tabs_geom: std::cell::Cell::new(None),
            click_body: std::cell::Cell::new(None),
            dash_monitor: None,
            dash_monitor_at: std::time::Instant::now(),
            term_screen: std::cell::Cell::new(None),
            dash_focus: DashFocus::Terminal,
            ex_panel_geom: std::cell::Cell::new(None),
            ex_list_geom: std::cell::Cell::new(None),
            term_panel_geom: std::cell::Cell::new(None),
            editor_panel_geom: std::cell::Cell::new(None),
            git_panel_geom: std::cell::Cell::new(None),
            monitor_panel_geom: std::cell::Cell::new(None),
            editor_diff: std::collections::BTreeMap::new(),
            editor_diff_path: None,
            last_click: None,
            git_tool_pref,
            pending_launch: None,
            session_location: SessionLocation::Local,
            hint: tr.t("hint.default").to_owned(),
            size: (cols, rows),
            next_tab: 2,
            clipboard: open_clipboard(),
            tr,
            should_quit: false,
        })
    }

    fn run(mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        loop {
            self.sessions.pump_all();
            // A session whose shell exited closes its own tab; when the last
            // tab closes, VELTOR quits.
            if self.sessions.active().is_some_and(|s| !s.is_alive()) {
                self.sessions.close_active();
            }
            if self.sessions.is_empty() {
                break;
            }

            // While the editor is open, surface external changes to the file.
            self.poll_editor_watch();
            // While the monitor is open, refresh its metrics on its interval.
            self.poll_monitor_refresh();
            // Keep the task table in step with the live terminal sessions.
            self.sync_session_tasks();
            // Refresh the status-bar git context on its timer.
            self.poll_context_refresh();
            // Refresh the dashboard's local metrics snapshot on its interval.
            self.poll_dash_monitor();
            // Keep the PTY sized to the terminal panel (not the whole window).
            self.sync_term_size()?;

            terminal.draw(|frame| self.draw(frame))?;

            if event::poll(Duration::from_millis(16))? {
                match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => self.on_key(key)?,
                    Event::Mouse(mouse) => self.on_mouse(mouse),
                    Event::Paste(text) => self.on_paste(&text),
                    Event::Resize(width, height) => {
                        let cols = width.max(1);
                        let rows = height.saturating_sub(2).max(1);
                        self.size = (cols, rows);
                        self.sessions.resize_all(rows, cols)?;
                    }
                    _ => {}
                }
            }

            // A requested external process runs with the TUI suspended, now that
            // the terminal is not borrowed by the draw/event calls above.
            if let Some((name, command)) = self.pending_launch.take() {
                self.launch_external(terminal, &name, command, None)?;
            }
            // An approved agent launch runs the same way, tied to its session.
            if let Some((sid, name, command)) = self.pending_agent_launch.take() {
                self.agents.set_status(sid, veltor_ai::AgentStatus::Running);
                self.launch_external(terminal, &name, command, Some(sid))?;
            }

            if self.should_quit {
                break;
            }
        }
        Ok(())
    }

    /// Suspend the TUI, run `command` with the inherited terminal, then restore
    /// the TUI. A missing/failing process is reported, never fatal. If the
    /// editor is open afterwards, re-check for an external change (the launched
    /// process may have edited the open file).
    fn launch_external(
        &mut self,
        terminal: &mut DefaultTerminal,
        name: &str,
        mut command: Command,
        agent: Option<veltor_ai::SessionId>,
    ) -> Result<()> {
        let task = self
            .tasks
            .start(veltor_core::TaskKind::Other, name.to_owned());
        // Release mouse capture so the external process gets a normal terminal.
        let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableMouseCapture);
        ratatui::restore();
        let status = command.status();
        *terminal = ratatui::init();
        let _ = crossterm::execute!(std::io::stdout(), crossterm::event::EnableMouseCapture);
        let _ = terminal.clear();
        self.hint = match &status {
            Ok(s) if s.success() => format!("{name} exited"),
            Ok(s) => format!("{name} exited ({s})"),
            Err(err) => format!("failed to launch {name}: {err}"),
        };
        match status {
            Ok(s) => {
                let code = s.code().unwrap_or(0);
                self.tasks.finish(task, code);
                if let Some(id) = agent {
                    self.agents
                        .set_status(id, veltor_ai::AgentStatus::Finished(code));
                }
            }
            Err(ref err) => {
                self.tasks
                    .set_status(task, veltor_core::TaskStatus::Failed(None));
                if let Some(id) = agent {
                    self.agents
                        .set_status(id, veltor_ai::AgentStatus::Error(err.to_string()));
                }
            }
        }
        self.poll_editor_watch();
        Ok(())
    }

    /// If the editor is open, check whether its file changed on disk and flag it.
    fn poll_editor_watch(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            editor.poll_external_change();
        }
    }

    /// Resolve the external Git tool and queue it to launch on `repo_root`, or
    /// report clearly (without crashing) that none is installed.
    fn request_external_git(&mut self, repo_root: PathBuf) {
        let pref = self.git_tool_pref_opt().map(str::to_owned);
        match veltor_git::find_git_tool(pref.as_deref()) {
            ToolSearch::Found(tool) => {
                self.hint = format!("Launching {}…", tool.name);
                self.overlay = Overlay::None;
                self.git = None;
                self.pending_launch = Some((tool.name.clone(), tool.command(&repo_root)));
            }
            ToolSearch::NotFound { tried } => {
                self.hint = format!(
                    "No Git tool found (tried: {}). Set git.external_tool in config.",
                    tried.join(", ")
                );
            }
        }
    }

    fn git_tool_pref_opt(&self) -> Option<&str> {
        let trimmed = self.git_tool_pref.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    }

    /// Handle a bracketed paste: insert the text atomically into whatever has
    /// focus — the editor buffer, the command palette, or the active shell
    /// (issue #57).
    fn on_paste(&mut self, text: &str) {
        match self.overlay {
            Overlay::Editor => {
                if let Some(e) = self.editor.as_mut() {
                    e.paste(text);
                }
            }
            Overlay::Palette => {
                for c in text.chars().filter(|c| *c != '\n' && *c != '\r') {
                    self.palette.push(c);
                }
            }
            Overlay::None => {
                if let Some(session) = self.sessions.active_mut() {
                    let _ = session.send_input(text.as_bytes());
                }
            }
            _ => {}
        }
    }

    /// Copy `text` to the local clipboard, reporting the outcome in the hint
    /// line. A missing clipboard backend is reported, never fatal (issue #57).
    fn copy_to_clipboard(&mut self, text: &str, what: &str) {
        self.hint = match self.clipboard.set_text(text) {
            Ok(()) => format!("Copied {what} to clipboard"),
            Err(e) => format!("Clipboard unavailable: {e}"),
        };
    }

    /// Route a key press: to the palette if it is open, otherwise through the
    /// input state machine (terminal vs command mode).
    fn on_key(&mut self, key: KeyEvent) -> Result<()> {
        match self.overlay {
            Overlay::Palette => {
                self.on_palette_key(key);
                return Ok(());
            }
            Overlay::Explorer => {
                self.on_explorer_key(key);
                return Ok(());
            }
            Overlay::Git => {
                self.on_git_key(key);
                return Ok(());
            }
            Overlay::Editor => {
                self.on_editor_key(key);
                return Ok(());
            }
            Overlay::Monitor => {
                self.on_monitor_key(key);
                return Ok(());
            }
            Overlay::Tasks => {
                self.on_tasks_key(key);
                return Ok(());
            }
            Overlay::Agents => {
                self.on_agents_key(key);
                return Ok(());
            }
            Overlay::Mcp => {
                self.on_mcp_key(key);
                return Ok(());
            }
            Overlay::Help => {
                // Any key closes the help overlay.
                self.overlay = Overlay::None;
                self.hint = self.tr.t("hint.default").to_owned();
                return Ok(());
            }
            Overlay::Profiles => {
                self.on_profiles_key(key);
                return Ok(());
            }
            Overlay::Theme => {
                self.on_theme_key(key);
                return Ok(());
            }
            Overlay::Prompt => {
                self.on_prompt_key(key);
                return Ok(());
            }
            Overlay::None => {}
        }
        // F1 opens help from the terminal without the prefix.
        if key.code == KeyCode::F(1) {
            self.open_help();
            return Ok(());
        }
        // When the explorer panel has focus, the keyboard drives it inline
        // (nav + open) instead of going to the shell. It yields the command
        // prefix (Ctrl+G) and F1 back to the global router, and steps aside
        // while a command prefix is pending so the next key completes it.
        if self.dash_focus == DashFocus::Explorer
            && self.router.mode() != InputMode::Command
            && self.dash_explorer_key(key)
        {
            return Ok(());
        }
        // When the editor panel has focus, the keyboard edits it inline. Esc
        // returns focus to the terminal (the file stays open); the command
        // prefix (Ctrl+G) still falls through to the global router.
        if self.dash_focus == DashFocus::Editor
            && self.overlay == Overlay::None
            && self.router.mode() != InputMode::Command
            && self.dash_editor_key(key)
        {
            return Ok(());
        }
        match self.router.handle(&key) {
            Routed::Forward => {
                if let Some(bytes) = encode_key(&key) {
                    if let Some(session) = self.sessions.active_mut() {
                        session.send_input(&bytes)?;
                    }
                }
            }
            Routed::EnteredCommand => {
                self.hint = self.tr.t("hint.command").to_owned();
            }
            Routed::ExitedCommand => self.hint = self.tr.t("hint.default").to_owned(),
            Routed::Fire(action) => self.apply_action(action)?,
        }
        Ok(())
    }

    /// Route a mouse event: left/middle clicks on tabs and overlay rows, and
    /// the wheel on the scrollback and long lists (issue #81).
    fn on_mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.on_mouse_click(mouse.column, mouse.row, false);
            }
            MouseEventKind::Down(MouseButton::Middle) => {
                self.on_mouse_click(mouse.column, mouse.row, true);
            }
            MouseEventKind::ScrollUp => self.on_mouse_scroll(true, mouse.column, mouse.row),
            MouseEventKind::ScrollDown => self.on_mouse_scroll(false, mouse.column, mouse.row),
            _ => {}
        }
    }

    /// The tab index or the `+` affordance at a column on the tab bar, from the
    /// same span widths [`veltor_ui::render_tabs`] lays out.
    fn tab_hit_at(&self, col: u16, bar: Rect) -> Option<TabHit> {
        let labels = self.sessions.labels();
        let mut x = bar.x;
        for (i, label) in labels.iter().enumerate() {
            let w = format!(" {}:{} ", i + 1, label).chars().count() as u16;
            if col >= x && col < x + w {
                return Some(TabHit::Tab(i));
            }
            x += w;
        }
        if col >= x && col < x + 3 {
            return Some(TabHit::Plus);
        }
        None
    }

    fn on_mouse_click(&mut self, col: u16, row: u16, middle: bool) {
        // Detect a left double-click on the same row within 400ms.
        let now = std::time::Instant::now();
        let double = !middle
            && self
                .last_click
                .is_some_and(|(_, r, t)| r == row && now.duration_since(t) < DOUBLE_CLICK);
        self.last_click = (!middle).then_some((col, row, now));

        // Tab bar: only when no overlay is covering it.
        if self.overlay == Overlay::None {
            if let Some(bar) = self.tabs_geom.get() {
                if row == bar.y {
                    match self.tab_hit_at(col, bar) {
                        Some(TabHit::Tab(i)) => {
                            self.sessions.focus(i);
                            if middle && !self.sessions.close_active() {
                                self.should_quit = true;
                            }
                        }
                        Some(TabHit::Plus) if !middle => self.open_profiles(),
                        Some(TabHit::Plus) | None => {}
                    }
                    return;
                }
            }
            // Click a dashboard panel to focus it. In the explorer a single
            // click selects the row; a double-click opens it (file → editor,
            // directory → descend). Clicking the editor or terminal focuses it.
            if self
                .ex_panel_geom
                .get()
                .is_some_and(|p| rect_contains(p, col, row))
            {
                self.focus_explorer_panel();
                if let Some(list) = self.ex_list_geom.get() {
                    if rect_contains(list, col, row) {
                        let rel = (row - list.y) as usize;
                        if let Some(e) = self.explorer.as_mut() {
                            if rel < e.entries.len() {
                                e.selected = rel;
                            }
                        }
                        if double {
                            if let Some(path) = self.explorer_selected_file() {
                                self.open_editor_inline(&path);
                            } else if let Some(e) = self.explorer.as_mut() {
                                e.activate();
                            }
                        }
                    }
                }
                return;
            }
            if self.editor.is_some()
                && self
                    .editor_panel_geom
                    .get()
                    .is_some_and(|p| rect_contains(p, col, row))
            {
                self.dash_focus = DashFocus::Editor;
                return;
            }
            if self
                .term_panel_geom
                .get()
                .is_some_and(|p| rect_contains(p, col, row))
            {
                self.dash_focus = DashFocus::Terminal;
                return;
            }
            // The GIT summary is display-only in the mosaic; clicking it opens
            // the full changes view (the same as Ctrl+G g).
            if self.ctx_branch.is_some()
                && self
                    .git_panel_geom
                    .get()
                    .is_some_and(|p| rect_contains(p, col, row))
            {
                self.open_git();
                return;
            }
            // The MONITOR summary is display-only too; clicking it opens the
            // full monitor view (processes, network, …), like Ctrl+G m.
            if self
                .monitor_panel_geom
                .get()
                .is_some_and(|p| rect_contains(p, col, row))
            {
                self.open_monitor();
                return;
            }
        }

        // Overlay list rows: item `i` sits at `body.y + i`.
        let Some(body) = self.click_body.get() else {
            return;
        };
        if col < body.x || col >= body.x + body.width || row < body.y || row >= body.y + body.height
        {
            return;
        }
        let rel = (row - body.y) as usize;
        match self.overlay {
            Overlay::Palette => {
                // Map through the same scroll offset the palette renders with.
                let rows = body.height as usize;
                let offset = self
                    .palette
                    .selected()
                    .saturating_sub(rows.saturating_sub(1));
                let idx = offset + rel;
                if idx < self.palette.matches().len() {
                    if let Some(id) = self
                        .palette
                        .matches()
                        .get(idx)
                        .map(|m| self.palette.item(m).id.clone())
                    {
                        self.overlay = Overlay::None;
                        self.palette.record_use(&id);
                        self.run_command(&id);
                    }
                }
            }
            Overlay::Explorer => {
                if let Some(explorer) = self.explorer.as_mut() {
                    if rel < explorer.entries.len() {
                        explorer.selected = rel;
                    }
                }
            }
            Overlay::Git => {
                if let Some(panel) = self.git.as_mut() {
                    if rel < panel.files.len() {
                        panel.selected = rel;
                    }
                }
            }
            Overlay::Tasks => {
                if rel < self.tasks.list().len() {
                    self.task_sel = rel;
                }
            }
            Overlay::Profiles if rel < self.profiles.len() => self.profile_sel = rel,
            Overlay::Theme if rel < Theme::ALL.len() => {
                self.theme_sel = rel;
                self.theme = Theme::ALL[rel];
            }
            Overlay::Prompt if rel <= self.prompt_tools.len() => self.prompt_sel = rel,
            _ => {}
        }
    }

    fn on_mouse_scroll(&mut self, up: bool, col: u16, row: u16) {
        match self.overlay {
            Overlay::None => {
                // In the dashboard, route the wheel to the panel under the
                // cursor: over the explorer it moves the selection, anywhere
                // else (including the terminal panel) it scrolls the focused
                // terminal's scrollback.
                if self
                    .ex_list_geom
                    .get()
                    .is_some_and(|p| rect_contains(p, col, row))
                {
                    if let Some(e) = self.explorer.as_mut() {
                        if up {
                            e.select_prev();
                        } else {
                            e.select_next();
                        }
                    }
                } else if let Some(s) = self.sessions.active_mut() {
                    if up {
                        s.scroll_up(3);
                    } else {
                        s.scroll_down(3);
                    }
                }
            }
            Overlay::Palette => {
                if up {
                    self.palette.select_prev();
                } else {
                    self.palette.select_next();
                }
            }
            Overlay::Explorer => {
                if let Some(explorer) = self.explorer.as_mut() {
                    if up {
                        explorer.select_prev();
                    } else {
                        explorer.select_next();
                    }
                }
            }
            Overlay::Git => {
                if let Some(panel) = self.git.as_mut() {
                    if up {
                        panel.select_prev();
                    } else {
                        panel.select_next();
                    }
                }
            }
            Overlay::Tasks => {
                if up {
                    self.task_sel = self.task_sel.saturating_sub(1);
                } else if !self.tasks.is_empty() {
                    self.task_sel = (self.task_sel + 1).min(self.tasks.list().len() - 1);
                }
            }
            Overlay::Agents => {
                if up {
                    self.agent_sel = self.agent_sel.saturating_sub(1);
                } else if !self.agents.is_empty() {
                    self.agent_sel = (self.agent_sel + 1).min(self.agents.entries().len() - 1);
                }
            }
            Overlay::Mcp => {
                if up {
                    self.mcp_server_sel = self.mcp_server_sel.saturating_sub(1);
                } else if !self.mcp_servers.is_empty() {
                    self.mcp_server_sel = (self.mcp_server_sel + 1).min(self.mcp_servers.len() - 1);
                }
            }
            Overlay::Profiles => {
                if up {
                    self.profile_sel = self.profile_sel.saturating_sub(1);
                } else if !self.profiles.is_empty() {
                    self.profile_sel = (self.profile_sel + 1).min(self.profiles.len() - 1);
                }
            }
            Overlay::Theme => {
                if up {
                    self.theme_sel = self.theme_sel.saturating_sub(1);
                } else {
                    self.theme_sel = (self.theme_sel + 1).min(Theme::ALL.len() - 1);
                }
                self.theme = Theme::ALL[self.theme_sel];
            }
            Overlay::Prompt => {
                if up {
                    self.prompt_sel = self.prompt_sel.saturating_sub(1);
                } else {
                    self.prompt_sel = (self.prompt_sel + 1).min(self.prompt_tools.len());
                }
            }
            _ => {}
        }
    }

    fn on_palette_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Enter => {
                if let Some(item) = self.palette.selected_item() {
                    let id = item.id.clone();
                    self.overlay = Overlay::None;
                    self.palette.record_use(&id);
                    self.run_command(&id);
                }
            }
            KeyCode::Up => self.palette.select_prev(),
            KeyCode::Down => self.palette.select_next(),
            KeyCode::Backspace => self.palette.backspace(),
            KeyCode::Char(c) => self.palette.push(c),
            _ => {}
        }
    }

    fn apply_action(&mut self, action: Action) -> Result<()> {
        match action {
            Action::OpenPalette => {
                self.palette.reset();
                self.overlay = Overlay::Palette;
                self.hint = self.tr.t("hint.palette").to_owned();
            }
            Action::Help => self.open_help(),
            Action::Quit => self.should_quit = true,
            Action::NewSession => self.new_session()?,
            Action::NextSession => {
                self.sessions.focus_next();
                self.hint = self.tr.t("hint.default").to_owned();
            }
            Action::PrevSession => {
                self.sessions.focus_prev();
                self.hint = self.tr.t("hint.default").to_owned();
            }
            Action::CloseSession => {
                if !self.sessions.close_active() {
                    self.should_quit = true;
                }
            }
            Action::ScrollUp => {
                if let Some(s) = self.sessions.active_mut() {
                    s.scroll_up(5);
                }
            }
            Action::ScrollDown => {
                if let Some(s) = self.sessions.active_mut() {
                    s.scroll_down(5);
                }
            }
            Action::FocusExplorer => self.focus_explorer_panel(),
            Action::FocusGit => self.open_git(),
            Action::FocusTerminal => {
                self.dash_focus = DashFocus::Terminal;
                self.focus("Terminal");
            }
            Action::FocusAgents => self.open_agents(),
            Action::FocusMonitor => self.open_monitor(),
            Action::FocusTasks => self.open_tasks(),
            Action::FocusMcp => self.open_mcp(),
        }
        Ok(())
    }

    /// Execute a palette command by its id.
    fn run_command(&mut self, id: &str) {
        match id {
            "quit" => self.should_quit = true,
            "new-session" => {
                let _ = self.new_session();
            }
            "next-session" => self.sessions.focus_next(),
            "prev-session" => self.sessions.focus_prev(),
            "close-session" => {
                if !self.sessions.close_active() {
                    self.should_quit = true;
                }
            }
            "theme-picker" => self.open_theme_picker(),
            "shell-prompt" => self.open_prompt(),
            "theme-cycle" => self.set_theme(self.theme.next()),
            "theme-default" => self.set_theme(Theme::Default),
            "theme-no-color" => self.set_theme(Theme::NoColor),
            "theme-high-contrast" => self.set_theme(Theme::HighContrast),
            "help" => {
                let _ = self.apply_action(Action::Help);
            }
            "focus-explorer" => self.open_explorer(),
            "focus-git" => self.open_git(),
            "git-external" => match discover_repo_root() {
                Some(root) => self.request_external_git(root),
                None => self.hint = "Not inside a Git repository".to_owned(),
            },
            "focus-terminal" => self.focus("Terminal"),
            "focus-monitor" => self.open_monitor(),
            "focus-tasks" => self.open_tasks(),
            "focus-mcp" => self.open_mcp(),
            "new-tab-profile" => self.open_profiles(),
            "focus-agents" => self.open_agents(),
            "agent-claude-code" => self.launch_agent(veltor_ai::AgentAdapter::claude_code()),
            "agent-codex" => self.launch_agent(veltor_ai::AgentAdapter::codex()),
            "agent-gemini" => self.launch_agent(veltor_ai::AgentAdapter::gemini()),
            _ => {}
        }
    }

    fn new_session(&mut self) -> Result<()> {
        let (cols, rows) = self.size;
        let label = format!("shell{}", self.next_tab);
        self.next_tab += 1;
        let session = PtySession::spawn_with(SessionConfig {
            rows,
            cols,
            label,
            env: prompt_env(&self.prompt_tool),
            ..SessionConfig::default()
        })?;
        self.sessions.open(session);
        self.hint = self.tr.t("hint.default").to_owned();
        Ok(())
    }

    fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.persist_theme();
        self.hint = format!("Theme: {}", theme.name());
    }

    /// Best-effort: save the current theme to the config so it is restored on
    /// the next run. A missing or unwritable config is ignored.
    fn persist_theme(&self) {
        if let Ok(path) = veltor_storage::Config::default_path() {
            let mut config = veltor_storage::Config::load(&path).unwrap_or_default();
            config.theme = self.theme.name().to_owned();
            let _ = config.save(&path);
        }
    }

    fn focus(&mut self, panel: &str) {
        self.hint = format!("Focus: {panel} (panels land with the layout work)");
    }

    /// Open the file-explorer overlay rooted at the current working directory.
    fn open_explorer(&mut self) {
        match Explorer::open() {
            Ok(explorer) => {
                self.explorer = Some(explorer);
                self.overlay = Overlay::Explorer;
                self.hint =
                    "↑↓ move · Enter open/preview · e edit · o $EDITOR · y copy path · ← parent · Esc close"
                        .to_owned();
            }
            Err(err) => self.hint = format!("Explorer unavailable: {err}"),
        }
    }

    /// Drive the inline (dashboard) explorer panel while it has focus. Returns
    /// `true` when the key was consumed; `false` for the command prefix (Ctrl+G)
    /// and F1, which fall through to the global router.
    fn dash_explorer_key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::F(1) {
            return false;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('g') | KeyCode::Char('G'))
        {
            return false;
        }
        if self.explorer.is_none() {
            self.dash_focus = DashFocus::Terminal;
            return false;
        }
        match key.code {
            KeyCode::Esc => {
                self.dash_focus = DashFocus::Terminal;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Up => {
                if let Some(e) = self.explorer.as_mut() {
                    e.select_prev();
                }
            }
            KeyCode::Down => {
                if let Some(e) = self.explorer.as_mut() {
                    e.select_next();
                }
            }
            KeyCode::Left | KeyCode::Backspace => {
                if let Some(e) = self.explorer.as_mut() {
                    e.ascend();
                }
            }
            // Enter opens a file inline in the right-hand editor panel, or
            // descends into a directory.
            KeyCode::Enter => {
                if let Some(path) = self.explorer_selected_file() {
                    self.open_editor_inline(&path);
                } else if let Some(e) = self.explorer.as_mut() {
                    e.activate();
                }
            }
            // 'o' opens the selected file in $EDITOR.
            KeyCode::Char('o') => {
                if let Some(path) = self.explorer_selected_file() {
                    self.open_external_editor(&path);
                }
            }
            _ => {}
        }
        true
    }

    /// Drive the inline editor panel while it has focus. Returns `true` when the
    /// key was consumed; `false` for the command prefix (Ctrl+G), which falls
    /// through to the global router. Esc returns focus to the terminal without
    /// closing the file (a search in progress is cancelled instead).
    fn dash_editor_key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(key.code, KeyCode::Char('g') | KeyCode::Char('G')) {
            return false;
        }
        if self.editor.is_none() {
            self.dash_focus = DashFocus::Terminal;
            return false;
        }
        if key.code == KeyCode::Esc && !ctrl && !self.editor.as_ref().is_some_and(|e| e.searching) {
            self.dash_focus = DashFocus::Terminal;
            self.hint = self.tr.t("hint.default").to_owned();
            return true;
        }
        self.on_editor_key(key);
        if self.editor.is_none() {
            self.dash_focus = DashFocus::Terminal;
        }
        true
    }

    /// Focus the inline explorer panel (opening the tree if needed) so the
    /// keyboard drives it; the terminal keeps running underneath.
    fn focus_explorer_panel(&mut self) {
        if self.explorer.is_none() {
            self.explorer = Explorer::open().ok();
        }
        if self.explorer.is_some() {
            self.dash_focus = DashFocus::Explorer;
            self.hint = "↑↓ mover · Enter abrir · ← subir · o $EDITOR · Esc terminal".to_owned();
        } else {
            self.hint = "No se pudo abrir el explorador".to_owned();
        }
    }

    fn on_explorer_key(&mut self, key: KeyEvent) {
        if self.explorer.is_none() {
            self.overlay = Overlay::None;
            return;
        }
        match key.code {
            KeyCode::Esc => {
                self.explorer = None;
                // If the editor is open underneath (explorer was opened from it
                // to add a tab), return to it instead of the terminal.
                self.overlay = if self.editor.is_some() {
                    Overlay::Editor
                } else {
                    Overlay::None
                };
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Up => {
                if let Some(explorer) = self.explorer.as_mut() {
                    explorer.select_prev();
                }
            }
            KeyCode::Down => {
                if let Some(explorer) = self.explorer.as_mut() {
                    explorer.select_next();
                }
            }
            KeyCode::Enter => {
                if let Some(explorer) = self.explorer.as_mut() {
                    explorer.activate();
                }
            }
            KeyCode::Left | KeyCode::Backspace => {
                if let Some(explorer) = self.explorer.as_mut() {
                    explorer.ascend();
                }
            }
            // Open the selected file: 'e' in VELTOR's editor, 'o' in $EDITOR.
            KeyCode::Char('e') => {
                if let Some(path) = self.explorer_selected_file() {
                    self.open_editor(&path);
                }
            }
            KeyCode::Char('o') => {
                if let Some(path) = self.explorer_selected_file() {
                    self.open_external_editor(&path);
                }
            }
            // Copy the selected path (file or directory) to the clipboard.
            KeyCode::Char('y') => {
                if let Some(path) = self.explorer_selected_path() {
                    let text = path.display().to_string();
                    self.copy_to_clipboard(&text, "path");
                }
            }
            _ => {}
        }
    }

    /// The selected explorer entry, if it is a file (not a directory).
    fn explorer_selected_file(&self) -> Option<PathBuf> {
        let explorer = self.explorer.as_ref()?;
        let entry = explorer.entries.get(explorer.selected)?;
        (!entry.is_dir).then(|| entry.path.clone())
    }

    /// The selected explorer entry's path, whether file or directory.
    fn explorer_selected_path(&self) -> Option<PathBuf> {
        let explorer = self.explorer.as_ref()?;
        Some(explorer.entries.get(explorer.selected)?.path.clone())
    }

    /// Open `path` in VELTOR's built-in editor: a new tab if the editor is
    /// already open, otherwise a fresh editor.
    fn open_editor(&mut self, path: &Path) {
        let result = if let Some(editor) = self.editor.as_mut() {
            editor.add_tab(path)
        } else {
            Editor::open(path).map(|editor| self.editor = Some(editor))
        };
        match result {
            Ok(()) => {
                // Keep the explorer tree so the dashboard panel stays populated
                // after opening a file.
                self.overlay = Overlay::Editor;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            Err(err) => self.hint = format!("Editor: {err}"),
        }
    }

    /// Open `path` in the built-in editor *inline* in the dashboard's right-hand
    /// EDITOR panel and focus it, so the file can be edited there without the
    /// terminal losing its place. A new tab if the editor is already open.
    fn open_editor_inline(&mut self, path: &Path) {
        let result = if let Some(editor) = self.editor.as_mut() {
            editor.add_tab(path)
        } else {
            Editor::open(path).map(|editor| self.editor = Some(editor))
        };
        match result {
            Ok(()) => {
                self.overlay = Overlay::None;
                self.dash_focus = DashFocus::Editor;
                self.hint = "editar · Ctrl+S guardar · Ctrl+Q cerrar · Esc al terminal".to_owned();
                self.refresh_editor_diff();
            }
            Err(err) => self.hint = format!("Editor: {err}"),
        }
    }

    /// Open `path` in the external editor (`$VISUAL`/`$EDITOR`/default).
    fn open_external_editor(&mut self, path: &Path) {
        let editor = resolve_editor(None);
        let command = editor_command(&editor, path);
        self.hint = format!("Launching {editor}…");
        self.overlay = Overlay::None;
        self.pending_launch = Some((editor, command));
    }

    fn close_editor(&mut self) {
        self.editor = None;
        self.overlay = Overlay::None;
        self.hint = self.tr.t("hint.default").to_owned();
    }

    fn on_editor_key(&mut self, key: KeyEvent) {
        if self.editor.is_none() {
            self.overlay = Overlay::None;
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        // Esc: cancel a search, or close (guarding unsaved changes). Handled
        // first, without a held borrow, so closing can clear App state.
        if key.code == KeyCode::Esc && !ctrl {
            if self.editor.as_ref().is_some_and(|e| e.searching) {
                if let Some(e) = self.editor.as_mut() {
                    e.cancel_search();
                }
                return;
            }
            let dirty = self.editor.as_ref().is_some_and(Editor::is_dirty);
            let armed = self.editor.as_ref().is_some_and(Editor::confirm_close);
            if dirty && !armed {
                if let Some(e) = self.editor.as_mut() {
                    e.arm_close();
                }
            } else {
                self.close_editor();
            }
            return;
        }

        if ctrl {
            match key.code {
                KeyCode::Char('s') => {
                    if let Some(e) = self.editor.as_mut() {
                        e.save();
                    }
                    // The gutter tracks changes vs HEAD; a save moves that line.
                    self.refresh_editor_diff();
                }
                KeyCode::Char('q') => self.close_editor(),
                KeyCode::Char('l') => {
                    if let Some(e) = self.editor.as_mut() {
                        e.reload();
                    }
                }
                KeyCode::Char('z') => {
                    if let Some(e) = self.editor.as_mut() {
                        e.undo();
                    }
                }
                KeyCode::Char('y') | KeyCode::Char('r') => {
                    if let Some(e) = self.editor.as_mut() {
                        e.redo();
                    }
                }
                KeyCode::Char('f') => {
                    if let Some(e) = self.editor.as_mut() {
                        e.start_search();
                    }
                }
                // Open another file in a new tab (via the explorer).
                KeyCode::Char('o') => self.open_explorer(),
                // Switch tabs.
                KeyCode::Right => {
                    if let Some(e) = self.editor.as_mut() {
                        e.next_tab();
                    }
                    self.refresh_editor_diff();
                }
                KeyCode::Left => {
                    if let Some(e) = self.editor.as_mut() {
                        e.prev_tab();
                    }
                    self.refresh_editor_diff();
                }
                // Close the active tab, or the editor if it was the last one.
                KeyCode::Char('w') => {
                    let empty = self.editor.as_mut().is_some_and(Editor::close_tab);
                    if empty {
                        self.close_editor();
                    }
                    self.refresh_editor_diff();
                }
                // Copy the current line to the clipboard.
                KeyCode::Char('c') => {
                    if let Some(line) = self.editor.as_ref().map(Editor::current_line) {
                        self.copy_to_clipboard(&line, "line");
                    }
                }
                // Paste from the clipboard at the cursor.
                KeyCode::Char('v') => {
                    if let Ok(text) = self.clipboard.get_text() {
                        if let Some(e) = self.editor.as_mut() {
                            e.paste(&text);
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        let Some(e) = self.editor.as_mut() else {
            return;
        };
        if e.searching {
            e.search_key(key.code);
        } else {
            e.edit_key(key.code);
        }
    }

    /// Open the Git overlay for the repository containing the working directory.
    fn open_git(&mut self) {
        match GitPanel::open() {
            Ok(panel) => {
                self.git = Some(panel);
                self.overlay = Overlay::Git;
                self.hint =
                    "↑↓ move · s stage · u unstage · o external tool · Esc close".to_owned();
            }
            Err(err) => self.hint = format!("Git: {err}"),
        }
    }

    fn on_git_key(&mut self, key: KeyEvent) {
        if self.git.is_none() {
            self.overlay = Overlay::None;
            return;
        }
        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.git = None;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Up => {
                if let Some(panel) = self.git.as_mut() {
                    panel.select_prev();
                }
            }
            KeyCode::Down => {
                if let Some(panel) = self.git.as_mut() {
                    panel.select_next();
                }
            }
            KeyCode::Char('s') | KeyCode::Enter => {
                if let Some(panel) = self.git.as_mut() {
                    panel.stage_selected();
                }
            }
            KeyCode::Char('u') => {
                if let Some(panel) = self.git.as_mut() {
                    panel.unstage_selected();
                }
            }
            KeyCode::Char('o') => {
                if let Some(root) = self.git.as_ref().map(|p| p.root.clone()) {
                    self.request_external_git(root);
                }
            }
            _ => {}
        }
    }

    fn draw(&self, frame: &mut Frame) {
        let area = frame.area();
        // Mouse geometry is recomputed every frame; clear last frame's.
        self.tabs_geom.set(None);
        self.click_body.set(None);
        self.ex_panel_geom.set(None);
        self.ex_list_geom.set(None);
        self.term_panel_geom.set(None);
        self.editor_panel_geom.set(None);
        self.git_panel_geom.set(None);
        self.monitor_panel_geom.set(None);
        if !veltor_ui::chrome::fits_minimum(area) {
            veltor_ui::render_too_small(frame, area, self.theme);
            return;
        }
        // The editor takes the whole screen rather than overlaying the terminal.
        if self.overlay == Overlay::Editor {
            self.draw_editor(frame, area);
            return;
        }
        // The dashboard is the default backdrop (a tiled mosaic with the
        // terminal as one panel); overlays and the which-key popup draw on top.
        self.draw_dashboard(frame, area);

        match self.overlay {
            Overlay::Palette => {
                let rect = veltor_ui::centered_rect(area, 52, 12);
                let rows = veltor_ui::render_palette(frame, rect, &self.palette, self.theme);
                self.click_body.set(Some(rows));
            }
            Overlay::Explorer => self.draw_explorer(frame, area),
            Overlay::Git => self.draw_git(frame, area),
            Overlay::Monitor => self.draw_monitor(frame, area),
            Overlay::Tasks => self.draw_tasks(frame, area),
            Overlay::Agents => self.draw_agents(frame, area),
            Overlay::Mcp => self.draw_mcp(frame, area),
            Overlay::Help => self.draw_help(frame, area),
            Overlay::Profiles => self.draw_profiles(frame, area),
            Overlay::Theme => self.draw_theme_picker(frame, area),
            Overlay::Prompt => self.draw_prompt(frame, area),
            // Drawn full-screen above (early return); unreachable here.
            Overlay::Editor => {}
            Overlay::None => {}
        }

        // While the command prefix is pending, show a which-key popup of the
        // actions available for the next keystroke.
        if self.overlay == Overlay::None && self.router.mode() == InputMode::Command {
            self.draw_which_key(frame, area);
        }
    }

    /// Draw the default dashboard: a header, a tiled body (explorer + git on
    /// the left; editor, a monitor/agents row, and the live terminal on the
    /// right) and a footer. Overlays (Ctrl+G) draw on top as "focus" views.
    fn draw_dashboard(&self, frame: &mut Frame, area: Rect) {
        let styles = self.theme.styles();
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(area);

        self.draw_dash_header(frame, header);

        let [left, right] =
            Layout::horizontal([Constraint::Length(30), Constraint::Min(0)]).areas(body);
        let [explorer_a, git_a] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(6)]).areas(left);
        let [editor_a, mid_a, term_a] = Layout::vertical([
            Constraint::Percentage(42),
            Constraint::Length(8),
            Constraint::Min(6),
        ])
        .areas(right);
        let [monitor_a, agents_a] =
            Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(mid_a);

        self.draw_dash_explorer(frame, explorer_a);
        self.draw_dash_git(frame, git_a);
        self.draw_dash_editor(frame, editor_a);
        self.draw_dash_monitor(frame, monitor_a);
        self.draw_dash_agents(frame, agents_a);
        self.draw_dash_terminal(frame, term_a);

        // Footer: mode + hint on the left, cwd/git context on the right.
        let hint = self.status_hint();
        let ctx = self.context_segment();
        if ctx.is_empty() {
            veltor_ui::render_status_bar(frame, footer, self.router.mode(), self.theme, &hint);
        } else {
            let ctx_w = (ctx.chars().count() as u16).min(footer.width.saturating_sub(12));
            let [bar_area, ctx_area] =
                Layout::horizontal([Constraint::Min(0), Constraint::Length(ctx_w)]).areas(footer);
            veltor_ui::render_status_bar(frame, bar_area, self.router.mode(), self.theme, &hint);
            let cstyle = if self.ctx_dirty {
                styles.warning
            } else {
                styles.status_bar
            };
            frame.render_widget(
                Paragraph::new(ctx)
                    .style(cstyle)
                    .alignment(Alignment::Right),
                ctx_area,
            );
        }
    }

    /// The dashboard header line: `VELTOR` wordmark, workspace, a local/remote
    /// badge on the left; the command prefix hint and an AI-approvals badge on
    /// the right.
    fn draw_dash_header(&self, frame: &mut Frame, area: Rect) {
        let styles = self.theme.styles();
        frame.render_widget(Paragraph::new("").style(styles.status_bar), area);

        let workspace = self
            .ctx_cwd
            .rsplit(['\\', '/'])
            .find(|s| !s.is_empty())
            .unwrap_or("workspace");
        let loc = self.session_location.indicator();
        let loc_style = if self.session_location.is_remote() {
            styles.warning.add_modifier(Modifier::BOLD)
        } else {
            styles.palette_selected
        };
        let left = Line::from(vec![
            Span::styled(
                " VELTOR ",
                styles.palette_match.add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("workspace: {workspace}  "),
                styles.status_bar.add_modifier(Modifier::DIM),
            ),
            Span::styled(format!(" {loc} "), loc_style),
        ]);

        let pending = self.approvals.pending_count();
        let mut right = vec![Span::styled(
            "Ctrl+G prefijo  ",
            styles.status_bar.add_modifier(Modifier::DIM),
        )];
        if pending > 0 {
            right.push(Span::styled(
                format!(
                    " IA · {pending} aprobación{} ",
                    if pending == 1 { "" } else { "es" }
                ),
                styles.warning.add_modifier(Modifier::BOLD),
            ));
        }
        let right = Line::from(right);
        let right_w = (right.width() as u16).min(area.width);
        let [left_a, right_a] =
            Layout::horizontal([Constraint::Min(0), Constraint::Length(right_w)]).areas(area);
        frame.render_widget(Paragraph::new(left).style(styles.status_bar), left_a);
        frame.render_widget(
            Paragraph::new(right)
                .style(styles.status_bar)
                .alignment(Alignment::Right),
            right_a,
        );
    }

    fn draw_dash_explorer(&self, frame: &mut Frame, area: Rect) {
        let focused = self.dash_focus == DashFocus::Explorer;
        let block = veltor_ui::panel_block(self.theme, "EXPLORADOR", focused);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.ex_panel_geom.set(Some(area));
        self.ex_list_geom.set(Some(inner));
        let styles = self.theme.styles();
        match self.explorer.as_ref() {
            Some(explorer) if !explorer.entries.is_empty() => {
                let items: Vec<ListItem> = explorer
                    .entries
                    .iter()
                    .map(|e| {
                        let marker = if e.is_dir { "▸ " } else { "  " };
                        let suffix = if e.is_dir { "/" } else { "" };
                        ListItem::new(format!("{marker}{}{suffix}", e.name))
                    })
                    .collect();
                let highlight = if focused {
                    styles.palette_selected.add_modifier(Modifier::BOLD)
                } else {
                    styles.palette_item.add_modifier(Modifier::DIM)
                };
                let list = List::new(items)
                    .style(styles.palette_item)
                    .highlight_style(highlight);
                let mut state = ListState::default();
                state.select(Some(explorer.selected));
                frame.render_stateful_widget(list, inner, &mut state);
            }
            _ => frame.render_widget(
                Paragraph::new("Ctrl+G e para explorar")
                    .style(styles.palette_item.add_modifier(Modifier::DIM)),
                inner,
            ),
        }
    }

    fn draw_dash_git(&self, frame: &mut Frame, area: Rect) {
        let block = veltor_ui::panel_block(self.theme, "GIT", false);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.git_panel_geom.set(Some(area));
        let styles = self.theme.styles();

        // Outside a repository: a single dim line, nothing else to show.
        if self.ctx_branch.is_none() {
            frame.render_widget(
                Paragraph::new("sin repositorio")
                    .style(styles.palette_item.add_modifier(Modifier::DIM)),
                inner,
            );
            return;
        }

        let g = &self.ctx_git;
        let branch = self.ctx_branch.as_deref().unwrap_or("—");
        let width = inner.width as usize;

        // Line 1: the branch gets the full inner width (the title was too narrow
        // and truncated long names), in the accent colour.
        let branch_line = Line::from(Span::styled(
            truncate_ellipsis(branch, width),
            styles.palette_match.add_modifier(Modifier::BOLD),
        ));

        // Line 2: overall dirty/clean state.
        let status_line = if g.is_dirty() {
            Line::from(Span::styled("● sin confirmar", styles.warning))
        } else {
            Line::from(Span::styled(
                "✔ limpio",
                styles.palette_item.add_modifier(Modifier::DIM),
            ))
        };

        // Line 3: the breakdown — modified / staged / untracked.
        let counts_line = Line::from(vec![
            Span::styled(format!("{} mod", g.modified), styles.warning),
            Span::styled("  ", styles.palette_item),
            Span::styled(
                format!("{} stg", g.staged),
                styles.palette_match.add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ", styles.palette_item),
            Span::styled(
                format!("{} new", g.untracked),
                styles.palette_item.add_modifier(Modifier::DIM),
            ),
        ]);

        // Line 4: local branch count + how to open the full view.
        let foot_line = Line::from(Span::styled(
            format!(
                "{} rama{} · Ctrl+G g",
                g.branches,
                if g.branches == 1 { "" } else { "s" }
            ),
            styles.palette_item.add_modifier(Modifier::DIM),
        ));

        frame.render_widget(
            Paragraph::new(vec![branch_line, status_line, counts_line, foot_line]),
            inner,
        );
    }

    fn draw_dash_editor(&self, frame: &mut Frame, area: Rect) {
        let focused = self.dash_focus == DashFocus::Editor;
        let block = veltor_ui::panel_block(self.theme, "EDITOR", focused);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.editor_panel_geom.set(Some(area));
        if self.editor.is_some() {
            self.draw_editor(frame, inner);
        } else {
            veltor_ui::render_empty_state(
                frame,
                inner,
                self.theme,
                "doble-clic un archivo del explorador (o Enter) para editar",
            );
        }
    }

    fn draw_dash_monitor(&self, frame: &mut Frame, area: Rect) {
        let block = veltor_ui::panel_block(self.theme, "MONITOR · local", false);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.monitor_panel_geom.set(Some(area));
        let styles = self.theme.styles();
        let Some(report) = self.dash_monitor.as_ref() else {
            frame.render_widget(
                Paragraph::new("muestreando…")
                    .style(styles.palette_item.add_modifier(Modifier::DIM)),
                inner,
            );
            return;
        };
        let cpu = report.cpu.global_percent.unwrap_or(0.0).round() as u16;
        let ram = pct(report.memory.used_bytes, report.memory.total_bytes);
        let disk = report
            .disks
            .first()
            .map(|d| pct(d.used_bytes(), d.total_bytes))
            .unwrap_or(0);
        let rows = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);
        veltor_ui::render_hgauge(
            frame,
            rows[0],
            self.theme,
            "CPU ",
            cpu,
            self.gauge_style(cpu),
        );
        veltor_ui::render_hgauge(
            frame,
            rows[1],
            self.theme,
            "RAM ",
            ram,
            self.gauge_style(ram),
        );
        veltor_ui::render_hgauge(
            frame,
            rows[2],
            self.theme,
            "Disk",
            disk,
            self.gauge_style(disk),
        );
        // A dim hint below the bars pointing at the full view (processes, net).
        if inner.height >= 5 {
            let hint = Rect {
                x: inner.x,
                y: inner.y + 4,
                width: inner.width,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new("Ctrl+G m · clic para ampliar")
                    .style(styles.palette_item.add_modifier(Modifier::DIM)),
                hint,
            );
        }
    }

    /// Colour a metric bar by load: green under 70%, amber under 90%, red above
    /// — so a near-full disk reads as a warning rather than a fixed hue. Falls
    /// back to the plain item style under the no-colour theme.
    fn gauge_style(&self, percent: u16) -> ratatui::style::Style {
        use ratatui::style::{Color, Style};
        if self.theme == Theme::NoColor {
            return self.theme.styles().palette_item;
        }
        let color = if percent < 70 {
            Color::Green
        } else if percent < 90 {
            Color::Yellow
        } else {
            Color::Red
        };
        Style::default().fg(color)
    }

    fn draw_dash_agents(&self, frame: &mut Frame, area: Rect) {
        let block = veltor_ui::panel_block(self.theme, "AGENTES", false);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let styles = self.theme.styles();
        let pending = self.approvals.pending_count();
        let mut lines = Vec::new();
        if pending > 0 {
            lines.push(Line::from(Span::styled(
                format!("● {pending} aprobación(es) pendiente(s)"),
                styles.warning.add_modifier(Modifier::BOLD),
            )));
        }
        lines.push(Line::from(Span::styled(
            "Ctrl+G a para la cola de agentes",
            styles.palette_item.add_modifier(Modifier::DIM),
        )));
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }

    fn draw_dash_terminal(&self, frame: &mut Frame, area: Rect) {
        let shell = self.session_location.indicator();
        let focused = self.dash_focus == DashFocus::Terminal;
        let block = veltor_ui::panel_block(self.theme, &format!("TERMINAL · {shell}"), focused);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.term_panel_geom.set(Some(area));
        if inner.height == 0 {
            return;
        }
        let [tabs_a, screen_a] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
        self.term_screen
            .set(Some((screen_a.width.max(1), screen_a.height.max(1))));
        let labels = self.sessions.labels();
        self.tabs_geom.set(Some(tabs_a));
        veltor_ui::render_tabs(
            frame,
            tabs_a,
            &labels,
            self.sessions.active_index(),
            self.theme,
        );
        if let Some(session) = self.sessions.active() {
            veltor_ui::render_screen(frame, screen_a, session.screen());
        }
    }

    /// Render the full-screen editor: a line-numbered text body and a status
    /// line with the file name, dirty flag, cursor position, an
    /// external-change warning, and the current message/help.
    fn draw_editor(&self, frame: &mut Frame, area: Rect) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let styles = self.theme.styles();
        let tab = editor.tab();

        // The tab bar is always visible (there is always at least one file).
        let [tabbar, body, status] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .areas(area);

        let mut chips: Vec<Span> = Vec::new();
        for (i, t) in editor.tabs.iter().enumerate() {
            let dirty = if t.buffer.is_dirty() { " ●" } else { "" };
            let label = format!(" {}{dirty} ", t.name());
            let style = if i == editor.active {
                styles.palette_selected.add_modifier(Modifier::BOLD)
            } else {
                styles.palette_item.add_modifier(Modifier::DIM)
            };
            chips.push(Span::styled(label, style));
            chips.push(Span::raw(" "));
        }
        frame.render_widget(Paragraph::new(Line::from(chips)), tabbar);

        // Diff markers apply only when the cache was computed for this file.
        let diff_active = self.editor_diff_path.as_deref() == Some(tab.doc.path());

        // Highlight the whole document once, then slice spans per visible line.
        let text = tab.buffer.text();
        let spans = match (&editor.highlighter, tab.lang) {
            (Some(hl), Some(lang)) => hl.highlight(lang, &text).unwrap_or_default(),
            _ => Vec::new(),
        };

        let total = tab.buffer.line_count();
        let num_width = total.to_string().len().max(3);
        let height = body.height as usize;
        let cursor = tab.buffer.cursor();
        let top = view_top(cursor.row, height, total);

        let mut rendered: Vec<Line> = Vec::with_capacity(height);
        for i in top..(top + height).min(total) {
            let mark = diff_active
                .then(|| self.editor_diff.get(&i).copied())
                .flatten();
            let gutter = format!("{:>num_width$} ", i + 1);
            let mut line_spans = vec![
                self.diff_marker_span(mark),
                Span::styled(gutter, styles.palette_border),
            ];
            let line = tab.buffer.line_text(i);
            let line_start = tab.buffer.line_start_byte(i);
            line_spans.extend(highlight_line(line, line_start, &spans));
            rendered.push(Line::from(line_spans));
        }
        frame.render_widget(Paragraph::new(rendered).style(styles.palette_item), body);

        // Place the terminal cursor if it is within the visible window. The
        // gutter is the diff marker (1) + the line number + a space.
        if cursor.row >= top && cursor.row < top + height {
            let cy = body.y + (cursor.row - top) as u16;
            let gutter = 1 + num_width as u16 + 1;
            let max_x = body.x + body.width.saturating_sub(1);
            let cx = (body.x + gutter + cursor.col as u16).min(max_x);
            frame.set_cursor_position(Position::new(cx, cy));
        }

        // Mode chip (editor-style): FIND while searching, INSERT when the editor
        // panel holds the keyboard, otherwise NORMAL (viewing).
        let (mode, mode_style) = if editor.searching {
            ("FIND", styles.warning.add_modifier(Modifier::BOLD))
        } else if self.dash_focus == DashFocus::Editor {
            ("INSERT", styles.palette_match.add_modifier(Modifier::BOLD))
        } else {
            ("NORMAL", styles.status_bar.add_modifier(Modifier::DIM))
        };

        let name = tab.name();
        let dirty = if tab.buffer.is_dirty() { " ●" } else { "" };
        let lang = match tab.lang {
            Some(Language::Rust) => "  rust",
            Some(Language::Json) => "  json",
            None => "",
        };
        let warn = if tab.external_changed {
            "  ⚠ changed on disk (Ctrl+L reload)"
        } else {
            ""
        };
        let message = if tab.message.is_empty() {
            "Ctrl+S save · Ctrl+F find · Ctrl+Z/Y undo · Ctrl+O open · Ctrl+←/→ tab · Esc close"
                .to_owned()
        } else {
            tab.message.clone()
        };
        let rest = format!(
            " {name}{dirty}{lang}  Ln {}, Col {}{warn}   {message}",
            cursor.row + 1,
            cursor.col + 1
        );
        let status_line = Line::from(vec![
            Span::styled(format!(" {mode} "), mode_style),
            Span::styled(rest, styles.status_bar),
        ]);
        frame.render_widget(Paragraph::new(status_line).style(styles.status_bar), status);
    }

    /// A single-column gutter marker for a line's diff state. With colour:
    /// green/amber/red bars for added/modified/removed. Under the no-colour
    /// theme: `+`/`~`/`-`. `None` renders a blank column.
    fn diff_marker_span(&self, mark: Option<DiffMark>) -> Span<'static> {
        use ratatui::style::{Color, Style};
        let Some(mark) = mark else {
            return Span::raw(" ");
        };
        if self.theme == Theme::NoColor {
            let ch = match mark {
                DiffMark::Added => "+",
                DiffMark::Modified => "~",
                DiffMark::Removed => "-",
            };
            return Span::styled(ch, self.theme.styles().palette_item);
        }
        let color = match mark {
            DiffMark::Added => Color::Green,
            DiffMark::Modified => Color::Yellow,
            DiffMark::Removed => Color::Red,
        };
        Span::styled("▎", Style::default().fg(color))
    }

    /// Render the file-explorer overlay: a directory listing on the left and a
    /// bounded text preview of the selected file on the right.
    fn draw_explorer(&self, frame: &mut Frame, area: Rect) {
        let Some(explorer) = self.explorer.as_ref() else {
            return;
        };
        let styles = self.theme.styles();
        let width = (area.width * 8 / 10).clamp(48.min(area.width), area.width);
        let height = (area.height * 8 / 10).clamp(12.min(area.height), area.height);
        let rect = veltor_ui::centered_rect(area, width, height);

        let inner = veltor_ui::render_overlay(
            frame,
            rect,
            self.theme,
            &format!("Explorer  {}", explorer.status),
            "↑↓ move · Enter open · e edit · o $EDITOR · y copy · ← parent · Esc",
        );

        let [list_area, preview_area] =
            Layout::horizontal([Constraint::Percentage(45), Constraint::Percentage(55)])
                .areas(inner);

        let items: Vec<ListItem> = explorer
            .entries
            .iter()
            .map(|e| {
                let marker = if e.is_dir { "▸ " } else { "  " };
                let suffix = if e.is_dir { "/" } else { "" };
                ListItem::new(format!("{marker}{}{suffix}", e.name))
            })
            .collect();
        let list = List::new(items)
            .style(styles.palette_item)
            .highlight_style(styles.palette_selected.add_modifier(Modifier::BOLD));
        let mut state = ListState::default();
        if !explorer.entries.is_empty() {
            state.select(Some(explorer.selected));
        }
        frame.render_stateful_widget(list, list_area, &mut state);
        self.click_body.set(Some(list_area));
        if explorer.entries.is_empty() {
            veltor_ui::render_empty_state(frame, list_area, self.theme, "empty folder");
        }

        let preview = match &explorer.preview {
            Some(p) if p.binary => "[binary file]".to_owned(),
            Some(p) => {
                let mut text = p.text.clone();
                if p.truncated {
                    text.push_str("\n… [truncated]");
                }
                text
            }
            None => "Enter to preview a file.".to_owned(),
        };
        let para = Paragraph::new(preview)
            .style(styles.palette_item)
            .wrap(Wrap { trim: false });
        frame.render_widget(para, preview_area);
    }

    /// Render the Git overlay: the working-tree status (a selectable file list
    /// with stage/unstage) on the left, recent commits and local branches on
    /// the right.
    fn draw_git(&self, frame: &mut Frame, area: Rect) {
        let Some(panel) = self.git.as_ref() else {
            return;
        };
        let styles = self.theme.styles();
        let width = (area.width * 8 / 10).clamp(48.min(area.width), area.width);
        let height = (area.height * 8 / 10).clamp(12.min(area.height), area.height);
        let rect = veltor_ui::centered_rect(area, width, height);

        let title = if panel.status_msg.is_empty() {
            format!("Git  on {}", panel.branch)
        } else {
            format!("Git  on {}  ·  {}", panel.branch, panel.status_msg)
        };
        let inner = veltor_ui::render_overlay(
            frame,
            rect,
            self.theme,
            &title,
            "↑↓ move · s stage · u unstage · o external tool · Esc",
        );

        let [list_area, info_area] =
            Layout::horizontal([Constraint::Percentage(45), Constraint::Percentage(55)])
                .areas(inner);

        let items: Vec<ListItem> = if panel.files.is_empty() {
            vec![ListItem::new("working tree clean")]
        } else {
            panel
                .files
                .iter()
                .map(|r| ListItem::new(format!("{} {}", r.marker, r.path)))
                .collect()
        };
        let list = List::new(items)
            .style(styles.palette_item)
            .highlight_style(styles.palette_selected.add_modifier(Modifier::BOLD));
        let mut state = ListState::default();
        if !panel.files.is_empty() {
            state.select(Some(panel.selected));
        }
        frame.render_stateful_widget(list, list_area, &mut state);
        self.click_body.set(Some(list_area));

        let mut info = String::from("Recent commits\n");
        if panel.commits.is_empty() {
            info.push_str(" (none)\n");
        }
        for c in panel.commits.iter().take(10) {
            info.push_str(&format!(" {} {}\n", c.short_id, c.summary));
        }
        info.push_str("\nBranches\n");
        for b in &panel.branches {
            let mark = if b.is_head { "*" } else { " " };
            info.push_str(&format!(" {} {}\n", mark, b.name));
        }
        let para = Paragraph::new(info)
            .style(styles.palette_item)
            .wrap(Wrap { trim: false });
        frame.render_widget(para, info_area);
    }

    /// Open the system-monitor overlay, taking an initial snapshot.
    fn open_monitor(&mut self) {
        self.monitor = Some(MonitorPanel::open());
        self.overlay = Overlay::Monitor;
        self.hint =
            "↑↓ top · s sort cpu/mem · p pause · +/- interval · r refresh · Esc close".to_owned();
    }

    /// Refresh the monitor's metrics when its interval elapses (driven from the
    /// run loop so the draw stays read-only). Sampling CPU briefly blocks, so it
    /// only runs when the overlay is open and not paused.
    fn poll_monitor_refresh(&mut self) {
        if self.overlay != Overlay::Monitor {
            return;
        }
        if let Some(panel) = self.monitor.as_mut() {
            if panel.due() {
                panel.refresh();
            }
        }
    }

    /// Refresh the dashboard's local metrics snapshot every ~2s (CPU sampling
    /// briefly blocks, so it is throttled and runs from the loop, not the draw).
    fn poll_dash_monitor(&mut self) {
        if self.dash_monitor.is_some()
            && self.dash_monitor_at.elapsed() < Duration::from_millis(2000)
        {
            return;
        }
        self.dash_monitor = Some(veltor_monitor::collect_local());
        self.dash_monitor_at = std::time::Instant::now();
    }

    /// Resize the PTY to match the terminal panel's inner area when it changes,
    /// so the shell wraps to the visible viewport rather than the whole window.
    fn sync_term_size(&mut self) -> Result<()> {
        if let Some((cols, rows)) = self.term_screen.get() {
            if (cols, rows) != self.size {
                self.size = (cols, rows);
                self.sessions.resize_all(rows, cols)?;
            }
        }
        Ok(())
    }

    fn on_monitor_key(&mut self, key: KeyEvent) {
        if self.monitor.is_none() {
            self.overlay = Overlay::None;
            return;
        }
        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.monitor = None;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Char('s') => {
                if let Some(p) = self.monitor.as_mut() {
                    p.toggle_sort();
                }
            }
            KeyCode::Char('p') | KeyCode::Char(' ') => {
                if let Some(p) = self.monitor.as_mut() {
                    p.toggle_pause();
                }
            }
            KeyCode::Char('r') => {
                if let Some(p) = self.monitor.as_mut() {
                    p.refresh();
                }
            }
            KeyCode::Char('+') | KeyCode::Char('=') => {
                if let Some(p) = self.monitor.as_mut() {
                    p.slower();
                }
            }
            KeyCode::Char('-') => {
                if let Some(p) = self.monitor.as_mut() {
                    p.faster();
                }
            }
            KeyCode::Up => {
                if let Some(p) = self.monitor.as_mut() {
                    p.fewer_rows();
                }
            }
            KeyCode::Down => {
                if let Some(p) = self.monitor.as_mut() {
                    p.more_rows();
                }
            }
            _ => {}
        }
    }

    fn draw_monitor(&self, frame: &mut Frame, area: Rect) {
        let Some(panel) = self.monitor.as_ref() else {
            return;
        };
        let styles = self.theme.styles();
        let width = (area.width * 9 / 10).clamp(56.min(area.width), area.width);
        let height = (area.height * 9 / 10).clamp(16.min(area.height), area.height);
        let rect = veltor_ui::centered_rect(area, width, height);

        let inner = veltor_ui::render_overlay(
            frame,
            rect,
            self.theme,
            panel.title().trim(),
            "↑↓ rows · s sort cpu/mem · p pause · +/- interval · r refresh · Esc",
        );

        let para = Paragraph::new(panel.body())
            .style(styles.palette_item)
            .wrap(Wrap { trim: false });
        frame.render_widget(para, inner);
    }

    /// Open the tasks overlay.
    fn open_tasks(&mut self) {
        self.sync_session_tasks();
        self.task_sel = 0;
        self.overlay = Overlay::Tasks;
        self.hint = "↑↓ select · c cancel/close · x clear finished · Esc close".to_owned();
    }

    /// Keep the task table in step with the live terminal sessions: each
    /// session is a running `Command` task; when a session is gone its task is
    /// marked finished. External launches (`Other`) are left untouched here.
    fn sync_session_tasks(&mut self) {
        let labels: Vec<String> = self
            .sessions
            .labels()
            .iter()
            .map(|s| s.to_string())
            .collect();

        let gone: Vec<u64> = self
            .tasks
            .list()
            .iter()
            .filter(|t| {
                t.kind == veltor_core::TaskKind::Command
                    && !t.status.is_finished()
                    && !labels.contains(&t.label)
            })
            .map(|t| t.id)
            .collect();
        for id in gone {
            self.tasks.finish(id, 0);
        }

        let tracked: std::collections::HashSet<String> = self
            .tasks
            .list()
            .iter()
            .filter(|t| t.kind == veltor_core::TaskKind::Command && !t.status.is_finished())
            .map(|t| t.label.clone())
            .collect();
        for label in labels {
            if !tracked.contains(&label) {
                self.tasks.start(veltor_core::TaskKind::Command, label);
            }
        }
    }

    fn on_tasks_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Up => self.task_sel = self.task_sel.saturating_sub(1),
            KeyCode::Down => {
                let len = self.tasks.list().len();
                if len > 0 {
                    self.task_sel = (self.task_sel + 1).min(len - 1);
                }
            }
            KeyCode::Char('c') => self.cancel_selected_task(),
            KeyCode::Char('x') => {
                self.tasks.prune_finished();
                let len = self.tasks.list().len();
                if self.task_sel >= len {
                    self.task_sel = len.saturating_sub(1);
                }
            }
            _ => {}
        }
    }

    /// Cancel the selected task. A running session task also closes its terminal
    /// session (by label); the reconciliation then leaves the cancelled task as
    /// final.
    fn cancel_selected_task(&mut self) {
        let Some(task) = self.tasks.list().get(self.task_sel).cloned() else {
            return;
        };
        if task.status.is_finished() {
            return;
        }
        self.tasks.cancel(task.id);
        if task.kind == veltor_core::TaskKind::Command {
            if let Some(idx) = self.sessions.labels().iter().position(|l| *l == task.label) {
                self.sessions.focus(idx);
                if !self.sessions.close_active() {
                    self.should_quit = true;
                }
            }
        }
    }

    fn draw_tasks(&self, frame: &mut Frame, area: Rect) {
        let styles = self.theme.styles();
        let width = (area.width * 8 / 10).clamp(48.min(area.width), area.width);
        let height = (area.height * 7 / 10).clamp(10.min(area.height), area.height);
        let rect = veltor_ui::centered_rect(area, width, height);

        let running = self.tasks.running_count();
        let inner = veltor_ui::render_overlay(
            frame,
            rect,
            self.theme,
            &format!("Tasks · {running} running"),
            "↑↓ select · c cancel/close · x clear finished · Esc",
        );

        if self.tasks.is_empty() {
            veltor_ui::render_empty_state(frame, inner, self.theme, "no tasks");
            return;
        }
        let items: Vec<ListItem> = self
            .tasks
            .list()
            .iter()
            .map(|t| {
                let kind = match t.kind {
                    veltor_core::TaskKind::Command => "term",
                    veltor_core::TaskKind::Ssh => "ssh",
                    veltor_core::TaskKind::Agent => "agent",
                    veltor_core::TaskKind::Docker => "docker",
                    veltor_core::TaskKind::Other => "proc",
                };
                ListItem::new(format!("{:<6} {:<11} {}", kind, t.status.label(), t.label))
            })
            .collect();
        let list = List::new(items)
            .style(styles.palette_item)
            .highlight_style(styles.palette_selected.add_modifier(Modifier::BOLD));
        let mut state = ListState::default();
        if !self.tasks.is_empty() {
            let max = self.tasks.list().len().saturating_sub(1);
            state.select(Some(self.task_sel.min(max)));
        }
        frame.render_stateful_widget(list, inner, &mut state);
        self.click_body.set(Some(inner));
    }

    /// Open the agents overlay, focusing the approvals pane when any is pending.
    fn open_agents(&mut self) {
        self.overlay = Overlay::Agents;
        self.agent_sel = 0;
        self.approval_sel = 0;
        self.agents_pane = if self.approvals.pending_count() > 0 {
            AgentsPane::Approvals
        } else {
            AgentsPane::Sessions
        };
        self.hint =
            "Tab switch · ↑↓ select · a/o/r decide · c cancel · x prune · Esc close".to_owned();
    }

    /// A stable approval identity per adapter kind, independent of the panel's
    /// session ids, so a grant remembered for "launch Claude Code" auto-approves
    /// the next launch of that same agent.
    fn approval_id_for(kind: veltor_ai::AgentKind) -> veltor_ai::SessionId {
        match kind.id() {
            "claude-code" => 1,
            "codex" => 2,
            "gemini" => 3,
            _ => 9,
        }
    }

    /// Launch a CLI agent. The launch itself is an approval-gated action: it is
    /// submitted to the queue, so a remembered grant auto-approves it and
    /// otherwise the operator decides from the panel before the agent spawns.
    fn launch_agent(&mut self, adapter: veltor_ai::AgentAdapter) {
        use veltor_ai::{AgentAction, AgentStatus, Risk, SessionLocation, Submit};

        if !adapter.is_installed() {
            self.hint = format!("{} is not installed", adapter.name);
            return;
        }
        let aid = Self::approval_id_for(adapter.kind);
        if self.held_agent_cmds.contains_key(&aid) {
            self.hint = format!("{} is already awaiting approval", adapter.name);
            return;
        }
        // Build the interactive command before the adapter moves into the panel.
        let mut command = Command::new(&adapter.program);
        command.args(adapter.args_for(&[]));
        let name = format!("agent {}", adapter.name);
        let action = AgentAction::RunCommand(name.clone());
        let sid = self.agents.register(adapter, ".", SessionLocation::Local);

        match self.approvals.submit(aid, action, Risk::Medium) {
            Submit::AutoAllowed => {
                self.pending_agent_launch = Some((sid, name, command));
                self.hint = "agent launch auto-approved (remembered grant)".to_owned();
            }
            Submit::Queued(_) => {
                self.agents.set_status(sid, AgentStatus::WaitingApproval);
                self.held_agent_cmds.insert(aid, (sid, name, command));
                self.open_agents();
                self.agents_pane = AgentsPane::Approvals;
                self.hint = "approval needed: a approve · o once · r reject".to_owned();
            }
        }
    }

    fn on_agents_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Tab => {
                self.agents_pane = match self.agents_pane {
                    AgentsPane::Sessions => AgentsPane::Approvals,
                    AgentsPane::Approvals => AgentsPane::Sessions,
                };
            }
            KeyCode::Up => match self.agents_pane {
                AgentsPane::Sessions => self.agent_sel = self.agent_sel.saturating_sub(1),
                AgentsPane::Approvals => self.approval_sel = self.approval_sel.saturating_sub(1),
            },
            KeyCode::Down => match self.agents_pane {
                AgentsPane::Sessions => {
                    let len = self.agents.entries().len();
                    if len > 0 {
                        self.agent_sel = (self.agent_sel + 1).min(len - 1);
                    }
                }
                AgentsPane::Approvals => {
                    let len = self.approvals.pending_count();
                    if len > 0 {
                        self.approval_sel = (self.approval_sel + 1).min(len - 1);
                    }
                }
            },
            KeyCode::Char('a') => {
                self.decide_selected_approval(veltor_ai::ApprovalDecision::Approve)
            }
            KeyCode::Char('o') => {
                self.decide_selected_approval(veltor_ai::ApprovalDecision::ApproveOnce)
            }
            KeyCode::Char('r') => {
                self.decide_selected_approval(veltor_ai::ApprovalDecision::Reject)
            }
            KeyCode::Char('c') => self.cancel_selected_agent(),
            KeyCode::Char('x') => {
                self.agents.prune_terminal();
                let len = self.agents.entries().len();
                if self.agent_sel >= len {
                    self.agent_sel = len.saturating_sub(1);
                }
            }
            _ => {}
        }
    }

    /// Resolve the selected pending request through the engine. `Allowed`
    /// releases the held launch (and `Approve` has the queue remember the grant,
    /// so the same agent launches without asking next time); `Denied` drops it
    /// and errors the session.
    fn decide_selected_approval(&mut self, decision: veltor_ai::ApprovalDecision) {
        use veltor_ai::{AgentStatus, Resolution};

        let Some(req) = self.approvals.pending().get(self.approval_sel).cloned() else {
            return;
        };
        let Some(res) = self.approvals.decide(req.id, decision) else {
            return;
        };
        match res {
            Resolution::Allowed => {
                if let Some((sid, name, command)) = self.held_agent_cmds.remove(&req.agent_id) {
                    self.agents.set_status(sid, AgentStatus::Running);
                    self.pending_agent_launch = Some((sid, name, command));
                }
                self.hint = "approved".to_owned();
            }
            Resolution::Denied => {
                if let Some((sid, _, _)) = self.held_agent_cmds.remove(&req.agent_id) {
                    self.agents
                        .set_status(sid, AgentStatus::Error("rejected".to_owned()));
                }
                self.hint = "rejected".to_owned();
            }
        }
        let len = self.approvals.pending_count();
        if self.approval_sel >= len {
            self.approval_sel = len.saturating_sub(1);
        }
    }

    /// Cancel the selected agent: mark it terminal, drop its pending requests and
    /// any launch held for it.
    fn cancel_selected_agent(&mut self) {
        let Some(entry) = self.agents.entries().get(self.agent_sel) else {
            return;
        };
        let id = entry.session.id;
        self.agents.cancel(id);
        // Drop any approval request/held launch tied to this panel session.
        if let Some(&aid) = self
            .held_agent_cmds
            .iter()
            .find(|(_, (sid, _, _))| *sid == id)
            .map(|(aid, _)| aid)
        {
            self.approvals.drop_agent(aid);
            self.held_agent_cmds.remove(&aid);
        }
        self.hint = "agent cancelled".to_owned();
    }

    fn draw_agents(&self, frame: &mut Frame, area: Rect) {
        let styles = self.theme.styles();
        let width = (area.width * 9 / 10).clamp(56.min(area.width), area.width);
        let height = (area.height * 9 / 10).clamp(16.min(area.height), area.height);
        let rect = veltor_ui::centered_rect(area, width, height);
        let inner = veltor_ui::render_overlay(
            frame,
            rect,
            self.theme,
            &format!(
                "Agents · {} active · {} pending",
                self.agents.active().count(),
                self.approvals.pending_count()
            ),
            "Tab switch · ↑↓ select · a/o/r decide · c cancel · x prune · Esc",
        );

        let rows =
            Layout::vertical([Constraint::Percentage(55), Constraint::Percentage(45)]).split(inner);

        // Sessions pane.
        let sess_focus = self.agents_pane == AgentsPane::Sessions;
        let sess_items: Vec<ListItem> = if self.agents.is_empty() {
            vec![ListItem::new("no agents — launch one from the palette")]
        } else {
            self.agents
                .entries()
                .iter()
                .map(|e| {
                    let usage = match (e.usage.tokens, e.usage.cost_usd) {
                        (Some(t), Some(c)) => format!("{t} tok ${c:.4}"),
                        (Some(t), None) => format!("{t} tok"),
                        _ => "—".to_owned(),
                    };
                    ListItem::new(format!(
                        "{:<10} {:<8} {:<12} {}",
                        e.session.adapter.name,
                        e.session.status.label(),
                        e.session.location.label(),
                        usage
                    ))
                })
                .collect()
        };
        let sess_border = if sess_focus {
            styles.palette_selected
        } else {
            styles.palette_border
        };
        let sess_list = List::new(sess_items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(sess_border)
                    .title(if sess_focus {
                        "Sessions ◂"
                    } else {
                        "Sessions"
                    }),
            )
            .style(styles.palette_item)
            .highlight_style(styles.palette_selected.add_modifier(Modifier::BOLD));
        let mut sess_state = ListState::default();
        if sess_focus && !self.agents.is_empty() {
            let max = self.agents.entries().len().saturating_sub(1);
            sess_state.select(Some(self.agent_sel.min(max)));
        }
        frame.render_stateful_widget(sess_list, rows[0], &mut sess_state);

        // Approvals pane.
        let appr_focus = self.agents_pane == AgentsPane::Approvals;
        let appr_items: Vec<ListItem> = if self.approvals.pending().is_empty() {
            vec![ListItem::new("no pending approvals")]
        } else {
            self.approvals
                .pending()
                .iter()
                .map(|r| {
                    let risk = match r.risk {
                        veltor_ai::Risk::Low => "low",
                        veltor_ai::Risk::Medium => "med",
                        veltor_ai::Risk::High => "HIGH",
                    };
                    ListItem::new(format!("[{}] {}", risk, r.action.describe()))
                })
                .collect()
        };
        let appr_border = if appr_focus {
            styles.palette_selected
        } else {
            styles.palette_border
        };
        let appr_list = List::new(appr_items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(appr_border)
                    .title(if appr_focus {
                        "Approvals ◂  (a approve · o once · r reject)"
                    } else {
                        "Approvals"
                    }),
            )
            .style(styles.palette_item)
            .highlight_style(styles.palette_selected.add_modifier(Modifier::BOLD));
        let mut appr_state = ListState::default();
        if appr_focus && !self.approvals.pending().is_empty() {
            let max = self.approvals.pending_count().saturating_sub(1);
            appr_state.select(Some(self.approval_sel.min(max)));
        }
        frame.render_stateful_widget(appr_list, rows[1], &mut appr_state);
    }

    /// Open the MCP overlay.
    fn open_mcp(&mut self) {
        self.overlay = Overlay::Mcp;
        self.mcp_server_sel = 0;
        self.mcp_tool_sel = 0;
        self.mcp_pane = McpPane::Servers;
        self.hint = "Tab switch · ↑↓ select · s start · y confirm repo · 1/2/3 allow/ask/deny · Enter call · Esc close".to_owned();
    }

    fn on_mcp_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Tab => {
                self.mcp_pane = match self.mcp_pane {
                    McpPane::Servers => McpPane::Tools,
                    McpPane::Tools => McpPane::Servers,
                };
            }
            KeyCode::Up => match self.mcp_pane {
                McpPane::Servers => self.mcp_server_sel = self.mcp_server_sel.saturating_sub(1),
                McpPane::Tools => self.mcp_tool_sel = self.mcp_tool_sel.saturating_sub(1),
            },
            KeyCode::Down => match self.mcp_pane {
                McpPane::Servers => {
                    let len = self.mcp_servers.len();
                    if len > 0 {
                        self.mcp_server_sel = (self.mcp_server_sel + 1).min(len - 1);
                    }
                }
                McpPane::Tools => {
                    let len = self.selected_server_tool_count();
                    if len > 0 {
                        self.mcp_tool_sel = (self.mcp_tool_sel + 1).min(len - 1);
                    }
                }
            },
            KeyCode::Char('s') => self.start_selected_mcp_server(),
            KeyCode::Char('y') => self.confirm_selected_mcp_server(),
            KeyCode::Char('1') => self.set_selected_tool_perm(veltor_mcp::ToolPermission::Allow),
            KeyCode::Char('2') => self.set_selected_tool_perm(veltor_mcp::ToolPermission::Ask),
            KeyCode::Char('3') => self.set_selected_tool_perm(veltor_mcp::ToolPermission::Deny),
            KeyCode::Enter if self.mcp_pane == McpPane::Tools => self.call_selected_tool(),
            _ => {}
        }
    }

    fn selected_server_tool_count(&self) -> usize {
        self.mcp_servers
            .get(self.mcp_server_sel)
            .and_then(|c| self.mcp_tools.get(&c.name))
            .map(|t| t.len())
            .unwrap_or(0)
    }

    /// Confirm a repository-sourced server so it may start.
    fn confirm_selected_mcp_server(&mut self) {
        let Some(name) = self
            .mcp_servers
            .get(self.mcp_server_sel)
            .and_then(|c| c.source.requires_confirmation().then(|| c.name.clone()))
        else {
            return;
        };
        self.mcp_confirmed.insert(name);
        self.hint = "repository server confirmed — press s to start".to_owned();
    }

    /// Start the selected server (respecting the trust rule), handshake and list
    /// its tools. Live/process-facing: needs a real MCP server installed.
    fn start_selected_mcp_server(&mut self) {
        let Some(cfg) = self.mcp_servers.get(self.mcp_server_sel).cloned() else {
            return;
        };
        let confirmed = self.mcp_confirmed.contains(&cfg.name);
        if cfg.can_start(confirmed).is_err() {
            self.hint = format!("'{}' is from a repository — press y to confirm", cfg.name);
            return;
        }
        let result: veltor_mcp::McpResult<Vec<(String, String)>> = (|| {
            let rt = tokio::runtime::Runtime::new().map_err(veltor_mcp::McpError::Io)?;
            rt.block_on(async {
                let mut client = veltor_mcp::McpClient::start(&cfg, confirmed)?;
                client.initialize().await?;
                let tools = client.list_tools().await?;
                let _ = client.stop().await;
                Ok(tools.into_iter().map(|t| (t.name, t.description)).collect())
            })
        })();
        match result {
            Ok(tools) => {
                let n = tools.len();
                self.mcp_tools.insert(cfg.name.clone(), tools);
                self.mcp_perms.entry(cfg.name.clone()).or_default();
                self.mcp_tool_sel = 0;
                self.mcp_pane = McpPane::Tools;
                self.hint = format!("'{}' started — {n} tool(s)", cfg.name);
            }
            Err(e) => self.hint = format!("start failed: {e}"),
        }
    }

    /// Set the permission of the selected tool on the selected server.
    fn set_selected_tool_perm(&mut self, perm: veltor_mcp::ToolPermission) {
        let Some(server) = self
            .mcp_servers
            .get(self.mcp_server_sel)
            .map(|c| c.name.clone())
        else {
            return;
        };
        let tool = match self
            .mcp_tools
            .get(&server)
            .and_then(|t| t.get(self.mcp_tool_sel))
        {
            Some((t, _)) => t.clone(),
            None => {
                self.hint = "start the server first".to_owned();
                return;
            }
        };
        self.mcp_perms.entry(server).or_default().set(tool, perm);
        self.hint = "permission set".to_owned();
    }

    /// Call the selected tool, enforcing its permission and recording it in the
    /// call log. A denied tool is logged as refused without contacting the
    /// server; an allowed one is called live (needs a real MCP server).
    fn call_selected_tool(&mut self) {
        let Some(cfg) = self.mcp_servers.get(self.mcp_server_sel).cloned() else {
            return;
        };
        let tool = match self
            .mcp_tools
            .get(&cfg.name)
            .and_then(|t| t.get(self.mcp_tool_sel))
        {
            Some((t, _)) => t.clone(),
            None => {
                self.hint = "start the server first".to_owned();
                return;
            }
        };
        let perms = self.mcp_perms.entry(cfg.name.clone()).or_default().clone();
        let confirmed = self.mcp_confirmed.contains(&cfg.name);

        if !perms.may_call(&tool, true) {
            self.mcp_log.record(&cfg.name, &tool, false);
            self.hint = format!("'{tool}' denied (per permission)");
            return;
        }
        let log = &mut self.mcp_log;
        let result: veltor_mcp::McpResult<()> = (|| {
            let rt = tokio::runtime::Runtime::new().map_err(veltor_mcp::McpError::Io)?;
            rt.block_on(async {
                let mut client = veltor_mcp::McpClient::start(&cfg, confirmed)?;
                client.initialize().await?;
                let call = client
                    .call_tool(&perms, log, &tool, serde_json::json!({}), true)
                    .await;
                let _ = client.stop().await;
                call.map(|_| ())
            })
        })();
        match result {
            Ok(()) => self.hint = format!("called '{tool}'"),
            Err(e) => self.hint = format!("call failed: {e}"),
        }
    }

    fn draw_mcp(&self, frame: &mut Frame, area: Rect) {
        let styles = self.theme.styles();
        let width = (area.width * 9 / 10).clamp(60.min(area.width), area.width);
        let height = (area.height * 9 / 10).clamp(16.min(area.height), area.height);
        let rect = veltor_ui::centered_rect(area, width, height);
        let inner = veltor_ui::render_overlay(
            frame,
            rect,
            self.theme,
            &format!(
                "MCP · {} server(s) · {} logged call(s)",
                self.mcp_servers.len(),
                self.mcp_log.len()
            ),
            "Tab switch · ↑↓ · s start · y confirm · 1/2/3 allow/ask/deny · Enter call · Esc",
        );

        let rows =
            Layout::vertical([Constraint::Percentage(70), Constraint::Percentage(30)]).split(inner);
        let top = Layout::horizontal([Constraint::Percentage(45), Constraint::Percentage(55)])
            .split(rows[0]);

        // Servers pane.
        let srv_focus = self.mcp_pane == McpPane::Servers;
        let srv_items: Vec<ListItem> = if self.mcp_servers.is_empty() {
            vec![ListItem::new(
                "no declared servers (add [[mcp.servers]] to config)",
            )]
        } else {
            self.mcp_servers
                .iter()
                .map(|c| {
                    let source = match c.source {
                        veltor_mcp::ServerSource::UserConfig => "user",
                        veltor_mcp::ServerSource::Workspace => "workspace",
                        veltor_mcp::ServerSource::Repository => "repo",
                    };
                    let state = if self.mcp_tools.contains_key(&c.name) {
                        "started"
                    } else if c.source.requires_confirmation()
                        && !self.mcp_confirmed.contains(&c.name)
                    {
                        "confirm!"
                    } else {
                        "idle"
                    };
                    ListItem::new(format!("{:<16} {:<10} {}", c.name, source, state))
                })
                .collect()
        };
        let srv_border = if srv_focus {
            styles.palette_selected
        } else {
            styles.palette_border
        };
        let srv_list = List::new(srv_items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(srv_border)
                    .title(if srv_focus { "Servers ◂" } else { "Servers" }),
            )
            .style(styles.palette_item)
            .highlight_style(styles.palette_selected.add_modifier(Modifier::BOLD));
        let mut srv_state = ListState::default();
        if srv_focus && !self.mcp_servers.is_empty() {
            let max = self.mcp_servers.len().saturating_sub(1);
            srv_state.select(Some(self.mcp_server_sel.min(max)));
        }
        frame.render_stateful_widget(srv_list, top[0], &mut srv_state);

        // Tools pane (for the selected server).
        let tool_focus = self.mcp_pane == McpPane::Tools;
        let server_name = self.mcp_servers.get(self.mcp_server_sel).map(|c| &c.name);
        let tools = server_name.and_then(|n| self.mcp_tools.get(n));
        let perms = server_name.and_then(|n| self.mcp_perms.get(n));
        let tool_items: Vec<ListItem> = match tools {
            None => vec![ListItem::new(
                "press s to start the server and list its tools",
            )],
            Some(ts) if ts.is_empty() => vec![ListItem::new("server exposes no tools")],
            Some(ts) => ts
                .iter()
                .map(|(name, desc)| {
                    let perm = perms.map(|p| p.permission(name)).unwrap_or_default();
                    let perm = match perm {
                        veltor_mcp::ToolPermission::Allow => "allow",
                        veltor_mcp::ToolPermission::Ask => "ask",
                        veltor_mcp::ToolPermission::Deny => "deny",
                    };
                    ListItem::new(format!("[{perm:<5}] {name}  {desc}"))
                })
                .collect(),
        };
        let tool_border = if tool_focus {
            styles.palette_selected
        } else {
            styles.palette_border
        };
        let tool_list = List::new(tool_items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(tool_border)
                    .title(if tool_focus {
                        "Tools ◂  (1 allow · 2 ask · 3 deny · Enter call)"
                    } else {
                        "Tools"
                    }),
            )
            .style(styles.palette_item)
            .highlight_style(styles.palette_selected.add_modifier(Modifier::BOLD));
        let mut tool_state = ListState::default();
        if tool_focus && self.selected_server_tool_count() > 0 {
            let max = self.selected_server_tool_count().saturating_sub(1);
            tool_state.select(Some(self.mcp_tool_sel.min(max)));
        }
        frame.render_stateful_widget(tool_list, top[1], &mut tool_state);

        // Call log.
        let log_items: Vec<ListItem> = if self.mcp_log.is_empty() {
            vec![ListItem::new("no tool calls yet")]
        } else {
            self.mcp_log
                .records()
                .iter()
                .rev()
                .take(50)
                .map(|r| {
                    let mark = if r.allowed { "ok " } else { "DENY" };
                    ListItem::new(format!("{mark}  {}/{}", r.server, r.tool))
                })
                .collect()
        };
        let log_list = List::new(log_items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(styles.palette_border)
                    .title("Call log"),
            )
            .style(styles.palette_item);
        frame.render_widget(log_list, rows[1]);
    }

    /// Refresh the status-bar git context on a timer (the shell may have
    /// committed or switched branch). The cwd itself does not change within the
    /// VELTOR process, so only the git state is re-read.
    fn poll_context_refresh(&mut self) {
        if self.ctx_last_refresh.elapsed() < Duration::from_secs(3) {
            return;
        }
        self.ctx_last_refresh = std::time::Instant::now();
        if let Ok(cwd) = std::env::current_dir() {
            let summary = read_git_summary(&cwd);
            self.ctx_branch = summary.branch.clone();
            self.ctx_dirty = summary.is_dirty();
            self.ctx_git = summary;
        }
        self.refresh_editor_diff();
    }

    /// Recompute the editor gutter diff markers for the active tab (against
    /// `HEAD`). Cheap no-op when no file is open; clears the cache then.
    fn refresh_editor_diff(&mut self) {
        let Some(editor) = self.editor.as_ref() else {
            self.editor_diff.clear();
            self.editor_diff_path = None;
            return;
        };
        let path = editor.tab().doc.path().to_path_buf();
        self.editor_diff = editor_diff_marks(&path);
        self.editor_diff_path = Some(path);
    }

    /// The right-hand status-bar segment: working directory and, inside a repo,
    /// the git branch with a `*` when the tree is dirty.
    fn context_segment(&self) -> String {
        let mut parts = Vec::new();
        if !self.ctx_cwd.is_empty() {
            parts.push(self.ctx_cwd.clone());
        }
        if let Some(branch) = &self.ctx_branch {
            let dirty = if self.ctx_dirty { "*" } else { "" };
            parts.push(format!("git:{branch}{dirty}"));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!(" {} ", parts.join("  "))
        }
    }

    /// Open the opt-in shell-prompt picker: "Off" plus any detected themed
    /// prompt tools. The choice is persisted and applied to sessions VELTOR
    /// launches from then on (a one-time rc snippet, see the user guide, makes
    /// the prompt actually render; VELTOR never edits the user's shell config).
    fn open_prompt(&mut self) {
        self.prompt_tools = veltor_terminal::detect_prompt_tools();
        // Selection 0 is "Off"; 1.. are the detected tools.
        self.prompt_sel = self
            .prompt_tools
            .iter()
            .position(|t| t.program == self.prompt_tool)
            .map(|i| i + 1)
            .unwrap_or(0);
        self.overlay = Overlay::Prompt;
        self.hint = "↑↓ select · Enter apply (new tabs) · Esc close".to_owned();
    }

    fn on_prompt_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Up => self.prompt_sel = self.prompt_sel.saturating_sub(1),
            KeyCode::Down => {
                self.prompt_sel = (self.prompt_sel + 1).min(self.prompt_tools.len());
            }
            KeyCode::Enter => {
                self.prompt_tool = if self.prompt_sel == 0 {
                    String::new()
                } else {
                    self.prompt_tools
                        .get(self.prompt_sel - 1)
                        .map(|t| t.program.clone())
                        .unwrap_or_default()
                };
                self.persist_prompt();
                self.overlay = Overlay::None;
                self.hint = if self.prompt_tool.is_empty() {
                    "Shell prompt: off".to_owned()
                } else {
                    format!("Shell prompt: {} (applies to new tabs)", self.prompt_tool)
                };
            }
            _ => {}
        }
    }

    /// Best-effort: persist the opt-in prompt tool to the config.
    fn persist_prompt(&self) {
        if let Ok(path) = veltor_storage::Config::default_path() {
            let mut config = veltor_storage::Config::load(&path).unwrap_or_default();
            config.prompt.tool = self.prompt_tool.clone();
            let _ = config.save(&path);
        }
    }

    fn draw_prompt(&self, frame: &mut Frame, area: Rect) {
        let styles = self.theme.styles();
        let width = 52u16.min(area.width);
        let height = (self.prompt_tools.len() as u16 + 4).clamp(5, area.height);
        let rect = veltor_ui::centered_rect(area, width, height);
        let inner = veltor_ui::render_overlay(
            frame,
            rect,
            self.theme,
            "Shell prompt (opt-in)",
            "↑↓ select · Enter apply · Esc close",
        );

        if self.prompt_tools.is_empty() {
            veltor_ui::render_empty_state(
                frame,
                inner,
                self.theme,
                "no prompt tool found — install starship or oh-my-posh",
            );
            return;
        }

        let mut items: Vec<ListItem> = vec![ListItem::new(" Off (default shell prompt) ")];
        items.extend(
            self.prompt_tools
                .iter()
                .map(|t| ListItem::new(format!(" {} ", t.name))),
        );
        let list = List::new(items)
            .style(styles.palette_item)
            .highlight_style(styles.palette_selected.add_modifier(Modifier::BOLD));
        let mut state = ListState::default();
        state.select(Some(self.prompt_sel.min(self.prompt_tools.len())));
        frame.render_stateful_widget(list, inner, &mut state);
        self.click_body.set(Some(inner));
    }

    /// Open the theme picker, which previews a theme live as the selection
    /// moves and persists it on Enter (or reverts on Esc).
    fn open_theme_picker(&mut self) {
        self.theme_original = self.theme;
        self.theme_sel = Theme::ALL
            .iter()
            .position(|t| *t == self.theme)
            .unwrap_or(0);
        self.overlay = Overlay::Theme;
        self.hint = "↑↓ preview · Enter apply · Esc cancel".to_owned();
    }

    fn on_theme_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                // Revert the live preview.
                self.theme = self.theme_original;
                self.overlay = Overlay::None;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Up => {
                self.theme_sel = self.theme_sel.saturating_sub(1);
                self.theme = Theme::ALL[self.theme_sel];
            }
            KeyCode::Down => {
                self.theme_sel = (self.theme_sel + 1).min(Theme::ALL.len() - 1);
                self.theme = Theme::ALL[self.theme_sel];
            }
            KeyCode::Enter => {
                self.theme = Theme::ALL[self.theme_sel];
                self.persist_theme();
                self.overlay = Overlay::None;
                self.hint = format!("Theme: {}", self.theme.name());
            }
            _ => {}
        }
    }

    fn draw_theme_picker(&self, frame: &mut Frame, area: Rect) {
        let styles = self.theme.styles();
        let width = 34u16.min(area.width);
        let height = (Theme::ALL.len() as u16 + 2).clamp(3, area.height);
        let rect = veltor_ui::centered_rect(area, width, height);
        let inner = veltor_ui::render_overlay(
            frame,
            rect,
            self.theme,
            "Theme",
            "↑↓ preview · Enter apply · Esc cancel",
        );

        let items: Vec<ListItem> = Theme::ALL
            .iter()
            .map(|t| ListItem::new(format!(" {} ", t.name())))
            .collect();
        let list = List::new(items)
            .style(styles.palette_item)
            .highlight_style(styles.palette_selected.add_modifier(Modifier::BOLD));
        let mut state = ListState::default();
        state.select(Some(self.theme_sel.min(Theme::ALL.len() - 1)));
        frame.render_stateful_widget(list, inner, &mut state);
        self.click_body.set(Some(inner));
    }

    /// Open the new-tab shell-profile picker.
    fn open_profiles(&mut self) {
        self.profiles = veltor_terminal::detect_profiles();
        self.profile_sel = 0;
        self.overlay = Overlay::Profiles;
        self.hint = "↑↓ select · Enter open tab · Esc close".to_owned();
    }

    fn on_profiles_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.hint = self.tr.t("hint.default").to_owned();
            }
            KeyCode::Up => self.profile_sel = self.profile_sel.saturating_sub(1),
            KeyCode::Down => {
                let len = self.profiles.len();
                if len > 0 {
                    self.profile_sel = (self.profile_sel + 1).min(len - 1);
                }
            }
            KeyCode::Enter => {
                if let Some(profile) = self.profiles.get(self.profile_sel).cloned() {
                    self.overlay = Overlay::None;
                    self.open_profile(&profile);
                }
            }
            _ => {}
        }
    }

    /// Open a new terminal tab running the given shell profile.
    fn open_profile(&mut self, profile: &veltor_terminal::ShellProfile) {
        let (cols, rows) = self.size;
        let label = format!("{} {}", profile.name, self.next_tab);
        self.next_tab += 1;
        match PtySession::spawn_with(SessionConfig {
            rows,
            cols,
            program: Some(profile.program.clone()),
            label,
            env: prompt_env(&self.prompt_tool),
            ..SessionConfig::default()
        }) {
            Ok(session) => {
                self.sessions.open(session);
                self.hint = self.tr.t("hint.default").to_owned();
            }
            Err(err) => self.hint = format!("could not start {}: {err}", profile.name),
        }
    }

    fn draw_profiles(&self, frame: &mut Frame, area: Rect) {
        let styles = self.theme.styles();
        let width = 42u16.min(area.width);
        let height = (self.profiles.len() as u16 + 2).clamp(3, area.height);
        let rect = veltor_ui::centered_rect(area, width, height);
        let inner = veltor_ui::render_overlay(
            frame,
            rect,
            self.theme,
            "New tab — choose shell",
            "↑↓ select · Enter open · Esc close",
        );

        if self.profiles.is_empty() {
            veltor_ui::render_empty_state(frame, inner, self.theme, "no shells detected");
            return;
        }
        let items: Vec<ListItem> = self
            .profiles
            .iter()
            .map(|p| ListItem::new(format!(" {} ", p.name)))
            .collect();
        let list = List::new(items)
            .style(styles.palette_item)
            .highlight_style(styles.palette_selected.add_modifier(Modifier::BOLD));
        let mut state = ListState::default();
        if !self.profiles.is_empty() {
            let max = self.profiles.len().saturating_sub(1);
            state.select(Some(self.profile_sel.min(max)));
        }
        frame.render_stateful_widget(list, inner, &mut state);
        self.click_body.set(Some(inner));
    }

    /// Open the full keybinding help overlay.
    fn open_help(&mut self) {
        self.overlay = Overlay::Help;
        self.hint = "any key or Esc to close".to_owned();
    }

    /// A which-key popup listing the actions available after the command prefix.
    fn draw_which_key(&self, frame: &mut Frame, area: Rect) {
        let styles = self.theme.styles();
        let entries = self.router.keymap().entries();
        let lines: Vec<String> = entries
            .iter()
            .map(|(c, a)| format!("{:>8}  {}", c.to_string(), a.label()))
            .collect();

        let width = 38u16.min(area.width);
        let height = (lines.len() as u16 + 2).min(area.height);
        let rect = veltor_ui::centered_rect(area, width, height);
        let inner = veltor_ui::render_overlay(frame, rect, self.theme, "Ctrl+G then…", "");
        frame.render_widget(
            Paragraph::new(lines.join("\n")).style(styles.palette_item),
            inner,
        );
    }

    /// The full keybinding cheatsheet. The command-prefix section is generated
    /// from the live keymap so it never drifts; the per-panel keys below are the
    /// overlay-specific bindings handled outside the keymap.
    fn draw_help(&self, frame: &mut Frame, area: Rect) {
        use std::fmt::Write as _;

        let styles = self.theme.styles();
        let width = (area.width * 8 / 10).clamp(52.min(area.width), area.width);
        let height = (area.height * 9 / 10).clamp(18.min(area.height), area.height);
        let rect = veltor_ui::centered_rect(area, width, height);
        let inner =
            veltor_ui::render_overlay(frame, rect, self.theme, "Help · keyboard", "any key closes");

        let mut s = String::new();
        let _ = writeln!(s, "Command prefix: Ctrl+G, then one of:");
        for (c, a) in self.router.keymap().entries() {
            let _ = writeln!(s, "  {:>8}  {}", c.to_string(), a.label());
        }
        let _ = writeln!(s, "\nAnywhere:");
        let _ = writeln!(s, "  F1 / ?    this help");
        let _ = writeln!(s, "  Esc       close the active panel");
        let _ = writeln!(s, "  PgUp/PgDn scroll the terminal");
        let _ = writeln!(s, "\nIn panels/overlays:");
        let _ = writeln!(s, "  Up/Down   move the selection");
        let _ = writeln!(s, "  Tab       switch pane (agents, MCP)");
        let _ = writeln!(s, "  Enter     activate / open");
        let _ = writeln!(s, "  Esc       close the panel");
        let _ = writeln!(s, "\nPer panel:");
        let _ = writeln!(s, "  Explorer  e editor · o $EDITOR · y copy path");
        let _ = writeln!(
            s,
            "  Editor    Ctrl+S save · Ctrl+F find · Ctrl+Z/Y undo/redo · Ctrl+C/V copy line/paste"
        );
        let _ = writeln!(s, "  Git       s/u stage/unstage · o external tool");
        let _ = writeln!(s, "  Monitor   s sort · p pause · +/- interval · r refresh");
        let _ = writeln!(s, "  Tasks     c cancel · x clear finished");
        let _ = writeln!(
            s,
            "  Agents    a/o/r approve/once/reject · c cancel · x prune"
        );
        let _ = writeln!(
            s,
            "  MCP       s start · y confirm repo · 1/2/3 allow/ask/deny · Enter call"
        );

        frame.render_widget(
            Paragraph::new(s)
                .style(styles.palette_item)
                .wrap(Wrap { trim: false }),
            inner,
        );
    }

    /// The status-bar hint, annotated with the scrollback offset when scrolled.
    fn status_hint(&self) -> String {
        match self.sessions.active() {
            Some(s) if s.scroll_offset() > 0 => {
                format!("{}  [scroll -{}]", self.hint, s.scroll_offset())
            }
            _ => self.hint.clone(),
        }
    }
}

/// The system-monitor overlay state: the latest snapshot plus the refresh
/// cadence and process sort the user chose. Refreshing re-samples via
/// `veltor-monitor`; the draw path only reads the stored report.
struct MonitorPanel {
    report: veltor_monitor::LocalReport,
    sort: veltor_monitor::ProcessSort,
    top: usize,
    paused: bool,
    interval: Duration,
    last_refresh: std::time::Instant,
}

impl MonitorPanel {
    fn open() -> MonitorPanel {
        MonitorPanel {
            report: veltor_monitor::collect_local(),
            sort: veltor_monitor::ProcessSort::Cpu,
            top: 10,
            paused: false,
            interval: Duration::from_secs(2),
            last_refresh: std::time::Instant::now(),
        }
    }

    fn refresh(&mut self) {
        self.report = veltor_monitor::collect_local();
        self.last_refresh = std::time::Instant::now();
    }

    fn due(&self) -> bool {
        !self.paused && self.last_refresh.elapsed() >= self.interval
    }

    fn toggle_sort(&mut self) {
        self.sort = match self.sort {
            veltor_monitor::ProcessSort::Cpu => veltor_monitor::ProcessSort::Memory,
            veltor_monitor::ProcessSort::Memory => veltor_monitor::ProcessSort::Cpu,
        };
    }

    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    fn slower(&mut self) {
        self.interval = (self.interval + Duration::from_secs(1)).min(Duration::from_secs(30));
    }

    fn faster(&mut self) {
        self.interval = self
            .interval
            .checked_sub(Duration::from_secs(1))
            .unwrap_or(Duration::from_secs(1))
            .max(Duration::from_secs(1));
    }

    fn fewer_rows(&mut self) {
        self.top = self.top.saturating_sub(1).max(1);
    }

    fn more_rows(&mut self) {
        self.top = (self.top + 1).min(40);
    }

    fn sort_label(&self) -> &'static str {
        match self.sort {
            veltor_monitor::ProcessSort::Cpu => "cpu",
            veltor_monitor::ProcessSort::Memory => "mem",
        }
    }

    fn title(&self) -> String {
        let state = if self.paused { " · PAUSED" } else { "" };
        format!(
            " Monitor · sort {} · every {}s{} ",
            self.sort_label(),
            self.interval.as_secs(),
            state
        )
    }

    /// Render the current snapshot as a text body for the overlay. Unavailable
    /// values read "no disponible" rather than a misleading zero.
    fn body(&self) -> String {
        use std::fmt::Write as _;

        use veltor_monitor::{format_bytes, sort_processes};

        let r = &self.report;
        let mut s = String::new();

        match r.cpu.global_percent {
            Some(p) => {
                let _ = writeln!(
                    s,
                    "CPU     {p:>5.1}%   ({} cores)",
                    r.cpu.per_core_percent.len()
                );
            }
            None => {
                let _ = writeln!(s, "CPU     no disponible");
            }
        }

        let m = &r.memory;
        let _ = writeln!(
            s,
            "RAM     {} / {}   (free {})",
            format_bytes(m.used_bytes),
            format_bytes(m.total_bytes),
            format_bytes(m.available_bytes)
        );
        if m.swap_total_bytes > 0 {
            let _ = writeln!(
                s,
                "Swap    {} / {}",
                format_bytes(m.swap_used_bytes),
                format_bytes(m.swap_total_bytes)
            );
        }

        let up = r.load.uptime_secs;
        let (hours, mins) = (up / 3600, (up % 3600) / 60);
        let load = match (r.load.load_one, r.load.load_five, r.load.load_fifteen) {
            (Some(a), Some(b), Some(c)) => format!("{a:.2} {b:.2} {c:.2}"),
            _ => "no disponible".to_owned(),
        };
        let _ = writeln!(s, "Uptime  {hours}h {mins}m   ·  load {load}");

        let _ = writeln!(s, "\nDisks");
        if r.disks.is_empty() {
            let _ = writeln!(s, "  (none)");
        }
        for d in &r.disks {
            let _ = writeln!(
                s,
                "  {:<18} {} / {}",
                d.mount_point,
                format_bytes(d.used_bytes()),
                format_bytes(d.total_bytes)
            );
        }

        let _ = writeln!(s, "\nNetwork (since boot)");
        if r.networks.is_empty() {
            let _ = writeln!(s, "  (none)");
        }
        for n in r.networks.iter().take(6) {
            let _ = writeln!(
                s,
                "  {:<14} down {}  up {}",
                n.interface,
                format_bytes(n.total_received_bytes),
                format_bytes(n.total_transmitted_bytes)
            );
        }

        if !r.temperatures.is_empty() {
            let _ = writeln!(s, "\nTemperatures");
            for t in r.temperatures.iter().take(6) {
                match t.celsius {
                    Some(c) => {
                        let _ = writeln!(s, "  {:<18} {c:.0} C", t.label);
                    }
                    None => {
                        let _ = writeln!(s, "  {:<18} no disponible", t.label);
                    }
                }
            }
        }

        let _ = writeln!(s, "\nTop processes (by {})", self.sort_label());
        let mut procs = r.processes.clone();
        sort_processes(&mut procs, self.sort);
        let _ = writeln!(s, "  {:>7}  {:>5}  {:>10}  NAME", "PID", "CPU%", "MEM");
        for p in procs.iter().take(self.top) {
            let _ = writeln!(
                s,
                "  {:>7}  {:>5.1}  {:>10}  {}",
                p.pid,
                p.cpu_percent,
                format_bytes(p.memory_bytes),
                p.name
            );
        }

        s
    }
}

/// The file-explorer overlay state: a confined [`Workspace`] rooted at the
/// current working directory, the directory currently being viewed, its listing
/// and the selected entry. Navigation never leaves the workspace — `ascend`
/// stops at the root and every path goes through [`Workspace::resolve`].
struct Explorer {
    ws: Workspace,
    dir: PathBuf,
    entries: Vec<Entry>,
    selected: usize,
    cfg: TreeConfig,
    preview: Option<TextPreview>,
    /// The current directory shown in the overlay title (relative to the root).
    status: String,
}

impl Explorer {
    fn open() -> Result<Explorer> {
        let cwd = std::env::current_dir()?;
        let ws = Workspace::new(&cwd)?;
        let dir = ws.root().to_path_buf();
        let mut explorer = Explorer {
            ws,
            dir,
            entries: Vec::new(),
            selected: 0,
            cfg: TreeConfig::default(),
            preview: None,
            status: String::new(),
        };
        explorer.reload();
        Ok(explorer)
    }

    fn reload(&mut self) {
        self.preview = None;
        match list_dir(&self.ws, &self.dir, &self.cfg) {
            Ok(entries) => {
                self.entries = entries;
                if self.selected >= self.entries.len() {
                    self.selected = self.entries.len().saturating_sub(1);
                }
                self.status = self.rel_display();
            }
            Err(err) => {
                self.entries.clear();
                self.selected = 0;
                self.status = format!("error: {err}");
            }
        }
    }

    /// The current directory relative to the workspace root, for the title.
    fn rel_display(&self) -> String {
        let rel = self.dir.strip_prefix(self.ws.root()).unwrap_or(&self.dir);
        let shown = rel.to_string_lossy().replace('\\', "/");
        if shown.is_empty() {
            "/".to_owned()
        } else {
            format!("/{shown}")
        }
    }

    fn select_next(&mut self) {
        if !self.entries.is_empty() && self.selected + 1 < self.entries.len() {
            self.selected += 1;
        }
    }

    fn select_prev(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    /// Enter a directory, or load a bounded preview of a file.
    fn activate(&mut self) {
        let Some(entry) = self.entries.get(self.selected) else {
            return;
        };
        if entry.is_dir {
            self.dir = entry.path.clone();
            self.selected = 0;
            self.reload();
        } else {
            let path = entry.path.clone();
            match preview_text(&self.ws, &path, 16 * 1024) {
                Ok(preview) => self.preview = Some(preview),
                Err(err) => self.status = format!("preview error: {err}"),
            }
        }
    }

    /// Go up one directory, never past the workspace root.
    fn ascend(&mut self) {
        if self.dir == *self.ws.root() {
            return;
        }
        if let Some(parent) = self.dir.parent() {
            self.dir = parent.to_path_buf();
            self.selected = 0;
            self.reload();
        }
    }
}

/// One row of the Git status list.
struct GitFileRow {
    path: String,
    /// Status marker: `S` staged, `M` modified, `?` untracked.
    marker: char,
    staged: bool,
}

/// The Git overlay state: the repository's working-tree status plus recent
/// history and local branches, for the repository containing the working
/// directory. Staging/unstaging act through `veltor-git`.
struct GitPanel {
    root: PathBuf,
    branch: String,
    files: Vec<GitFileRow>,
    commits: Vec<CommitInfo>,
    branches: Vec<BranchInfo>,
    selected: usize,
    status_msg: String,
}

impl GitPanel {
    fn open() -> Result<GitPanel> {
        let cwd = std::env::current_dir()?;
        let repo = Repo::discover(&cwd)?;
        let root = repo.workdir().unwrap_or(&cwd).to_path_buf();
        let mut panel = GitPanel {
            root,
            branch: String::new(),
            files: Vec::new(),
            commits: Vec::new(),
            branches: Vec::new(),
            selected: 0,
            status_msg: String::new(),
        };
        panel.reload();
        Ok(panel)
    }

    fn reload(&mut self) {
        let repo = match Repo::discover(&self.root) {
            Ok(repo) => repo,
            Err(err) => {
                self.status_msg = format!("error: {err}");
                return;
            }
        };
        match repo.status() {
            Ok(st) => {
                self.branch = st.branch.unwrap_or_else(|| "(unborn)".to_owned());
                let mut files = Vec::new();
                for path in st.staged {
                    files.push(GitFileRow {
                        path,
                        marker: 'S',
                        staged: true,
                    });
                }
                for path in st.modified {
                    files.push(GitFileRow {
                        path,
                        marker: 'M',
                        staged: false,
                    });
                }
                for path in st.untracked {
                    files.push(GitFileRow {
                        path,
                        marker: '?',
                        staged: false,
                    });
                }
                self.files = files;
                if self.selected >= self.files.len() {
                    self.selected = self.files.len().saturating_sub(1);
                }
            }
            Err(err) => self.status_msg = format!("status error: {err}"),
        }
        self.commits = repo.log(20).unwrap_or_default();
        self.branches = repo.local_branches().unwrap_or_default();
    }

    fn select_next(&mut self) {
        if self.selected + 1 < self.files.len() {
            self.selected += 1;
        }
    }

    fn select_prev(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    fn stage_selected(&mut self) {
        let Some(path) = self.files.get(self.selected).map(|r| r.path.clone()) else {
            return;
        };
        if let Ok(repo) = Repo::discover(&self.root) {
            self.status_msg = match repo.stage(&PathBuf::from(&path)) {
                Ok(()) => format!("staged {path}"),
                Err(err) => format!("stage error: {err}"),
            };
        }
        self.reload();
    }

    fn unstage_selected(&mut self) {
        let Some((path, staged)) = self
            .files
            .get(self.selected)
            .map(|r| (r.path.clone(), r.staged))
        else {
            return;
        };
        if !staged {
            self.status_msg = format!("{path} is not staged");
            return;
        }
        if let Ok(repo) = Repo::discover(&self.root) {
            self.status_msg = match repo.unstage(&PathBuf::from(&path)) {
                Ok(()) => format!("unstaged {path}"),
                Err(err) => format!("unstage error: {err}"),
            };
        }
        self.reload();
    }
}

/// One open file in the editor: a file-backed [`Document`], its in-memory
/// [`RopeBuffer`], the detected [`Language`], and a `notify` watcher.
struct EditorTab {
    doc: Document,
    buffer: RopeBuffer,
    lang: Option<Language>,
    watcher: Option<FileWatcher>,
    message: String,
    external_changed: bool,
    /// Armed by a first Esc when there are unsaved changes; a second Esc closes.
    confirm_close: bool,
}

impl EditorTab {
    fn open(path: &Path) -> Result<EditorTab> {
        let (doc, text) = Document::open(path)?;
        // Watching is best-effort; editing still works if it cannot be set up.
        let watcher = FileWatcher::new(path).ok();
        Ok(EditorTab {
            doc,
            buffer: RopeBuffer::from_str(&text),
            lang: Language::from_path(path),
            watcher,
            message: String::new(),
            external_changed: false,
            confirm_close: false,
        })
    }

    fn name(&self) -> String {
        self.doc
            .path()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled".to_owned())
    }

    /// React to a watcher notification by confirming (via content fingerprint)
    /// that the file really changed, then flagging it. Our own saves update the
    /// fingerprint first, so they never raise a false warning.
    fn poll_external_change(&mut self) {
        let fired = self.watcher.as_ref().is_some_and(FileWatcher::changed);
        if fired && self.doc.externally_changed() {
            self.external_changed = true;
            self.message = "File changed on disk — Ctrl+L to reload".to_owned();
        }
    }

    fn save(&mut self) {
        match self.doc.save(&self.buffer.text()) {
            Ok(()) => {
                self.buffer.mark_saved();
                self.external_changed = false;
                self.confirm_close = false;
                self.message = "Saved".to_owned();
            }
            Err(err) => self.message = format!("Save failed: {err}"),
        }
    }

    fn reload(&mut self) {
        match self.doc.reload() {
            Ok(text) => {
                self.buffer = RopeBuffer::from_str(&text);
                self.external_changed = false;
                self.message = "Reloaded from disk".to_owned();
            }
            Err(err) => self.message = format!("Reload failed: {err}"),
        }
    }

    fn arm_close(&mut self) {
        self.confirm_close = true;
        self.message = "Unsaved changes — Esc again to discard, Ctrl+S to save".to_owned();
    }
}

/// The built-in editor: one or more open files ([`EditorTab`]s) with an active
/// one, a shared Tree-sitter highlighter, and editor-wide search state.
struct Editor {
    tabs: Vec<EditorTab>,
    active: usize,
    searching: bool,
    query: String,
    /// Built once; `None` if the grammars failed to load (editing still works).
    highlighter: Option<SyntaxHighlighter>,
}

impl Editor {
    fn open(path: &Path) -> Result<Editor> {
        Ok(Editor {
            tabs: vec![EditorTab::open(path)?],
            active: 0,
            searching: false,
            query: String::new(),
            highlighter: SyntaxHighlighter::new().ok(),
        })
    }

    /// Open `path` in a new tab (or focus it if already open).
    fn add_tab(&mut self, path: &Path) -> Result<()> {
        if let Some(i) = self.tabs.iter().position(|t| t.doc.path() == path) {
            self.active = i;
            return Ok(());
        }
        self.tabs.push(EditorTab::open(path)?);
        self.active = self.tabs.len() - 1;
        Ok(())
    }

    fn tab(&self) -> &EditorTab {
        &self.tabs[self.active]
    }

    fn tab_mut(&mut self) -> &mut EditorTab {
        &mut self.tabs[self.active]
    }

    fn next_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.active = (self.active + 1) % self.tabs.len();
        }
    }

    fn prev_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.active = (self.active + self.tabs.len() - 1) % self.tabs.len();
        }
    }

    /// Close the active tab. Returns `true` if the editor is now empty and
    /// should be closed by the caller.
    fn close_tab(&mut self) -> bool {
        if self.tabs.len() <= 1 {
            return true;
        }
        self.tabs.remove(self.active);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        false
    }

    fn poll_external_change(&mut self) {
        self.tab_mut().poll_external_change();
    }

    fn save(&mut self) {
        self.tab_mut().save();
    }

    fn reload(&mut self) {
        self.tab_mut().reload();
    }

    fn is_dirty(&self) -> bool {
        self.tab().buffer.is_dirty()
    }

    fn confirm_close(&self) -> bool {
        self.tab().confirm_close
    }

    fn arm_close(&mut self) {
        self.tab_mut().arm_close();
    }

    fn after_edit(&mut self) {
        self.tab_mut().confirm_close = false;
    }

    fn undo(&mut self) {
        self.tab_mut().buffer.undo();
        self.after_edit();
    }

    fn redo(&mut self) {
        self.tab_mut().buffer.redo();
        self.after_edit();
    }

    /// The text of the line the cursor is on (for copy), without a trailing
    /// newline.
    fn current_line(&self) -> String {
        let buffer = &self.tab().buffer;
        let row = buffer.cursor().row;
        buffer.line_text(row).trim_end_matches('\n').to_owned()
    }

    /// Insert pasted `text` at the cursor as one edit, mapping newlines to real
    /// line breaks.
    fn paste(&mut self, text: &str) {
        let buffer = &mut self.tab_mut().buffer;
        for c in text.chars() {
            match c {
                '\n' => buffer.insert_newline(),
                '\r' => {}
                other => buffer.insert_char(other),
            }
        }
        self.after_edit();
    }

    fn start_search(&mut self) {
        self.searching = true;
        self.query.clear();
        self.tab_mut().message = "Search: ".to_owned();
    }

    fn cancel_search(&mut self) {
        self.searching = false;
        self.tab_mut().message.clear();
    }

    fn search_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Enter => {
                let query = self.query.clone();
                let found = self.tab_mut().buffer.search_next(&query);
                self.searching = false;
                self.tab_mut().message = if found {
                    format!("Found: {query}")
                } else {
                    format!("Not found: {query}")
                };
            }
            KeyCode::Backspace => {
                self.query.pop();
                let q = self.query.clone();
                self.tab_mut().message = format!("Search: {q}");
            }
            KeyCode::Char(c) => {
                self.query.push(c);
                let q = self.query.clone();
                self.tab_mut().message = format!("Search: {q}");
            }
            _ => {}
        }
    }

    fn edit_key(&mut self, code: KeyCode) {
        self.after_edit();
        let buffer = &mut self.tab_mut().buffer;
        match code {
            KeyCode::Enter => buffer.insert_newline(),
            KeyCode::Char(c) => buffer.insert_char(c),
            KeyCode::Tab => {
                for _ in 0..4 {
                    buffer.insert_char(' ');
                }
            }
            KeyCode::Backspace => buffer.backspace(),
            KeyCode::Delete => buffer.delete_forward(),
            KeyCode::Left => buffer.move_left(),
            KeyCode::Right => buffer.move_right(),
            KeyCode::Up => buffer.move_up(),
            KeyCode::Down => buffer.move_down(),
            KeyCode::Home => buffer.move_home(),
            KeyCode::End => buffer.move_end(),
            KeyCode::PageUp => {
                for _ in 0..10 {
                    buffer.move_up();
                }
            }
            KeyCode::PageDown => {
                for _ in 0..10 {
                    buffer.move_down();
                }
            }
            _ => {}
        }
    }
}

/// Map a highlight category to a terminal style. Colors are fixed (not
/// theme-derived) so highlighting reads consistently across themes.
fn highlight_style(kind: HighlightKind) -> Style {
    let base = Style::default();
    match kind {
        HighlightKind::Keyword => base.fg(Color::Magenta),
        HighlightKind::Function => base.fg(Color::Blue),
        HighlightKind::Type => base.fg(Color::Cyan),
        HighlightKind::String => base.fg(Color::Green),
        HighlightKind::Comment => base.fg(Color::DarkGray).add_modifier(Modifier::ITALIC),
        HighlightKind::Number | HighlightKind::Constant => base.fg(Color::Yellow),
        HighlightKind::Property => base.fg(Color::Cyan),
        HighlightKind::Variable => base.fg(Color::White),
        HighlightKind::Punctuation => base.fg(Color::Gray),
        HighlightKind::Other => base,
    }
}

/// Split one line into styled spans using whole-document highlight spans.
/// `line_start` is the line's byte offset into the document. Highlight spans
/// are ordered and non-overlapping, so a single left-to-right pass suffices.
fn highlight_line(line: String, line_start: usize, spans: &[HighlightSpan]) -> Vec<Span<'static>> {
    let line_end = line_start + line.len();
    let mut out: Vec<Span<'static>> = Vec::new();
    let mut cursor = 0usize; // byte offset within the line
    for span in spans {
        if span.end <= line_start || span.start >= line_end {
            continue;
        }
        let seg_start = span.start.max(line_start) - line_start;
        let seg_end = span.end.min(line_end) - line_start;
        if seg_start > cursor {
            out.push(Span::raw(line[cursor..seg_start].to_string()));
        }
        if seg_end > seg_start {
            out.push(Span::styled(
                line[seg_start..seg_end].to_string(),
                highlight_style(span.kind),
            ));
            cursor = seg_end;
        }
    }
    if cursor < line.len() {
        out.push(Span::raw(line[cursor..].to_string()));
    }
    if out.is_empty() {
        out.push(Span::raw(line));
    }
    out
}

/// The first visible row so the cursor row stays on screen (scrolls to keep the
/// cursor at the bottom once it passes the visible window).
fn view_top(cursor_row: usize, height: usize, _total: usize) -> usize {
    if height == 0 || cursor_row < height {
        0
    } else {
        cursor_row - height + 1
    }
}

/// The working directory of the repository containing the current directory.
fn discover_repo_root() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let repo = Repo::discover(&cwd).ok()?;
    repo.workdir().map(Path::to_path_buf)
}

/// The commands offered by the palette. Each `id` is handled in
/// [`App::run_command`].
/// The extra environment for a VELTOR-launched session given the opt-in prompt
/// tool (empty = off). Sets `VELTOR_PROMPT` so a shell rc snippet (see the user
/// guide) can initialize the themed prompt only in VELTOR's sessions.
fn prompt_env(tool: &str) -> Vec<(String, String)> {
    if tool.is_empty() {
        Vec::new()
    } else {
        vec![("VELTOR_PROMPT".to_owned(), tool.to_owned())]
    }
}

/// Maximum gap between two clicks on the same row to count as a double-click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Whether the cell at (`col`, `row`) falls inside `r`.
fn rect_contains(r: Rect, col: u16, row: u16) -> bool {
    col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height
}

/// `s` truncated to at most `max` columns, with a trailing `…` when it was cut.
/// Counts by characters (good enough for branch names, which are ASCII-ish);
/// `max == 0` yields an empty string.
fn truncate_ellipsis(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let keep = max.saturating_sub(1);
    let mut out: String = s.chars().take(keep).collect();
    out.push('…');
    out
}

/// A per-line change marker for the editor gutter, derived from a unified diff
/// of the working tree against `HEAD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffMark {
    /// A newly added line (no counterpart in `HEAD`).
    Added,
    /// A line that replaced a deleted one (a `-`/`+` pair in the same run).
    Modified,
    /// A line adjacent to where one or more lines were deleted.
    Removed,
}

/// Parse a unified-diff patch into per-line markers keyed by **0-based new-file
/// line index**. `+` lines become [`DiffMark::Added`], a `+` that pairs with a
/// preceding `-` in the same run becomes [`DiffMark::Modified`], and an
/// unpaired `-` marks the following line as [`DiffMark::Removed`]. Lines outside
/// the file (a deletion at end of file) simply fall past the rendered range.
fn diff_line_marks(patch: &str) -> std::collections::BTreeMap<usize, DiffMark> {
    let mut marks = std::collections::BTreeMap::new();
    let mut new_line: usize = 0; // 1-based new-file line within the current hunk
    let mut in_hunk = false;
    let mut pending_del: usize = 0; // unpaired '-' lines in the current run

    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("@@") {
            // "@@ -a,b +c,d @@" — take c, the hunk's first new-file line.
            new_line = rest
                .split_whitespace()
                .find_map(|t| t.strip_prefix('+'))
                .and_then(|t| t.split(',').next())
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(1);
            in_hunk = true;
            pending_del = 0;
            continue;
        }
        if !in_hunk {
            continue;
        }
        match line.chars().next() {
            Some('+') => {
                let mark = if pending_del > 0 {
                    pending_del -= 1;
                    DiffMark::Modified
                } else {
                    DiffMark::Added
                };
                marks.insert(new_line.saturating_sub(1), mark);
                new_line += 1;
            }
            Some('-') => pending_del += 1,
            Some(' ') => {
                if pending_del > 0 {
                    marks
                        .entry(new_line.saturating_sub(1))
                        .or_insert(DiffMark::Removed);
                    pending_del = 0;
                }
                new_line += 1;
            }
            _ => {
                // Blank line or "\ No newline…": the hunk body is over.
                if pending_del > 0 {
                    marks
                        .entry(new_line.saturating_sub(1))
                        .or_insert(DiffMark::Removed);
                    pending_del = 0;
                }
                in_hunk = false;
            }
        }
    }
    if pending_del > 0 {
        marks
            .entry(new_line.saturating_sub(1))
            .or_insert(DiffMark::Removed);
    }
    marks
}

/// Compute editor-gutter diff markers for the file at `path`: discover its
/// repository, diff the working tree against `HEAD`, and parse the patch.
/// Best-effort — any error (no repo, bare repo, path outside the work tree)
/// yields no markers.
fn editor_diff_marks(path: &std::path::Path) -> std::collections::BTreeMap<usize, DiffMark> {
    let empty = std::collections::BTreeMap::new();
    let Some(dir) = path.parent() else {
        return empty;
    };
    let Ok(repo) = veltor_git::Repo::discover(dir) else {
        return empty;
    };
    let Some(workdir) = repo.workdir().map(|w| w.to_path_buf()) else {
        return empty;
    };
    let Ok(rel) = path.strip_prefix(&workdir) else {
        return empty;
    };
    match repo.diff_file_vs_head(rel) {
        Ok(d) => diff_line_marks(&d.patch),
        Err(_) => empty,
    }
}

/// `used`/`total` as a 0..=100 percentage, saturating and dividing safely.
fn pct(used: u64, total: u64) -> u16 {
    if total == 0 {
        return 0;
    }
    ((used.min(total) as u128 * 100 / total as u128) as u16).min(100)
}

fn palette_items(keymap: &veltor_ui::input::Keymap) -> Vec<PaletteItem> {
    // The shortcut text for an action, resolved from the live keymap (so a
    // rebind updates the palette) and prefixed with the command-mode key.
    let sc = |action: Action| {
        keymap
            .binding_for(action)
            .map(|c| format!("^G {c}"))
            .unwrap_or_default()
    };
    vec![
        PaletteItem::with_keywords("quit", "Quit VELTOR", "exit close")
            .with_description("Leave VELTOR")
            .with_shortcut(sc(Action::Quit)),
        PaletteItem::with_keywords("new-session", "New terminal session", "tab open shell")
            .with_description("Open a new terminal tab")
            .with_shortcut(sc(Action::NewSession)),
        PaletteItem::with_keywords("next-session", "Next session", "tab")
            .with_description("Go to the next tab")
            .with_shortcut(sc(Action::NextSession)),
        PaletteItem::with_keywords("prev-session", "Previous session", "tab")
            .with_description("Go to the previous tab")
            .with_shortcut(sc(Action::PrevSession)),
        PaletteItem::with_keywords("close-session", "Close session", "tab")
            .with_description("Close the current tab")
            .with_shortcut(sc(Action::CloseSession)),
        PaletteItem::with_keywords("theme-picker", "Theme: choose…", "color appearance picker")
            .with_description("Pick a theme with live preview"),
        PaletteItem::with_keywords("theme-cycle", "Cycle theme", "color appearance")
            .with_description("Switch to the next theme"),
        PaletteItem::with_keywords("theme-default", "Theme: Default", "color")
            .with_description("Colored default theme"),
        PaletteItem::with_keywords("theme-no-color", "Theme: No color", "accessibility nocolor")
            .with_description("Text attributes only, for NO_COLOR"),
        PaletteItem::with_keywords(
            "theme-high-contrast",
            "Theme: High contrast",
            "accessibility a11y vision",
        )
        .with_description("High-contrast black and white"),
        PaletteItem::new("focus-explorer", "Focus Explorer")
            .with_description("Browse files")
            .with_shortcut(sc(Action::FocusExplorer)),
        PaletteItem::new("focus-git", "Focus Git")
            .with_description("Working tree, commits, branches")
            .with_shortcut(sc(Action::FocusGit)),
        PaletteItem::with_keywords(
            "git-external",
            "Open external Git tool",
            "lazygit gitui merge rebase",
        )
        .with_description("Delegate to lazygit/gitui"),
        PaletteItem::new("focus-terminal", "Focus Terminal")
            .with_description("Return focus to the shell")
            .with_shortcut(sc(Action::FocusTerminal)),
        PaletteItem::new("focus-monitor", "Focus Monitor")
            .with_description("CPU, memory and processes")
            .with_shortcut(sc(Action::FocusMonitor)),
        PaletteItem::new("focus-tasks", "Focus Tasks")
            .with_description("Running tasks and sessions")
            .with_shortcut(sc(Action::FocusTasks)),
        PaletteItem::new("focus-mcp", "Focus MCP")
            .with_description("MCP servers and tools")
            .with_shortcut(sc(Action::FocusMcp)),
        PaletteItem::new("new-tab-profile", "New tab (choose shell…)")
            .with_description("New tab with a chosen shell"),
        PaletteItem::with_keywords("shell-prompt", "Shell prompt…", "starship oh-my-posh theme")
            .with_description("Opt into a themed prompt for VELTOR sessions"),
        PaletteItem::new("focus-agents", "Focus Agents")
            .with_description("AI agents and approval queue")
            .with_shortcut(sc(Action::FocusAgents)),
        PaletteItem::new("agent-claude-code", "Launch agent: Claude Code")
            .with_description("Start Claude Code in a new tab"),
        PaletteItem::new("agent-codex", "Launch agent: Codex")
            .with_description("Start Codex in a new tab"),
        PaletteItem::new("agent-gemini", "Launch agent: Gemini")
            .with_description("Start Gemini in a new tab"),
        PaletteItem::new("help", "Help")
            .with_description("Keyboard reference")
            .with_shortcut(sc(Action::Help)),
    ]
}

/// Encode a key event as the bytes a terminal application expects on stdin.
fn encode_key(key: &KeyEvent) -> Option<Vec<u8>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let mut bytes = Vec::new();

    match key.code {
        KeyCode::Char(c) => {
            if ctrl {
                bytes.push(control_byte(c)?);
            } else {
                if alt {
                    bytes.push(0x1b);
                }
                let mut buf = [0u8; 4];
                bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
        KeyCode::Enter => bytes.push(b'\r'),
        KeyCode::Tab => bytes.push(b'\t'),
        KeyCode::BackTab => bytes.extend_from_slice(b"\x1b[Z"),
        KeyCode::Backspace => bytes.push(0x7f),
        KeyCode::Esc => bytes.push(0x1b),
        KeyCode::Left => bytes.extend_from_slice(b"\x1b[D"),
        KeyCode::Right => bytes.extend_from_slice(b"\x1b[C"),
        KeyCode::Up => bytes.extend_from_slice(b"\x1b[A"),
        KeyCode::Down => bytes.extend_from_slice(b"\x1b[B"),
        KeyCode::Home => bytes.extend_from_slice(b"\x1b[H"),
        KeyCode::End => bytes.extend_from_slice(b"\x1b[F"),
        KeyCode::PageUp => bytes.extend_from_slice(b"\x1b[5~"),
        KeyCode::PageDown => bytes.extend_from_slice(b"\x1b[6~"),
        KeyCode::Delete => bytes.extend_from_slice(b"\x1b[3~"),
        KeyCode::Insert => bytes.extend_from_slice(b"\x1b[2~"),
        _ => return None,
    }

    (!bytes.is_empty()).then_some(bytes)
}

/// Map a character typed with Ctrl to its control byte (Ctrl+A = 0x01, ...).
fn control_byte(c: char) -> Option<u8> {
    let c = c.to_ascii_lowercase();
    match c {
        'a'..='z' => Some(c as u8 - b'a' + 1),
        ' ' | '@' => Some(0),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' => Some(0x1f),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_ellipsis_keeps_short_strings() {
        assert_eq!(truncate_ellipsis("develop", 10), "develop");
        assert_eq!(truncate_ellipsis("develop", 7), "develop");
    }

    #[test]
    fn truncate_ellipsis_cuts_long_strings() {
        assert_eq!(truncate_ellipsis("feature/dashboard", 8), "feature…");
        assert_eq!(truncate_ellipsis("abc", 1), "…");
        assert_eq!(truncate_ellipsis("abc", 0), "");
    }

    #[test]
    fn git_summary_dirty_when_any_count_nonzero() {
        assert!(!GitSummary::default().is_dirty());
        let staged = GitSummary {
            staged: 1,
            ..Default::default()
        };
        assert!(staged.is_dirty());
        let untracked = GitSummary {
            untracked: 2,
            ..Default::default()
        };
        assert!(untracked.is_dirty());
    }

    #[test]
    fn diff_marks_pure_addition() {
        // Three lines added to an empty/short file at new-file line 1.
        let patch = "@@ -0,0 +1,3 @@\n+alpha\n+beta\n+gamma\n";
        let m = diff_line_marks(patch);
        assert_eq!(m.get(&0), Some(&DiffMark::Added));
        assert_eq!(m.get(&1), Some(&DiffMark::Added));
        assert_eq!(m.get(&2), Some(&DiffMark::Added));
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn diff_marks_modification_is_a_del_add_pair() {
        // Line 2 replaced: context, then -old/+new, then context.
        let patch = "@@ -1,3 +1,3 @@\n one\n-old two\n+new two\n three\n";
        let m = diff_line_marks(patch);
        assert_eq!(m.get(&1), Some(&DiffMark::Modified));
        assert!(!m.contains_key(&0));
        assert!(!m.contains_key(&2));
    }

    #[test]
    fn diff_marks_deletion_marks_following_line() {
        // Lines removed between new-file line 1 and 2.
        let patch = "@@ -1,3 +1,1 @@\n one\n-two\n-three\n";
        let m = diff_line_marks(patch);
        // The unpaired deletions mark the line that follows them (index 1).
        assert_eq!(m.get(&1), Some(&DiffMark::Removed));
    }

    #[test]
    fn diff_marks_empty_patch_is_empty() {
        assert!(diff_line_marks("").is_empty());
    }
}
