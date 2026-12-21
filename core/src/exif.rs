//! EXIF / TIFF reader and a minimal EXIF writer.
//!
//! Shared by JPEG (APP1), PNG (eXIf), WebP (EXIF chunk), HEIC (Exif item) and TIFF files.
//! Every read is bounds-checked; IFD loops and sizes are capped so malformed input
//! can neither panic nor spin.

use crate::report::{Category, Gps, Report, Severity};
use crate::rules;

const MAX_ENTRIES: usize = 1024;
const MAX_IFDS: usize = 16;

pub struct Exif {
    pub fields: Vec<(String, String)>,
    pub gps: Option<Gps>,
    pub orientation: Option<u16>,
    /// Embedded thumbnail as (offset, length) inside the TIFF data.
    pub thumbnail: Option<(usize, usize)>,
    pub has_maker_note: bool,
    /// XMP, IPTC and Photoshop blocks stored as TIFF tags (TIFF files, sometimes EXIF).
    pub xmp: Option<String>,
    pub iptc: Option<Vec<u8>>,
    pub photoshop: Option<Vec<u8>>,
}

pub(crate) struct Tiff<'a> {
    pub d: &'a [u8],
    pub le: bool,
}

impl<'a> Tiff<'a> {
    pub fn u16(&self, o: usize) -> Option<u16> {
        let b = self.d.get(o..o.checked_add(2)?)?;
        Some(if self.le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        })
    }
    pub fn u32(&self, o: usize) -> Option<u32> {
        let b = self.d.get(o..o.checked_add(4)?)?;
        let a = [b[0], b[1], b[2], b[3]];
        Some(if self.le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub tag: u16,
    pub typ: u16,
    pub count: u32,
    /// Absolute offset of the value bytes.
    pub at: usize,
    pub len: usize,
}

pub(crate) fn type_size(t: u16) -> usize {
    match t {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        _ => 0,
    }
}

pub(crate) fn read_ifd(t: &Tiff, off: usize) -> Option<(Vec<Entry>, u32)> {
    let n = t.u16(off)? as usize;
    if n > MAX_ENTRIES {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let e = off + 2 + i * 12;
        let tag = t.u16(e)?;
        let typ = t.u16(e + 2)?;
        let count = t.u32(e + 4)?;
        let len = type_size(typ).checked_mul(count as usize)?;
        let at = if len <= 4 {
            e + 8
        } else {
            t.u32(e + 8)? as usize
        };
        if at.checked_add(len)? > t.d.len() {
            continue; // value points outside the data: skip the entry, keep the rest
        }
        out.push(Entry {
            tag,
            typ,
            count,
            at,
            len,
        });
    }
    let next = t.u32(off + 2 + n * 12).unwrap_or(0);
    Some((out, next))
}

fn tag_name(ifd: Ifd, tag: u16) -> Option<&'static str> {
    Some(match (ifd, tag) {
        (Ifd::Gps, 0x0001) => "GPSLatitudeRef",
        (Ifd::Gps, 0x0002) => "GPSLatitude",
        (Ifd::Gps, 0x0003) => "GPSLongitudeRef",
        (Ifd::Gps, 0x0004) => "GPSLongitude",
        (Ifd::Gps, 0x0006) => "GPSAltitude",
        (Ifd::Gps, 0x0014) => "GPSDestLatitude",
        (Ifd::Gps, 0x0016) => "GPSDestLongitude",
        (Ifd::Gps, 0x001B) => "GPSProcessingMethod",
        (Ifd::Gps, 0x001C) => "GPSAreaInformation",
        (Ifd::Gps, 0x001D) => "GPSDateStamp",
        (Ifd::Gps, _) => return None,
        (_, 0x010E) => "ImageDescription",
        (_, 0x010F) => "Make",
        (_, 0x0110) => "Model",
        (_, 0x0131) => "Software",
        (_, 0x0132) => "DateTime",
        (_, 0x013B) => "Artist",
        (_, 0x013C) => "HostComputer",
        (_, 0x8298) => "Copyright",
        (_, 0x9003) => "DateTimeOriginal",
        (_, 0x9004) => "DateTimeDigitized",
        (_, 0x9286) => "UserComment",
        (_, 0x9C9B) => "XPTitle",
        (_, 0x9C9C) => "XPComment",
        (_, 0x9C9D) => "XPAuthor",
        (_, 0x9C9E) => "XPKeywords",
        (_, 0x9C9F) => "XPSubject",
        (_, 0xA420) => "ImageUniqueID",
        (_, 0xA430) => "CameraOwnerName",
        (_, 0xA431) => "BodySerialNumber",
        (_, 0xA432) => "LensSpecification",
        (_, 0xA433) => "LensMake",
        (_, 0xA434) => "LensModel",
        (_, 0xA435) => "LensSerialNumber",
        (_, 0xC614) => "UniqueCameraModel",
        // Old-style tags some cameras still write in IFD0 / EXIF IFD.
        (_, 0xFDE9) => "SerialNumber",
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Ifd {
    Main,
    Exif,
    Gps,
    Thumb,
}

fn ascii(t: &Tiff, e: &Entry) -> String {
    let b = &t.d[e.at..e.at + e.len];
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

fn utf16le(b: &[u8]) -> String {
    let u: Vec<u16> = b
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&u)
        .trim_end_matches('\0')
        .to_string()
}

fn rationals(t: &Tiff, e: &Entry) -> Vec<f64> {
    (0..e.count as usize)
        .take(8)
        .filter_map(|i| {
            let n = t.u32(e.at + i * 8)? as f64;
            let d = t.u32(e.at + i * 8 + 4)? as f64;
            Some(if d == 0.0 { 0.0 } else { n / d })
        })
        .collect()
}

fn value_string(t: &Tiff, ifd: Ifd, e: &Entry) -> String {
    match (e.tag, e.typ) {
        (0x9286, _) => {
            // 8-byte character code, then text.
            let b = &t.d[e.at..e.at + e.len];
            if b.len() <= 8 {
                return String::new();
            }
            let (code, text) = b.split_at(8);
            if code.starts_with(b"UNICODE") {
                if t.le {
                    utf16le(text)
                } else {
                    let u: Vec<u16> = text
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_be_bytes([c[0], c[1]]))
                        .collect();
                    String::from_utf16_lossy(&u)
                }
            } else {
                String::from_utf8_lossy(text)
                    .trim_end_matches('\0')
                    .trim()
                    .to_string()
            }
        }
        (0x9C9B..=0x9C9F, _) => utf16le(&t.d[e.at..e.at + e.len]),
        (_, 2) => ascii(t, e),
        (_, 5) | (_, 10) => {
            let v = rationals(t, e);
            if ifd == Ifd::Gps && v.len() == 3 {
                format!("{}° {}' {:.2}\"", v[0], v[1], v[2])
            } else {
                v.iter()
                    .map(|x| format!("{x}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        }
        (_, 3) => t.u16(e.at).map(|v| v.to_string()).unwrap_or_default(),
        (_, 4) => t.u32(e.at).map(|v| v.to_string()).unwrap_or_default(),
        _ => format!("{} bytes", e.len),
    }
}

/// Parse TIFF-structured EXIF data (starting at the byte-order mark).
pub fn parse(d: &[u8]) -> Option<Exif> {
    let le = match d.get(0..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let t = Tiff { d, le };
    if t.u16(2)? != 42 {
        return None;
    }
    let mut ex = Exif {
        fields: Vec::new(),
        gps: None,
        orientation: None,
        thumbnail: None,
        has_maker_note: false,
        xmp: None,
        iptc: None,
        photoshop: None,
    };
    let mut queue: Vec<(Ifd, usize)> = vec![(Ifd::Main, t.u32(4)? as usize)];
    let mut seen: Vec<usize> = Vec::new();
    let (mut lat, mut lon, mut lat_ref, mut lon_ref) = (None, None, 'N', 'E');
    let (mut thumb_off, mut thumb_len) = (None, None);

    while let Some((ifd, off)) = queue.pop() {
        if off == 0 || seen.contains(&off) || seen.len() >= MAX_IFDS {
            continue;
        }
        seen.push(off);
        let Some((entries, next)) = read_ifd(&t, off) else {
            continue;
        };
        if ifd == Ifd::Main && next != 0 {
            queue.push((Ifd::Thumb, next as usize));
        }
        for e in &entries {
            match (ifd, e.tag) {
                (Ifd::Main | Ifd::Thumb, 0x8769) => {
                    queue.push((Ifd::Exif, t.u32(e.at).unwrap_or(0) as usize))
                }
                (Ifd::Main | Ifd::Thumb, 0x8825) => {
                    queue.push((Ifd::Gps, t.u32(e.at).unwrap_or(0) as usize))
                }
                (Ifd::Main, 0x0112) => ex.orientation = t.u16(e.at),
                (Ifd::Thumb, 0x0201) => thumb_off = t.u32(e.at),
                (Ifd::Thumb, 0x0202) => thumb_len = t.u32(e.at),
                (Ifd::Exif, 0x927C) => ex.has_maker_note = true,
                (Ifd::Main, 0x02BC) => {
                    ex.xmp = Some(String::from_utf8_lossy(&t.d[e.at..e.at + e.len]).into_owned())
                }
                (Ifd::Main, 0x83BB) => ex.iptc = Some(t.d[e.at..e.at + e.len].to_vec()),
                (Ifd::Main, 0x8649) => ex.photoshop = Some(t.d[e.at..e.at + e.len].to_vec()),
                (Ifd::Gps, 0x0001) => lat_ref = ascii(&t, e).chars().next().unwrap_or('N'),
                (Ifd::Gps, 0x0003) => lon_ref = ascii(&t, e).chars().next().unwrap_or('E'),
                (Ifd::Gps, 0x0002) => lat = dms(&rationals(&t, e)),
                (Ifd::Gps, 0x0004) => lon = dms(&rationals(&t, e)),
                _ => {}
            }
            if ifd == Ifd::Thumb {
                continue;
            }
            if let Some(name) = tag_name(ifd, e.tag) {
                if name.ends_with("Ref") {
                    continue;
                }
                let v = value_string(&t, ifd, e);
                if !v.trim().is_empty() {
                    ex.fields.push((name.to_string(), v));
                }
            }
        }
    }
    if let (Some(la), Some(lo)) = (lat, lon) {
        let la = if lat_ref == 'S' { -la } else { la };
        let lo = if lon_ref == 'W' { -lo } else { lo };
        if la.abs() <= 90.0 && lo.abs() <= 180.0 && !(la == 0.0 && lo == 0.0) {
            ex.gps = Some(Gps { lat: la, lon: lo });
        }
    }
    if let (Some(o), Some(l)) = (thumb_off, thumb_len) {
        let (o, l) = (o as usize, l as usize);
        if l > 0 && o.checked_add(l).is_some_and(|end| end <= d.len()) {
            ex.thumbnail = Some((o, l));
        }
    }
    Some(ex)
}

fn dms(v: &[f64]) -> Option<f64> {
    if v.len() < 3 || v.iter().any(|x| !x.is_finite()) {
        return None;
    }
    Some(v[0] + v[1] / 60.0 + v[2] / 3600.0)
}

/// Add the findings of parsed EXIF to a report.
pub fn report(ex: &Exif, source: &str, r: &mut Report) {
    for (name, value) in &ex.fields {
        if let Some(f) = rules::finding(source, name, value) {
            r.add(f);
        }
    }
    if ex.has_maker_note {
        r.add(rules::custom(
            &format!("{source} MakerNote"),
            "Maker notes (can hold serial numbers)",
            "camera-specific data block",
            Category::Device,
            Severity::Yellow,
        ));
    }
    if let Some(x) = &ex.xmp {
        crate::xmp::report(x, "XMP", r);
    }
    if let Some(i) = &ex.iptc {
        crate::iptc::report_iptc(i, r);
    }
    if let Some(p) = &ex.photoshop {
        let mut block = b"Photoshop 3.0\0".to_vec();
        block.extend_from_slice(p);
        crate::iptc::report_photoshop(&block, r);
    }
    if let Some(g) = ex.gps {
        r.gps.get_or_insert(g);
    }
}

/// A minimal big-endian EXIF block holding only the orientation tag.
pub fn orientation_only(o: u16) -> Vec<u8> {
    let mut v = Vec::with_capacity(26);
    v.extend_from_slice(b"MM\0\x2a\0\0\0\x08"); // header, IFD0 at 8
    v.extend_from_slice(&1u16.to_be_bytes()); // one entry
    v.extend_from_slice(&0x0112u16.to_be_bytes());
    v.extend_from_slice(&3u16.to_be_bytes()); // SHORT
    v.extend_from_slice(&1u32.to_be_bytes());
    v.extend_from_slice(&o.to_be_bytes());
    v.extend_from_slice(&[0, 0]);
    v.extend_from_slice(&0u32.to_be_bytes()); // no next IFD
    v
}
