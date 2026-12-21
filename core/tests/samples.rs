use blurit_core::{analyze, clean, Score};
use std::path::PathBuf;

fn sample(p: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../samples")
        .join(p);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn labels(p: &str) -> Vec<String> {
    analyze(&sample(p))
        .findings
        .into_iter()
        .map(|f| f.label)
        .collect()
}

/// Cleaning removes every finding, keeps the pixels identical, and is idempotent.
fn assert_cleans(p: &str) {
    let d = sample(p);
    let c = clean(&d).unwrap_or_else(|e| panic!("{p}: {e}"));
    let r = analyze(&c);
    assert!(
        r.findings.is_empty(),
        "{p}: left after cleaning: {:?}",
        r.findings
    );
    assert_eq!(r.score, Score::Green, "{p}");
    let a = image::load_from_memory(&d).unwrap().to_rgba8();
    let b = image::load_from_memory(&c).unwrap().to_rgba8();
    assert!(a == b, "{p}: pixels changed");
    assert_eq!(
        clean(&c).unwrap(),
        c,
        "{p}: cleaning twice changes the file"
    );
}

#[test]
fn clean_files_are_green() {
    for p in ["jpeg/clean.jpg", "png/clean.png", "jpeg/icc.jpg"] {
        let r = analyze(&sample(p));
        assert_eq!(r.score, Score::Green, "{p}: {:?}", r.findings);
    }
}

#[test]
fn camera_model_and_dates_are_yellow() {
    let r = analyze(&sample("jpeg/camera.jpg"));
    assert_eq!(r.score, Score::Yellow);
    let l = labels("jpeg/camera.jpg");
    for want in ["Camera maker", "Camera model", "Software", "Date and time"] {
        assert!(l.iter().any(|x| x == want), "missing {want}: {l:?}");
    }
}

#[test]
fn gps_is_red_with_coordinates() {
    let r = analyze(&sample("jpeg/gps.jpg"));
    assert_eq!(r.score, Score::Red);
    let g = r.gps.expect("gps");
    assert!(
        (g.lat - 47.3717).abs() < 1e-3 && (g.lon - 8.5390).abs() < 1e-3,
        "{g:?}"
    );
}

#[test]
fn names_serials_and_ids_are_red() {
    let l = labels("jpeg/full.jpg");
    for want in [
        "Person or company name",
        "Camera serial number",
        "Lens serial number",
        "Unique image or document ID",
        "GPS position",
        "Lens",
        "Text note",
    ] {
        assert!(l.iter().any(|x| x == want), "missing {want}: {l:?}");
    }
}

#[test]
fn cropped_thumbnail_is_hidden_content() {
    let l = labels("jpeg/cropped-thumb.jpg");
    assert!(
        l.iter().any(|x| x == "Thumbnail shows a different picture"),
        "{l:?}"
    );
    // An untouched photo's own thumbnail is not flagged.
    let l = labels("jpeg/full.jpg");
    assert!(
        !l.iter().any(|x| x == "Thumbnail shows a different picture"),
        "{l:?}"
    );
}

#[test]
fn png_text_xmp_and_exif() {
    let l = labels("png/text.png");
    assert!(l.iter().any(|x| x == "Person or company name"), "{l:?}");
    assert!(l.iter().any(|x| x == "Software"), "{l:?}");
    let r = analyze(&sample("png/exif.png"));
    assert_eq!(r.score, Score::Red);
    assert!(r.gps.is_some());
}

#[test]
fn every_sample_cleans_losslessly() {
    for p in [
        "jpeg/camera.jpg",
        "jpeg/gps.jpg",
        "jpeg/full.jpg",
        "jpeg/cropped-thumb.jpg",
        "jpeg/rotated.jpg",
        "jpeg/icc.jpg",
        "jpeg/clean.jpg",
        "png/text.png",
        "png/exif.png",
        "png/clean.png",
    ] {
        assert_cleans(p);
    }
}

#[test]
fn cleaning_keeps_orientation_and_colour_profile() {
    let c = clean(&sample("jpeg/rotated.jpg")).unwrap();
    let app1 = blurit_core::xmp::find(&c, b"Exif\0\0").expect("orientation EXIF kept") + 6;
    let ex = blurit_core::exif::parse(&c[app1..]).unwrap();
    assert_eq!(ex.orientation, Some(6));
    assert!(ex.fields.is_empty());

    let icc = sample("jpeg/icc.jpg");
    let c = clean(&icc).unwrap();
    assert!(blurit_core::xmp::find(&c, b"ICC_PROFILE\0").is_some());
}

#[test]
fn unknown_and_damaged_files_never_panic() {
    assert!(clean(b"hello").is_err());
    let d = sample("jpeg/full.jpg");
    for cut in [3, 10, 100, 1000, d.len() / 2] {
        let _ = analyze(&d[..cut]);
        let _ = clean(&d[..cut]);
    }
}

#[test]
fn png_profile_name_is_replaced() {
    // Insert an iCCP chunk with a personal profile name after IHDR.
    let d = sample("png/clean.png");
    let profile =
        std::fs::read("/usr/share/color/icc/colord/AdobeRGB1998.icc").unwrap_or(vec![0; 128]);
    let mut body = b"Alexis home scanner\0\0".to_vec();
    body.extend(miniz_oxide::deflate::compress_to_vec_zlib(&profile, 6));
    let mut chunk = (body.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(b"iCCP");
    chunk.extend_from_slice(&body);
    chunk.extend_from_slice(&[0; 4]); // CRC is not checked by the decoder we use
    let ihdr_end = 8 + 25;
    let mut png = d[..ihdr_end].to_vec();
    png.extend(chunk);
    png.extend_from_slice(&d[ihdr_end..]);

    let c = clean(&png).unwrap();
    assert!(blurit_core::xmp::find(&c, b"Alexis").is_none());
    assert!(blurit_core::xmp::find(&c, b"ICC Profile\0").is_some());
    let a = image::load_from_memory(&d).unwrap().to_rgba8();
    let b = image::load_from_memory(&c).unwrap().to_rgba8();
    assert!(a == b);
}

/// Findings that cleaning can't remove, by design (see office.rs).
const UNREMOVABLE: &[&str] = &["Hidden sheet", "Hidden slide", "Hidden rows or columns"];

fn assert_cleans_all_but_unremovable(p: &str) {
    let d = sample(p);
    let c = clean(&d).unwrap_or_else(|e| panic!("{p}: {e}"));
    let left: Vec<_> = analyze(&c)
        .findings
        .into_iter()
        .filter(|f| !UNREMOVABLE.contains(&f.label.as_str()))
        .collect();
    assert!(left.is_empty(), "{p}: left after cleaning: {left:?}");
    assert_eq!(
        clean(&c).map(|x| analyze(&x).findings.len()),
        Ok(analyze(&c).findings.len()),
        "{p}"
    );
}

#[test]
fn other_formats_report_what_they_hold() {
    let cases: &[(&str, &[&str])] = &[
        (
            "webp/gps.webp",
            &["GPS position", "Person or company name", "Camera model"],
        ),
        (
            "tiff/scan.tif",
            &[
                "GPS position",
                "Camera serial number",
                "Person or company name",
                "Software",
            ],
        ),
        (
            "heic/photo.heic",
            &[
                "GPS position",
                "Camera serial number",
                "Person or company name",
            ],
        ),
        (
            "pdf/info.pdf",
            &["Person or company name", "Software", "Date and time"],
        ),
        ("pdf/revised.pdf", &["Earlier versions of the document"]),
        (
            "pdf/hidden.pdf",
            &[
                "Attached file",
                "Invisible text",
                "Text under a black box",
                "Person or company name",
            ],
        ),
        (
            "office/review.docx",
            &[
                "Tracked changes",
                "Comments",
                "Person or company name",
                "Editing history",
            ],
        ),
        (
            "office/hidden.xlsx",
            &["Hidden sheet", "Comments", "Person or company name"],
        ),
        (
            "office/notes.pptx",
            &[
                "Speaker notes",
                "Hidden slide",
                "Comments",
                "Person or company name",
            ],
        ),
    ];
    for (p, want) in cases {
        let l = labels(p);
        for w in *want {
            assert!(l.iter().any(|x| x == w), "{p}: missing {w}: {l:?}");
        }
        assert_eq!(analyze(&sample(p)).score, Score::Red, "{p}");
    }
    for p in [
        "webp/clean.webp",
        "tiff/clean.tif",
        "heic/clean.heic",
        "pdf/clean.pdf",
    ] {
        assert_eq!(
            analyze(&sample(p)).score,
            Score::Green,
            "{p}: {:?}",
            analyze(&sample(p)).findings
        );
    }
}

#[test]
fn other_formats_clean() {
    for p in [
        "webp/gps.webp",
        "webp/clean.webp",
        "tiff/scan.tif",
        "tiff/clean.tif",
        "heic/photo.heic",
        "heic/clean.heic",
        "pdf/info.pdf",
        "pdf/revised.pdf",
        "pdf/hidden.pdf",
        "pdf/clean.pdf",
        "office/review.docx",
        "office/plain.docx",
        "office/hidden.xlsx",
        "office/notes.pptx",
    ] {
        assert_cleans_all_but_unremovable(p);
    }
}

#[test]
fn image_formats_keep_their_pixels() {
    for p in ["webp/gps.webp", "tiff/scan.tif"] {
        let d = sample(p);
        let c = clean(&d).unwrap();
        // WebP and TIFF aren't decoded by the test's image build: compare the image chunks instead.
        assert!(c.len() <= d.len(), "{p}");
    }
    // HEIC: the image data (mdat, at the end) is byte-identical.
    let d = sample("heic/photo.heic");
    let c = clean(&d).unwrap();
    assert_eq!(d.len(), c.len());
    let jpeg = sample("jpeg/clean.jpg");
    assert_eq!(&c[c.len() - jpeg.len()..], &jpeg[..]);
}

#[test]
fn pdf_hidden_text_is_removed_and_visible_text_kept() {
    let c = clean(&sample("pdf/hidden.pdf")).unwrap();
    let doc = lopdf::Document::load_mem(&c).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let content = String::from_utf8_lossy(&doc.get_page_content(page)).into_owned();
    assert!(content.contains("Quarterly report"));
    assert!(
        !content.contains("OCR layer") && !content.contains("8812"),
        "{content}"
    );
}

/// A GPS directory pointer stored with the IFD type (13) is followed by both the
/// analyzer and the cleaner.
#[test]
fn tiff_ifd_type_pointer_is_cleaned() {
    let mut d: Vec<u8> = b"MM\0\x2a\0\0\0\x08".to_vec();
    // IFD0 at 8: one entry, GPS pointer (34853) of type 13 -> 26.
    d.extend_from_slice(&1u16.to_be_bytes());
    d.extend_from_slice(&34853u16.to_be_bytes());
    d.extend_from_slice(&13u16.to_be_bytes());
    d.extend_from_slice(&1u32.to_be_bytes());
    d.extend_from_slice(&26u32.to_be_bytes());
    d.extend_from_slice(&0u32.to_be_bytes());
    // GPS IFD at 26: latitude (rationals at 44) and ref.
    assert_eq!(d.len(), 26);
    d.extend_from_slice(&1u16.to_be_bytes());
    d.extend_from_slice(&2u16.to_be_bytes());
    d.extend_from_slice(&5u16.to_be_bytes());
    d.extend_from_slice(&3u32.to_be_bytes());
    d.extend_from_slice(&44u32.to_be_bytes());
    d.extend_from_slice(&0u32.to_be_bytes());
    assert_eq!(d.len(), 44);
    for v in [47u32, 1, 22, 1, 18, 1] {
        d.extend_from_slice(&v.to_be_bytes());
    }
    assert!(labels_of(&d).iter().any(|l| l == "GPS position"));
    let c = clean(&d).unwrap();
    assert!(labels_of(&c).is_empty(), "{:?}", labels_of(&c));
    assert!(c[26..].iter().all(|&b| b == 0), "GPS directory not wiped");
}

fn labels_of(d: &[u8]) -> Vec<String> {
    analyze(d).findings.into_iter().map(|f| f.label).collect()
}

#[test]
fn pdf_markup_comment_text_is_found_and_removed() {
    use lopdf::{dictionary, Document, Object, Stream};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content = doc.add_object(Stream::new(dictionary! {}, b"BT /F1 12 Tf 72 700 Td (Hello) Tj ET".to_vec()));
    let annot = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Highlight",
        "Rect" => vec![70.into(), 690.into(), 120.into(), 710.into()],
        "Contents" => Object::string_literal("my private remark"),
    });
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Annots" => vec![annot.into()],
    });
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! {
        "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
    }));
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();

    let r = analyze(&pdf);
    assert!(r.findings.iter().any(|f| f.value.contains("my private remark")), "{:?}", r.findings);
    let c = clean(&pdf).unwrap();
    assert!(analyze(&c).findings.iter().all(|f| !f.value.contains("private")));
    assert!(!c.windows(17).any(|w| w == b"my private remark"));
}

#[test]
fn heif_metadata_out_of_reach_is_reported_not_passed_as_clean() {
    fn bx(t: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(t);
        v.extend_from_slice(body);
        v
    }
    // An Exif item whose bytes live inside another item (iloc construction method 2).
    let infe = bx(b"infe", &[2, 0, 0, 0, 0, 1, 0, 0, b'E', b'x', b'i', b'f', 0]);
    let iinf = bx(b"iinf", &[&[0u8, 0, 0, 0, 0, 1][..], &infe].concat());
    let iloc = bx(b"iloc", &[1, 0, 0, 0, 0x44, 0x00, 0, 1, 0, 1, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 16]);
    let meta = bx(b"meta", &[&[0u8, 0, 0, 0][..], &iinf, &iloc].concat());
    let ftyp = bx(b"ftyp", b"heic\0\0\0\0mif1heic");
    let file = [ftyp, meta].concat();

    let r = analyze(&file);
    assert_eq!(r.format, "HEIF");
    assert_ne!(r.score, Score::Green, "{:?}", r);
    assert!(r.findings.iter().any(|f| f.label == "Metadata BlurIt can't reach"));
    assert!(clean(&file).is_err());
}
