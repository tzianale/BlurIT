//! A small, forgiving XMP reader: walks the XML tags and reports the properties the rules
//! know about. Not a full XML parser; it only needs to find names and their text.

use crate::report::{Gps, Report};
use crate::rules;

const MAX_TAGS: usize = 20_000;

/// Properties found in an XMP packet, as (local name, value).
pub fn properties(xml: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut rest = xml;
    let mut tags = 0;
    while let Some(lt) = rest.find('<') {
        let text = &rest[..lt];
        if !text.trim().is_empty() {
            if let Some(owner) = stack.iter().rev().find(|n| !is_structural(n)) {
                push(&mut out, owner, &unescape(text.trim()));
            }
        }
        rest = &rest[lt + 1..];
        tags += 1;
        if tags > MAX_TAGS {
            break;
        }
        if rest.starts_with("!--") {
            rest = rest.find("-->").map_or("", |i| &rest[i + 3..]);
            continue;
        }
        if rest.starts_with('?') || rest.starts_with('!') {
            rest = rest.find('>').map_or("", |i| &rest[i + 1..]);
            continue;
        }
        let Some(gt) = find_tag_end(rest) else { break };
        let tag = &rest[..gt];
        rest = &rest[gt + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            let name = local(name.trim());
            if let Some(pos) = stack.iter().rposition(|n| *n == name) {
                stack.truncate(pos);
            }
            continue;
        }
        let self_closing = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let (name, attrs) = match tag.find(|c: char| c.is_whitespace()) {
            Some(i) => (&tag[..i], &tag[i..]),
            None => (tag, ""),
        };
        let name = local(name);
        if name == "History" {
            push(&mut out, "History", "editing steps recorded");
        }
        for (k, v) in attributes(attrs) {
            if k.starts_with("xmlns") || k.starts_with("rdf:") || k.starts_with("xml:") {
                continue;
            }
            // Attributes of rdf:li or rdf:Description belong to the property that holds them.
            let key = local(&k);
            push(&mut out, &key, &unescape(&v));
        }
        if !self_closing {
            stack.push(name);
        }
    }
    out
}

fn push(out: &mut Vec<(String, String)>, name: &str, value: &str) {
    if out.len() < 500 && !value.is_empty() {
        out.push((name.to_string(), value.to_string()));
    }
}

fn is_structural(n: &str) -> bool {
    matches!(
        n,
        "li" | "Seq" | "Bag" | "Alt" | "Description" | "RDF" | "xmpmeta" | "xapmeta"
    )
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_string()
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"') | (None, '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

fn attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim().to_string();
        let after = rest[eq + 1..].trim_start();
        let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let body = &after[1..];
        let Some(end) = body.find(q) else { break };
        out.push((key, body[..end].to_string()));
        rest = &body[end + 1..];
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#xA;", "\n")
        .replace("&amp;", "&")
}

/// XMP GPS values look like "47,22.302N" or "47,22,18.12N".
fn coord(v: &str) -> Option<f64> {
    let v = v.trim();
    let hemi = v.chars().last()?;
    let nums: Vec<f64> = v[..v.len() - hemi.len_utf8()]
        .split(',')
        .map(|p| p.trim().parse().ok())
        .collect::<Option<_>>()?;
    let deg = match nums.as_slice() {
        [d, m] => d + m / 60.0,
        [d, m, s] => d + m / 60.0 + s / 3600.0,
        _ => return None,
    };
    Some(if matches!(hemi, 'S' | 'W') { -deg } else { deg })
}

/// Report the findings of an XMP packet.
pub fn report(xml: &str, source: &str, r: &mut Report) {
    let props = properties(xml);
    let (mut lat, mut lon) = (None, None);
    for (k, v) in &props {
        match k.as_str() {
            "GPSLatitude" => lat = coord(v),
            "GPSLongitude" => lon = coord(v),
            _ => {}
        }
        if let Some(f) = rules::finding(source, k, v) {
            r.add(f);
        }
    }
    if let (Some(lat), Some(lon)) = (lat, lon) {
        if lat.abs() <= 90.0 && lon.abs() <= 180.0 {
            r.gps.get_or_insert(Gps { lat, lon });
        }
    }
}

/// Find an XMP packet inside arbitrary bytes (used for PDF, WebP, HEIC).
pub fn find_packet(data: &[u8]) -> Option<&str> {
    let start = find(data, b"<x:xmpmeta").or_else(|| find(data, b"<x:xapmeta"))?;
    let rel_end =
        find(&data[start..], b"</x:xmpmeta>").or_else(|| find(&data[start..], b"</x:xapmeta>"))?;
    std::str::from_utf8(&data[start..start + rel_end + 12]).ok()
}

pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_elements_attributes_and_lists() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF><rdf:Description
            xmp:CreatorTool="Photoshop" exif:GPSLatitude="47,22.302N" exif:GPSLongitude="8,32.34E">
            <dc:creator><rdf:Seq><rdf:li>Alexis &amp; Co</rdf:li></rdf:Seq></dc:creator>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let p = properties(xml);
        assert!(p.contains(&("CreatorTool".into(), "Photoshop".into())));
        assert!(p.contains(&("creator".into(), "Alexis & Co".into())));
        let mut r = Report::new("test");
        report(xml, "XMP", &mut r);
        let g = r.gps.unwrap();
        assert!((g.lat - 47.3717).abs() < 1e-3 && (g.lon - 8.539).abs() < 1e-3);
    }

    #[test]
    fn survives_garbage() {
        for s in [
            "<",
            "<a b=\"",
            "<<<>>>",
            "<a></b></a>",
            "<!-- ",
            "<x:xmpmeta",
        ] {
            let _ = properties(s);
        }
    }
}
