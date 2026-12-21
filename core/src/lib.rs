//! BlurIt core: find what a file leaks, and make a copy without it.
//!
//! Pure functions over bytes: no I/O, no network. Formats are detected by their magic
//! bytes, never by the name or MIME type a page reports.

pub mod exif;
pub mod iptc;
pub mod jpeg;
pub mod png;
pub mod report;
pub mod rules;
pub mod xmp;

pub use report::{Category, Finding, Gps, Report, Score, Severity};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    Unknown,
}

pub fn detect(d: &[u8]) -> Format {
    if jpeg::is_jpeg(d) {
        Format::Jpeg
    } else if png::is_png(d) {
        Format::Png
    } else {
        Format::Unknown
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CleanError {
    /// The file's structure is broken; we won't guess.
    Damaged,
    /// We don't know this format.
    Unsupported,
    /// We can read it but can't remove something from it.
    CannotRemove(String),
}

impl std::fmt::Display for CleanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CleanError::Damaged => {
                write!(f, "the file is damaged, so BlurIt can't safely rewrite it")
            }
            CleanError::Unsupported => write!(f, "BlurIt can't clean this file type yet"),
            CleanError::CannotRemove(why) => write!(f, "{why}"),
        }
    }
}

/// What the file leaks.
pub fn analyze(d: &[u8]) -> Report {
    let fmt = detect(d);
    let mut r = Report::new(match fmt {
        Format::Jpeg => "JPEG",
        Format::Png => "PNG",
        Format::Unknown => "Unknown",
    });
    match fmt {
        Format::Jpeg => jpeg::analyze(d, &mut r),
        Format::Png => png::analyze(d, &mut r),
        Format::Unknown => r.notes.push("BlurIt doesn't check this file type.".into()),
    }
    r.finish()
}

/// A copy of the file without its metadata.
pub fn clean(d: &[u8]) -> Result<Vec<u8>, CleanError> {
    match detect(d) {
        Format::Jpeg => jpeg::clean(d),
        Format::Png => png::clean(d),
        Format::Unknown => Err(CleanError::Unsupported),
    }
}
