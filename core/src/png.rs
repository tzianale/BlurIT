//! PNG: report text chunks, XMP, EXIF and timestamps; rebuild without them.
//! Image data (IDAT) and colour chunks are copied unchanged.

use crate::exif;
use crate::report::Report;
use crate::rules;
use crate::xmp;
use crate::CleanError;

const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
const MAX_TEXT: usize = 1 << 20;

pub fn is_png(d: &[u8]) -> bool {
    d.starts_with(SIG)
}

struct Chunk<'a> {
    kind: [u8; 4],
    data: &'a [u8],
    start: usize,
    end: usize,
}

fn chunks(d: &[u8]) -> (Vec<Chunk<'_>>, bool) {
    let mut out = Vec::new();
    let mut i = SIG.len();
    while i + 12 <= d.len() {
        let len = u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]) as usize;
        let kind = [d[i + 4], d[i + 5], d[i + 6], d[i + 7]];
        let Some(end) = i
            .checked_add(12)
            .and_then(|x| x.checked_add(len))
            .filter(|&e| e <= d.len())
        else {
            return (out, false);
        };
        out.push(Chunk {
            kind,
            data: &d[i + 8..i + 8 + len],
            start: i,
            end,
        });
        i = end;
        if &kind == b"IEND" {
            return (out, true);
        }
    }
    (out, false)
}

fn inflate(z: &[u8]) -> Option<Vec<u8>> {
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(z, MAX_TEXT).ok()
}

/// Decode a text chunk to (keyword, text).
fn text_chunk(c: &Chunk) -> Option<(String, String)> {
    let d = c.data;
    let nul = d.iter().position(|&b| b == 0)?;
    let key = String::from_utf8_lossy(&d[..nul]).into_owned();
    let rest = &d[nul + 1..];
    let text = match &c.kind {
        b"tEXt" => rest.iter().map(|&b| b as char).collect(), // Latin-1
        b"zTXt" => String::from_utf8_lossy(&inflate(rest.get(1..)?)?).into_owned(),
        b"iTXt" => {
            let (flag, rest) = (*rest.first()?, rest.get(2..)?);
            let lang_end = rest.iter().position(|&b| b == 0)?;
            let rest = &rest[lang_end + 1..];
            let tk_end = rest.iter().position(|&b| b == 0)?;
            let body = &rest[tk_end + 1..];
            if flag == 1 {
                String::from_utf8_lossy(&inflate(body)?).into_owned()
            } else {
                String::from_utf8_lossy(body).into_owned()
            }
        }
        _ => return None,
    };
    Some((key, text))
}

/// Chunks a clean copy keeps: image data and how to display it. Everything else is dropped.
fn is_kept(kind: &[u8; 4]) -> bool {
    matches!(
        kind,
        b"IHDR"
            | b"PLTE"
            | b"IDAT"
            | b"IEND"
            | b"tRNS"
            | b"gAMA"
            | b"cHRM"
            | b"sRGB"
            | b"iCCP"
            | b"sBIT"
            | b"pHYs"
            | b"bKGD"
            | b"cICP"
            | b"mDCV"
            | b"cLLI"
            | b"acTL"
            | b"fcTL"
            | b"fdAT"
    )
}

/// Chunks analyze() reads itself.
fn is_known_metadata(kind: &[u8; 4]) -> bool {
    matches!(kind, b"tEXt" | b"zTXt" | b"iTXt" | b"eXIf" | b"tIME")
}

pub fn analyze(d: &[u8], r: &mut Report) {
    let (chunks, complete) = chunks(d);
    if chunks.is_empty() || &chunks[0].kind != b"IHDR" {
        r.notes
            .push("The PNG structure is damaged; it can't be checked or cleaned.".into());
        return;
    }
    r.cleanable = true;
    if !complete {
        r.notes
            .push("The PNG ends early; only the part before the damage was checked.".into());
    }
    for c in &chunks {
        match &c.kind {
            b"tEXt" | b"zTXt" | b"iTXt" => {
                let Some((key, text)) = text_chunk(c) else {
                    continue;
                };
                if key == "XML:com.adobe.xmp" {
                    xmp::report(&text, "XMP", r);
                } else if key.starts_with("Raw profile type exif")
                    || key.starts_with("Raw profile type APP1")
                {
                    if let Some(bytes) = raw_profile(&text) {
                        let tiff = bytes.strip_prefix(b"Exif\0\0").unwrap_or(&bytes);
                        if let Some(ex) = exif::parse(tiff) {
                            exif::report(&ex, "EXIF", r);
                        }
                    }
                } else if key.starts_with("Raw profile type") {
                    continue;
                } else if let Some(f) = rules::finding("PNG", &key.replace(' ', ""), &text) {
                    r.add(f);
                } else if !text.trim().is_empty() {
                    r.add(rules::custom(
                        &format!("PNG {key}"),
                        "Text note",
                        &text,
                        crate::report::Category::Other,
                        crate::report::Severity::Yellow,
                    ));
                }
            }
            b"eXIf" => {
                if let Some(ex) = exif::parse(c.data) {
                    exif::report(&ex, "EXIF", r);
                }
            }
            b"tIME" if c.data.len() == 7 => {
                let y = u16::from_be_bytes([c.data[0], c.data[1]]);
                let v = format!(
                    "{y}-{:02}-{:02} {:02}:{:02}",
                    c.data[2], c.data[3], c.data[4], c.data[5]
                );
                if let Some(f) = rules::finding("PNG", "ModifyDate", &v) {
                    r.add(f);
                }
            }
            k if !is_kept(k) && !is_known_metadata(k) => {
                let name = String::from_utf8_lossy(k).into_owned();
                r.add(rules::custom(
                    &format!("PNG {name}"),
                    "Extra data block",
                    &format!("{name} chunk, {} bytes", c.data.len()),
                    crate::report::Category::Other,
                    crate::report::Severity::Yellow,
                ));
            }
            _ => {}
        }
    }
    if let Some(last) = chunks.last() {
        if complete && d.len() > last.end + 16 {
            r.add(rules::hidden(
                "PNG trailer",
                "Data after the end of the image",
                &format!("{} bytes", d.len() - last.end),
            ));
        }
    }
}

/// ImageMagick's "Raw profile" text: "\nexif\n   <len>\n<hex...>".
fn raw_profile(text: &str) -> Option<Vec<u8>> {
    let mut lines = text.trim_start().lines();
    lines.next()?;
    let len: usize = lines.next()?.trim().parse().ok()?;
    let hex: String = lines
        .collect::<String>()
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect();
    let bytes: Vec<u8> = (0..hex.len() / 2)
        .filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
        .collect();
    (bytes.len() >= len.min(MAX_TEXT)).then(|| bytes[..len.min(bytes.len())].to_vec())
}

pub fn clean(d: &[u8]) -> Result<Vec<u8>, CleanError> {
    let (chunks, _) = chunks(d);
    if chunks.is_empty() || &chunks[0].kind != b"IHDR" {
        return Err(CleanError::Damaged);
    }
    let mut out = Vec::with_capacity(d.len());
    out.extend_from_slice(SIG);
    let mut has_end = false;
    for c in &chunks {
        if !is_kept(&c.kind) {
            continue;
        }
        if &c.kind == b"iCCP" {
            // The profile name is free text: replace it, keep the colour data.
            let Some(nul) = c.data.iter().position(|&b| b == 0) else {
                continue;
            };
            let mut body = b"ICC Profile\0".to_vec();
            body.extend_from_slice(&c.data[nul + 1..]);
            write_chunk(&mut out, b"iCCP", &body);
            continue;
        }
        out.extend_from_slice(&d[c.start..c.end]);
        has_end |= &c.kind == b"IEND";
    }
    if !has_end {
        out.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
    }
    Ok(out)
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    let mut crc = crc32(0xFFFF_FFFF, kind);
    crc = crc32(crc, body);
    out.extend_from_slice(&(crc ^ 0xFFFF_FFFF).to_be_bytes());
}

fn crc32(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    #[test]
    fn crc_matches_iend() {
        let mut v = Vec::new();
        super::write_chunk(&mut v, b"IEND", &[]);
        assert_eq!(&v[8..], &[0xAE, 0x42, 0x60, 0x82]);
    }
}
