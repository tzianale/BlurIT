//! TIFF: the metadata lives in the same directories (IFDs) as the image structure.
//!
//! Cleaning rewrites each IFD in place, keeping only the tags needed to show the image
//! (an allowlist), and overwrites with zeros the values of every dropped tag, including
//! whole EXIF and GPS sub-directories. Offsets never move, so the image data is untouched.

use crate::exif::{self, Tiff};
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
            | 301 | 317..=325 | 332 | 338..=341 | 347 | 512 | 515..=521 | 529..=532 | 34675
    )
}

/// Tags whose values are offsets of other directories.
fn is_ifd_pointer(tag: u16, typ: u16) -> bool {
    matches!(tag, 330 | 400 | 34665 | 34853 | 40965) || typ == 13
}

struct Raw {
    tag: u16,
    typ: u16,
    count: u32,
    pos: usize,
    /// Value bytes, clamped to the file.
    at: usize,
    len: usize,
}

fn raw_entries(t: &Tiff, off: usize) -> Option<Vec<Raw>> {
    let n = t.u16(off)? as usize;
    if n > 4096 || off + 2 + n * 12 + 4 > t.d.len() {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let pos = off + 2 + i * 12;
        let tag = t.u16(pos)?;
        let typ = t.u16(pos + 2)?;
        let count = t.u32(pos + 4)?;
        let len = exif::type_size(typ).saturating_mul(count as usize);
        let at = if len <= 4 {
            pos + 8
        } else {
            t.u32(pos + 8)? as usize
        };
        let at = at.min(t.d.len());
        let len = len.min(t.d.len() - at);
        out.push(Raw {
            tag,
            typ,
            count,
            pos,
            at,
            len,
        });
    }
    Some(out)
}

fn values_u32(t: &Tiff, e: &Raw) -> Vec<u32> {
    let step = match e.typ {
        3 | 8 => 2,
        _ => 4,
    };
    (0..e.count as usize)
        .take(1024)
        .filter_map(|i| {
            let p = e.at + i * step;
            if p + step > e.at + e.len {
                return None;
            }
            if step == 2 {
                t.u16(p).map(|v| v as u32)
            } else {
                t.u32(p)
            }
        })
        .collect()
}

fn zero(out: &mut [u8], at: usize, len: usize) {
    let end = at.saturating_add(len).min(out.len());
    if at < end {
        out[at..end].fill(0);
    }
}

const EXIF_IFD: u16 = 34665;

pub fn clean(d: &[u8]) -> Result<Vec<u8>, CleanError> {
    if !is_tiff(d) {
        return Err(CleanError::Damaged);
    }
    let le = d[0] == b'I';
    let mut out = d.to_vec();
    let t = Tiff { d, le };
    let mut off = t.u32(4).ok_or(CleanError::Damaged)? as usize;
    let mut seen = Vec::new();
    // One visited set and budget for every directory wiped in this file.
    let mut wiped: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut budget = WIPE_BUDGET;
    while off != 0 {
        if seen.contains(&off) || seen.len() >= MAX_IFDS {
            break;
        }
        seen.push(off);
        wiped.insert(off);
        let entries = raw_entries(&t, off).ok_or(CleanError::Damaged)?;
        let next = t.u32(off + 2 + entries.len() * 12).unwrap_or(0);
        let old_jpeg = entries
            .iter()
            .any(|e| e.tag == 259 && values_u32(&t, e).first() == Some(&6));
        let mut kept: Vec<[u8; 12]> = Vec::new();
        for e in &entries {
            // 513/514 point at a JPEG: the image itself for old-style JPEG TIFFs, else a thumbnail.
            if is_kept(e.tag) || (old_jpeg && matches!(e.tag, 513 | 514)) {
                kept.push(d[e.pos..e.pos + 12].try_into().unwrap());
                continue;
            }
            if is_ifd_pointer(e.tag, e.typ) {
                for sub in values_u32(&t, e) {
                    wipe_ifd(&t, &mut out, sub as usize, 0, &mut wiped, &mut budget)?;
                }
            }
            if e.tag == 513 {
                let len = entries
                    .iter()
                    .find(|x| x.tag == 514)
                    .and_then(|x| values_u32(&t, x).first().copied())
                    .unwrap_or(0);
                if let Some(&start) = values_u32(&t, e).first() {
                    zero(&mut out, start as usize, len as usize);
                }
            }
            if e.len > 4 {
                zero(&mut out, e.at, e.len);
            }
        }
        // Rewrite the directory: kept entries, the next-IFD pointer, zeros after.
        let end = off + 2 + entries.len() * 12 + 4;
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

/// Directories a dropped pointer may lead to. Past this, cleaning fails instead of
/// leaving anything unwiped.
const WIPE_BUDGET: usize = 4096;

/// Zero a directory that is being dropped: its values, any image data it points to
/// (previews), and the directories it points to.
fn wipe_ifd(
    t: &Tiff,
    out: &mut [u8],
    off: usize,
    depth: usize,
    seen: &mut std::collections::HashSet<usize>,
    budget: &mut usize,
) -> Result<(), CleanError> {
    if off == 0 || off >= t.d.len() || !seen.insert(off) {
        return Ok(());
    }
    if depth > 16 || *budget == 0 {
        return Err(CleanError::CannotRemove(
            "the file's metadata is nested too deeply to remove safely".into(),
        ));
    }
    *budget -= 1;
    // Not a readable directory: nothing there can be read as metadata either
    // (the analyzer reads directories the same way), and the bytes may be image data.
    let Some(entries) = raw_entries(t, off) else {
        return Ok(());
    };
    let get = |tag: u16| {
        entries
            .iter()
            .find(|e| e.tag == tag)
            .map(|e| values_u32(t, e))
            .unwrap_or_default()
    };
    for (offs, lens) in [
        (get(273), get(279)),
        (get(324), get(325)),
        (get(513), get(514)),
    ] {
        for (o, l) in offs.iter().zip(lens.iter()) {
            zero(out, *o as usize, *l as usize);
        }
    }
    for e in &entries {
        if is_ifd_pointer(e.tag, e.typ) || e.tag == EXIF_IFD {
            for sub in values_u32(t, e) {
                wipe_ifd(t, out, sub as usize, depth + 1, seen, budget)?;
            }
        }
        if e.len > 4 {
            zero(out, e.at, e.len);
        }
    }
    zero(out, off, 2 + entries.len() * 12 + 4);
    Ok(())
}
