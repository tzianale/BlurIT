//! HEIC / HEIF / AVIF (ISO base media file format).
//!
//! Metadata are items: "Exif" and "mime" (XMP). Their bytes are found through the item
//! location box (iloc). Cleaning overwrites each metadata item in place with an empty,
//! valid block of the same size, so no offset in the file changes and the image is
//! untouched. Orientation lives in an image property (irot), not in EXIF, so it stays.

use crate::exif;
use crate::report::Report;
use crate::rules;
use crate::xmp;
use crate::CleanError;

pub fn is_heif(d: &[u8]) -> bool {
    if d.len() < 16 || &d[4..8] != b"ftyp" {
        return false;
    }
    let size = (u32::from_be_bytes([d[0], d[1], d[2], d[3]]) as usize).min(d.len());
    d[8..size.max(12)].as_chunks::<4>().0.iter().any(|b| {
        matches!(
            b,
            b"heic" | b"heix" | b"hevc" | b"heim" | b"heis" | b"mif1" | b"msf1" | b"avif" | b"avis"
        )
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Exif,
    Xmp,
}

struct Item {
    id: u32,
    kind: Kind,
}

/// Iterate boxes in `d[range]`: (type, body range).
fn boxes(d: &[u8], start: usize, end: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    let mut i = start;
    while i + 8 <= end && out.len() < 4096 {
        let size = u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]) as u64;
        let kind: [u8; 4] = [d[i + 4], d[i + 5], d[i + 6], d[i + 7]];
        let (hdr, size) = match size {
            0 => (8, (end - i) as u64),
            1 => {
                let Some(b) = d.get(i + 8..i + 16) else { break };
                (16, u64::from_be_bytes(b.try_into().unwrap()))
            }
            s => (8, s),
        };
        let Some(box_end) = (i as u64)
            .checked_add(size)
            .filter(|&e| e <= end as u64 && size >= hdr as u64)
        else {
            break;
        };
        out.push((kind, i + hdr, box_end as usize));
        i = box_end as usize;
    }
    out
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
    end: usize,
}

impl Reader<'_> {
    fn n(&mut self, bytes: usize) -> Option<u64> {
        if bytes == 0 {
            return Some(0);
        }
        if bytes > 8 || self.p + bytes > self.end {
            return None;
        }
        let v = self.d[self.p..self.p + bytes]
            .iter()
            .fold(0u64, |a, &b| (a << 8) | b as u64);
        self.p += bytes;
        Some(v)
    }
    fn cstr(&mut self) -> Option<&[u8]> {
        let rest = self.d.get(self.p..self.end)?;
        let nul = rest.iter().position(|&b| b == 0)?;
        self.p += nul + 1;
        Some(&rest[..nul])
    }
}

/// A metadata item and its byte ranges (start, end) in the file.
type MetaItem = (Kind, Vec<(usize, usize)>);

/// Metadata items and their byte ranges in the file, and whether any metadata item is
/// stored where BlurIt can't follow it (then it is reported, and cleaning refuses).
fn metadata_items(d: &[u8]) -> Option<(Vec<MetaItem>, bool)> {
    let meta = boxes(d, 0, d.len()).into_iter().find(|b| &b.0 == b"meta")?;
    let children = boxes(d, meta.1 + 4, meta.2); // meta is a full box
    let mut items: Vec<Item> = Vec::new();
    let mut idat: Option<(usize, usize)> = None;
    for (kind, s, e) in &children {
        if kind == b"idat" {
            idat = Some((*s, *e));
        }
        if kind != b"iinf" {
            continue;
        }
        let version = *d.get(*s)?;
        let first = s + 4 + if version == 0 { 2 } else { 4 };
        for (k, is, ie) in boxes(d, first, *e) {
            if &k != b"infe" {
                continue;
            }
            let mut r = Reader { d, p: is, end: ie };
            let v = (r.n(4)? >> 24) as u8;
            if v < 2 {
                // Old item entries: id, protection index, name, content type.
                let id = r.n(2)? as u32;
                r.n(2)?;
                r.cstr()?;
                let ct = r.cstr().unwrap_or(&[]);
                if ct.starts_with(b"application/rdf+xml") {
                    items.push(Item {
                        id,
                        kind: Kind::Xmp,
                    });
                }
                continue;
            }
            let id = r.n(if v == 2 { 2 } else { 4 })? as u32;
            r.n(2)?;
            let typ = r.n(4)?.to_be_bytes();
            r.cstr()?;
            match &typ[4..8] {
                b"Exif" => items.push(Item {
                    id,
                    kind: Kind::Exif,
                }),
                b"mime" => {
                    let ct = r.cstr().unwrap_or(&[]);
                    if ct.starts_with(b"application/rdf+xml") {
                        items.push(Item {
                            id,
                            kind: Kind::Xmp,
                        });
                    }
                }
                _ => {}
            }
        }
    }
    let (_, s, e) = children.iter().find(|b| &b.0 == b"iloc")?;
    let mut r = Reader { d, p: *s, end: *e };
    let version = (r.n(4)? >> 24) as u8;
    let sizes = r.n(2)?;
    let (off_size, len_size, base_size) = (
        (sizes >> 12) as usize,
        ((sizes >> 8) & 0xF) as usize,
        ((sizes >> 4) & 0xF) as usize,
    );
    let index_size = if version >= 1 {
        (sizes & 0xF) as usize
    } else {
        0
    };
    let count = r.n(if version < 2 { 2 } else { 4 })?;
    let mut out = Vec::new();
    let mut unreachable = false;
    let mut located = std::collections::HashSet::new();
    for _ in 0..count.min(10_000) {
        let id = r.n(if version < 2 { 2 } else { 4 })? as u32;
        let method = if version >= 1 { r.n(2)? & 0xF } else { 0 };
        r.n(2)?; // data reference index
        let base = r.n(base_size)?;
        let extents = r.n(2)?;
        let mut ranges = Vec::new();
        let mut lost = false;
        for _ in 0..extents.min(1000) {
            r.n(index_size)?;
            let off = r.n(off_size)?;
            let len = r.n(len_size)?;
            let start = match method {
                0 => base.checked_add(off).map(|v| v as usize),
                1 => idat.and_then(|i| i.0.checked_add(base.checked_add(off)? as usize)),
                _ => None, // stored inside another item: not followed
            };
            match start.and_then(|s| Some((s, s.checked_add(len as usize)?))) {
                Some((s, e)) if e <= d.len() => ranges.push((s, e)),
                _ => lost = true,
            }
        }
        if let Some(item) = items.iter().find(|i| i.id == id) {
            located.insert(id);
            unreachable |= lost;
            out.push((item.kind, ranges));
        }
    }
    // A metadata item with no location at all can't be checked either.
    unreachable |= items.iter().any(|i| !located.contains(&i.id));
    Some((out, unreachable))
}

fn gather(d: &[u8], ranges: &[(usize, usize)]) -> Vec<u8> {
    ranges
        .iter()
        .flat_map(|&(s, e)| d[s..e].iter().copied())
        .take(16 << 20)
        .collect()
}

pub fn analyze(d: &[u8], r: &mut Report) {
    let Some((items, unreachable)) = metadata_items(d) else {
        r.notes
            .push("The HEIF structure is damaged; it can't be checked or cleaned.".into());
        return;
    };
    r.cleanable = !unreachable;
    if unreachable {
        r.add(rules::hidden(
            "HEIF metadata",
            "Metadata BlurIt can't reach",
            "stored in a way BlurIt doesn't follow",
        ));
    }
    for (kind, ranges) in items {
        let data = gather(d, &ranges);
        match kind {
            Kind::Exif => {
                // 4-byte offset to the TIFF header, counted from after these 4 bytes.
                let skip = data
                    .get(0..4)
                    .map(|b| u32::from_be_bytes(b.try_into().unwrap()) as usize)
                    .unwrap_or(0);
                if let Some(tiff) = data.get(4 + skip..) {
                    if let Some(ex) = exif::parse(tiff) {
                        exif::report(&ex, "EXIF", r);
                    }
                }
            }
            Kind::Xmp => xmp::report(&String::from_utf8_lossy(&data), "XMP", r),
        }
    }
}

const EMPTY_EXIF: &[u8] = b"\0\0\0\0MM\0\x2a\0\0\0\x08\0\0\0\0\0\0";
const EMPTY_XMP: &[u8] = br#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"/><?xpacket end="w"?>"#;

pub fn clean(d: &[u8]) -> Result<Vec<u8>, CleanError> {
    let (items, unreachable) = metadata_items(d).ok_or(CleanError::Damaged)?;
    if unreachable {
        return Err(CleanError::CannotRemove(
            "some of its metadata is stored in a way BlurIt can't remove".into(),
        ));
    }
    let mut out = d.to_vec();
    for (kind, ranges) in items {
        let total: usize = ranges.iter().map(|(s, e)| e - s).sum();
        let (fill, pad) = match kind {
            Kind::Exif => (EMPTY_EXIF, 0u8),
            Kind::Xmp => (EMPTY_XMP, b' '),
        };
        let mut replacement = vec![pad; total];
        if total >= fill.len() {
            replacement[..fill.len()].copy_from_slice(fill);
        } else {
            replacement.fill(0);
        }
        let mut p = 0;
        for (s, e) in ranges {
            out[s..e].copy_from_slice(&replacement[p..p + (e - s)]);
            p += e - s;
        }
    }
    Ok(out)
}
