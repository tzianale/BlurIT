//! Inputs the fuzzer once broke: analyze and clean must not panic, and a clean copy
//! must not keep anything cleaning is meant to remove.
use blurit_core::{analyze, clean, UNREMOVABLE};
use std::path::PathBuf;

#[test]
fn fuzz_regressions() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fuzz/regressions");
    let mut failures = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let d = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let res = std::panic::catch_unwind(|| {
            let _ = analyze(&d);
            if let Ok(c) = clean(&d) {
                let left: Vec<_> = analyze(&c)
                    .findings
                    .into_iter()
                    .filter(|f| !UNREMOVABLE.contains(&f.label.as_str()))
                    .map(|f| format!("{}: {} ({})", f.label, f.value, f.field))
                    .collect();
                if !left.is_empty() {
                    return Err(format!("{} left: {left:?}", analyze(&d).format));
                }
            }
            Ok(())
        });
        match res {
            Ok(Ok(())) => {}
            Ok(Err(e)) => failures.push(format!("{name}: {e}")),
            Err(_) => failures.push(format!("{name}: panicked")),
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
