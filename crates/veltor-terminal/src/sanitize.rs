//! Treat terminal output as untrusted (plan §9 "Terminal y output").
//!
//! A program running in the PTY can emit escape sequences that try to drive the
//! *host* terminal: read the clipboard, set the window title, or flood the
//! parser with an unterminated sequence. [`OutputSanitizer`] is a small,
//! streaming state machine that sits between the PTY and the VT parser and:
//!
//! - **rejects OSC 52 clipboard *reads*** (`OSC 52 ; <sel> ; ?`), always — a
//!   program must never be able to exfiltrate the user's clipboard;
//! - **gates OSC 52 clipboard *writes*** behind [`OscPolicy::clipboard_write`]
//!   (off by default);
//! - **caps the size of a single accumulated sequence** so a never-terminated
//!   OSC cannot grow memory without bound; the overflowing sequence is dropped.
//!
//! Everything else — CSI sequences, SGR colors, cursor moves, plain text, and
//! other OSC sequences such as the window title — passes through unchanged so
//! real applications (vim, htop, tmux) work normally.

/// Policy for clipboard (OSC 52) sequences in terminal output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OscPolicy {
    /// Whether a program may *write* the clipboard via OSC 52. Reads are always
    /// rejected regardless of this flag. Defaults to `false`.
    pub clipboard_write: bool,
}

/// Default cap on the length of a single accumulated escape sequence.
pub const DEFAULT_MAX_SEQ_LEN: usize = 64 * 1024;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Outside any escape sequence.
    Normal,
    /// Saw `ESC`, waiting to see whether this is an OSC (`ESC ]`).
    Esc,
    /// Inside an OSC sequence, accumulating until its terminator.
    Osc,
    /// An OSC overran the size cap: discard its remaining payload until the
    /// sequence terminates (`BEL`) or a new escape (`ESC`) resynchronizes us.
    OscFlush,
}

/// Streaming sanitizer for terminal output. Feed it raw PTY bytes and pass the
/// returned bytes to the VT parser. It keeps state across calls, so a sequence
/// split over several reads is handled correctly.
#[derive(Debug, Clone)]
pub struct OutputSanitizer {
    policy: OscPolicy,
    max_seq_len: usize,
    state: State,
    /// The in-progress sequence, starting at its leading `ESC`.
    seq: Vec<u8>,
}

impl OutputSanitizer {
    /// A sanitizer with the given policy and the default size cap.
    pub fn new(policy: OscPolicy) -> Self {
        Self::with_limit(policy, DEFAULT_MAX_SEQ_LEN)
    }

    /// A sanitizer with an explicit size cap (minimum 16 bytes).
    pub fn with_limit(policy: OscPolicy, max_seq_len: usize) -> Self {
        OutputSanitizer {
            policy,
            max_seq_len: max_seq_len.max(16),
            state: State::Normal,
            seq: Vec::new(),
        }
    }

    /// Sanitize `input`, returning the bytes that are safe to feed to the VT
    /// parser. Partial sequences at the end of `input` are held until the next
    /// call rather than emitted.
    pub fn feed(&mut self, input: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(input.len());
        for &b in input {
            self.step(b, &mut out);
        }
        out
    }

    fn step(&mut self, b: u8, out: &mut Vec<u8>) {
        match self.state {
            State::Normal => {
                if b == ESC {
                    self.state = State::Esc;
                    self.seq.clear();
                    self.seq.push(b);
                } else {
                    out.push(b);
                }
            }
            State::Esc => {
                if b == ESC {
                    // `ESC ESC`: the first ESC was a lone one; emit it and stay
                    // in Esc for this new ESC.
                    out.push(ESC);
                    self.seq.clear();
                    self.seq.push(ESC);
                } else if b == b']' {
                    self.state = State::Osc;
                    self.seq.push(b);
                } else {
                    // Not an OSC (e.g. a CSI `ESC [`): pass the held ESC and this
                    // byte through untouched; the rest of the sequence follows as
                    // ordinary bytes and the VT parser reassembles it.
                    out.push(ESC);
                    out.push(b);
                    self.state = State::Normal;
                    self.seq.clear();
                }
            }
            State::Osc => {
                self.seq.push(b);
                if self.seq.len() > self.max_seq_len {
                    // Oversized / never-terminated: drop what we have and keep
                    // discarding payload until the sequence actually ends.
                    self.state = State::OscFlush;
                    self.seq.clear();
                    return;
                }
                if b == BEL || self.ends_with_st() {
                    self.finish_osc(out);
                    self.state = State::Normal;
                    self.seq.clear();
                }
            }
            State::OscFlush => {
                if b == BEL {
                    self.state = State::Normal;
                } else if b == ESC {
                    // Could be a new sequence (or the start of an ST): resync.
                    self.state = State::Esc;
                    self.seq.clear();
                    self.seq.push(ESC);
                }
                // Otherwise discard the byte.
            }
        }
    }

    /// Whether the accumulated OSC ends with the ST terminator `ESC \`.
    fn ends_with_st(&self) -> bool {
        let n = self.seq.len();
        n >= 2 && self.seq[n - 2] == ESC && self.seq[n - 1] == b'\\'
    }

    /// Decide whether the complete OSC in `self.seq` is emitted or dropped.
    fn finish_osc(&self, out: &mut Vec<u8>) {
        if self.keep_osc() {
            out.extend_from_slice(&self.seq);
        }
    }

    fn keep_osc(&self) -> bool {
        // Strip the leading `ESC ]` and the trailing terminator to get the body.
        let term_len = if self.seq.last() == Some(&BEL) { 1 } else { 2 };
        let end = self.seq.len().saturating_sub(term_len);
        let body = &self.seq[2.min(end)..end];
        let body = String::from_utf8_lossy(body);

        let mut fields = body.split(';');
        match fields.next() {
            Some("52") => {
                // OSC 52 ; <selection> ; <data>. Read requests use `?` as data.
                let _selection = fields.next();
                let data = fields.next();
                match data {
                    Some("?") => false,                     // read: always reject
                    Some(_) => self.policy.clipboard_write, // write: gated
                    None => false,                          // malformed: reject
                }
            }
            // Title/icon and any other OSC: pass through (the VT parser handles
            // them; raw bytes never reach the host terminal in VELTOR).
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sanitize(policy: OscPolicy, input: &[u8]) -> Vec<u8> {
        OutputSanitizer::new(policy).feed(input)
    }

    const DENY: OscPolicy = OscPolicy {
        clipboard_write: false,
    };
    const ALLOW: OscPolicy = OscPolicy {
        clipboard_write: true,
    };

    #[test]
    fn plain_text_and_csi_pass_through_unchanged() {
        let input = b"hello \x1b[31mred\x1b[0m world\r\n";
        assert_eq!(sanitize(DENY, input), input);
    }

    #[test]
    fn osc_52_read_request_is_always_rejected() {
        // BEL-terminated and ST-terminated forms.
        assert_eq!(sanitize(DENY, b"\x1b]52;c;?\x07"), b"");
        assert_eq!(sanitize(ALLOW, b"\x1b]52;c;?\x1b\\"), b"");
    }

    #[test]
    fn osc_52_write_is_gated_by_policy() {
        let write = b"\x1b]52;c;SGVsbG8=\x07";
        assert_eq!(sanitize(DENY, write), b""); // dropped by default
        assert_eq!(sanitize(ALLOW, write), write); // kept when allowed
    }

    #[test]
    fn window_title_osc_passes_through() {
        let title = b"\x1b]0;my window title\x07";
        assert_eq!(sanitize(DENY, title), title);
    }

    #[test]
    fn surrounding_text_is_preserved_when_a_sequence_is_dropped() {
        assert_eq!(sanitize(DENY, b"A\x1b]52;c;?\x07B"), b"AB");
    }

    #[test]
    fn sequence_split_across_reads_is_handled() {
        let mut s = OutputSanitizer::new(DENY);
        assert_eq!(s.feed(b"before\x1b]52;c;"), b"before");
        assert_eq!(s.feed(b"?\x07after"), b"after"); // read still rejected
    }

    #[test]
    fn oversized_unterminated_sequence_is_dropped_then_resyncs() {
        let mut s = OutputSanitizer::with_limit(DENY, 16);
        // A long OSC that never terminates: everything accumulated is dropped.
        let mut flood = b"\x1b]0;".to_vec();
        flood.extend(std::iter::repeat_n(b'x', 100));
        assert_eq!(s.feed(&flood), b"");
        // Once the sequence finally terminates, normal text flows again.
        assert_eq!(s.feed(b"\x07ok\r\n"), b"ok\r\n");
    }

    #[test]
    fn malformed_osc_52_without_data_is_rejected() {
        assert_eq!(sanitize(ALLOW, b"\x1b]52;c\x07"), b"");
    }

    #[test]
    fn lone_escape_then_text_is_not_lost() {
        // ESC followed by a non-`]` byte is an ordinary (non-OSC) escape.
        assert_eq!(sanitize(DENY, b"\x1bOA"), b"\x1bOA");
    }
}
