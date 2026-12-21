// Runs the Rust core (WebAssembly) off the main thread. The background replaces this
// worker if a file crashes it or takes too long, so one bad file can't stall BlurIt.
importScripts("wasm/blurit_wasm.js");
const ready = wasm_bindgen({ module_or_path: "wasm/blurit_wasm_bg.wasm" });
const message = (err) => String((err && err.message) || err);

function inspect(bytes, checkOnly) {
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
        error = message(err);
        clean = null;
      }
    } else {
      error = report.notes[0] || "BlurIt can't clean this file type yet.";
    }
  }
  return [{ report, clean, error, remaining }, clean ? [clean.buffer] : []];
}

// Faces and plates, plus a small upright preview to draw the boxes on.
function detect(bytes, previewMax) {
  const packed = wasm_bindgen.detect(bytes, previewMax);
  const len = new DataView(packed.buffer, packed.byteOffset, 4).getUint32(0, true);
  const found = JSON.parse(new TextDecoder().decode(packed.subarray(4, 4 + len)));
  const preview = packed.slice(4 + len);
  return [{ ...found, preview }, [preview.buffer]];
}

function blur(bytes, areas) {
  const out = wasm_bindgen.blur(bytes, JSON.stringify(areas));
  return [{ bytes: out }, [out.buffer]];
}

onmessage = async (e) => {
  const { id, op, bytes } = e.data;
  let res;
  try {
    await ready;
    res = op === "detect" ? detect(bytes, e.data.previewMax)
      : op === "blur" ? blur(bytes, e.data.areas)
      : inspect(bytes, e.data.check_only);
  } catch (err) {
    // detect and blur throw readable errors for photos they can't read; anything else
    // is a crash inside the core, after which the background starts a fresh worker.
    const fatal = !(err instanceof Error && op && op !== "inspect" && /photo|detector/.test(err.message));
    postMessage({ id, ok: false, error: message(err), fatal });
    return;
  }
  postMessage({ id, ok: true, ...res[0] }, res[1]);
};
