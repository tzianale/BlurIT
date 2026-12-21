//! blurit: check what files leak, and write clean copies.
//!
//!   blurit check FILE...           findings and score per file
//!   blurit check --json FILE...    the same as JSON
//!   blurit clean FILE [-o OUT]     write a clean copy (default: NAME.clean.EXT)

use blurit_core::{analyze, clean, Score, Severity};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("check") => check(&args[1..]),
        Some("clean") => clean_cmd(&args[1..]),
        Some("faces") => faces_cmd(&args[1..]),
        _ => {
            eprintln!("usage: blurit check [--json] FILE...\n       blurit clean FILE [-o OUT]\n       blurit faces FILE [-o OUT]   (find faces and plates; with -o, write them hidden)");
            ExitCode::from(2)
        }
    }
}

fn check(args: &[String]) -> ExitCode {
    let json = args.iter().any(|a| a == "--json");
    let mut worst = Score::Green;
    for f in args.iter().filter(|a| *a != "--json") {
        let data = match std::fs::read(f) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{f}: {e}");
                return ExitCode::from(2);
            }
        };
        let r = analyze(&data);
        worst = worst.max(r.score);
        if json {
            println!("{}", serde_json::to_string(&r).unwrap());
            continue;
        }
        println!("{f}: {} {:?}", r.format, r.score);
        for x in &r.findings {
            let mark = if x.severity == Severity::Red {
                "!!"
            } else {
                " !"
            };
            println!("  {mark} {}: {}  ({})", x.label, x.value, x.field);
        }
        if let Some(g) = r.gps {
            if let Some(l) = blurit_core::geo::locate(g.lat, g.lon) {
                let town = l
                    .town
                    .map(|t| format!(", {} km from {t}", l.town_km.unwrap_or(0.0)))
                    .unwrap_or_default();
                println!(
                    "  @@ Taken near {} ({} km away){town}  [{:.5}, {:.5}]",
                    l.place, l.km, g.lat, g.lon
                );
            }
        }
        for n in &r.notes {
            println!("  -- {n}");
        }
    }
    // Exit code: 0 green, 1 yellow, 3 red (2 is for usage and I/O errors).
    ExitCode::from(match worst {
        Score::Green => 0,
        Score::Yellow => 1,
        Score::Red => 3,
    })
}

fn clean_cmd(args: &[String]) -> ExitCode {
    let Some(input) = args.first() else {
        eprintln!("usage: blurit clean FILE [-o OUT]");
        return ExitCode::from(2);
    };
    let out = match args.iter().position(|a| a == "-o") {
        Some(i) => match args.get(i + 1) {
            Some(o) => PathBuf::from(o),
            None => {
                eprintln!("-o needs a file name");
                return ExitCode::from(2);
            }
        },
        None => default_out(Path::new(input)),
    };
    let data = match std::fs::read(input) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{input}: {e}");
            return ExitCode::from(2);
        }
    };
    match clean(&data) {
        Ok(c) => {
            if let Err(e) = std::fs::write(&out, c) {
                eprintln!("{}: {e}", out.display());
                return ExitCode::from(2);
            }
            println!("{}", out.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{input}: {e}");
            ExitCode::from(1)
        }
    }
}

fn default_out(p: &Path) -> PathBuf {
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let name = match p.extension().and_then(|s| s.to_str()) {
        Some(ext) => format!("{stem}.clean.{ext}"),
        None => format!("{stem}.clean"),
    };
    p.with_file_name(name)
}

fn faces_cmd(args: &[String]) -> ExitCode {
    let Some(input) = args.first() else {
        eprintln!("usage: blurit faces FILE [-o OUT]");
        return ExitCode::from(2);
    };
    let data = match std::fs::read(input) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{input}: {e}");
            return ExitCode::from(2);
        }
    };
    let t = std::time::Instant::now();
    let det = match blurit_core::blur::detect(&data) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{input}: {e}");
            return ExitCode::from(1);
        }
    };
    println!(
        "{input}: {}x{}, {} found in {} ms",
        det.width,
        det.height,
        det.areas.len(),
        t.elapsed().as_millis()
    );
    for a in &det.areas {
        println!(
            "  {:?} {:.0},{:.0} {:.0}x{:.0} score {:.2}",
            a.kind, a.x, a.y, a.w, a.h, a.score
        );
    }
    if let Some(i) = args.iter().position(|a| a == "-o") {
        let Some(out) = args.get(i + 1) else {
            eprintln!("-o needs a file name");
            return ExitCode::from(2);
        };
        let t = std::time::Instant::now();
        match blurit_core::blur::blur(&data, &det.areas) {
            Ok(b) => {
                if let Err(e) = std::fs::write(out, b) {
                    eprintln!("{out}: {e}");
                    return ExitCode::from(2);
                }
                println!("{out} ({} ms)", t.elapsed().as_millis());
            }
            Err(e) => {
                eprintln!("{input}: {e}");
                return ExitCode::from(1);
            }
        }
    }
    ExitCode::SUCCESS
}
