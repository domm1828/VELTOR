//! Local PTY sessions, VT parsing, scrollback and output sanitization.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 0 spike (issue #2): a minimal but real local terminal session built on
//! `portable-pty` (ConPTY on Windows, Unix PTY elsewhere) and a `vt100` parser.
//!
//! Phase 1 (issue #6): the local terminal engine. Output is treated as
//! untrusted and run through [`sanitize::OutputSanitizer`] before the parser
//! (rejecting OSC 52 clipboard reads, gating writes, capping sequence size);
//! the screen model and bounded scrollback live in [`emulator::TerminalEmulator`];
//! and [`SessionManager`] holds several sessions as tabs. The shell is detected,
//! not assumed (plan §4.2, §8, §9).

use std::io::{Read, Write};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread;

use anyhow::{Context, Result};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};

pub mod emulator;
pub mod sanitize;

pub use emulator::TerminalEmulator;
pub use sanitize::{OscPolicy, OutputSanitizer};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-terminal";

/// Default lines of scrollback kept per session. Bounded on purpose so output
/// cannot grow memory without bound (plan §8, §4.2).
pub const DEFAULT_SCROLLBACK: usize = 10_000;

/// How to start a terminal session.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Initial rows.
    pub rows: u16,
    /// Initial columns.
    pub cols: u16,
    /// Lines of scrollback to keep.
    pub scrollback: usize,
    /// Program to run; `None` detects the user's shell (see [`detect_shell`]).
    pub program: Option<String>,
    /// Working directory to start in; `None` inherits the current one.
    pub cwd: Option<String>,
    /// Output sanitization policy (clipboard write gating).
    pub osc_policy: OscPolicy,
    /// A short label for the tab/UI.
    pub label: String,
}

impl Default for SessionConfig {
    fn default() -> Self {
        SessionConfig {
            rows: 24,
            cols: 80,
            scrollback: DEFAULT_SCROLLBACK,
            program: None,
            cwd: None,
            osc_policy: OscPolicy::default(),
            label: "shell".to_owned(),
        }
    }
}

/// A live local terminal session: a child process attached to a PTY, whose
/// output is sanitized and parsed into a terminal screen model.
pub struct PtySession {
    emulator: TerminalEmulator,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    rx: Receiver<Vec<u8>>,
    alive: bool,
    label: String,
}

impl PtySession {
    /// Spawn the user's detected shell in a new PTY of the given size, with
    /// default scrollback and sanitization policy.
    pub fn spawn_default_shell(rows: u16, cols: u16) -> Result<Self> {
        Self::spawn_with(SessionConfig {
            rows,
            cols,
            ..SessionConfig::default()
        })
    }

    /// Spawn `program` in a new PTY of the given size (default scrollback and
    /// policy).
    pub fn spawn(program: String, rows: u16, cols: u16) -> Result<Self> {
        Self::spawn_with(SessionConfig {
            rows,
            cols,
            program: Some(program),
            ..SessionConfig::default()
        })
    }

    /// Spawn a session described by `config`.
    pub fn spawn_with(config: SessionConfig) -> Result<Self> {
        let rows = config.rows.max(1);
        let cols = config.cols.max(1);
        let program = config.program.clone().unwrap_or_else(detect_shell);

        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("opening a pseudoterminal")?;

        let mut cmd = CommandBuilder::new(&program);
        if let Some(cwd) = &config.cwd {
            cmd.cwd(cwd);
        }
        let child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("spawning shell '{program}'"))?;

        // Drop the slave so the reader sees EOF once the child exits.
        drop(pair.slave);

        let writer = pair.master.take_writer().context("taking PTY writer")?;
        let mut reader = pair
            .master
            .try_clone_reader()
            .context("cloning PTY reader")?;

        let (tx, rx) = channel::<Vec<u8>>();
        thread::Builder::new()
            .name("veltor-pty-reader".into())
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if tx.send(buf[..n].to_vec()).is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            })
            .context("starting PTY reader thread")?;

        Ok(Self {
            emulator: TerminalEmulator::new(rows, cols, config.scrollback, config.osc_policy),
            master: pair.master,
            writer,
            child,
            rx,
            alive: true,
            label: config.label,
        })
    }

    /// Drain any pending PTY output into the emulator. Returns `true` if new
    /// bytes were processed (i.e. the screen may have changed).
    pub fn pump(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.rx.try_recv() {
                Ok(bytes) => {
                    self.emulator.feed(&bytes);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.alive = false;
                    break;
                }
            }
        }
        if let Ok(Some(_status)) = self.child.try_wait() {
            self.alive = false;
        }
        changed
    }

    /// The current screen model, for rendering.
    pub fn screen(&self) -> &vt100::Screen {
        self.emulator.screen()
    }

    /// The tab/UI label of this session.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Forward raw input bytes (already encoded as terminal input) to the shell.
    /// Any pending scrollback view jumps back to live first.
    pub fn send_input(&mut self, bytes: &[u8]) -> Result<()> {
        self.emulator.scroll_to_live();
        self.writer.write_all(bytes).context("writing to PTY")?;
        self.writer.flush().context("flushing PTY")?;
        Ok(())
    }

    /// Resize both the PTY and the emulator to `rows` × `cols`.
    pub fn resize(&mut self, rows: u16, cols: u16) -> Result<()> {
        let rows = rows.max(1);
        let cols = cols.max(1);
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("resizing PTY")?;
        self.emulator.resize(rows, cols);
        Ok(())
    }

    /// Scroll the view towards older output.
    pub fn scroll_up(&mut self, lines: usize) {
        self.emulator.scroll_up(lines);
    }

    /// Scroll the view towards newer output.
    pub fn scroll_down(&mut self, lines: usize) {
        self.emulator.scroll_down(lines);
    }

    /// Jump back to the live (bottom) view.
    pub fn scroll_to_live(&mut self) {
        self.emulator.scroll_to_live();
    }

    /// How far back the view is currently scrolled (0 = live).
    pub fn scroll_offset(&self) -> usize {
        self.emulator.scroll_offset()
    }

    /// Whether the child process is still running.
    pub fn is_alive(&self) -> bool {
        self.alive
    }
}

/// Several terminal sessions presented as tabs, with one active at a time.
#[derive(Default)]
pub struct SessionManager {
    sessions: Vec<PtySession>,
    active: usize,
}

impl SessionManager {
    /// An empty manager.
    pub fn new() -> Self {
        SessionManager::default()
    }

    /// Add `session` and make it active. Returns its index.
    pub fn open(&mut self, session: PtySession) -> usize {
        self.sessions.push(session);
        self.active = self.sessions.len() - 1;
        self.active
    }

    /// Number of open sessions.
    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    /// Whether there are no sessions.
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// The active session index (meaningless when empty).
    pub fn active_index(&self) -> usize {
        self.active
    }

    /// The active session, if any.
    pub fn active(&self) -> Option<&PtySession> {
        self.sessions.get(self.active)
    }

    /// The active session, mutably, if any.
    pub fn active_mut(&mut self) -> Option<&mut PtySession> {
        self.sessions.get_mut(self.active)
    }

    /// Focus the session at `index`, if it exists.
    pub fn focus(&mut self, index: usize) {
        if index < self.sessions.len() {
            self.active = index;
        }
    }

    /// Focus the next tab, wrapping around.
    pub fn focus_next(&mut self) {
        if !self.sessions.is_empty() {
            self.active = (self.active + 1) % self.sessions.len();
        }
    }

    /// Focus the previous tab, wrapping around.
    pub fn focus_prev(&mut self) {
        if !self.sessions.is_empty() {
            self.active = (self.active + self.sessions.len() - 1) % self.sessions.len();
        }
    }

    /// Close the active session. Returns `true` if any sessions remain.
    pub fn close_active(&mut self) -> bool {
        if self.sessions.is_empty() {
            return false;
        }
        self.sessions.remove(self.active);
        if self.active >= self.sessions.len() {
            self.active = self.sessions.len().saturating_sub(1);
        }
        !self.sessions.is_empty()
    }

    /// Resize every session (they all render into the same area).
    pub fn resize_all(&mut self, rows: u16, cols: u16) -> Result<()> {
        for session in &mut self.sessions {
            session.resize(rows, cols)?;
        }
        Ok(())
    }

    /// Pump every session so background tabs keep updating. Returns `true` if
    /// any session processed new output.
    pub fn pump_all(&mut self) -> bool {
        let mut changed = false;
        for session in &mut self.sessions {
            changed |= session.pump();
        }
        changed
    }

    /// The tab labels, in order.
    pub fn labels(&self) -> Vec<&str> {
        self.sessions.iter().map(PtySession::label).collect()
    }
}

/// Pick the user's shell from the environment without assuming one (plan §6).
/// On Windows this honors `COMSPEC`; elsewhere `SHELL`, each with a safe
/// fallback.
pub fn detect_shell() -> String {
    if cfg!(windows) {
        std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string())
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
    }
}

/// Probe that a pseudo-terminal can be allocated on this platform (ConPTY on
/// Windows, a Unix PTY elsewhere), for `veltor doctor`. Opens and immediately
/// closes a PTY pair; no shell is spawned.
pub fn probe_pty() -> Result<(), String> {
    native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map(|_pair| ())
        .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pty_can_be_allocated() {
        probe_pty().expect("a PTY should be allocatable on CI runners");
    }

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-terminal");
    }

    #[test]
    fn detect_shell_is_non_empty() {
        assert!(!detect_shell().is_empty());
    }

    #[test]
    fn spawn_sets_up_the_pipeline() {
        let session = PtySession::spawn_default_shell(24, 80).expect("spawn shell");
        let (rows, cols) = session.screen().size();
        assert_eq!((rows.get(), cols.get()), (24, 80));
        assert!(session.is_alive());
        assert_eq!(session.scroll_offset(), 0);
    }

    #[test]
    fn session_manager_tabs_open_switch_and_close() {
        let mut mgr = SessionManager::new();
        assert!(mgr.is_empty());

        mgr.open(
            PtySession::spawn_with(SessionConfig {
                label: "one".into(),
                ..SessionConfig::default()
            })
            .unwrap(),
        );
        mgr.open(
            PtySession::spawn_with(SessionConfig {
                label: "two".into(),
                ..SessionConfig::default()
            })
            .unwrap(),
        );
        assert_eq!(mgr.len(), 2);
        assert_eq!(mgr.active_index(), 1); // last opened is active
        assert_eq!(mgr.labels(), vec!["one", "two"]);

        mgr.focus_next(); // wraps to 0
        assert_eq!(mgr.active_index(), 0);
        mgr.focus_prev(); // wraps to 1
        assert_eq!(mgr.active_index(), 1);

        assert!(mgr.close_active()); // one remains
        assert_eq!(mgr.len(), 1);
        assert_eq!(mgr.active_index(), 0);
        assert!(!mgr.close_active()); // none remain
        assert!(mgr.is_empty());
    }
}
