//! The terminal emulation core: a [`vt100`] parser fed through the output
//! [`OutputSanitizer`], with bounded scrollback and scroll controls.
//!
//! This type owns no OS resources, so it is cheap to construct and can be unit
//! tested without spawning a PTY. [`crate::PtySession`] pairs it with the PTY
//! plumbing.

use std::num::NonZeroU16;

use crate::sanitize::{OscPolicy, OutputSanitizer};

fn nonzero(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v).unwrap_or(NonZeroU16::MIN)
}

/// A VT100 screen plus bounded scrollback, fed through output sanitization.
pub struct TerminalEmulator {
    parser: vt100::Parser,
    sanitizer: OutputSanitizer,
    scrollback_limit: usize,
}

impl TerminalEmulator {
    /// Create an emulator of `rows`×`cols` keeping up to `scrollback` lines of
    /// history, sanitizing output per `policy`.
    pub fn new(rows: u16, cols: u16, scrollback: usize, policy: OscPolicy) -> Self {
        TerminalEmulator {
            parser: vt100::Parser::new(nonzero(rows.max(1)), nonzero(cols.max(1)), scrollback),
            sanitizer: OutputSanitizer::new(policy),
            scrollback_limit: scrollback,
        }
    }

    /// Feed raw PTY output: it is sanitized, then applied to the screen.
    pub fn feed(&mut self, raw: &[u8]) {
        let clean = self.sanitizer.feed(raw);
        if !clean.is_empty() {
            self.parser.process(&clean);
        }
    }

    /// The current screen, for rendering.
    pub fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    /// Resize the screen to `rows`×`cols`.
    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.parser
            .set_size(nonzero(rows.max(1)), nonzero(cols.max(1)));
    }

    /// The configured maximum scrollback length, in lines.
    pub fn scrollback_limit(&self) -> usize {
        self.scrollback_limit
    }

    /// How far back the view is currently scrolled, in lines (0 = live).
    pub fn scroll_offset(&self) -> usize {
        self.parser.screen().scrollback()
    }

    /// Scroll the view `lines` towards older output (clamped to history).
    pub fn scroll_up(&mut self, lines: usize) {
        let target = self.scroll_offset().saturating_add(lines);
        self.parser.screen_mut().set_scrollback(target);
    }

    /// Scroll the view `lines` towards newer output.
    pub fn scroll_down(&mut self, lines: usize) {
        let target = self.scroll_offset().saturating_sub(lines);
        self.parser.screen_mut().set_scrollback(target);
    }

    /// Jump back to the live (bottom) view.
    pub fn scroll_to_live(&mut self) {
        self.parser.screen_mut().set_scrollback(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emu(rows: u16, cols: u16, scrollback: usize) -> TerminalEmulator {
        TerminalEmulator::new(rows, cols, scrollback, OscPolicy::default())
    }

    #[test]
    fn renders_fed_text() {
        let mut e = emu(4, 20, 100);
        e.feed(b"hello");
        assert!(e.screen().contents().contains("hello"));
    }

    #[test]
    fn sanitizes_output_before_the_parser_sees_it() {
        let mut e = emu(4, 20, 100);
        // An OSC 52 clipboard-read request must never reach the parser, but the
        // surrounding text must.
        e.feed(b"A\x1b]52;c;?\x07B");
        let contents = e.screen().contents();
        assert!(contents.contains("AB"), "got {contents:?}");
    }

    #[test]
    fn scrollback_is_bounded_by_the_configured_limit() {
        let limit = 50;
        let mut e = emu(4, 20, limit);
        // Push far more lines than the limit.
        for i in 0..500 {
            e.feed(format!("line{i}\r\n").as_bytes());
        }
        // Try to scroll further back than any history could possibly be.
        e.scroll_up(usize::MAX / 2);
        assert!(
            e.scroll_offset() <= limit,
            "scrollback {} exceeded limit {limit}",
            e.scroll_offset()
        );
    }

    #[test]
    fn scroll_down_clamps_at_live_view() {
        let mut e = emu(4, 20, 100);
        for i in 0..20 {
            e.feed(format!("l{i}\r\n").as_bytes());
        }
        e.scroll_up(5);
        assert!(e.scroll_offset() > 0);
        e.scroll_down(1000);
        assert_eq!(e.scroll_offset(), 0);
    }
}
