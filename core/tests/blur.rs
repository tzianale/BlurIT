use blurit_core::blur::{blur, detect, Area, Kind};
use blurit_core::{analyze, report::Score};

fn sample(p: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../samples/{p}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn finds_both_faces() {
    let d = detect(&sample("blur/people.jpg")).unwrap();
    let faces: Vec<_> = d.areas.iter().filter(|a| a.kind == Kind::Face).collect();
    assert_eq!(faces.len(), 2, "{:?}", d.areas);
    // The two officers stand left and right of the middle, heads in the upper half.
    assert!(faces.iter().any(|a| a.x + a.w / 2.0 < 800.0));
    assert!(faces.iter().any(|a| a.x + a.w / 2.0 > 800.0));
    assert!(faces.iter().all(|a| a.y < 600.0));
}

#[test]
fn finds_plates() {
    for f in ["blur/taxi.jpg", "blur/truck.jpg"] {
        let d = detect(&sample(f)).unwrap();
        let plates: Vec<_> = d.areas.iter().filter(|a| a.kind == Kind::Plate).collect();
        assert!(!plates.is_empty(), "{f}: {:?}", d.areas);
        // Both plates sit low on the front of the vehicle.
        assert!(
            plates.iter().any(|a| a.y > 900.0 && a.w > a.h),
            "{f}: {plates:?}"
        );
    }
}

#[test]
fn nothing_in_plain_photos() {
    for f in ["jpeg/clean.jpg", "jpeg/full.jpg", "png/text.png"] {
        assert!(detect(&sample(f)).unwrap().areas.is_empty(), "{f}");
    }
}

#[test]
fn blur_hides_only_the_chosen_areas_and_drops_metadata() {
    let src = sample("blur/people.jpg");
    let d = detect(&src).unwrap();
    let keep = d.areas[0];
    let out = blur(&src, &d.areas[1..]).unwrap();
    assert_eq!(
        analyze(&out).score,
        Score::Green,
        "{:?}",
        analyze(&out).findings
    );
    let a = image::load_from_memory(&src).unwrap().to_rgb8();
    let b = image::load_from_memory(&out).unwrap().to_rgb8();
    assert_eq!(a.dimensions(), b.dimensions());
    let diff = |r: &Area| {
        let mut s = 0u64;
        let mut n = 0u64;
        for y in r.y as u32..(r.y + r.h) as u32 {
            for x in r.x as u32..(r.x + r.w) as u32 {
                for c in 0..3 {
                    s += (a.get_pixel(x, y)[c] as i32 - b.get_pixel(x, y)[c] as i32).unsigned_abs()
                        as u64;
                }
                n += 3;
            }
        }
        s as f64 / n as f64
    };
    assert!(diff(&d.areas[1]) > 8.0, "blurred face barely changed");
    assert!(diff(&keep) < 4.0, "unticked face changed: {}", diff(&keep));
}

#[test]
fn orientation_is_applied() {
    // A sideways photo with an EXIF Orientation of 6 is detected and written upright.
    let src = sample("jpeg/rotated.jpg");
    let d = detect(&src).unwrap();
    assert_eq!((d.width, d.height), (480, 640));
    let out = blur(&src, &[]).unwrap();
    let img = image::load_from_memory(&out).unwrap();
    assert_eq!((img.width(), img.height()), (d.width, d.height));
}

#[test]
fn not_a_photo_or_damaged() {
    assert!(detect(&sample("pdf/info.pdf")).is_err());
    assert!(detect(b"\xFF\xD8\xFF\xE0\x00\x10JFIF").is_err());
    assert!(blur(b"\x89PNG\r\n\x1a\n", &[]).is_err());
}

#[test]
fn finds_text_once() {
    // The phone number and web address painted on the truck's side.
    let d = detect(&sample("blur/truck.jpg")).unwrap();
    let text: Vec<_> = d.areas.iter().filter(|a| a.kind == Kind::Text).collect();
    assert!(
        text.iter()
            .any(|a| a.x > 1050.0 && a.x < 1200.0 && a.y > 620.0 && a.y < 720.0),
        "{text:?}"
    );
    // A plate is reported as a plate, not again as text.
    let d = detect(&sample("blur/taxi.jpg")).unwrap();
    let plate = d.areas.iter().find(|a| a.kind == Kind::Plate).unwrap();
    assert!(
        !d.areas
            .iter()
            .any(|a| a.kind == Kind::Text && (a.y - plate.y).abs() < plate.h),
        "{:?}",
        d.areas
    );
}
