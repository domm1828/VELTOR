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
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use veltor_editor::{editor_command, resolve_editor, Document, EditBuffer, FileWatcher};
use veltor_files::{list_dir, preview_text, Entry, TextPreview, TreeConfig, Workspace};
use veltor_git::{BranchInfo, CommitInfo, Repo, ToolSearch};
use veltor_i18n::{I18n, Lang};
use veltor_terminal::{PtySession, SessionConfig, SessionManager};
use veltor_ui::input::Action;
use veltor_ui::{CommandPalette, InputRouter, PaletteItem, Routed, Theme};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Build a translator from the `VELTOR_LANG` environment variable (default en).
fn i18n() -> I18n {
    let code = std::env::var("VELTOR_LANG").unwrap_or_default();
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
    println!("VELTOR {VERSION} — {}", i18n().t("app.tagline"));
    println!();
    println!("USAGE:");
    println!("    veltor [COMMAND]");
    println!();
    println!("COMMANDS:");
    println!("    tui            Launch the interactive terminal (default)");
    println!("    doctor         Diagnose the environment (PTY, Git, keyring, SSH, agents)");
    println!();
    println!("OPTIONS:");
    println!("    -h, --help     Print this help");
    println!("    -V, --version  Print the version");
    println!();
    println!("In the TUI, press Ctrl+G for commands: 'p' palette, 'e' file explorer,");
    println!("'g' git, 'c' new tab, 'n'/'b' next/prev tab, 'x' close tab,");
    println!("PgUp/PgDn scroll, 'q' quit. Every other key goes to the shell.");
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

/// Set up the terminal, run the event loop, and restore on exit.
fn run_tui() -> Result<ExitCode> {
    // Best-effort redacting file logging; failure must not block the TUI.
    let _log_guard = veltor_core::logging::default_log_dir()
        .and_then(veltor_core::logging::init_file_logging)
        .ok();
    tracing::info!("veltor {VERSION} starting TUI");

    veltor_ui::install_panic_hook();
    let mut terminal = ratatui::init();
    let result = App::new(&terminal).and_then(|app| app.run(&mut terminal));
    ratatui::restore();
    tracing::info!("veltor TUI stopped");
    result?;
    Ok(ExitCode::SUCCESS)
}

/// What, if anything, is overlaid on top of the panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overlay {
    None,
    Palette,
    Explorer,
    Git,
    Editor,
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
    /// Configured external Git tool (empty = auto-detect), from the TOML config.
    git_tool_pref: String,
    /// A pending request to suspend the TUI and run a process (name + command).
    pending_launch: Option<(String, Command)>,
    hint: String,
    /// Last known terminal body size (cols, rows), excluding tab/status bars.
    size: (u16, u16),
    /// Counter for labeling new tabs.
    next_tab: usize,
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

        let mut sessions = SessionManager::new();
        sessions.open(PtySession::spawn_with(SessionConfig {
            rows,
            cols,
            label: "shell".to_owned(),
            ..SessionConfig::default()
        })?);
        Ok(App {
            sessions,
            router: InputRouter::default(),
            palette: CommandPalette::new(palette_items()),
            theme: Theme::default(),
            overlay: Overlay::None,
            explorer: None,
            git: None,
            editor: None,
            git_tool_pref,
            pending_launch: None,
            hint: default_hint(),
            size: (cols, rows),
            next_tab: 2,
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

            terminal.draw(|frame| self.draw(frame))?;

            if event::poll(Duration::from_millis(16))? {
                match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => self.on_key(key)?,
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
                self.launch_external(terminal, &name, command)?;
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
    ) -> Result<()> {
        ratatui::restore();
        let status = command.status();
        *terminal = ratatui::init();
        let _ = terminal.clear();
        self.hint = match status {
            Ok(s) if s.success() => format!("{name} exited"),
            Ok(s) => format!("{name} exited ({s})"),
            Err(err) => format!("failed to launch {name}: {err}"),
        };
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
            Overlay::None => {}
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
                self.hint =
                    "p palette · e explorer · g git · c/n/b/x tabs · PgUp/PgDn scroll · q quit · Esc"
                        .to_owned();
            }
            Routed::ExitedCommand => self.hint = default_hint(),
            Routed::Fire(action) => self.apply_action(action)?,
        }
        Ok(())
    }

    fn on_palette_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.hint = default_hint();
            }
            KeyCode::Enter => {
                if let Some(item) = self.palette.selected_item() {
                    let id = item.id.clone();
                    self.overlay = Overlay::None;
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
                self.hint = "Type to filter · Enter to run · Esc to close".to_owned();
            }
            Action::Help => {
                self.hint = "Ctrl+G then: p palette · e explorer · g git · c/n/b/x tabs · PgUp/PgDn scroll · q quit"
                    .to_owned();
            }
            Action::Quit => self.should_quit = true,
            Action::NewSession => self.new_session()?,
            Action::NextSession => {
                self.sessions.focus_next();
                self.hint = default_hint();
            }
            Action::PrevSession => {
                self.sessions.focus_prev();
                self.hint = default_hint();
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
            Action::FocusExplorer => self.open_explorer(),
            Action::FocusGit => self.open_git(),
            Action::FocusTerminal => self.focus("Terminal"),
            Action::FocusAgents => self.focus("Agents"),
            Action::FocusMonitor => self.focus("Monitor"),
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
            "focus-monitor" => self.focus("Monitor"),
            "focus-agents" => self.focus("Agents"),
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
            ..SessionConfig::default()
        })?;
        self.sessions.open(session);
        self.hint = default_hint();
        Ok(())
    }

    fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.hint = format!("Theme: {}", theme.name());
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
                    "↑↓ move · Enter open/preview · e edit · o $EDITOR · ← parent · Esc close"
                        .to_owned();
            }
            Err(err) => self.hint = format!("Explorer unavailable: {err}"),
        }
    }

    fn on_explorer_key(&mut self, key: KeyEvent) {
        if self.explorer.is_none() {
            self.overlay = Overlay::None;
            return;
        }
        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.explorer = None;
                self.hint = default_hint();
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
            _ => {}
        }
    }

    /// The selected explorer entry, if it is a file (not a directory).
    fn explorer_selected_file(&self) -> Option<PathBuf> {
        let explorer = self.explorer.as_ref()?;
        let entry = explorer.entries.get(explorer.selected)?;
        (!entry.is_dir).then(|| entry.path.clone())
    }

    /// Open `path` in VELTOR's built-in editor.
    fn open_editor(&mut self, path: &Path) {
        match Editor::open(path) {
            Ok(editor) => {
                self.editor = Some(editor);
                self.explorer = None;
                self.overlay = Overlay::Editor;
                self.hint = default_hint();
            }
            Err(err) => self.hint = format!("Editor: {err}"),
        }
    }

    /// Open `path` in the external editor (`$VISUAL`/`$EDITOR`/default).
    fn open_external_editor(&mut self, path: &Path) {
        let editor = resolve_editor(None);
        let command = editor_command(&editor, path);
        self.hint = format!("Launching {editor}…");
        self.explorer = None;
        self.overlay = Overlay::None;
        self.pending_launch = Some((editor, command));
    }

    fn close_editor(&mut self) {
        self.editor = None;
        self.overlay = Overlay::None;
        self.hint = default_hint();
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
            let dirty = self.editor.as_ref().is_some_and(|e| e.buffer.is_dirty());
            let armed = self.editor.as_ref().is_some_and(|e| e.confirm_close);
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
                }
                KeyCode::Char('q') => self.close_editor(),
                KeyCode::Char('l') => {
                    if let Some(e) = self.editor.as_mut() {
                        e.reload();
                    }
                }
                KeyCode::Char('z') => {
                    if let Some(e) = self.editor.as_mut() {
                        e.buffer.undo();
                        e.after_edit();
                    }
                }
                KeyCode::Char('y') | KeyCode::Char('r') => {
                    if let Some(e) = self.editor.as_mut() {
                        e.buffer.redo();
                        e.after_edit();
                    }
                }
                KeyCode::Char('f') => {
                    if let Some(e) = self.editor.as_mut() {
                        e.start_search();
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
                self.hint = default_hint();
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
        if !veltor_ui::chrome::fits_minimum(area) {
            veltor_ui::render_too_small(frame, area, self.theme);
            return;
        }
        // The editor takes the whole screen rather than overlaying the terminal.
        if self.overlay == Overlay::Editor {
            self.draw_editor(frame, area);
            return;
        }
        let [tabs_area, term_area, status_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(area);

        let labels = self.sessions.labels();
        veltor_ui::render_tabs(
            frame,
            tabs_area,
            &labels,
            self.sessions.active_index(),
            self.theme,
        );

        if let Some(session) = self.sessions.active() {
            veltor_ui::render_screen(frame, term_area, session.screen());
        }

        let hint = self.status_hint();
        veltor_ui::render_status_bar(frame, status_area, self.router.mode(), self.theme, &hint);

        match self.overlay {
            Overlay::Palette => {
                let rect = veltor_ui::centered_rect(area, 52, 12);
                veltor_ui::render_palette(frame, rect, &self.palette, self.theme);
            }
            Overlay::Explorer => self.draw_explorer(frame, area),
            Overlay::Git => self.draw_git(frame, area),
            // Drawn full-screen above (early return); unreachable here.
            Overlay::Editor => {}
            Overlay::None => {}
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
        let [body, status] =
            Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(area);

        let lines = editor.buffer.lines();
        let total = lines.len();
        let num_width = total.to_string().len().max(3);
        let height = body.height as usize;
        let cursor = editor.buffer.cursor();
        let top = view_top(cursor.row, height, total);

        let mut rendered: Vec<Line> = Vec::with_capacity(height);
        for (i, line) in lines.iter().enumerate().skip(top).take(height) {
            let gutter = format!("{:>num_width$} ", i + 1);
            rendered.push(Line::from(vec![
                Span::styled(gutter, styles.palette_border),
                Span::raw(line.clone()),
            ]));
        }
        frame.render_widget(Paragraph::new(rendered).style(styles.palette_item), body);

        // Place the terminal cursor if it is within the visible window.
        if cursor.row >= top && cursor.row < top + height {
            let cy = body.y + (cursor.row - top) as u16;
            let gutter = num_width as u16 + 1;
            let max_x = body.x + body.width.saturating_sub(1);
            let cx = (body.x + gutter + cursor.col as u16).min(max_x);
            frame.set_cursor_position(Position::new(cx, cy));
        }

        let name = editor
            .doc
            .path()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled".to_owned());
        let dirty = if editor.buffer.is_dirty() { "*" } else { "" };
        let warn = if editor.external_changed {
            "  ⚠ changed on disk (Ctrl+L reload)"
        } else {
            ""
        };
        let message = if editor.message.is_empty() {
            "Ctrl+S save · Ctrl+F find · Ctrl+Z/Y undo/redo · Esc close".to_owned()
        } else {
            editor.message.clone()
        };
        let status_line = format!(
            " {name}{dirty}  Ln {}, Col {}{warn}   {message}",
            cursor.row + 1,
            cursor.col + 1
        );
        frame.render_widget(Paragraph::new(status_line).style(styles.status_bar), status);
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

        frame.render_widget(Clear, rect);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(styles.palette_border)
            .title(format!(" Explorer  {} ", explorer.status));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);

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

        frame.render_widget(Clear, rect);
        let title = if panel.status_msg.is_empty() {
            format!(" Git  on {} ", panel.branch)
        } else {
            format!(" Git  on {}  ·  {} ", panel.branch, panel.status_msg)
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(styles.palette_border)
            .title(title);
        let inner = block.inner(rect);
        frame.render_widget(block, rect);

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

/// The built-in editor state: a file-backed [`Document`], the in-memory
/// [`EditBuffer`], and a `notify` watcher for external changes.
struct Editor {
    doc: Document,
    buffer: EditBuffer,
    watcher: Option<FileWatcher>,
    message: String,
    searching: bool,
    query: String,
    external_changed: bool,
    /// Armed by a first Esc when there are unsaved changes; a second Esc closes.
    confirm_close: bool,
}

impl Editor {
    fn open(path: &Path) -> Result<Editor> {
        let (doc, text) = Document::open(path)?;
        // Watching is best-effort; editing still works if it cannot be set up.
        let watcher = FileWatcher::new(path).ok();
        Ok(Editor {
            doc,
            buffer: EditBuffer::from_str(&text),
            watcher,
            message: String::new(),
            searching: false,
            query: String::new(),
            external_changed: false,
            confirm_close: false,
        })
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
                self.buffer = EditBuffer::from_str(&text);
                self.external_changed = false;
                self.message = "Reloaded from disk".to_owned();
            }
            Err(err) => self.message = format!("Reload failed: {err}"),
        }
    }

    fn after_edit(&mut self) {
        self.confirm_close = false;
    }

    fn arm_close(&mut self) {
        self.confirm_close = true;
        self.message = "Unsaved changes — Esc again to discard, Ctrl+S to save".to_owned();
    }

    fn start_search(&mut self) {
        self.searching = true;
        self.query.clear();
        self.message = "Search: ".to_owned();
    }

    fn cancel_search(&mut self) {
        self.searching = false;
        self.message.clear();
    }

    fn search_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Enter => {
                let query = self.query.clone();
                let found = self.buffer.search_next(&query);
                self.searching = false;
                self.message = if found {
                    format!("Found: {query}")
                } else {
                    format!("Not found: {query}")
                };
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.message = format!("Search: {}", self.query);
            }
            KeyCode::Char(c) => {
                self.query.push(c);
                self.message = format!("Search: {}", self.query);
            }
            _ => {}
        }
    }

    fn edit_key(&mut self, code: KeyCode) {
        self.after_edit();
        match code {
            KeyCode::Enter => self.buffer.insert_newline(),
            KeyCode::Char(c) => self.buffer.insert_char(c),
            KeyCode::Tab => {
                for _ in 0..4 {
                    self.buffer.insert_char(' ');
                }
            }
            KeyCode::Backspace => self.buffer.backspace(),
            KeyCode::Delete => self.buffer.delete_forward(),
            KeyCode::Left => self.buffer.move_left(),
            KeyCode::Right => self.buffer.move_right(),
            KeyCode::Up => self.buffer.move_up(),
            KeyCode::Down => self.buffer.move_down(),
            KeyCode::Home => self.buffer.move_home(),
            KeyCode::End => self.buffer.move_end(),
            KeyCode::PageUp => {
                for _ in 0..10 {
                    self.buffer.move_up();
                }
            }
            KeyCode::PageDown => {
                for _ in 0..10 {
                    self.buffer.move_down();
                }
            }
            _ => {}
        }
    }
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

fn default_hint() -> String {
    "Ctrl+G for commands".to_owned()
}

/// The commands offered by the palette. Each `id` is handled in
/// [`App::run_command`].
fn palette_items() -> Vec<PaletteItem> {
    vec![
        PaletteItem::with_keywords("quit", "Quit VELTOR", "exit close"),
        PaletteItem::with_keywords("new-session", "New terminal session", "tab open shell"),
        PaletteItem::with_keywords("next-session", "Next session", "tab"),
        PaletteItem::with_keywords("prev-session", "Previous session", "tab"),
        PaletteItem::with_keywords("close-session", "Close session", "tab"),
        PaletteItem::with_keywords("theme-cycle", "Cycle theme", "color appearance"),
        PaletteItem::with_keywords("theme-default", "Theme: Default", "color"),
        PaletteItem::with_keywords("theme-no-color", "Theme: No color", "accessibility nocolor"),
        PaletteItem::with_keywords(
            "theme-high-contrast",
            "Theme: High contrast",
            "accessibility a11y vision",
        ),
        PaletteItem::new("focus-explorer", "Focus Explorer"),
        PaletteItem::new("focus-git", "Focus Git"),
        PaletteItem::with_keywords(
            "git-external",
            "Open external Git tool",
            "lazygit gitui merge rebase",
        ),
        PaletteItem::new("focus-terminal", "Focus Terminal"),
        PaletteItem::new("focus-monitor", "Focus Monitor"),
        PaletteItem::new("focus-agents", "Focus Agents"),
        PaletteItem::new("help", "Help"),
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
