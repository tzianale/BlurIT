//! Photoshop image resources (JPEG APP13) and the IPTC records inside them.

use crate::report::Report;
use crate::rules;

/// Report a Photoshop APP13 block: IPTC fields and embedded thumbnails.
pub fn report_photoshop(body: &[u8], r: &mut Report) {
    let Some(mut d) = body.strip_prefix(b"Photoshop 3.0\0") else {
        return;
    };
    let mut guard = 0;
    while d.len() >= 12 && d.starts_with(b"8BIM") && guard < 1000 {
        guard += 1;
        let id = u16::from_be_bytes([d[4], d[5]]);
        let name_len = d[6] as usize;
        let mut p = 7 + name_len;
        if p % 2 == 1 {
            p += 1;
        }
        let Some(sz) = d.get(p..p + 4) else { return };
        let size = u32::from_be_bytes([sz[0], sz[1], sz[2], sz[3]]) as usize;
        p += 4;
        let Some(data) = d.get(p..p.saturating_add(size)) else {
            return;
        };
        match id {
            0x0404 => report_iptc(data, r),
            0x0409 | 0x040C => r.add(rules::hidden(
                "Photoshop",
                "Embedded thumbnail",
                "Photoshop preview image",
            )),
            _ => {}
        }
        let mut next = p + size;
        if next % 2 == 1 {
            next += 1;
        }
        d = d.get(next..).unwrap_or(&[]);
    }
}

pub fn report_iptc(mut d: &[u8], r: &mut Report) {
    while d.len() >= 5 && d[0] == 0x1C {
        let (rec, ds) = (d[1], d[2]);
        let len = u16::from_be_bytes([d[3], d[4]]) as usize;
        if len & 0x8000 != 0 {
            return; // extended length: not used for text fields
        }
        let Some(v) = d.get(5..5 + len) else { return };
        if rec == 2 {
            let name = match ds {
                5 => "Title",
                25 => "Keywords",
                55 => "CreateDate",
                80 => "By-line",
                85 => "AuthorsPosition",
                90 => "City",
                92 => "Sublocation",
                95 => "Province",
                100 => "CountryCode",
                101 => "Country",
                110 => "Credit",
                115 => "Source",
                116 => "Copyright",
                120 => "Description",
                122 => "CaptionWriter",
                _ => "",
            };
            let name = if name == "Credit" {
                "Contributor"
            } else {
                name
            };
            if !name.is_empty() {
                if let Some(f) = rules::finding("IPTC", name, &String::from_utf8_lossy(v)) {
                    r.add(f);
                }
            }
        }
        d = &d[5 + len..];
    }
}
