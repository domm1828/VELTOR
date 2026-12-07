#![no_main]
//! Fuzz the terminal output sanitizer: arbitrary PTY bytes must never panic,
//! and the sanitizer's state machine must stay bounded (plan §11, issue #26).

use libfuzzer_sys::fuzz_target;
use veltor_terminal::{OscPolicy, OutputSanitizer};

fuzz_target!(|data: &[u8]| {
    // Whole-input feed, writes denied.
    let mut deny = OutputSanitizer::new(OscPolicy {
        clipboard_write: false,
    });
    let _ = deny.feed(data);

    // Chunked feed with writes allowed: exercises sequences split across reads
    // and the clipboard-write path.
    let mut allow = OutputSanitizer::new(OscPolicy {
        clipboard_write: true,
    });
    for chunk in data.chunks(7) {
        let _ = allow.feed(chunk);
    }
});
