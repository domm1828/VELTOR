//! Local PTY sessions, VT parsing, scrollback and output sanitization.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 0 spike (issue #2): a minimal but real local terminal session built on
//! `portable-pty` (ConPTY on Windows, Unix PTY elsewhere) and a `vt100` parser.
//! A background thread drains the PTY output into a channel; [`PtySession::pump`]
//! feeds it to the parser so the UI can render the current [`vt100::Screen`].

use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread;

use anyhow::{Context, Result};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-terminal";

/// Lines of scrollback kept by the parser. Bounded on purpose (plan §8, §4.2).
const SCROLLBACK: usize = 10_000;

/// A live local terminal session: a child process attached to a PTY, whose
/// output is parsed into a terminal screen model.
pub struct PtySession {
    parser: vt100::Parser,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    rx: Receiver<Vec<u8>>,
    alive: bool,
}

impl PtySession {
    /// Spawn the user's default shell in a new PTY of the given size.
    pub fn spawn_default_shell(rows: u16, cols: u16) -> Result<Self> {
        Self::spawn(default_shell(), rows, cols)
    }

    /// Spawn `program` in a new PTY of the given size.
    pub fn spawn(program: String, rows: u16, cols: u16) -> Result<Self> {
        let rows = rows.max(1);
        let cols = cols.max(1);

        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("opening a pseudoterminal")?;

        let cmd = CommandBuilder::new(&program);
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
            parser: vt100::Parser::new(nonzero(rows), nonzero(cols), SCROLLBACK),
            master: pair.master,
            writer,
            child,
            rx,
            alive: true,
        })
    }

    /// Drain any pending PTY output into the parser. Returns `true` if new bytes
    /// were processed (i.e. the screen may have changed).
    pub fn pump(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.rx.try_recv() {
                Ok(bytes) => {
                    self.parser.process(&bytes);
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
        self.parser.screen()
    }

    /// Forward raw input bytes (already encoded as terminal input) to the shell.
    pub fn send_input(&mut self, bytes: &[u8]) -> Result<()> {
        self.writer.write_all(bytes).context("writing to PTY")?;
        self.writer.flush().context("flushing PTY")?;
        Ok(())
    }

    /// Resize both the PTY and the parser to `rows` x `cols`.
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
        self.parser.set_size(nonzero(rows), nonzero(cols));
        Ok(())
    }

    /// Whether the child process is still running.
    pub fn is_alive(&self) -> bool {
        self.alive
    }
}

/// Build a `NonZeroU16`, clamping zero to one (the caller already clamps).
fn nonzero(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v).unwrap_or(NonZeroU16::MIN)
}

/// Pick the user's default shell without assuming one exists (plan §6).
fn default_shell() -> String {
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
    fn default_shell_is_non_empty() {
        assert!(!default_shell().is_empty());
    }

    #[test]
    fn spawn_and_read_echo() {
        // Spawn the default shell and verify the session starts and the parser
        // has the requested dimensions. We don't assert on shell output (it
        // differs per platform), only that the pipeline is wired.
        let session = PtySession::spawn_default_shell(24, 80).expect("spawn shell");
        let (rows, cols) = session.screen().size();
        assert_eq!((rows.get(), cols.get()), (24, 80));
        assert!(session.is_alive());
    }
}
