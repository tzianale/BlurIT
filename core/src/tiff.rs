//! TIFF: the metadata lives in the same directories (IFDs) as the image structure.
//!
//! Cleaning rewrites each IFD in place, keeping only the tags needed to show the image
//! (an allowlist), and overwrites with zeros the values of every dropped tag, including
//! whole EXIF and GPS sub-directories. Offsets never move, so the image data is untouched.

use crate::exif::{self, read_ifd, Tiff};
use crate::report::Report;
use crate::CleanError;

const MAX_IFDS: usize = 64;

pub fn is_tiff(d: &[u8]) -> bool {
    d.len() >= 8 && (d.starts_with(b"II\x2a\0") || d.starts_with(b"MM\0\x2a"))
}

pub fn analyze(d: &[u8], r: &mut Report) {
    match exif::parse(d) {
        Some(ex) => {
            exif::report(&ex, "TIFF", r);
            r.cleanable = true;
        }
        None => r
            .notes
            .push("The TIFF structure is damaged; it can't be checked or cleaned.".into()),
    }
}

/// Tags a clean TIFF keeps: image layout, colour and orientation.
fn is_kept(tag: u16) -> bool {
    matches!(
        tag,
        254..=259 | 262 | 263 | 266 | 273 | 274 | 277..=284 | 286 | 287 | 290..=293 | 296 | 297
            | 301 | 317..=325 | 332 | 338..=341 | 347 | 512..=521 | 529..=532 | 34675
    )
}

const EXIF_IFD: u16 = 34665;
const GPS_IFD: u16 = 34853;
const INTEROP_IFD: u16 = 40965;

pub fn clean(d: &[u8]) -> Result<Vec<u8>, CleanError> {
    if !is_tiff(d) {
        return Err(CleanError::Damaged);
    }
    let le = d[0] == b'I';
    let mut out = d.to_vec();
    let t = Tiff { d, le };
    let mut off = t.u32(4).ok_or(CleanError::Damaged)? as usize;
    let mut seen = Vec::new();
    while off != 0 {
        if seen.contains(&off) || seen.len() >= MAX_IFDS {
            break;
        }
        seen.push(off);
        let (entries, next) = read_ifd(&t, off).ok_or(CleanError::Damaged)?;
        let raw_count = t.u16(off).ok_or(CleanError::Damaged)? as usize;
        let mut kept: Vec<[u8; 12]> = Vec::new();
        for e in &entries {
            let pos = entry_pos(&t, off, raw_count, e.tag).ok_or(CleanError::Damaged)?;
            if is_kept(e.tag) {
                let mut raw = [0u8; 12];
                raw.copy_from_slice(&d[pos..pos + 12]);
                kept.push(raw);
                continue;
            }
            if matches!(e.tag, EXIF_IFD | GPS_IFD | INTEROP_IFD) {
                if let Some(sub) = t.u32(e.at) {
                    wipe_ifd(&t, &mut out, sub as usize, 0);
                }
            }
            if e.len > 4 {
                out[e.at..e.at + e.len].fill(0);
            }
        }
        // Rewrite the directory: kept entries, the next-IFD pointer, zeros after.
        let end = off + 2 + raw_count * 12 + 4;
        if end > out.len() {
            return Err(CleanError::Damaged);
        }
        let n = kept.len() as u16;
        out[off..off + 2].copy_from_slice(&if le { n.to_le_bytes() } else { n.to_be_bytes() });
        let mut p = off + 2;
        for raw in &kept {
            out[p..p + 12].copy_from_slice(raw);
            p += 12;
        }
        out[p..p + 4].copy_from_slice(&if le {
            next.to_le_bytes()
        } else {
            next.to_be_bytes()
        });
        out[p + 4..end].fill(0);
        off = next as usize;
    }
    Ok(out)
}

/// Byte position of the entry with `tag` in the IFD at `off`.
fn entry_pos(t: &Tiff, off: usize, count: usize, tag: u16) -> Option<usize> {
    (0..count)
        .map(|i| off + 2 + i * 12)
        .find(|&p| t.u16(p) == Some(tag))
}

/// Zero a sub-IFD, its out-of-line values, and any sub-IFDs it points to.
fn wipe_ifd(t: &Tiff, out: &mut [u8], off: usize, depth: usize) {
    if depth > 4 || off == 0 {
        return;
    }
    let Some((entries, _)) = read_ifd(t, off) else {
        return;
    };
    let Some(count) = t.u16(off) else { return };
    for e in &entries {
        if matches!(e.tag, EXIF_IFD | GPS_IFD | INTEROP_IFD) {
            if let Some(sub) = t.u32(e.at) {
                wipe_ifd(t, out, sub as usize, depth + 1);
            }
        }
        if e.len > 4 {
            out[e.at..e.at + e.len].fill(0);
        }
    }
    let end = (off + 2 + count as usize * 12 + 4).min(out.len());
    out[off..end].fill(0);
}
