//! WebAssembly bindings for the extension. JSON out, bytes in and out.

use wasm_bindgen::prelude::*;

/// Report for a file, as JSON.
#[wasm_bindgen]
pub fn analyze(data: &[u8]) -> String {
    serde_json::to_string(&blurit_core::analyze(data)).unwrap_or_else(|_| "{}".into())
}

/// Clean copy of a file. Throws with a readable reason if it can't be cleaned.
#[wasm_bindgen]
pub fn clean(data: &[u8]) -> Result<Vec<u8>, JsError> {
    blurit_core::clean(data).map_err(|e| JsError::new(&e.to_string()))
}

/// Nearest place and a small map for a GPS position, as JSON ("null" if none).
#[wasm_bindgen]
pub fn locate(lat: f64, lon: f64) -> String {
    serde_json::to_string(&blurit_core::geo::locate(lat, lon)).unwrap_or_else(|_| "null".into())
}

/// Faces and licence plates in a JPEG or PNG photo, with a small upright preview.
/// Packed as: JSON length (4 bytes, little-endian), JSON {width, height, areas}, JPEG preview.
#[wasm_bindgen]
pub fn detect(data: &[u8], preview_max: u32) -> Result<Vec<u8>, JsError> {
    let (d, preview) = blurit_core::blur::detect_with_preview(data, preview_max)
        .map_err(|e| JsError::new(&e.to_string()))?;
    let json = serde_json::to_vec(&d).map_err(|e| JsError::new(&e.to_string()))?;
    let mut out = (json.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&json);
    out.extend_from_slice(&preview);
    Ok(out)
}

/// The photo with the given areas (JSON list from `detect`) hidden, without metadata.
#[wasm_bindgen]
pub fn blur(data: &[u8], areas: &str) -> Result<Vec<u8>, JsError> {
    let areas: Vec<blurit_core::blur::Area> =
        serde_json::from_str(areas).map_err(|e| JsError::new(&e.to_string()))?;
    blurit_core::blur::blur(data, &areas).map_err(|e| JsError::new(&e.to_string()))
}
