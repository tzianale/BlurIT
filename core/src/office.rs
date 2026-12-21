//! Word, Excel and PowerPoint files (OOXML: a ZIP of XML parts).
//!
//! Reported: document properties, comments and their authors, tracked changes, editing
//! session IDs, preview thumbnails, speaker notes, hidden sheets, rows, columns and slides.
//!
//! Cleaning rewrites the package: properties emptied, tracked changes accepted (deleted
//! text removed, inserted text kept), comments and their anchors removed, speaker notes
//! blanked, thumbnail removed. Hidden sheets, rows, columns and slides can't be removed
//! safely (formulas and links may point at them), so they stay reported.

use std::io::{Cursor, Read, Write};

use crate::report::{Category, Report, Severity};
use crate::rules;
use crate::xmp;
use crate::CleanError;

const MAX_ENTRIES: usize = 10_000;
const MAX_TOTAL: u64 = 512 << 20;

pub struct Package {
    pub kind: &'static str,
    pub parts: Vec<(String, Vec<u8>)>,
}

pub fn is_zip(d: &[u8]) -> bool {
    d.starts_with(b"PK\x03\x04")
}

/// Read an OOXML package. None if it's not a Word/Excel/PowerPoint file.
pub fn read(d: &[u8]) -> Option<Package> {
    let mut z = zip::ZipArchive::new(Cursor::new(d)).ok()?;
    if z.len() > MAX_ENTRIES {
        return None;
    }
    let mut parts = Vec::new();
    let mut total = 0u64;
    for i in 0..z.len() {
        let mut f = z.by_index(i).ok()?;
        if f.is_dir() {
            continue;
        }
        let name = f.name().ok()?.to_string();
        let budget = MAX_TOTAL.saturating_sub(total);
        let mut buf = Vec::new();
        (&mut f).take(budget + 1).read_to_end(&mut buf).ok()?;
        total += buf.len() as u64;
        if total > MAX_TOTAL {
            return None;
        }
        parts.push((name, buf));
    }
    let has = |p: &str| parts.iter().any(|(n, _)| n.starts_with(p));
    if !has("[Content_Types].xml") {
        return None;
    }
    let kind = if has("word/") {
        "Word"
    } else if has("xl/") {
        "Excel"
    } else if has("ppt/") {
        "PowerPoint"
    } else {
        return None;
    };
    Some(Package { kind, parts })
}

fn s(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Text inside every <tag>…</tag> (any prefix).
fn texts(xml: &str, local: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = find_tag(rest, local) {
        let after = &rest[i..];
        let Some(gt) = after.find('>') else { break };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let end = body.find("</").unwrap_or(body.len());
        out.push(body[..end].to_string());
        rest = &body[end..];
        if out.len() > 1000 {
            break;
        }
    }
    out
}

/// Position of the next start tag with this local name (`<x:name` + space, `>` or `/`).
fn find_tag(xml: &str, local: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = xml[from..].find('<').map(|i| i + from) {
        let rest = &xml[i + 1..];
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        let name = &rest[..name_end];
        if !name.starts_with('/')
            && !name.starts_with('?')
            && !name.starts_with('!')
            && name.rsplit(':').next() == Some(local)
        {
            return Some(i);
        }
        from = i + 1;
    }
    None
}

fn attr_values(xml: &str, attr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let pat = format!("{attr}=\"");
    let mut rest = xml;
    while let Some(i) = rest.find(&pat) {
        let ok = i == 0 || rest[..i].ends_with(char::is_whitespace);
        let body = &rest[i + pat.len()..];
        let end = body.find('"').unwrap_or(body.len());
        if ok {
            out.push(body[..end].to_string());
        }
        rest = &body[end..];
        if out.len() > 1000 {
            break;
        }
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn add_names(r: &mut Report, source: &str, names: impl IntoIterator<Item = String>) {
    let mut seen = Vec::new();
    for n in names {
        let n = unescape(&n);
        if n.trim().is_empty() || seen.contains(&n) {
            continue;
        }
        if let Some(f) = rules::finding(source, "Author", &n) {
            r.add(f);
        }
        seen.push(n);
    }
}

fn sample(texts: &[String]) -> String {
    let joined = texts
        .iter()
        .map(|t| unescape(t))
        .collect::<Vec<_>>()
        .join(" ");
    joined.trim().to_string()
}

pub fn analyze(p: &Package, r: &mut Report) {
    r.cleanable = true;
    for (name, data) in &p.parts {
        let xml = s(data);
        match name.as_str() {
            "docProps/core.xml" => {
                for (k, v) in xmp::properties(&xml) {
                    if k == "revision" && matches!(v.trim(), "0" | "1") {
                        continue;
                    }
                    let k = if k == "description" {
                        "Description".to_string()
                    } else {
                        k
                    };
                    if let Some(f) = rules::finding("Office", &k, &unescape(&v)) {
                        r.add(f);
                    }
                }
            }
            "docProps/app.xml" => {
                for (k, v) in xmp::properties(&xml) {
                    let v = unescape(&v);
                    match k.as_str() {
                        "TotalTime" if v.trim() == "0" => {}
                        "Template" | "HyperlinkBase" if !v.trim().is_empty() => {
                            r.add(rules::custom(
                                &format!("Office {k}"),
                                "File path or link",
                                &v,
                                Category::Identity,
                                Severity::Yellow,
                            ))
                        }
                        _ => {
                            if let Some(f) = rules::finding("Office", &k, &v) {
                                r.add(f);
                            }
                        }
                    }
                }
            }
            "docProps/custom.xml" => {
                for (k, v) in attr_values(&xml, "name").into_iter().zip(
                    texts(&xml, "lpwstr")
                        .into_iter()
                        .chain(std::iter::repeat(String::new())),
                ) {
                    r.add(rules::custom(
                        &format!("Office custom {k}"),
                        "Custom property",
                        &format!("{k}: {}", unescape(&v)),
                        Category::Other,
                        Severity::Yellow,
                    ));
                }
            }
            n if n.starts_with("docProps/thumbnail") => {
                r.add(rules::custom(
                    "Office thumbnail",
                    "Preview image",
                    "picture of the first page, saved by the app",
                    Category::Other,
                    Severity::Yellow,
                ));
            }
            // Word
            "word/comments.xml" => {
                let t = texts(&xml, "t");
                if !t.is_empty() {
                    r.add(rules::hidden("Word comments", "Comments", &sample(&t)));
                }
                add_names(r, "Word comment", attr_values(&xml, "w:author"));
            }
            "word/people.xml" => add_names(r, "Word people", attr_values(&xml, "w15:author")),
            "word/settings.xml" if xml.contains("<w:rsids>") => {
                r.add(rules::custom(
                    "Word rsids",
                    "Editing session IDs",
                    "IDs that link the editing sessions of this file",
                    Category::Software,
                    Severity::Yellow,
                ));
            }
            n if n.starts_with("word/") && n.ends_with(".xml") && is_word_body(n) => {
                let dels = texts(&xml, "delText");
                if find_tag(&xml, "del").is_some()
                    || find_tag(&xml, "ins").is_some()
                    || find_tag(&xml, "moveFrom").is_some()
                {
                    let v = if dels.is_empty() {
                        "insertions and edits are recorded".to_string()
                    } else {
                        format!("deleted text: {}", sample(&dels))
                    };
                    r.add(rules::hidden("Word tracked changes", "Tracked changes", &v));
                    add_names(r, "Word change", attr_values(&xml, "w:author"));
                }
            }
            // Excel
            "xl/workbook.xml" => {
                for tag in sheet_tags(&xml) {
                    if tag.contains("state=\"hidden\"") || tag.contains("state=\"veryHidden\"") {
                        let name = attr_values(&tag, "name").pop().unwrap_or_default();
                        r.add(rules::hidden(
                            "Excel hidden sheet",
                            "Hidden sheet",
                            &unescape(&name),
                        ));
                    }
                }
            }
            n if n.starts_with("xl/comments") || n.starts_with("xl/threadedComments/") => {
                let t = texts(&xml, "t");
                if !t.is_empty() || !texts(&xml, "text").is_empty() {
                    r.add(rules::hidden(
                        "Excel comments",
                        "Comments",
                        &sample(if t.is_empty() { &[] } else { &t }),
                    ));
                }
                add_names(r, "Excel comment", texts(&xml, "author"));
            }
            n if n.starts_with("xl/persons/") => {
                add_names(r, "Excel people", attr_values(&xml, "displayName"))
            }
            n if n.starts_with("xl/worksheets/sheet")
                && (xml.contains(" hidden=\"1\"") || xml.contains(" hidden=\"true\"")) =>
            {
                let num = name
                    .trim_start_matches("xl/worksheets/sheet")
                    .trim_end_matches(".xml");
                r.add(rules::hidden(
                    "Excel hidden cells",
                    "Hidden rows or columns",
                    &format!("in sheet {num}"),
                ));
            }
            // PowerPoint
            n if n.starts_with("ppt/notesSlides/notesSlide") && n.ends_with(".xml") => {
                let t: Vec<String> = texts(&xml, "t")
                    .into_iter()
                    .filter(|t| !t.trim().is_empty() && t.trim().parse::<u32>().is_err())
                    .collect();
                if !t.is_empty() {
                    r.add(rules::hidden(
                        "PowerPoint notes",
                        "Speaker notes",
                        &sample(&t),
                    ));
                }
            }
            n if n.starts_with("ppt/comments/") => {
                let t = texts(&xml, "text");
                if !t.is_empty() {
                    r.add(rules::hidden(
                        "PowerPoint comments",
                        "Comments",
                        &sample(&t),
                    ));
                }
            }
            "ppt/commentAuthors.xml" => {
                add_names(r, "PowerPoint comment", attr_values(&xml, "name"))
            }
            n if n.starts_with("ppt/authors") => {
                add_names(r, "PowerPoint comment", attr_values(&xml, "name"))
            }
            n if n.starts_with("ppt/slides/slide") && n.ends_with(".xml") => {
                if let Some(i) = find_tag(&xml, "sld") {
                    let tag = &xml[i..i + xml[i..].find('>').unwrap_or(0)];
                    if tag.contains("show=\"0\"") || tag.contains("show=\"false\"") {
                        let num = name
                            .trim_start_matches("ppt/slides/slide")
                            .trim_end_matches(".xml");
                        r.add(rules::hidden(
                            "PowerPoint hidden slide",
                            "Hidden slide",
                            &format!("slide {num}"),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
}

fn is_word_body(n: &str) -> bool {
    n == "word/document.xml"
        || n.starts_with("word/header")
        || n.starts_with("word/footer")
        || n == "word/footnotes.xml"
        || n == "word/endnotes.xml"
}

fn sheet_tags(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = find_tag(rest, "sheet") {
        let end = rest[i..].find('>').map(|e| i + e + 1).unwrap_or(rest.len());
        out.push(rest[i..end].to_string());
        rest = &rest[end..];
    }
    out
}

// ---------- XML editing helpers ----------

/// End of the start tag at `i` (index after '>') and whether it is self-closing.
fn tag_end(xml: &str, i: usize) -> Option<(usize, bool)> {
    let mut q: Option<char> = None;
    for (j, c) in xml[i..].char_indices() {
        match (q, c) {
            (None, '"') | (None, '\'') => q = Some(c),
            (Some(x), c) if c == x => q = None,
            (None, '>') => return Some((i + j + 1, xml[i..i + j].ends_with('/'))),
            _ => {}
        }
    }
    None
}

fn qname_at(xml: &str, i: usize) -> &str {
    let rest = &xml[i + 1..];
    let e = rest
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(rest.len());
    &rest[..e]
}

/// Find the matching end of the element starting at `i`; returns (content start, content end, element end).
fn element_span(xml: &str, i: usize) -> Option<(usize, usize, usize)> {
    let qname = qname_at(xml, i).to_string();
    let (open_end, selfc) = tag_end(xml, i)?;
    if selfc {
        return Some((open_end, open_end, open_end));
    }
    let close = format!("</{qname}>");
    let mut depth = 1;
    let mut p = open_end;
    while depth > 0 {
        let next_close = xml[p..].find(&close).map(|x| x + p)?;
        // Nested elements with the same name.
        let mut q = p;
        while let Some(o) = xml[q..next_close].find(&format!("<{qname}")).map(|x| x + q) {
            let after = xml
                .as_bytes()
                .get(o + 1 + qname.len())
                .copied()
                .unwrap_or(b'>');
            if matches!(after, b' ' | b'>' | b'/' | b'\n' | b'\t' | b'\r') {
                if let Some((_, sc)) = tag_end(xml, o) {
                    if !sc {
                        depth += 1;
                    }
                }
            }
            q = o + 1;
        }
        depth -= 1;
        if depth == 0 {
            return Some((open_end, next_close, next_close + close.len()));
        }
        p = next_close + close.len();
    }
    None
}

/// Remove every element with this local name, with its content.
pub fn remove_elements(xml: &str, local: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(i) = find_tag(rest, local) {
        let Some((_, _, end)) = element_span(rest, i) else {
            break;
        };
        out.push_str(&rest[..i]);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Replace every element with this local name by its content.
pub fn unwrap_elements(xml: &str, local: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml.to_string();
    loop {
        let Some(i) = find_tag(&rest, local) else {
            break;
        };
        let Some((cs, ce, end)) = element_span(&rest, i) else {
            break;
        };
        out.push_str(&rest[..i]);
        let inner = rest[cs..ce].to_string();
        rest = format!("{inner}{}", &rest[end..]);
    }
    out.push_str(&rest);
    out
}

/// Remove attributes whose name starts with `prefix` (e.g. "w:rsid").
fn remove_attrs(xml: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    let pat = format!(" {prefix}");
    while let Some(i) = rest.find(&pat) {
        let after = &rest[i + 1..];
        let Some(eq) = after.find("=\"") else { break };
        if after[..eq].contains(|c: char| c.is_whitespace() || c == '>' || c == '<') {
            out.push_str(&rest[..i + 1]);
            rest = &rest[i + 1..];
            continue;
        }
        let vstart = i + 1 + eq + 2;
        let Some(vend) = rest[vstart..].find('"') else {
            break;
        };
        out.push_str(&rest[..i]);
        rest = &rest[vstart + vend + 1..];
    }
    out.push_str(rest);
    out
}

/// The part with only its root element, emptied: `<?xml ...?><root attrs/>`.
fn empty_root(xml: &str) -> String {
    let mut i = 0;
    loop {
        let Some(o) = xml[i..].find('<').map(|x| x + i) else {
            return xml.to_string();
        };
        let next = xml.as_bytes().get(o + 1).copied();
        if next == Some(b'?') || next == Some(b'!') {
            i = o + 1;
            continue;
        }
        let Some((end, selfc)) = tag_end(xml, o) else {
            return xml.to_string();
        };
        let open = &xml[o..end];
        let open = if selfc {
            open.to_string()
        } else {
            format!("{}/>", &open[..open.len() - 1])
        };
        return format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{open}");
    }
}

/// Replace the text of every <a:t> with nothing.
fn blank_text(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(i) = find_tag(rest, "t") {
        let Some((cs, ce, end)) = element_span(rest, i) else {
            break;
        };
        out.push_str(&rest[..cs]);
        out.push_str(&rest[ce..end]);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn remove_relationships(xml: &str, drop: impl Fn(&str) -> bool) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(i) = find_tag(rest, "Relationship") {
        let Some((end, _)) = tag_end(rest, i) else {
            break;
        };
        let tag = &rest[i..end];
        out.push_str(&rest[..i]);
        if !drop(tag) {
            out.push_str(tag);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn remove_overrides(xml: &str, removed: &[String]) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(i) = find_tag(rest, "Override") {
        let Some((end, _)) = tag_end(rest, i) else {
            break;
        };
        let tag = &rest[i..end];
        out.push_str(&rest[..i]);
        let part = attr_values(tag, "PartName").pop().unwrap_or_default();
        if !removed.iter().any(|r| part.trim_start_matches('/') == r) {
            out.push_str(tag);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

pub fn clean(p: &Package) -> Result<Vec<u8>, CleanError> {
    let mut parts: Vec<(String, Vec<u8>)> = p.parts.clone();
    let mut removed: Vec<String> = Vec::new();

    // Excel comment parts are linked from sheets: unlink and remove them.
    let comment_part = |n: &str| {
        n.starts_with("xl/comments")
            || n.starts_with("xl/drawings/vmlDrawing")
            || n.starts_with("xl/threadedComments/")
    };
    for (name, _) in &parts {
        if comment_part(name)
            || name.starts_with("docProps/thumbnail")
            || name.starts_with("xl/persons/")
        {
            removed.push(name.clone());
        }
    }

    for (name, data) in parts.iter_mut() {
        let xml = s(data);
        let new = match name.as_str() {
            "docProps/core.xml" | "docProps/app.xml" | "docProps/custom.xml" => {
                Some(empty_root(&xml))
            }
            "word/comments.xml"
            | "word/commentsExtended.xml"
            | "word/commentsIds.xml"
            | "word/commentsExtensible.xml"
            | "word/people.xml" => Some(empty_root(&xml)),
            "word/settings.xml" => Some(remove_attrs(&remove_elements(&xml, "rsids"), "w:rsid")),
            n if n.starts_with("word/") && n.ends_with(".xml") && is_word_body(n) => {
                let mut x = xml.clone();
                for tag in [
                    "del",
                    "moveFrom",
                    "rPrChange",
                    "pPrChange",
                    "sectPrChange",
                    "tblPrChange",
                    "trPrChange",
                    "tcPrChange",
                    "numberingChange",
                    "moveFromRangeStart",
                    "moveFromRangeEnd",
                    "moveToRangeStart",
                    "moveToRangeEnd",
                    "commentRangeStart",
                    "commentRangeEnd",
                    "commentReference",
                ] {
                    x = remove_elements(&x, tag);
                }
                for tag in ["ins", "moveTo"] {
                    x = unwrap_elements(&x, tag);
                }
                Some(remove_attrs(&x, "w:rsid"))
            }
            n if n.starts_with("word/") && n.ends_with(".xml") => {
                Some(remove_attrs(&xml, "w:rsid"))
            }
            n if n.starts_with("xl/worksheets/sheet") => {
                Some(remove_elements(&xml, "legacyDrawing"))
            }
            n if n.starts_with("xl/worksheets/_rels/")
                || n == "_rels/.rels"
                || n.starts_with("xl/_rels/") =>
            {
                Some(remove_relationships(&xml, |t| {
                    let target = attr_values(t, "Target").pop().unwrap_or_default();
                    let typ = attr_values(t, "Type").pop().unwrap_or_default();
                    typ.ends_with("/comments")
                        || typ.ends_with("/vmlDrawing")
                        || typ.ends_with("/threadedComment")
                        || typ.ends_with("/person")
                        || target.contains("thumbnail")
                }))
            }
            n if n.starts_with("ppt/notesSlides/notesSlide") && n.ends_with(".xml") => {
                Some(blank_text(&xml))
            }
            n if n.starts_with("ppt/comments/")
                || n == "ppt/commentAuthors.xml"
                || n.starts_with("ppt/authors") =>
            {
                Some(empty_root(&xml))
            }
            "[Content_Types].xml" => Some(remove_overrides(&xml, &removed)),
            _ => None,
        };
        if let Some(x) = new {
            *data = x.into_bytes();
        }
    }
    parts.retain(|(n, _)| !removed.contains(n));

    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    // [Content_Types].xml first, as Office writes it.
    parts.sort_by_key(|(n, _)| n != "[Content_Types].xml");
    for (name, data) in &parts {
        w.start_file(name.as_str(), opts)
            .map_err(|_| CleanError::Damaged)?;
        w.write_all(data).map_err(|_| CleanError::Damaged)?;
    }
    let out = w.finish().map_err(|_| CleanError::Damaged)?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_editing() {
        let x = r#"<w:p><w:ins w:id="1" w:author="A"><w:r><w:t>new</w:t></w:r></w:ins><w:del w:author="A"><w:r><w:delText>old</w:delText></w:r></w:del><w:r w:rsidR="00AB"><w:t>x</w:t></w:r></w:p>"#;
        let y = remove_elements(x, "del");
        let y = unwrap_elements(&y, "ins");
        let y = remove_attrs(&y, "w:rsid");
        assert_eq!(
            y,
            "<w:p><w:r><w:t>new</w:t></w:r><w:r><w:t>x</w:t></w:r></w:p>"
        );
        assert_eq!(
            empty_root("<?xml version=\"1.0\"?><a:b x=\"1\"><c/></a:b>")
                .lines()
                .last(),
            Some("<a:b x=\"1\"/>")
        );
        assert_eq!(
            blank_text("<a:p><a:t>secret</a:t></a:p>"),
            "<a:p><a:t></a:t></a:p>"
        );
        // Nested same-name elements.
        assert_eq!(remove_elements("<a><b><b>1</b></b>2</a>", "b"), "<a>2</a>");
    }
}
