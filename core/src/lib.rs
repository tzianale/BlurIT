//! BlurIt core: find what a file leaks, and make a copy without it.
//!
//! Pure functions over bytes: no I/O, no network. Formats are detected by their magic
//! bytes, never by the name or MIME type a page reports.

pub mod blur;
pub mod exif;
pub mod geo;
pub mod heif;
pub mod iptc;
pub mod jpeg;
pub mod office;
pub mod pdf;
pub mod png;
pub mod report;
pub mod rules;
pub mod tiff;
pub mod webp;
pub mod xmp;

pub use report::{Category, Finding, Gps, Report, Score, Severity};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    WebP,
    Heif,
    Tiff,
    Pdf,
    Office,
    Unknown,
}

pub fn detect(d: &[u8]) -> Format {
    if jpeg::is_jpeg(d) {
        Format::Jpeg
    } else if png::is_png(d) {
        Format::Png
    } else if webp::is_webp(d) {
        Format::WebP
    } else if heif::is_heif(d) {
        Format::Heif
    } else if tiff::is_tiff(d) {
        Format::Tiff
    } else if pdf::is_pdf(d) {
        Format::Pdf
    } else if office::is_zip(d) && office::read(d).is_some() {
        Format::Office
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
        Format::WebP => "WebP",
        Format::Heif => "HEIF",
        Format::Tiff => "TIFF",
        Format::Pdf => "PDF",
        Format::Office => "Office",
        Format::Unknown => "Unknown",
    });
    match fmt {
        Format::Jpeg => jpeg::analyze(d, &mut r),
        Format::Png => png::analyze(d, &mut r),
        Format::WebP => webp::analyze(d, &mut r),
        Format::Heif => heif::analyze(d, &mut r),
        Format::Tiff => tiff::analyze(d, &mut r),
        Format::Pdf => pdf::analyze(d, &mut r),
        Format::Office => {
            if let Some(p) = office::read(d) {
                r.format = p.kind.to_string();
                office::analyze(&p, &mut r);
            }
        }
        Format::Unknown => r.notes.push("BlurIt doesn't check this file type.".into()),
    }
    r.finish()
}

/// Findings `clean` leaves on purpose: removing them could break the file.
pub const UNREMOVABLE: &[&str] = &["Hidden sheet", "Hidden slide", "Hidden rows or columns"];

fn removable(r: &Report) -> usize {
    r.findings
        .iter()
        .filter(|f| !UNREMOVABLE.contains(&f.label.as_str()))
        .count()
}

/// A copy of the file without its metadata.
///
/// The copy is checked again before it is returned. If a pass left something (a damaged
/// file can parse differently once rewritten), it is cleaned again; if it still holds
/// anything removable after three passes, cleaning fails instead of returning it.
pub fn clean(d: &[u8]) -> Result<Vec<u8>, CleanError> {
    let mut out = clean_once(d)?;
    for _ in 0..3 {
        if removable(&analyze(&out)) == 0 {
            return Ok(out);
        }
        out = clean_once(&out)?;
    }
    Err(CleanError::CannotRemove(
        "BlurIt couldn't remove everything from this damaged file".into(),
    ))
}

fn clean_once(d: &[u8]) -> Result<Vec<u8>, CleanError> {
    match detect(d) {
        Format::Jpeg => jpeg::clean(d),
        Format::Png => png::clean(d),
        Format::WebP => webp::clean(d),
        Format::Heif => heif::clean(d),
        Format::Tiff => tiff::clean(d),
        Format::Pdf => pdf::clean(d),
        Format::Office => office::read(d)
            .ok_or(CleanError::Damaged)
            .and_then(|p| office::clean(&p)),
        Format::Unknown => Err(CleanError::Unsupported),
    }
}
