//! Find faces and licence plates in a photo and hide them, locally.
//!
//! Models (bundled, run with tract): YuNet face detector (MIT) and LPD-YuNet licence-plate
//! detector (Apache-2.0), both from the OpenCV model zoo. The photo is checked whole and
//! in four overlapping tiles, so small faces in large photos are found too.
//!
//! Faces get a coarse mosaic; plates are filled with one colour, because pixelated text
//! can sometimes be recovered. The output is re-encoded (pixels change) and has no metadata.

use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use image::{DynamicImage, GenericImageView, ImageFormat, RgbImage};
use serde::{Deserialize, Serialize};
use tract_onnx::prelude::*;

use crate::{exif, jpeg};

static FACE_MODEL: &[u8] = include_bytes!("../../models/face_yunet_2023mar.onnx");
static PLATE_MODEL: &[u8] = include_bytes!("../../models/plate_lpd_yunet_2023mar.onnx");
static TEXT_MODEL: &[u8] = include_bytes!("../../models/text_ppocrv3_2023may.onnx");
const TEXT_SIZE: usize = 736; // PP-OCR detector input (letterboxed square)

const WORK_MAX: u32 = 1600;
const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 64_000_000; // 64 MP
const MAX_ALLOC: u64 = 512 * 1024 * 1024; // detection runs on a copy at most this big
const FACE_SCORE: f32 = 0.6;
const PLATE_SCORE: f32 = 0.45;
const NMS_IOU: f32 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Face,
    Plate,
    Text,
}

/// A box in the photo as it is displayed (orientation applied), in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub kind: Kind,
    #[serde(default)]
    pub score: f32,
}

#[derive(Debug, Serialize)]
pub struct Detection {
    pub width: u32,
    pub height: u32,
    pub areas: Vec<Area>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BlurError {
    NotAPhoto,
    Model(String),
}

impl std::fmt::Display for BlurError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlurError::NotAPhoto => write!(f, "blurring works on JPEG and PNG photos"),
            BlurError::Model(e) => write!(f, "the detector failed: {e}"),
        }
    }
}

type Plan = Arc<TypedRunnableModel>;

fn load(bytes: &[u8]) -> TractResult<Plan> {
    onnx()
        .model_for_read(&mut Cursor::new(bytes))?
        .into_optimized()?
        .into_runnable()
}

fn load_text() -> TractResult<Plan> {
    let fact = f32::fact([1, 3, TEXT_SIZE, TEXT_SIZE]);
    onnx()
        .model_for_read(&mut Cursor::new(TEXT_MODEL))?
        .with_input_fact(0, fact.into())?
        .into_optimized()?
        .into_runnable()
}

fn models() -> Result<&'static (Plan, Plan, Plan), BlurError> {
    static M: OnceLock<Result<(Plan, Plan, Plan), String>> = OnceLock::new();
    M.get_or_init(|| {
        let f = load(FACE_MODEL).map_err(|e| e.to_string())?;
        let p = load(PLATE_MODEL).map_err(|e| e.to_string())?;
        let t = load_text().map_err(|e| e.to_string())?;
        Ok((f, p, t))
    })
    .as_ref()
    .map_err(|e| BlurError::Model(e.clone()))
}

/// Decode a JPEG or PNG and turn it upright (EXIF orientation).
pub fn decode(d: &[u8]) -> Result<(DynamicImage, ImageFormat), BlurError> {
    let fmt = if jpeg::is_jpeg(d) {
        ImageFormat::Jpeg
    } else if crate::png::is_png(d) {
        ImageFormat::Png
    } else {
        return Err(BlurError::NotAPhoto);
    };
    // A damaged or hostile header can claim a huge size: refuse it before allocating.
    let mut reader = image::ImageReader::with_format(Cursor::new(d), fmt);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let img = reader.decode().map_err(|_| BlurError::NotAPhoto)?;
    if img.width() as u64 * img.height() as u64 > MAX_PIXELS {
        return Err(BlurError::NotAPhoto);
    }
    let o = if fmt == ImageFormat::Jpeg {
        jpeg_orientation(d)
    } else {
        1
    };
    Ok((orient(img, o), fmt))
}

fn jpeg_orientation(d: &[u8]) -> u16 {
    let Some(i) = crate::xmp::find(&d[..d.len().min(128 * 1024)], b"Exif\0\0") else {
        return 1;
    };
    exif::parse(&d[i + 6..])
        .and_then(|e| e.orientation)
        .unwrap_or(1)
}

fn orient(img: DynamicImage, o: u16) -> DynamicImage {
    match o {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// NCHW float tensor, BGR, values 0..255, from an RGB image already at the model's size.
fn tensor_bgr(img: &RgbImage, w: usize, h: usize) -> Tensor {
    let mut data = vec![0f32; 3 * w * h];
    for (x, y, p) in img.enumerate_pixels() {
        let (x, y) = (x as usize, y as usize);
        if x >= w || y >= h {
            continue;
        }
        let i = y * w + x;
        data[i] = p[2] as f32;
        data[w * h + i] = p[1] as f32;
        data[2 * w * h + i] = p[0] as f32;
    }
    Tensor::from_shape(&[1, 3, h, w], &data).expect("shape matches data")
}

fn out_f32(t: &TValue) -> Result<Vec<f32>, BlurError> {
    t.to_plain_array_view::<f32>()
        .map(|a| a.iter().copied().collect())
        .map_err(|e| BlurError::Model(e.to_string()))
}

/// YuNet: 640x640 input (letterboxed), outputs per stride 8/16/32.
fn faces(plan: &Plan, img: &RgbImage) -> Result<Vec<Area>, BlurError> {
    const S: u32 = 640;
    let scale = S as f32 / img.width().max(img.height()) as f32;
    let (w, h) = (
        ((img.width() as f32 * scale) as u32).max(1),
        ((img.height() as f32 * scale) as u32).max(1),
    );
    let small = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
    let mut canvas = RgbImage::new(S, S);
    image::imageops::replace(&mut canvas, &small, 0, 0);
    let out = plan
        .run(tvec!(
            tensor_bgr(&canvas, S as usize, S as usize).into_tvalue()
        ))
        .map_err(|e| BlurError::Model(e.to_string()))?;
    // Output order: cls_8,16,32, obj_8,16,32, bbox_8,16,32, kps_8,16,32.
    let mut found = Vec::new();
    for (k, stride) in [8usize, 16, 32].into_iter().enumerate() {
        let cls = out_f32(&out[k])?;
        let obj = out_f32(&out[3 + k])?;
        let bbox = out_f32(&out[6 + k])?;
        let cols = S as usize / stride;
        for idx in 0..cls.len().min(obj.len()).min(bbox.len() / 4) {
            let score = (cls[idx].clamp(0.0, 1.0) * obj[idx].clamp(0.0, 1.0)).sqrt();
            if score < FACE_SCORE {
                continue;
            }
            let (r, c) = ((idx / cols) as f32, (idx % cols) as f32);
            let s = stride as f32;
            let cx = (c + bbox[idx * 4]) * s;
            let cy = (r + bbox[idx * 4 + 1]) * s;
            let bw = bbox[idx * 4 + 2].exp() * s;
            let bh = bbox[idx * 4 + 3].exp() * s;
            found.push(Area {
                x: (cx - bw / 2.0) / scale,
                y: (cy - bh / 2.0) / scale,
                w: bw / scale,
                h: bh / scale,
                kind: Kind::Face,
                score,
            });
        }
    }
    Ok(found)
}

/// LPD-YuNet: 320x240 input (stretched), prior boxes, four corner points per plate.
fn plates(plan: &Plan, img: &RgbImage) -> Result<Vec<Area>, BlurError> {
    const W: usize = 320;
    const H: usize = 240;
    let small = image::imageops::resize(
        img,
        W as u32,
        H as u32,
        image::imageops::FilterType::Triangle,
    );
    let out = plan
        .run(tvec!(tensor_bgr(&small, W, H).into_tvalue()))
        .map_err(|e| BlurError::Model(e.to_string()))?;
    let (loc, conf, iou) = (out_f32(&out[0])?, out_f32(&out[1])?, out_f32(&out[2])?);
    let priors = plate_priors(W, H);
    let (sx, sy) = (
        img.width() as f32 / W as f32,
        img.height() as f32 / H as f32,
    );
    let mut found = Vec::new();
    for (i, p) in priors.iter().enumerate() {
        if i * 14 + 14 > loc.len() || i * 2 + 2 > conf.len() || i >= iou.len() {
            break;
        }
        let score = (conf[i * 2 + 1] * iou[i].clamp(0.0, 1.0)).max(0.0).sqrt();
        if score < PLATE_SCORE {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for k in [4usize, 6, 10, 12] {
            let x = (p[0] + loc[i * 14 + k] * 0.1 * p[2]) * W as f32;
            let y = (p[1] + loc[i * 14 + k + 1] * 0.1 * p[3]) * H as f32;
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        found.push(Area {
            x: x0 * sx,
            y: y0 * sy,
            w: (x1 - x0) * sx,
            h: (y1 - y0) * sy,
            kind: Kind::Plate,
            score,
        });
    }
    Ok(found)
}

/// PP-OCRv3 text detector (DB): a per-pixel text probability map, turned into boxes
/// around connected regions, each grown a little as DB's "unclip" step does.
fn text(plan: &Plan, img: &RgbImage) -> Result<Vec<Area>, BlurError> {
    const S: usize = TEXT_SIZE;
    const MEAN: [f32; 3] = [123.675, 116.28, 103.53];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];
    let scale = S as f32 / img.width().max(img.height()) as f32;
    let (w, h) = (
        ((img.width() as f32 * scale) as usize).clamp(1, S),
        ((img.height() as f32 * scale) as usize).clamp(1, S),
    );
    let small = image::imageops::resize(
        img,
        w as u32,
        h as u32,
        image::imageops::FilterType::Triangle,
    );
    // BGR, normalised channel by channel as the reference pipeline does; padding stays 0.
    let mut data = vec![0f32; 3 * S * S];
    for (x, y, p) in small.enumerate_pixels() {
        let i = y as usize * S + x as usize;
        for (c, v) in [p[2], p[1], p[0]].into_iter().enumerate() {
            data[c * S * S + i] = (v as f32 - MEAN[c]) / (255.0 * STD[c]);
        }
    }
    let input =
        Tensor::from_shape(&[1, 3, S, S], &data).map_err(|e| BlurError::Model(e.to_string()))?;
    let out = plan
        .run(tvec!(input.into_tvalue()))
        .map_err(|e| BlurError::Model(e.to_string()))?;
    let prob = out_f32(&out[0])?;
    if prob.len() < S * S {
        return Err(BlurError::Model("unexpected text map size".into()));
    }

    let mut seen = vec![false; S * S];
    let mut stack = Vec::new();
    let mut found = Vec::new();
    for start in 0..S * S {
        let (sx, sy) = (start % S, start / S);
        if seen[start] || sx >= w || sy >= h || prob[start] <= 0.3 {
            continue;
        }
        // One region: bounding box, size and mean probability.
        let (mut x0, mut y0, mut x1, mut y1) = (sx, sy, sx, sy);
        let (mut n, mut sum) = (0usize, 0f32);
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % S, i / S);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            n += 1;
            sum += prob[i];
            let mut push = |j: usize| {
                if !seen[j] && prob[j] > 0.3 && j % S < w && j / S < h {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < S {
                push(i + 1);
            }
            if y > 0 {
                push(i - S);
            }
            if y + 1 < S {
                push(i + S);
            }
        }
        let score = sum / n as f32;
        let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
        if n < 8 || score < 0.5 || bw.min(bh) < 3.0 {
            continue;
        }
        // Unclip: grow by area * ratio / perimeter on every side.
        let d = bw * bh * 1.5 / (2.0 * (bw + bh));
        found.push(Area {
            x: (x0 as f32 - d) / scale,
            y: (y0 as f32 - d) / scale,
            w: (bw + 2.0 * d) / scale,
            h: (bh + 2.0 * d) / scale,
            kind: Kind::Text,
            score,
        });
        if found.len() >= 300 {
            break;
        }
    }
    Ok(found)
}

fn plate_priors(w: usize, h: usize) -> Vec<[f32; 4]> {
    let min_sizes: [&[f32]; 4] = [
        &[10.0, 16.0, 24.0],
        &[32.0, 48.0],
        &[64.0, 96.0],
        &[128.0, 192.0, 256.0],
    ];
    let steps = [8.0f32, 16.0, 32.0, 64.0];
    let f2 = [h.div_ceil(2) / 2, w.div_ceil(2) / 2];
    let f3 = [f2[0] / 2, f2[1] / 2];
    let f4 = [f3[0] / 2, f3[1] / 2];
    let f5 = [f4[0] / 2, f4[1] / 2];
    let f6 = [f5[0] / 2, f5[1] / 2];
    let mut out = Vec::new();
    for (k, f) in [f3, f4, f5, f6].iter().enumerate() {
        for i in 0..f[0] {
            for j in 0..f[1] {
                for &m in min_sizes[k] {
                    out.push([
                        (j as f32 + 0.5) * steps[k] / w as f32,
                        (i as f32 + 0.5) * steps[k] / h as f32,
                        m / w as f32,
                        m / h as f32,
                    ]);
                }
            }
        }
    }
    out
}

fn iou(a: &Area, b: &Area) -> f32 {
    let ix = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let iy = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if ix <= 0.0 || iy <= 0.0 {
        return 0.0;
    }
    let inter = ix * iy;
    inter / (a.w * a.h + b.w * b.h - inter)
}

/// Keep the best box of each overlapping group; also drop boxes mostly inside a better one.
fn nms(mut v: Vec<Area>) -> Vec<Area> {
    v.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep: Vec<Area> = Vec::new();
    for a in v {
        let inside = |k: &Area| {
            let ix = (a.x + a.w).min(k.x + k.w) - a.x.max(k.x);
            let iy = (a.y + a.h).min(k.y + k.h) - a.y.max(k.y);
            ix > 0.0 && iy > 0.0 && ix * iy > 0.6 * a.w * a.h
        };
        if keep
            .iter()
            .all(|k| k.kind != a.kind || (iou(&a, k) < NMS_IOU && !inside(k)))
        {
            keep.push(a);
        }
        if keep.len() >= 200 {
            break;
        }
    }
    keep
}

/// Shape checks that drop detector noise: plates are wide and small, faces aren't huge.
fn plausible(a: &Area, width: u32, height: u32) -> bool {
    let share = (a.w * a.h) / (width as f32 * height as f32);
    match a.kind {
        Kind::Plate => (1.3..=8.0).contains(&(a.w / a.h)) && share < 0.15,
        Kind::Face => (0.4..=2.5).contains(&(a.w / a.h)) && share < 0.6,
        Kind::Text => share < 0.5,
    }
}

/// Faces and plates in the photo, in displayed-image pixels.
pub fn detect(d: &[u8]) -> Result<Detection, BlurError> {
    let (img, _) = decode(d)?;
    detect_in(&img)
}

/// Like `detect`, plus a small upright JPEG of the photo (longest side `max`) to show
/// the boxes on. The preview has no metadata.
pub fn detect_with_preview(d: &[u8], max: u32) -> Result<(Detection, Vec<u8>), BlurError> {
    let (img, _) = decode(d)?;
    let det = detect_in(&img)?;
    let small = img
        .thumbnail(max.clamp(64, 2048), max.clamp(64, 2048))
        .to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(&small)
        .map_err(|e| BlurError::Model(e.to_string()))?;
    Ok((det, out))
}

fn detect_in(img: &DynamicImage) -> Result<Detection, BlurError> {
    let (width, height) = img.dimensions();
    let (fm, pm, tm) = models()?;
    let work = if width.max(height) > WORK_MAX {
        img.thumbnail(WORK_MAX, WORK_MAX)
    } else {
        img.clone()
    }
    .to_rgb8();
    let back = width as f32 / work.width() as f32;

    // The whole photo, then four overlapping tiles for small faces and plates.
    let (ww, wh) = work.dimensions();
    let mut views = vec![(0u32, 0u32, ww, wh)];
    if ww.max(wh) >= 800 {
        let (tw, th) = ((ww as f32 * 0.6) as u32, (wh as f32 * 0.6) as u32);
        for (x, y) in [(0, 0), (ww - tw, 0), (0, wh - th), (ww - tw, wh - th)] {
            views.push((x, y, tw, th));
        }
    }
    let mut all = Vec::new();
    for (x, y, w, h) in views {
        let tile = image::imageops::crop_imm(&work, x, y, w, h).to_image();
        for mut a in faces(fm, &tile)?.into_iter().chain(plates(pm, &tile)?) {
            a.x = (a.x + x as f32) * back;
            a.y = (a.y + y as f32) * back;
            a.w *= back;
            a.h *= back;
            all.push(a);
        }
    }
    // Text: once, on the whole photo (the detector works at line level).
    for mut a in text(tm, &work)? {
        a.x *= back;
        a.y *= back;
        a.w *= back;
        a.h *= back;
        all.push(a);
    }
    let kept = nms(all);
    // A plate is also text: keep it once, as the plate.
    let covered = |t: &Area| {
        kept.iter().any(|o| {
            o.kind != Kind::Text && {
                let ix = (t.x + t.w).min(o.x + o.w) - t.x.max(o.x);
                let iy = (t.y + t.h).min(o.y + o.h) - t.y.max(o.y);
                ix > 0.0 && iy > 0.0 && ix * iy > 0.5 * t.w * t.h
            }
        })
    };
    let kept: Vec<Area> = kept
        .iter()
        .filter(|a| a.kind != Kind::Text || !covered(a))
        .copied()
        .collect();
    let areas = kept
        .into_iter()
        .filter(|a| a.w >= 4.0 && a.h >= 4.0)
        .filter(|a| plausible(a, width, height))
        .map(|mut a| {
            a.x = a.x.clamp(0.0, width as f32);
            a.y = a.y.clamp(0.0, height as f32);
            a.w = a.w.min(width as f32 - a.x);
            a.h = a.h.min(height as f32 - a.y);
            a
        })
        .collect();
    Ok(Detection {
        width,
        height,
        areas,
    })
}

/// The photo with the given areas hidden, upright, re-encoded without metadata.
pub fn blur(d: &[u8], areas: &[Area]) -> Result<Vec<u8>, BlurError> {
    let (img, fmt) = decode(d)?;
    let mut img = img.to_rgb8();
    let (iw, ih) = img.dimensions();
    for a in areas.iter().take(500) {
        // A margin around the box, so hair, ears and plate frames are covered too.
        let m = match a.kind {
            Kind::Face => 0.15,
            Kind::Plate => 0.08,
            Kind::Text => 0.04,
        };
        let x0 = (a.x - a.w * m).max(0.0) as u32;
        let y0 = (a.y - a.h * m).max(0.0) as u32;
        let x1 = ((a.x + a.w * (1.0 + m)).max(0.0) as u32).min(iw);
        let y1 = ((a.y + a.h * (1.0 + m)).max(0.0) as u32).min(ih);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        match a.kind {
            Kind::Face => mosaic(
                &mut img,
                x0,
                y0,
                x1,
                y1,
                ((x1 - x0).max(y1 - y0) / 6).max(4),
            ),
            // Pixelated text can sometimes be read back, so text gets one flat colour.
            Kind::Plate | Kind::Text => fill(&mut img, x0, y0, x1, y1),
        }
    }
    let mut out = Vec::new();
    let res = match fmt {
        ImageFormat::Png => {
            DynamicImage::ImageRgb8(img).write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        }
        _ => image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&img),
    };
    res.map_err(|e| BlurError::Model(e.to_string()))?;
    Ok(out)
}

fn mean(img: &RgbImage, x0: u32, y0: u32, x1: u32, y1: u32) -> [u8; 3] {
    let mut s = [0u64; 3];
    let mut n = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = img.get_pixel(x, y);
            for c in 0..3 {
                s[c] += p[c] as u64;
            }
            n += 1;
        }
    }
    let n = n.max(1);
    [(s[0] / n) as u8, (s[1] / n) as u8, (s[2] / n) as u8]
}

fn mosaic(img: &mut RgbImage, x0: u32, y0: u32, x1: u32, y1: u32, block: u32) {
    let mut by = y0;
    while by < y1 {
        let ey = (by + block).min(y1);
        let mut bx = x0;
        while bx < x1 {
            let ex = (bx + block).min(x1);
            let c = mean(img, bx, by, ex, ey);
            for y in by..ey {
                for x in bx..ex {
                    img.put_pixel(x, y, image::Rgb(c));
                }
            }
            bx = ex;
        }
        by = ey;
    }
}

fn fill(img: &mut RgbImage, x0: u32, y0: u32, x1: u32, y1: u32) {
    let c = mean(img, x0, y0, x1, y1);
    for y in y0..y1 {
        for x in x0..x1 {
            img.put_pixel(x, y, image::Rgb(c));
        }
    }
}
