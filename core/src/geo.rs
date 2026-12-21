//! Where a photo was taken, from data bundled with BlurIt: nearest place (GeoNames) and a
//! small map drawn from coastlines, borders and lakes (Natural Earth). No network.

use std::sync::OnceLock;

use serde::Serialize;

static PLACES_Z: &[u8] = include_bytes!("../../data/places.bin.z");
static LINES_Z: &[u8] = include_bytes!("../../data/lines.bin.z");

struct Places {
    data: Vec<u8>,
    count: usize,
    countries: Vec<String>,
    recs: usize,
    names: usize,
}

const REC: usize = 18;

struct Place {
    lat: f64,
    lon: f64,
    pop: u32,
    name: String,
    country: String,
}

fn u32le(d: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}
fn i32le(d: &[u8], i: usize) -> i32 {
    u32le(d, i) as i32
}

fn places() -> Option<&'static Places> {
    static P: OnceLock<Option<Places>> = OnceLock::new();
    P.get_or_init(|| {
        let data =
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(PLACES_Z, 64 << 20).ok()?;
        if !data.starts_with(b"BLP2") {
            return None;
        }
        let count = u32le(&data, 4) as usize;
        let nc = u32le(&data, 8) as usize;
        let mut p = 12;
        let mut countries = Vec::with_capacity(nc);
        for _ in 0..nc {
            let end = p + data[p..].iter().position(|&b| b == 0)?;
            countries.push(String::from_utf8_lossy(&data[p..end]).into_owned());
            p = end + 1;
        }
        let recs = p;
        let names = recs + count * REC;
        (names <= data.len()).then_some(Places {
            data,
            count,
            countries,
            recs,
            names,
        })
    })
    .as_ref()
}

impl Places {
    fn lat_at(&self, i: usize) -> f64 {
        i32le(&self.data, self.recs + i * REC) as f64 / 1e5
    }
    fn get(&self, i: usize) -> Place {
        let r = self.recs + i * REC;
        let d = &self.data;
        let off = self.names + u32le(d, r + 12) as usize;
        let end = off + d[off..].iter().position(|&b| b == 0).unwrap_or(0);
        let c = u16::from_le_bytes([d[r + 16], d[r + 17]]) as usize;
        Place {
            lat: i32le(d, r) as f64 / 1e5,
            lon: i32le(d, r + 4) as f64 / 1e5,
            pop: u32le(d, r + 8),
            name: String::from_utf8_lossy(&d[off..end]).into_owned(),
            country: self.countries.get(c).cloned().unwrap_or_default(),
        }
    }
    /// Index range of places with latitude in [lo, hi] (records are sorted by latitude).
    fn band(&self, lo: f64, hi: f64) -> std::ops::Range<usize> {
        let first = |x: f64| {
            let (mut a, mut b) = (0, self.count);
            while a < b {
                let m = (a + b) / 2;
                if self.lat_at(m) < x {
                    a = m + 1
                } else {
                    b = m
                }
            }
            a
        };
        first(lo)..first(hi)
    }
}

fn km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dp = p2 - p1;
    let dl = (lon2 - lon1).to_radians();
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    6371.0 * 2.0 * a.sqrt().asin()
}

#[derive(Debug, Serialize)]
pub struct Location {
    /// "Küsnacht, Switzerland"
    pub place: String,
    pub km: f64,
    /// The nearest town with 50,000+ people, if it isn't the place itself: "Zürich".
    pub town: Option<String>,
    pub town_km: Option<f64>,
    pub lat: f64,
    pub lon: f64,
    pub svg: String,
}

/// Nearest place to a point, and a map around it.
pub fn locate(lat: f64, lon: f64) -> Option<Location> {
    if !(lat.is_finite() && lon.is_finite() && lat.abs() <= 90.0 && lon.abs() <= 180.0) {
        return None;
    }
    let p = places()?;
    let mut best: Option<(f64, usize)> = None;
    let mut town: Option<(f64, usize)> = None;
    for deg in [0.5, 2.0, 10.0, 180.0] {
        for i in p.band(lat - deg, lat + deg) {
            let pl = p.get(i);
            let d = km(lat, lon, pl.lat, pl.lon);
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, i));
            }
            if pl.pop >= 50_000 && town.is_none_or(|(b, _)| d < b) {
                town = Some((d, i));
            }
        }
        if best.is_some_and(|(d, _)| d < deg * 100.0) {
            break;
        }
    }
    let (d, i) = best?;
    let pl = p.get(i);
    let (town, town_km) = match town {
        Some((td, ti)) if ti != i && td < 60.0 && !pl.name.contains(&p.get(ti).name) => {
            (Some(p.get(ti).name), Some(round1(td)))
        }
        _ => (None, None),
    };
    Some(Location {
        place: format!("{}, {}", pl.name, pl.country),
        km: round1(d),
        town,
        town_km,
        lat,
        lon,
        svg: map_svg(lat, lon, p),
    })
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

// ---------- Map ----------

const W: f64 = 320.0;
const H: f64 = 200.0;
const HALF_KM: f64 = 12.0; // half the map height

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn map_svg(lat: f64, lon: f64, p: &Places) -> String {
    let kx = lat.to_radians().cos().max(0.05) * 111.32; // km per degree of longitude
    let ky = 110.57;
    let scale = H / (2.0 * HALF_KM); // px per km
    let to_px = |la: f64, lo: f64| {
        (
            W / 2.0 + (lo - lon) * kx * scale,
            H / 2.0 - (la - lat) * ky * scale,
        )
    };
    let dlon = (W / 2.0 / scale) / kx;
    let dlat = HALF_KM / ky;
    let (x0, x1, y0, y1) = (lon - dlon, lon + dlon, lat - dlat, lat + dlat);

    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" aria-label="Map around the photo's location"><rect width="{W}" height="{H}" fill="#eef1ec"/>"##
    );
    let mut lakes = String::new();
    let mut lines = String::new();
    if let Ok(data) = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(LINES_Z, 64 << 20) {
        if data.starts_with(b"BLL1") {
            let n = u32le(&data, 4) as usize;
            let mut q = 8;
            for _ in 0..n {
                if q + 21 > data.len() {
                    break;
                }
                let kind = data[q];
                let pts = u32le(&data, q + 1) as usize;
                let bb = [
                    i32le(&data, q + 5),
                    i32le(&data, q + 9),
                    i32le(&data, q + 13),
                    i32le(&data, q + 17),
                ]
                .map(|v| v as f64 / 1e4);
                let start = q + 21;
                q = start + pts * 8;
                if q > data.len() || bb[2] < x0 || bb[0] > x1 || bb[3] < y0 || bb[1] > y1 {
                    continue;
                }
                let mut path = String::new();
                for k in 0..pts {
                    let lo = i32le(&data, start + k * 8) as f64 / 1e4;
                    let la = i32le(&data, start + k * 8 + 4) as f64 / 1e4;
                    let (x, y) = to_px(la, lo);
                    path.push_str(&format!(
                        "{}{:.1},{:.1}",
                        if k == 0 { "M" } else { "L" },
                        x,
                        y
                    ));
                }
                match kind {
                    0 => lines.push_str(&format!(r##"<path d="{path}" fill="none" stroke="#7a99b8" stroke-width="1.2"/>"##)),
                    1 => lines.push_str(&format!(r##"<path d="{path}" fill="none" stroke="#9a8f86" stroke-width="1" stroke-dasharray="4 3"/>"##)),
                    _ => lakes.push_str(&format!(r##"<path d="{path}Z" fill="#c4d9ee" stroke="#7a99b8" stroke-width="0.8"/>"##)),
                }
            }
        }
    }
    svg.push_str(&lakes);
    svg.push_str(&lines);

    // Nearby places: the biggest few in view.
    let mut near: Vec<Place> = p
        .band(y0, y1)
        .map(|i| p.get(i))
        .filter(|pl| pl.lon >= x0 && pl.lon <= x1)
        .collect();
    near.sort_by_key(|p| std::cmp::Reverse(p.pop));
    // Label boxes already used (x0, y0, x1, y1), starting with the pin.
    let mut taken: Vec<(f64, f64, f64, f64)> = vec![
        (
            W / 2.0 - 10.0,
            H / 2.0 - 10.0,
            W / 2.0 + 10.0,
            H / 2.0 + 10.0,
        ),
        (0.0, H - 26.0, 60.0, H),
        (W - 120.0, H - 14.0, W, H),
    ];
    let overlaps = |a: (f64, f64, f64, f64), b: &(f64, f64, f64, f64)| {
        a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1
    };
    let mut shown = 0;
    for pl in near.iter().take(60) {
        let (x, y) = to_px(pl.lat, pl.lon);
        let w = pl.name.chars().count() as f64 * 5.6 + 8.0;
        let right = x + w < W - 4.0;
        let label = if right {
            (x - 3.0, y - 7.0, x + w, y + 6.0)
        } else {
            (x - w, y - 7.0, x + 3.0, y + 6.0)
        };
        if taken.iter().any(|b| overlaps(label, b)) {
            continue;
        }
        taken.push(label);
        let (anchor, dx) = if right { ("start", 5.0) } else { ("end", -5.0) };
        svg.push_str(&format!(
            r##"<circle cx="{x:.1}" cy="{y:.1}" r="2.2" fill="#4a5361"/><text x="{:.1}" y="{:.1}" font-size="10" font-family="system-ui,sans-serif" fill="#2d3440" text-anchor="{anchor}">{}</text>"##,
            x + dx,
            y + 3.5,
            esc(&pl.name)
        ));
        shown += 1;
        if shown >= 7 {
            break;
        }
    }
    // The photo's location.
    let (cx, cy) = (W / 2.0, H / 2.0);
    svg.push_str(&format!(
        r##"<circle cx="{cx}" cy="{cy}" r="9" fill="#c62828" fill-opacity="0.18"/><circle cx="{cx}" cy="{cy}" r="4.5" fill="#c62828" stroke="#fff" stroke-width="1.5"/>"##
    ));
    // Scale bar: 5 km.
    let bar = 5.0 * scale;
    svg.push_str(&format!(
        r##"<path d="M10,{y}h{bar:.1}" stroke="#2d3440" stroke-width="2"/><text x="10" y="{t}" font-size="9" font-family="system-ui,sans-serif" fill="#2d3440">5 km</text><text x="{r}" y="{t2}" font-size="8" font-family="system-ui,sans-serif" fill="#5b6472" text-anchor="end">GeoNames · Natural Earth</text></svg>"##,
        y = H - 10.0,
        t = H - 14.0,
        r = W - 6.0,
        t2 = H - 6.0,
    ));
    svg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_zurich_and_geneva() {
        let l = locate(47.3717, 8.5390).unwrap();
        assert!(
            l.place.starts_with("Zürich") || l.place.contains("Zürich"),
            "{l:?}"
        );
        assert!(l.place.ends_with("Switzerland"), "{l:?}");
        assert!(l.km < 3.0);
        let g = locate(46.2044, 6.1432).unwrap();
        assert!(
            g.place.contains("Gen") || g.place.contains("Genève") || g.place.contains("Geneva"),
            "{}",
            g.place
        );
        assert!(g.svg.starts_with("<svg") && g.svg.ends_with("</svg>"));
    }

    #[test]
    fn writes_map_for_review() {
        if let Ok(dir) = std::env::var("BLURIT_MAP_OUT") {
            for (n, la, lo) in [
                ("zurich", 47.3717, 8.539),
                ("geneva", 46.2044, 6.1432),
                ("kuesnacht", 47.318, 8.583),
            ] {
                std::fs::write(format!("{dir}/{n}.svg"), locate(la, lo).unwrap().svg).unwrap();
            }
        }
    }

    #[test]
    fn middle_of_the_ocean_still_answers() {
        let l = locate(-40.0, -130.0).unwrap();
        assert!(l.km > 500.0);
        assert!(locate(f64::NAN, 0.0).is_none());
        assert!(locate(91.0, 0.0).is_none());
    }
}
