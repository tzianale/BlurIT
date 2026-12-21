//! Any bytes: analyze must return, never panic.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = blurit_core::analyze(data);
});
