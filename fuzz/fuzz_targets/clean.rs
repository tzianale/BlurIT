//! Any bytes: clean must return, never panic, and a clean copy must stay clean.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(c) = blurit_core::clean(data) {
        let r = blurit_core::analyze(&c);
        // Only findings cleaning can't remove by design may remain.
        let unremovable = ["Hidden sheet", "Hidden slide", "Hidden rows or columns"];
        for f in &r.findings {
            assert!(
                unremovable.contains(&f.label.as_str()),
                "clean copy still has {:?}",
                f
            );
        }
    }
});
