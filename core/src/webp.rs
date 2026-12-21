//! WebP (RIFF): EXIF and XMP chunks are read, then dropped. Image, alpha, animation and
//! colour profile chunks are copied unchanged; the VP8X flags and RIFF size are updated.

use crate::exif;
use crate::report::Report;
use crate::xmp;
use crate::CleanError;

pub fn is_webp(d: &[u8]) -> bool {
    d.len() >= 12 && &d[0..4] == b"RIFF" && &d[8..12] == b"WEBP"
}

struct Chunk {
    kind: [u8; 4],
    start: usize,
    body: std::ops::Range<usize>,
    end: usize,
}

fn chunks(d: &[u8]) -> Option<Vec<Chunk>> {
    let riff_end = (u32::from_le_bytes(d.get(4..8)?.try_into().ok()?) as usize)
        .checked_add(8)?
        .min(d.len());
    let mut out = Vec::new();
    let mut i = 12;
    while i + 8 <= riff_end {
        let kind: [u8; 4] = d[i..i + 4].try_into().ok()?;
        let len = u32::from_le_bytes(d[i + 4..i + 8].try_into().ok()?) as usize;
        let body_end = (i + 8).checked_add(len)?;
        if body_end > d.len() {
            return None;
        }
        let end = (body_end + (len & 1)).min(d.len());
        out.push(Chunk {
            kind,
            start: i,
            body: i + 8..body_end,
            end,
        });
        i = end;
    }
    Some(out)
}

fn is_kept(kind: &[u8; 4]) -> bool {
    matches!(
        kind,
        b"VP8 " | b"VP8L" | b"VP8X" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP"
    )
}

pub fn analyze(d: &[u8], r: &mut Report) {
    let Some(chunks) = chunks(d) else {
        r.notes
            .push("The WebP structure is damaged; it can't be checked or cleaned.".into());
        return;
    };
    r.cleanable = true;
    for c in &chunks {
        let body = &d[c.body.clone()];
        match &c.kind {
            b"EXIF" => {
                let tiff = body.strip_prefix(b"Exif\0\0").unwrap_or(body);
                if let Some(ex) = exif::parse(tiff) {
                    exif::report(&ex, "EXIF", r);
                }
            }
            b"XMP " => xmp::report(&String::from_utf8_lossy(body), "XMP", r),
            k if !is_kept(k) => {
                let name = String::from_utf8_lossy(k).trim().to_string();
                r.add(crate::rules::custom(
                    &format!("WebP {name}"),
                    "Extra data block",
                    &format!("{name} chunk, {} bytes", body.len()),
                    crate::report::Category::Other,
                    crate::report::Severity::Yellow,
                ));
            }
            _ => {}
        }
    }
}

pub fn clean(d: &[u8]) -> Result<Vec<u8>, CleanError> {
    let chunks = chunks(d).ok_or(CleanError::Damaged)?;
    let mut out = Vec::with_capacity(d.len());
    out.extend_from_slice(b"RIFF\0\0\0\0WEBP");
    for c in &chunks {
        if !is_kept(&c.kind) {
            continue;
        }
        let at = out.len();
        out.extend_from_slice(&d[c.start..c.end]);
        if &c.kind == b"VP8X" && !c.body.is_empty() {
            out[at + 8] &= !(0x08 | 0x04); // EXIF and XMP flags
        }
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}
