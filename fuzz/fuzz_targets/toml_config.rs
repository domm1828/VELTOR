#![no_main]
//! Fuzz the TOML config parser: arbitrary text must either parse or return an
//! error, never panic (plan §11, issue #26).

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = veltor_storage::Config::from_toml_str(text);
    }
});
