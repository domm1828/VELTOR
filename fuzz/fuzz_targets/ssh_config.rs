#![no_main]
//! Fuzz the `~/.ssh/config` parser: arbitrary text must parse without panicking
//! (plan §11, issue #26).

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = veltor_ssh::parse_ssh_config(text);
    }
});
