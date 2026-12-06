//! VELTOR command-line entry point.
//!
//! Phase 0 spike (issues #1, #2): wires the workspace together and launches a
//! minimal interactive TUI that runs the local shell in a PTY, rendered with
//! Ratatui. Also exposes `--version`, `--help` and `doctor`.
//!
//! Phase 1 (issue #4): `doctor` now runs real checks by assembling probes from
//! each crate (this binary is the composition root, so it may depend on them),
//! and the TUI initialises redacting file logging.

use std::env;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::{DefaultTerminal, Frame};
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
    println!("In the TUI, press Ctrl+G for commands: 'p' palette, 'c' new tab,");
    println!("'n'/'b' next/prev tab, 'x' close tab, PgUp/PgDn scroll, 'q' quit.");
    println!("Every other key goes to the shell.");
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

            if self.should_quit {
                break;
            }
        }
        Ok(())
    }

    /// Route a key press: to the palette if it is open, otherwise through the
    /// input state machine (terminal vs command mode).
    fn on_key(&mut self, key: KeyEvent) -> Result<()> {
        if self.overlay == Overlay::Palette {
            self.on_palette_key(key);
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
                self.hint = "p palette · c/n/b/x tabs · PgUp/PgDn scroll · q quit · Esc".to_owned();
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
                self.hint =
                    "Ctrl+G then: p palette · c/n/b/x tabs · PgUp/PgDn scroll · q quit".to_owned();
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
            Action::FocusExplorer => self.focus("Explorer"),
            Action::FocusGit => self.focus("Git"),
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
            "focus-explorer" => self.focus("Explorer"),
            "focus-git" => self.focus("Git"),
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

    fn draw(&self, frame: &mut Frame) {
        let area = frame.area();
        if !veltor_ui::chrome::fits_minimum(area) {
            veltor_ui::render_too_small(frame, area, self.theme);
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

        if self.overlay == Overlay::Palette {
            let rect = veltor_ui::centered_rect(area, 52, 12);
            veltor_ui::render_palette(frame, rect, &self.palette, self.theme);
        }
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
