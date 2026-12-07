//! The local system clipboard (plan §"Portapapeles local").
//!
//! User copy/paste is abstracted behind [`Clipboard`] so the app depends on a
//! trait, not on `arboard` directly. [`SystemClipboard`] is the real backend
//! (local OS clipboard via `arboard`); [`MemoryClipboard`] is an in-memory
//! stand-in for tests and headless runs. The OS backend touches real hardware,
//! so it is exercised by hand; everything that drives a clipboard is tested
//! against the in-memory one.
//!
//! This is the **user's** copy/paste. It is unrelated to the terminal's OSC 52
//! policy (which governs programs *inside* the terminal reaching the host
//! clipboard, and is unchanged).

use std::fmt;

/// Something that went wrong reaching the clipboard (e.g. no display server).
#[derive(Debug)]
pub enum ClipboardError {
    /// The clipboard backend is not available on this machine/session.
    Unavailable(String),
    /// A read or write failed.
    Access(String),
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClipboardError::Unavailable(s) => write!(f, "clipboard unavailable: {s}"),
            ClipboardError::Access(s) => write!(f, "clipboard access failed: {s}"),
        }
    }
}

impl std::error::Error for ClipboardError {}

/// A text clipboard the app can copy to and paste from.
pub trait Clipboard {
    /// Put `text` on the clipboard.
    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError>;
    /// Read the clipboard's current text.
    fn get_text(&mut self) -> Result<String, ClipboardError>;
}

/// An in-memory clipboard for tests and headless environments. Never fails.
#[derive(Debug, Default)]
pub struct MemoryClipboard {
    contents: String,
}

impl MemoryClipboard {
    pub fn new() -> MemoryClipboard {
        MemoryClipboard::default()
    }
}

impl Clipboard for MemoryClipboard {
    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.contents = text.to_owned();
        Ok(())
    }

    fn get_text(&mut self) -> Result<String, ClipboardError> {
        Ok(self.contents.clone())
    }
}

/// The real OS clipboard, backed by `arboard`. Constructed lazily so a machine
/// with no clipboard (e.g. headless Linux) degrades to an error the caller can
/// report, rather than crashing.
///
/// Network/hardware-facing: exercised against a real desktop, not in CI.
pub struct SystemClipboard {
    inner: arboard::Clipboard,
}

impl SystemClipboard {
    /// Open the OS clipboard. Returns [`ClipboardError::Unavailable`] when there
    /// is no clipboard backend (no display server, etc.).
    pub fn new() -> Result<SystemClipboard, ClipboardError> {
        match arboard::Clipboard::new() {
            Ok(inner) => Ok(SystemClipboard { inner }),
            Err(e) => Err(ClipboardError::Unavailable(e.to_string())),
        }
    }
}

impl Clipboard for SystemClipboard {
    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.inner
            .set_text(text.to_owned())
            .map_err(|e| ClipboardError::Access(e.to_string()))
    }

    fn get_text(&mut self) -> Result<String, ClipboardError> {
        self.inner
            .get_text()
            .map_err(|e| ClipboardError::Access(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_clipboard_round_trips() {
        let mut cb = MemoryClipboard::new();
        cb.set_text("hola").unwrap();
        assert_eq!(cb.get_text().unwrap(), "hola");
        cb.set_text("otra cosa").unwrap();
        assert_eq!(cb.get_text().unwrap(), "otra cosa");
    }

    #[test]
    fn empty_by_default() {
        let mut cb = MemoryClipboard::new();
        assert_eq!(cb.get_text().unwrap(), "");
    }

    // The trait lets callers be generic over any backend.
    fn copy_and_paste<C: Clipboard>(cb: &mut C, text: &str) -> String {
        cb.set_text(text).unwrap();
        cb.get_text().unwrap()
    }

    #[test]
    fn code_is_generic_over_the_trait() {
        let mut cb = MemoryClipboard::new();
        assert_eq!(
            copy_and_paste(&mut cb, "/home/u/project/src"),
            "/home/u/project/src"
        );
    }
}
