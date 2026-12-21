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
