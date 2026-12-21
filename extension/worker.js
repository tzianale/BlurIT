// Runs the Rust core (WebAssembly) off the main thread. The background replaces this
// worker if a file crashes it or takes too long, so one bad file can't stall BlurIt.
importScripts("wasm/blurit_wasm.js");
const ready = wasm_bindgen({ module_or_path: "wasm/blurit_wasm_bg.wasm" });

onmessage = async (e) => {
  const { id, bytes, check_only: checkOnly } = e.data;
  try {
    await ready;
    const report = JSON.parse(wasm_bindgen.analyze(bytes));
    if (report.gps) report.location = JSON.parse(wasm_bindgen.locate(report.gps.lat, report.gps.lon));
    let clean = null;
    let error = null;
    let remaining = [];
    if (report.score !== "green" && !checkOnly) {
      if (report.cleanable) {
        try {
          clean = wasm_bindgen.clean(bytes);
          remaining = JSON.parse(wasm_bindgen.analyze(clean)).findings;
        } catch (err) {
          error = String((err && err.message) || err);
          clean = null;
        }
      } else {
        error = report.notes[0] || "BlurIt can't clean this file type yet.";
      }
    }
    postMessage({ id, ok: true, report, clean, error, remaining }, clean ? [clean.buffer] : []);
  } catch (err) {
    // A crash inside the core: report it; the background starts a fresh worker.
    postMessage({ id, ok: false, error: String((err && err.message) || err), fatal: true });
  }
};
