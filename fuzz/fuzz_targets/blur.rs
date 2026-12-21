//! Any bytes: decoding a photo and blurring areas in it must return, never panic.
//! The first 16 bytes pick two areas, so odd boxes (outside, negative, huge) are covered.
#![no_main]
use blurit_core::blur::{blur, Area, Kind};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() < 16 {
        return;
    }
    let (head, img) = data.split_at(16);
    let v = |i: usize| i16::from_le_bytes([head[i], head[i + 1]]) as f32;
    let areas = [
        Area { x: v(0), y: v(2), w: v(4), h: v(6), kind: Kind::Face, score: 1.0 },
        Area { x: v(8), y: v(10), w: v(12), h: v(14), kind: Kind::Plate, score: 1.0 },
    ];
    let _ = blur(img, &areas);
});
