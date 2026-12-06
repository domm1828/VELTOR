//! VELTOR command-line entry point.
//!
//! Phase 0 spike (issues #1, #2): wires the workspace together and launches a
//! minimal interactive TUI that runs the local shell in a PTY, rendered with
//! Ratatui. Also exposes `--version`, `--help` and a placeholder `doctor`.

use std::env;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::Paragraph;
use ratatui::{DefaultTerminal, Frame};
use veltor_terminal::PtySession;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TAGLINE: &str = "Your terminal. Your workspace. Your agents.";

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
    println!("VELTOR {VERSION} — {TAGLINE}");
    println!();
    println!("USAGE:");
    println!("    veltor [COMMAND]");
    println!();
    println!("COMMANDS:");
    println!("    tui            Launch the interactive terminal (default)");
    println!("    doctor         Diagnose the environment (placeholder, see issue #4)");
    println!();
    println!("OPTIONS:");
    println!("    -h, --help     Print this help");
    println!("    -V, --version  Print the version");
    println!();
    println!("In the TUI, press Ctrl+Q to quit. Every other key goes to the shell.");
}

fn doctor() -> ExitCode {
    println!("veltor doctor — environment diagnostics");
    println!();
    println!("  [pending] PTY / ConPTY");
    println!("  [pending] Git");
    println!("  [pending] SSH agent");
    println!("  [pending] keyring");
    println!("  [pending] CLI agents (Claude Code, Codex, Gemini)");
    println!("  [pending] terminal support");
    println!();
    println!("Not implemented yet — tracked by issue #4 (Phase 1).");
    ExitCode::SUCCESS
}

/// Set up the terminal, run the event loop, and restore on exit.
fn run_tui() -> Result<ExitCode> {
    veltor_ui::install_panic_hook();
    let mut terminal = ratatui::init();
    let result = tui_loop(&mut terminal);
    ratatui::restore();
    result?;
    Ok(ExitCode::SUCCESS)
}

fn tui_loop(terminal: &mut DefaultTerminal) -> Result<()> {
    let size = terminal.size()?;
    let cols = size.width.max(1);
    // Reserve the bottom line for the status bar.
    let rows = size.height.saturating_sub(1).max(1);
    let mut session = PtySession::spawn_default_shell(rows, cols)?;

    loop {
        session.pump();
        terminal.draw(|frame| draw(frame, &session))?;

        if event::poll(Duration::from_millis(16))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    if is_quit(&key) {
                        break;
                    }
                    if let Some(bytes) = encode_key(&key) {
                        session.send_input(&bytes)?;
                    }
                }
                Event::Resize(width, height) => {
                    let rows = height.saturating_sub(1).max(1);
                    session.resize(rows, width.max(1))?;
                }
                _ => {}
            }
        }

        if !session.is_alive() {
            break;
        }
    }
    Ok(())
}

fn draw(frame: &mut Frame, session: &PtySession) {
    let [term_area, status_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(frame.area());

    veltor_ui::render_screen(frame, term_area, session.screen());

    let status = Paragraph::new(" VELTOR spike · Ctrl+Q to quit · local shell ").style(
        Style::default()
            .fg(Color::Black)
            .bg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );
    frame.render_widget(status, status_area);
}

/// Ctrl+Q quits the spike; everything else is forwarded to the shell.
fn is_quit(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('q') | KeyCode::Char('Q'))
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
