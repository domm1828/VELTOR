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
    /// Extra environment variables to set for the child (e.g. an opt-in prompt
    /// marker). Applied on top of the inherited environment.
    pub env: Vec<(String, String)>,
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
            env: Vec::new(),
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
    /// Carry buffer for scanning terminal queries (DSR/DA) that need a reply;
    /// holds an incomplete trailing control sequence between reads.
    qscan: Vec<u8>,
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
        for (key, value) in &config.env {
            cmd.env(key, value);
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
            qscan: Vec::new(),
        })
    }

    /// Drain any pending PTY output into the emulator. Returns `true` if new
    /// bytes were processed (i.e. the screen may have changed).
    pub fn pump(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.rx.try_recv() {
                Ok(bytes) => {
                    self.qscan.extend_from_slice(&bytes);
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
        if changed {
            self.answer_terminal_queries();
        }
        if let Ok(Some(_status)) = self.child.try_wait() {
            self.alive = false;
        }
        changed
    }

    /// Reply to terminal queries the program emitted this round. Windows ConPTY
    /// in particular sends a cursor-position report request (`CSI 6 n`) and
    /// *blocks until it is answered* before drawing the shell prompt — without
    /// this reply the terminal pane stays blank. We answer with the emulator's
    /// current cursor position, and also handle a status report (`CSI 5 n`) and
    /// primary Device Attributes (`CSI c`).
    fn answer_terminal_queries(&mut self) {
        let q = scan_terminal_queries(&mut self.qscan);
        let mut reply = Vec::new();
        if q.cursor_position {
            let (row, col) = self.emulator.screen().cursor_position();
            reply.extend_from_slice(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
        }
        if q.status {
            reply.extend_from_slice(b"\x1b[0n");
        }
        if q.device_attributes {
            // Identify as a VT102.
            reply.extend_from_slice(b"\x1b[?6c");
        }
        if !reply.is_empty() {
            let _ = self.send_input(&reply);
        }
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

/// Terminal queries found in program output that the host must answer.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TermQueries {
    /// `CSI 6 n` — report the cursor position (`CSI row ; col R`).
    cursor_position: bool,
    /// `CSI 5 n` — report device status (`CSI 0 n` = OK).
    status: bool,
    /// `CSI c` / `CSI 0 c` — report primary Device Attributes.
    device_attributes: bool,
}

/// Scan terminal output in `buf` for host queries that need a reply, consuming
/// the bytes it inspects and keeping any incomplete trailing control sequence
/// for the next call. The buffer is scan-only (the VT parser is fed the original
/// bytes separately); it is capped so a never-terminated sequence cannot grow it
/// without bound.
fn scan_terminal_queries(buf: &mut Vec<u8>) -> TermQueries {
    const ESC: u8 = 0x1b;
    let mut q = TermQueries::default();
    let n = buf.len();
    let mut i = 0usize;
    let mut consumed = 0usize;
    while i < n {
        if buf[i] != ESC {
            i += 1;
            consumed = i;
            continue;
        }
        // A CSI is `ESC [ <params> <final>` with final in 0x40..=0x7e.
        if i + 1 >= n {
            break; // incomplete: keep the trailing ESC
        }
        if buf[i + 1] != b'[' {
            i += 1; // a non-CSI escape; irrelevant to queries
            consumed = i;
            continue;
        }
        let mut j = i + 2;
        while j < n && !(0x40..=0x7e).contains(&buf[j]) {
            j += 1;
        }
        if j >= n {
            break; // incomplete CSI: keep from the ESC
        }
        let params = &buf[i + 2..j];
        match buf[j] {
            b'n' if params == b"6" => q.cursor_position = true,
            b'n' if params == b"5" => q.status = true,
            b'c' if params.is_empty() || params == b"0" => q.device_attributes = true,
            _ => {}
        }
        i = j + 1;
        consumed = i;
    }
    buf.drain(..consumed);
    // Bound the carry: a lone ESC/partial CSI that never completes is dropped.
    if buf.len() > 64 {
        buf.clear();
    }
    q
}

/// A selectable shell profile for a new tab: a display name and the program to
/// launch for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellProfile {
    pub name: String,
    pub program: String,
}

impl ShellProfile {
    fn new(name: impl Into<String>, program: impl Into<String>) -> ShellProfile {
        ShellProfile {
            name: name.into(),
            program: program.into(),
        }
    }
}

/// Whether `program` is launchable: an absolute/relative path that exists, or a
/// bare name found on `PATH` (honouring `PATHEXT` on Windows).
pub fn program_on_path(program: &str) -> bool {
    let p = std::path::Path::new(program);
    if p.is_absolute() || program.contains('/') || program.contains('\\') {
        return p.is_file();
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_string())
            .split(';')
            .map(|s| s.to_string())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&paths) {
        if dir.join(program).is_file() {
            return true;
        }
        if cfg!(windows) {
            for ext in &exts {
                if dir.join(format!("{program}{ext}")).is_file() {
                    return true;
                }
            }
        }
    }
    false
}

/// Detect the available shell profiles for new tabs. Pure core: PATH-based
/// detection goes through `on_path` so it can be unit-tested. The real
/// [`detect_profiles`] adds filesystem probes (e.g. Git Bash) on top.
pub fn detect_profiles_with(on_path: impl Fn(&str) -> bool) -> Vec<ShellProfile> {
    let mut v = Vec::new();
    if cfg!(windows) {
        if on_path("pwsh.exe") {
            v.push(ShellProfile::new("PowerShell", "pwsh.exe"));
        }
        v.push(ShellProfile::new("Windows PowerShell", "powershell.exe"));
        v.push(ShellProfile::new(
            "Command Prompt",
            std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string()),
        ));
        if on_path("wsl.exe") {
            v.push(ShellProfile::new("WSL", "wsl.exe"));
        }
    } else {
        let login = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        v.push(ShellProfile::new("Default shell", login));
        for (name, prog) in [("bash", "bash"), ("zsh", "zsh"), ("fish", "fish")] {
            if on_path(prog) {
                v.push(ShellProfile::new(name, prog));
            }
        }
    }
    dedup_profiles(v)
}

/// Detect the available shell profiles for new tabs, including filesystem
/// probes that cannot be unit-tested (not exercised in CI).
pub fn detect_profiles() -> Vec<ShellProfile> {
    let mut v = detect_profiles_with(program_on_path);
    if cfg!(windows) {
        for cand in [
            "C:\\Program Files\\Git\\bin\\bash.exe",
            "C:\\Program Files (x86)\\Git\\bin\\bash.exe",
        ] {
            if std::path::Path::new(cand).is_file() {
                v.push(ShellProfile::new("Git Bash", cand));
                break;
            }
        }
    }
    dedup_profiles(v)
}

/// Drop profiles that launch the same program, keeping the first.
fn dedup_profiles(profiles: Vec<ShellProfile>) -> Vec<ShellProfile> {
    let mut seen = std::collections::HashSet::new();
    profiles
        .into_iter()
        .filter(|p| seen.insert(p.program.to_ascii_lowercase()))
        .collect()
}

/// A themed shell-prompt generator VELTOR can offer to enable (opt-in). VELTOR
/// never installs it nor edits the user's shell config; it only marks the
/// sessions it launches (see the user guide for the one-line opt-in snippet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptTool {
    /// Display name, e.g. `starship`.
    pub name: String,
    /// The program checked on `PATH`.
    pub program: String,
}

/// Detect themed prompt tools available on `PATH`, through `on_path` (pure core,
/// unit-tested).
pub fn detect_prompt_tools_with(on_path: impl Fn(&str) -> bool) -> Vec<PromptTool> {
    let mut v = Vec::new();
    for (name, program) in [("starship", "starship"), ("oh-my-posh", "oh-my-posh")] {
        if on_path(program) {
            v.push(PromptTool {
                name: name.to_owned(),
                program: program.to_owned(),
            });
        }
    }
    v
}

/// Detect themed prompt tools installed on this machine.
pub fn detect_prompt_tools() -> Vec<PromptTool> {
    detect_prompt_tools_with(program_on_path)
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
    fn profiles_are_detected_and_deduped() {
        // Nothing extra on PATH: still yields at least the always-present
        // shells for the platform, with no duplicate programs.
        let none = detect_profiles_with(|_| false);
        assert!(!none.is_empty());
        let mut programs: Vec<String> = none.iter().map(|p| p.program.to_lowercase()).collect();
        let before = programs.len();
        programs.sort();
        programs.dedup();
        assert_eq!(programs.len(), before, "profiles must not repeat a program");

        // With extra shells on PATH, they appear.
        let all = detect_profiles_with(|_| true);
        assert!(all.len() >= none.len());
    }

    #[test]
    fn prompt_tools_detected_only_when_on_path() {
        assert!(detect_prompt_tools_with(|_| false).is_empty());
        let all = detect_prompt_tools_with(|_| true);
        assert!(all.iter().any(|t| t.program == "starship"));
        assert!(all.iter().any(|t| t.program == "oh-my-posh"));
        // Only one tool present.
        let one = detect_prompt_tools_with(|p| p == "starship");
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].program, "starship");
    }

    #[test]
    fn scans_cursor_position_and_device_queries() {
        let mut buf = b"text\x1b[6nmore".to_vec();
        let q = scan_terminal_queries(&mut buf);
        assert!(q.cursor_position);
        assert!(!q.status && !q.device_attributes);

        let mut buf = b"\x1b[5n".to_vec();
        assert!(scan_terminal_queries(&mut buf).status);

        for seq in [&b"\x1b[c"[..], &b"\x1b[0c"[..]] {
            let mut buf = seq.to_vec();
            assert!(scan_terminal_queries(&mut buf).device_attributes, "{seq:?}");
        }

        // A plain SGR color sequence is not a query.
        let mut buf = b"\x1b[31mred\x1b[0m".to_vec();
        let q = scan_terminal_queries(&mut buf);
        assert_eq!(q, TermQueries::default());
    }

    #[test]
    fn query_split_across_reads_is_detected_once_complete() {
        // `CSI 6 n` arrives in two halves.
        let mut buf = b"abc\x1b[".to_vec();
        let q1 = scan_terminal_queries(&mut buf);
        assert!(!q1.cursor_position, "must wait for the final byte");
        buf.extend_from_slice(b"6n");
        let q2 = scan_terminal_queries(&mut buf);
        assert!(q2.cursor_position);
        assert!(buf.is_empty());
    }

    #[test]
    #[ignore = "spawns a real shell; run locally with --ignored --nocapture"]
    fn real_shell_output_renders() {
        // Regression guard for the blank-pane bug: Windows ConPTY blocks on a
        // cursor-position report (`CSI 6 n`) until answered. With pump() replying,
        // the shell draws its prompt and command output. Not run in CI (needs a
        // real shell/PTY); kept for local verification across platforms.
        let mut s = PtySession::spawn_default_shell(24, 80).expect("spawn shell");
        s.send_input(b"echo VELTOR_OK\r\n").expect("write");
        let start = std::time::Instant::now();
        let mut contents = String::new();
        while start.elapsed() < std::time::Duration::from_secs(5) {
            s.pump();
            contents = s.screen().contents();
            if contents.contains("VELTOR_OK") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            contents.contains("VELTOR_OK"),
            "shell output never rendered; screen was: {contents:?}"
        );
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
