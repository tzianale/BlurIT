//! PDF: document info, XMP, attachments, comments, earlier saved versions, and text the
//! reader can't see (invisible text, text drawn under a black box).
//!
//! Cleaning rewrites the file through lopdf as a single version, without the info
//! dictionary, XMP, app private data, attachments and sticky-note comments, and with
//! hidden text removed from the page content.

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::report::{Category, Report, Severity};
use crate::rules;
use crate::xmp;
use crate::CleanError;

const MAX_STREAM: usize = 32 << 20;

pub fn is_pdf(d: &[u8]) -> bool {
    xmp::find(&d[..d.len().min(1024)], b"%PDF-").is_some()
}

fn text(o: &Object) -> String {
    match o {
        Object::String(b, _) => decode_text(b),
        Object::Name(n) => String::from_utf8_lossy(n).into_owned(),
        Object::Integer(i) => i.to_string(),
        Object::Real(r) => r.to_string(),
        _ => String::new(),
    }
}

/// PDF text strings: UTF-16BE with a byte-order mark, else PDFDocEncoding (~Latin-1).
fn decode_text(b: &[u8]) -> String {
    if b.starts_with(&[0xFE, 0xFF]) {
        let u: Vec<u16> = b[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&u)
    } else if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&b[3..]).into_owned()
    } else {
        b.iter().map(|&c| c as char).collect()
    }
}

fn deref<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Object> {
    doc.dereference(o).ok().map(|(_, o)| o)
}

fn name_of(dict: &Dictionary, k: &[u8]) -> Option<Vec<u8>> {
    dict.get(k)
        .ok()
        .and_then(|o| o.as_name().ok())
        .map(|n| n.to_vec())
}

// The analyzer and the cleaner recognise things with the same tests, so whatever is
// reported is also what gets removed.

fn is_xmp_stream(s: &Stream) -> bool {
    s.dict.has_type(b"Metadata") || name_of(&s.dict, b"Subtype").as_deref() == Some(b"XML")
}

fn is_attachment(dict: &Dictionary) -> bool {
    dict.has(b"EF") && (name_of(dict, b"Type").as_deref() == Some(b"Filespec") || dict.has(b"F"))
}

fn is_annot(dict: &Dictionary) -> bool {
    name_of(dict, b"Type").as_deref() == Some(b"Annot")
        || (dict.has(b"Rect") && dict.has(b"Subtype"))
}

/// Annotations a person writes on (highlights, notes, stamps...): their /Contents and
/// /RC hold the comment text. Links and form fields don't.
fn is_markup(dict: &Dictionary) -> bool {
    is_annot(dict)
        && !matches!(
            name_of(dict, b"Subtype").as_deref(),
            Some(b"Link") | Some(b"Widget")
        )
}

/// Annotations that are notes rather than page content: sticky notes and attachments.
fn is_note(dict: &Dictionary) -> bool {
    is_annot(dict)
        && matches!(
            name_of(dict, b"Subtype").as_deref(),
            Some(b"Text") | Some(b"Popup") | Some(b"FileAttachment")
        )
}

/// How many times the file was saved: each incremental update adds an %%EOF.
fn versions(d: &[u8]) -> usize {
    let mut n = 0;
    let mut rest = d;
    while let Some(i) = xmp::find(rest, b"%%EOF") {
        n += 1;
        rest = &rest[i + 5..];
    }
    // A trailing %%EOF followed by only whitespace is the normal end.
    n
}

fn info_key(k: &str) -> &str {
    match k {
        "Creator" => "CreatorTool", // the app that made the original, not a person
        "Producer" => "Producer",
        "CreationDate" => "CreateDate",
        "ModDate" => "ModifyDate",
        other => other,
    }
}

pub fn analyze(d: &[u8], r: &mut Report) {
    let doc = match Document::load_mem(d) {
        Ok(doc) => doc,
        Err(_) => {
            r.notes
                .push("The PDF structure is damaged; it can't be checked or cleaned.".into());
            return;
        }
    };
    if doc.is_encrypted() {
        r.notes
            .push("This PDF is encrypted, so BlurIt can't check or clean it.".into());
        return;
    }
    r.cleanable = true;

    if let Some(info) = doc
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|o| deref(&doc, o))
        .and_then(|o| o.as_dict().ok())
    {
        for (k, v) in info.iter() {
            let key = String::from_utf8_lossy(k).into_owned();
            let value = text(deref(&doc, v).unwrap_or(v));
            if value.trim().is_empty() {
                continue;
            }
            let f = rules::finding("PDF", info_key(&key), &value).unwrap_or_else(|| {
                rules::custom(
                    &format!("PDF {key}"),
                    "Text note",
                    &value,
                    Category::Other,
                    Severity::Yellow,
                )
            });
            r.add(f);
        }
    }

    let n = versions(d);
    if n > 1 {
        r.add(rules::hidden(
            "PDF revisions",
            "Earlier versions of the document",
            &format!(
                "{n} saved versions are inside; older ones can hold deleted text or old details"
            ),
        ));
    }

    for obj in doc.objects.values() {
        match obj {
            Object::Stream(s) if is_xmp_stream(s) => {
                if let Ok(c) = s
                    .decompressed_content_with_limit(MAX_STREAM)
                    .or_else(|_| Ok::<_, ()>(s.content.clone()))
                {
                    xmp::report(&String::from_utf8_lossy(&c), "XMP", r);
                }
            }
            Object::Dictionary(dict) | Object::Stream(Stream { dict, .. }) => {
                report_dict(&doc, dict, r)
            }
            _ => {}
        }
    }

    for (_, page) in doc.get_pages() {
        if let Ok(content) = doc.get_page_content_with_limit(page, MAX_STREAM) {
            if let Ok(c) = Content::decode(&content) {
                let h = hidden_text(&c.operations);
                for i in h.invisible.iter().take(3) {
                    r.add(rules::hidden(
                        "PDF invisible text",
                        "Invisible text",
                        &op_text(&c.operations[*i]),
                    ));
                }
                for i in h.covered.iter().take(3) {
                    r.add(rules::hidden(
                        "PDF covered text",
                        "Text under a black box",
                        &op_text(&c.operations[*i]),
                    ));
                }
            }
        }
    }
}

fn report_dict(doc: &Document, dict: &Dictionary, r: &mut Report) {
    if is_attachment(dict) {
        let file = dict
            .get(b"UF")
            .or_else(|_| dict.get(b"F"))
            .map(text)
            .unwrap_or_default();
        r.add(rules::hidden(
            "PDF attachment",
            "Attached file",
            if file.is_empty() {
                "an embedded file"
            } else {
                &file
            },
        ));
    }
    if dict.has(b"PieceInfo") {
        r.add(rules::custom(
            "PDF PieceInfo",
            "Editing data from the creating app",
            "private application data",
            Category::Software,
            Severity::Yellow,
        ));
    }
    if is_annot(dict) {
        if let Ok(t) = dict.get(b"T") {
            let v = text(deref(doc, t).unwrap_or(t));
            if let Some(f) = rules::finding("PDF comment", "Author", &v) {
                r.add(f);
            }
        }
        if is_markup(dict) {
            for key in [b"Contents".as_slice(), b"RC"] {
                if let Ok(c) = dict.get(key) {
                    let v = text(deref(doc, c).unwrap_or(c));
                    if let Some(f) = rules::finding("PDF comment", "Comment", &v) {
                        r.add(f);
                    }
                }
            }
        }
    }
}

// ---------- Hidden text in page content ----------

#[derive(Clone, Copy)]
struct M([f64; 6]);

impl M {
    const ID: M = M([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    fn mul(self, o: M) -> M {
        let (a, b) = (self.0, o.0);
        M([
            a[0] * b[0] + a[1] * b[2],
            a[0] * b[1] + a[1] * b[3],
            a[2] * b[0] + a[3] * b[2],
            a[2] * b[1] + a[3] * b[3],
            a[4] * b[0] + a[5] * b[2] + b[4],
            a[4] * b[1] + a[5] * b[3] + b[5],
        ])
    }
    fn apply(self, x: f64, y: f64) -> (f64, f64) {
        let m = self.0;
        (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
    }
    fn translate(x: f64, y: f64) -> M {
        M([1.0, 0.0, 0.0, 1.0, x, y])
    }
}

#[derive(Clone, Copy)]
struct State {
    ctm: M,
    mode: i64,
    black: bool,
    leading: f64,
}

pub struct Hidden {
    pub invisible: Vec<usize>,
    pub covered: Vec<usize>,
}

fn nums(op: &Operation) -> Vec<f64> {
    op.operands
        .iter()
        .filter_map(|o| o.as_float_f64().ok())
        .collect()
}

fn op_text(op: &Operation) -> String {
    let mut s = String::new();
    for o in &op.operands {
        match o {
            Object::String(b, _) => s.push_str(&decode_text(b)),
            Object::Array(a) => {
                for x in a {
                    if let Object::String(b, _) = x {
                        s.push_str(&decode_text(b));
                    }
                }
            }
            _ => {}
        }
    }
    if s.trim().is_empty() {
        "(encoded text)".into()
    } else {
        s
    }
}

/// Find text-showing operations a reader can't see.
pub fn hidden_text(ops: &[Operation]) -> Hidden {
    let mut st = State {
        ctm: M::ID,
        mode: 0,
        black: true,
        leading: 0.0,
    };
    let mut stack: Vec<State> = Vec::new();
    let (mut tm, mut tlm) = (M::ID, M::ID);
    let mut path: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mut texts: Vec<(usize, f64, f64)> = Vec::new(); // op index, x, y (page space)
    let mut boxes: Vec<(usize, f64, f64, f64, f64)> = Vec::new(); // op index, x0, y0, x1, y1
    let mut invisible = Vec::new();

    for (i, op) in ops.iter().enumerate() {
        let n = nums(op);
        match op.operator.as_str() {
            "q" => {
                if stack.len() < 64 {
                    stack.push(st)
                }
            }
            "Q" => st = stack.pop().unwrap_or(st),
            "cm" if n.len() == 6 => st.ctm = M([n[0], n[1], n[2], n[3], n[4], n[5]]).mul(st.ctm),
            "Tr" if !n.is_empty() => st.mode = n[0] as i64,
            "TL" if !n.is_empty() => st.leading = n[0],
            "g" if n.len() == 1 => st.black = n[0] < 0.1,
            "rg" if n.len() == 3 => st.black = n.iter().all(|v| *v < 0.1),
            "k" if n.len() == 4 => st.black = n[3] > 0.9 || n[..3].iter().all(|v| *v > 0.9),
            "sc" | "scn" if !n.is_empty() => {
                st.black = match n.len() {
                    1 => n[0] < 0.1,
                    3 => n.iter().all(|v| *v < 0.1),
                    4 => n[3] > 0.9,
                    _ => false,
                }
            }
            "BT" => {
                tm = M::ID;
                tlm = M::ID;
            }
            "Tm" if n.len() == 6 => {
                tlm = M([n[0], n[1], n[2], n[3], n[4], n[5]]);
                tm = tlm;
            }
            "Td" | "TD" if n.len() == 2 => {
                if op.operator == "TD" {
                    st.leading = -n[1];
                }
                tlm = M::translate(n[0], n[1]).mul(tlm);
                tm = tlm;
            }
            "T*" => {
                tlm = M::translate(0.0, -st.leading).mul(tlm);
                tm = tlm;
            }
            "Tj" | "TJ" | "'" | "\"" => {
                if op.operator != "Tj" && op.operator != "TJ" {
                    tlm = M::translate(0.0, -st.leading).mul(tlm);
                    tm = tlm;
                }
                let (x, y) = tm.mul(st.ctm).apply(0.0, 0.0);
                if st.mode == 3 || st.mode == 7 {
                    invisible.push(i);
                } else {
                    texts.push((i, x, y));
                }
            }
            "re" if n.len() == 4 => {
                let pts = [
                    (n[0], n[1]),
                    (n[0] + n[2], n[1]),
                    (n[0], n[1] + n[3]),
                    (n[0] + n[2], n[1] + n[3]),
                ]
                .map(|(x, y)| st.ctm.apply(x, y));
                let xs = pts.map(|p| p.0);
                let ys = pts.map(|p| p.1);
                path.push((
                    xs.iter().cloned().fold(f64::MAX, f64::min),
                    ys.iter().cloned().fold(f64::MAX, f64::min),
                    xs.iter().cloned().fold(f64::MIN, f64::max),
                    ys.iter().cloned().fold(f64::MIN, f64::max),
                ));
            }
            "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                if st.black {
                    for p in path.drain(..) {
                        // Ignore hairlines and page-sized backgrounds' edges: a box must have area.
                        if p.2 - p.0 > 2.0 && p.3 - p.1 > 2.0 && boxes.len() < 10_000 {
                            boxes.push((i, p.0, p.1, p.2, p.3));
                        }
                    }
                }
                path.clear();
            }
            "n" | "S" | "s" => path.clear(),
            _ => {}
        }
    }
    let covered = texts
        .iter()
        .filter(|(i, x, y)| {
            boxes.iter().any(|(bi, x0, y0, x1, y1)| {
                bi > i && x >= x0 && x <= x1 && *y >= y0 - 2.0 && y <= y1
            })
        })
        .map(|(i, _, _)| *i)
        .collect();
    Hidden { invisible, covered }
}

// ---------- Cleaning ----------

pub fn clean(d: &[u8]) -> Result<Vec<u8>, CleanError> {
    let mut doc = Document::load_mem(d).map_err(|_| CleanError::Damaged)?;
    if doc.is_encrypted() {
        return Err(CleanError::CannotRemove(
            "the PDF is encrypted, so BlurIt can't rewrite it".into(),
        ));
    }
    doc.trailer.remove(b"Info");
    doc.trailer.remove(b"ID");

    if let Ok(cat) = doc.catalog_mut() {
        cat.remove(b"Metadata");
        cat.remove(b"PieceInfo");
        if let Ok(Object::Dictionary(names)) = cat.get_mut(b"Names") {
            names.remove(b"EmbeddedFiles");
        }
    }
    // Names may be a reference.
    let names_ref = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"Names").ok())
        .and_then(|o| o.as_reference().ok());
    if let Some(id) = names_ref {
        if let Ok(names) = doc.get_dictionary_mut(id) {
            names.remove(b"EmbeddedFiles");
        }
    }

    // Every object, tested the same way the analyzer tests it.
    let ids: Vec<ObjectId> = doc.objects.keys().cloned().collect();
    let mut dropped: Vec<ObjectId> = Vec::new();
    for id in &ids {
        let Some(obj) = doc.objects.get_mut(id) else {
            continue;
        };
        if let Object::Stream(st) = obj {
            if is_xmp_stream(st) || st.dict.has_type(b"EmbeddedFile") {
                *obj = Object::Null;
                continue;
            }
        }
        if let Object::Dictionary(dict) | Object::Stream(Stream { dict, .. }) = obj {
            dict.remove(b"Metadata");
            dict.remove(b"PieceInfo");
            if is_attachment(dict) {
                dict.remove(b"EF");
                dict.remove(b"RF");
            }
            if is_note(dict) {
                dropped.push(*id);
            } else if is_annot(dict) {
                for k in [b"T".as_slice(), b"M", b"CreationDate", b"NM"] {
                    dict.remove(k);
                }
                if is_markup(dict) {
                    dict.remove(b"Contents");
                    dict.remove(b"RC");
                }
            }
        }
    }
    for (_, page) in doc.get_pages() {
        let annots = doc
            .get_dictionary(page)
            .ok()
            .and_then(|p| p.get(b"Annots").ok())
            .cloned();
        let list = match annots {
            Some(Object::Array(a)) => Some((None, a)),
            Some(Object::Reference(r)) => doc
                .get_object(r)
                .ok()
                .and_then(|o| o.as_array().ok())
                .map(|a| (Some(r), a.clone())),
            _ => None,
        };
        if let Some((holder, list)) = list {
            let kept: Vec<Object> = list
                .into_iter()
                .filter(|o| {
                    !o.as_reference()
                        .map(|r| dropped.contains(&r))
                        .unwrap_or(false)
                })
                .collect();
            match holder {
                Some(r) => {
                    if let Ok(o) = doc.get_object_mut(r) {
                        *o = Object::Array(kept);
                    }
                }
                None => {
                    if let Ok(p) = doc.get_dictionary_mut(page) {
                        p.set("Annots", Object::Array(kept));
                    }
                }
            }
        }
    }

    // Hidden text: rewrite page content without it.
    for (_, page) in doc.get_pages() {
        let Ok(content) = doc.get_page_content_with_limit(page, MAX_STREAM) else {
            continue;
        };
        let Ok(c) = Content::decode(&content) else {
            continue;
        };
        let h = hidden_text(&c.operations);
        if h.invisible.is_empty() && h.covered.is_empty() {
            continue;
        }
        let drop: std::collections::HashSet<usize> =
            h.invisible.iter().chain(&h.covered).cloned().collect();
        let ops: Vec<Operation> = c
            .operations
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !drop.contains(i))
            .map(|(_, o)| o)
            .collect();
        let bytes = Content { operations: ops }
            .encode()
            .map_err(|_| CleanError::Damaged)?;
        let mut s = Stream::new(Dictionary::new(), bytes);
        let _ = s.compress();
        let id = doc.add_object(Object::Stream(s));
        if let Ok(p) = doc.get_dictionary_mut(page) {
            p.set("Contents", Object::Reference(id));
        }
    }

    for id in dropped {
        doc.objects.insert(id, Object::Null);
    }
    // Metadata streams and embedded files are now unreferenced: drop them.
    doc.prune_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|_| CleanError::Damaged)?;
    Ok(out)
}
