//! JPEG: walk the segments, report metadata, and rebuild the file without it.
//!
//! Cleaning copies the compressed image data byte for byte (no re-encoding). It keeps
//! JFIF (without thumbnail), the ICC colour profile, the Adobe colour transform segment
//! and the orientation, and drops EXIF, XMP, IPTC, comments, other APPn blocks and
//! anything after the end of the image.

use crate::exif;
use crate::iptc;
use crate::report::{Category, Report, Severity};
use crate::rules;
use crate::xmp;
use crate::CleanError;

const XMP_ID: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const XMP_EXT_ID: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// A marker segment: marker, offset of the 0xFF, total length including marker.
    Segment(u8),
    /// Entropy-coded data between markers.
    Data,
    Eoi,
}

struct Part {
    kind: Kind,
    start: usize,
    end: usize,
}

/// Split a JPEG into its parts. Stops at EOI; `trailing` is what follows it.
fn parts(d: &[u8]) -> Option<(Vec<Part>, usize)> {
    if d.get(0..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut out = vec![Part {
        kind: Kind::Segment(0xD8),
        start: 0,
        end: 2,
    }];
    let mut i = 2;
    let mut in_scan = false;
    loop {
        if i >= d.len() {
            // Truncated file: treat what we have as the end.
            return Some((out, d.len()));
        }
        if d[i] != 0xFF {
            if !in_scan {
                return None;
            }
            // Entropy-coded data: scan to the next real marker.
            let start = i;
            while i + 1 < d.len() {
                if d[i] == 0xFF {
                    let m = d[i + 1];
                    // As in libjpeg: any FF xx other than stuffing, a restart or a fill
                    // byte is a marker and ends the data.
                    if m != 0x00 && !(0xD0..=0xD7).contains(&m) && m != 0xFF {
                        break;
                    }
                }
                i += 1;
            }
            if i + 1 >= d.len() {
                i = d.len();
            }
            // Fill bytes (FF FF … xx) before the marker belong to the marker, not the data:
            // otherwise dropping that marker would glue an FF onto the next data byte and
            // turn it into a new marker.
            let mut end = i;
            while end > start && d[end - 1] == 0xFF && i < d.len() {
                end -= 1;
            }
            out.push(Part {
                kind: Kind::Data,
                start,
                end,
            });
            i = end;
            continue;
        }
        // Skip fill bytes.
        let mut j = i + 1;
        while j < d.len() && d[j] == 0xFF {
            j += 1;
        }
        let Some(&m) = d.get(j) else {
            return Some((out, d.len()));
        };
        let start = i;
        i = j + 1;
        match m {
            0xD9 => {
                out.push(Part {
                    kind: Kind::Eoi,
                    start,
                    end: i,
                });
                return Some((out, i));
            }
            0x00 | 0xD0..=0xD7 | 0x01 => {
                // Stray stuffing/restart outside a scan: keep as data.
                out.push(Part {
                    kind: Kind::Data,
                    start,
                    end: i,
                });
            }
            _ => {
                let len = u16::from_be_bytes([*d.get(i)?, *d.get(i + 1)?]) as usize;
                if len < 2 {
                    return None;
                }
                let end = (i + len).min(d.len());
                out.push(Part {
                    kind: Kind::Segment(m),
                    start,
                    end,
                });
                i = end;
                if m == 0xDA {
                    in_scan = true;
                }
            }
        }
    }
}

fn payload<'a>(d: &'a [u8], p: &Part) -> &'a [u8] {
    d.get(p.start + 4..p.end).unwrap_or(&[])
}

/// Segments a clean copy keeps: what the decoder needs, plus JFIF, the colour profile and
/// Adobe's colour transform flag. Everything else is dropped.
fn is_kept(m: u8, body: &[u8]) -> bool {
    match m {
        0xC0..=0xCF | 0xDB | 0xDD | 0xDA => true, // SOFn, DHT, DAC, DQT, DRI, SOS
        0xE0 => body.starts_with(b"JFIF\0"),
        0xE2 => body.starts_with(b"ICC_PROFILE\0"),
        0xEE => body.starts_with(b"Adobe"),
        _ => false,
    }
}

pub fn is_jpeg(d: &[u8]) -> bool {
    d.len() >= 3 && d[0] == 0xFF && d[1] == 0xD8 && d[2] == 0xFF
}

pub fn analyze(d: &[u8], r: &mut Report) {
    let Some((parts, eoi_end)) = parts(d) else {
        r.notes
            .push("The JPEG structure is damaged; it can't be checked or cleaned.".into());
        return;
    };
    r.cleanable = true;
    let mut thumb: Option<&[u8]> = None;
    for p in &parts {
        let Kind::Segment(m) = p.kind else { continue };
        let body = payload(d, p);
        match m {
            0xE1 if body.starts_with(b"Exif\0\0") => {
                if let Some(ex) = exif::parse(&body[6..]) {
                    exif::report(&ex, "EXIF", r);
                    if let Some((o, l)) = ex.thumbnail {
                        thumb = body.get(6 + o..6 + o + l);
                    }
                }
            }
            0xE1 if body.starts_with(XMP_ID) => {
                if let Ok(s) = std::str::from_utf8(&body[XMP_ID.len()..]) {
                    xmp::report(s, "XMP", r);
                }
            }
            0xE1 if body.starts_with(XMP_EXT_ID) => {
                r.add(rules::custom(
                    "XMP extension",
                    "Extra XMP data",
                    "extended XMP block",
                    Category::Other,
                    Severity::Yellow,
                ));
            }
            0xED => iptc::report_photoshop(body, r),
            0xFE => {
                if let Some(f) = rules::finding("JPEG", "Comment", &String::from_utf8_lossy(body)) {
                    r.add(f);
                }
            }
            0xE2 if body.starts_with(b"MPF\0") => {
                r.add(rules::hidden(
                    "JPEG MPF",
                    "Extra images inside the file",
                    "multi-picture data (depth map, HDR or preview images)",
                ));
            }
            0xE0 if body.starts_with(b"JFXX\0") => {
                r.add(rules::hidden(
                    "JFXX",
                    "Embedded thumbnail",
                    "JFIF extension thumbnail",
                ));
            }
            0xE0 if body.starts_with(b"JFIF\0")
                && body.len() >= 14
                && body[12] as usize * body[13] as usize > 0 =>
            {
                r.add(rules::hidden(
                    "JFIF",
                    "Embedded thumbnail",
                    "JFIF thumbnail",
                ));
            }
            m if !(0xE0..=0xEF).contains(&m) && m != 0xFE && !is_kept(m, body) && m != 0xD8 => {
                r.add(rules::custom(
                    &format!("JPEG marker {m:02X}"),
                    "Extra data block",
                    &format!("segment FF{m:02X}, {} bytes", body.len()),
                    Category::Other,
                    Severity::Yellow,
                ));
            }
            0xE3..=0xEF if m != 0xEE && m != 0xED => {
                r.add(rules::custom(
                    &format!("JPEG APP{}", m - 0xE0),
                    "Extra metadata block",
                    &format!("APP{} segment, {} bytes", m - 0xE0, body.len()),
                    Category::Other,
                    Severity::Yellow,
                ));
            }
            _ => {}
        }
    }
    let trailing = d.len().saturating_sub(eoi_end);
    if trailing > 16 && d[eoi_end..].iter().any(|&b| b != 0) {
        r.add(rules::hidden(
            "JPEG trailer",
            "Data after the end of the image",
            &format!("{trailing} bytes (another image, a video or app data)"),
        ));
    }
    if let Some(t) = thumb {
        if let Some(why) = thumbnail_differs(t, d) {
            r.add(rules::hidden(
                "EXIF thumbnail",
                "Thumbnail shows a different picture",
                &why,
            ));
        }
    }
}

/// Compare the EXIF thumbnail with the main image: different shape or different content
/// means the thumbnail may show what was cropped or edited away.
pub fn thumbnail_differs(thumb: &[u8], full: &[u8]) -> Option<String> {
    let t = image::load_from_memory_with_format(thumb, image::ImageFormat::Jpeg).ok()?;
    let (fw, fh) = jpeg_size(full)?;
    let (tw, th) = (t.width() as f64, t.height() as f64);
    let ratio_t = tw / th;
    let ratio_f = fw as f64 / fh as f64;
    // Rotated thumbnails keep the sensor shape; compare both ways.
    let diff = ((ratio_t - ratio_f).abs() / ratio_f).min((1.0 / ratio_t - ratio_f).abs() / ratio_f);
    if diff > 0.05 {
        return Some(format!(
            "thumbnail is {}×{}, the image is {}×{}: it may show the uncropped original",
            tw, th, fw, fh
        ));
    }
    if (fw as u64) * (fh as u64) > 60_000_000 {
        return None;
    }
    let f = image::load_from_memory_with_format(full, image::ImageFormat::Jpeg).ok()?;
    let a = tiny(&t);
    let b = tiny(&f);
    let mean_diff: f64 = a
        .iter()
        .zip(&b)
        .map(|(x, y)| (*x as f64 - *y as f64).abs())
        .sum::<f64>()
        / a.len() as f64;
    (mean_diff > 24.0).then(|| {
        "the thumbnail's content differs from the image: it may show an earlier version".to_string()
    })
}

fn tiny(img: &image::DynamicImage) -> Vec<u8> {
    img.resize_exact(16, 12, image::imageops::FilterType::Triangle)
        .to_luma8()
        .into_raw()
}

/// Width and height from the first SOF segment.
pub fn jpeg_size(d: &[u8]) -> Option<(u32, u32)> {
    let (parts, _) = parts(d)?;
    for p in parts {
        if let Kind::Segment(m) = p.kind {
            if matches!(m, 0xC0..=0xCF) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
                let b = payload(d, &p);
                if b.len() >= 5 {
                    let h = u16::from_be_bytes([b[1], b[2]]) as u32;
                    let w = u16::from_be_bytes([b[3], b[4]]) as u32;
                    return (w > 0 && h > 0).then_some((w, h));
                }
            }
        }
    }
    None
}

pub fn clean(d: &[u8]) -> Result<Vec<u8>, CleanError> {
    let (parts, _) = parts(d).ok_or(CleanError::Damaged)?;
    let mut orientation = None;
    for p in &parts {
        if let Kind::Segment(0xE1) = p.kind {
            let body = payload(d, p);
            if body.starts_with(b"Exif\0\0") {
                orientation = exif::parse(&body[6..]).and_then(|e| e.orientation);
            }
        }
    }
    let mut out = Vec::with_capacity(d.len());
    out.extend_from_slice(&[0xFF, 0xD8]);
    let mut wrote_exif = false;
    let mut saw_eoi = false;
    for p in &parts {
        match p.kind {
            Kind::Segment(0xD8) => {}
            Kind::Segment(m) => {
                let body = payload(d, p);
                let keep = is_kept(m, body);
                if !keep {
                    continue;
                }
                if m == 0xE0 {
                    // JFIF without its thumbnail.
                    let mut seg = d[p.start..(p.start + 18).min(p.end)].to_vec();
                    if seg.len() == 18 {
                        seg[2] = 0;
                        seg[3] = 16;
                        seg[16] = 0;
                        seg[17] = 0;
                        out.extend_from_slice(&seg);
                    }
                } else {
                    out.extend_from_slice(&d[p.start..p.end]);
                }
                // Orientation goes right after JFIF (or first if there is none).
                if !wrote_exif && (m == 0xE0 || !body.starts_with(b"JFIF\0")) {
                    if let Some(o) = orientation.filter(|&o| o != 1 && o <= 8) {
                        let ex = exif::orientation_only(o);
                        let len = (2 + 6 + ex.len()) as u16;
                        if m != 0xE0 {
                            // Insert before this segment instead of after it.
                            let seg = out.split_off(out.len() - (p.end - p.start));
                            push_exif(&mut out, len, &ex);
                            out.extend_from_slice(&seg);
                        } else {
                            push_exif(&mut out, len, &ex);
                        }
                    }
                    wrote_exif = true;
                }
            }
            Kind::Data => out.extend_from_slice(&d[p.start..p.end]),
            Kind::Eoi => {
                out.extend_from_slice(&[0xFF, 0xD9]);
                saw_eoi = true;
            }
        }
    }
    if !saw_eoi {
        out.extend_from_slice(&[0xFF, 0xD9]);
    }
    Ok(out)
}

fn push_exif(out: &mut Vec<u8>, len: u16, ex: &[u8]) {
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(ex);
}
