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
