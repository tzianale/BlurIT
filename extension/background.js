// BlurIt background: runs the Rust core (WebAssembly, in worker.js) on files sent by the
// content script. No network access: the only fetch is the extension's own .wasm file.

const MAX_CLEAN = 200 * 1024 * 1024; // bigger files are only checked, never rewritten
const HEAD = 16 * 1024 * 1024;       // how much of a big file is checked
const TIMEOUT = 30000;               // a file that takes longer is passed through unchanged
const COLORS = { green: "#2e7d32", yellow: "#c98a00", red: "#c62828" };
const RANK = { green: 0, yellow: 1, red: 2 };

const tabs = new Map(); // tabId -> [{ name, size, report, outcome }]

// ---------- The core runs in a worker that is replaced if it crashes or hangs ----------

let worker = null;
let nextId = 1;
const waiting = new Map();

function startWorker() {
  worker = new Worker(browser.runtime.getURL("worker.js"));
  worker.onmessage = (e) => {
    const w = waiting.get(e.data.id);
    if (!w) return;
    waiting.delete(e.data.id);
    clearTimeout(w.timer);
    if (e.data.fatal) restartWorker();
    w.resolve(e.data);
  };
  worker.onerror = () => restartWorker();
}

function restartWorker() {
  if (worker) worker.terminate();
  worker = null;
  for (const [id, w] of waiting) {
    clearTimeout(w.timer);
    w.resolve({ id, ok: false, error: "BlurIt's checker stopped on this file." });
  }
  waiting.clear();
}

function runCore(bytes, checkOnly, extra = {}) {
  if (!worker) startWorker();
  const id = nextId++;
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      waiting.delete(id);
      resolve({ id, ok: false, error: "Checking this file took too long." });
      restartWorker();
    }, TIMEOUT);
    waiting.set(id, { resolve, timer });
    worker.postMessage({ id, bytes, check_only: checkOnly, ...extra }, [bytes.buffer]);
  });
}

async function inspect(file) {
  const tooBig = file.size > MAX_CLEAN;
  const bytes = new Uint8Array(await (tooBig ? file.slice(0, HEAD) : file).arrayBuffer());
  const res = await runCore(bytes, tooBig);
  if (!res.ok) {
    // Unknown is not "nothing found": with "Ask me" the user decides, with "Always clean"
    // the original goes through with a note (an upload is never blocked by BlurIt).
    const findings = [{ field: "checker", label: "Not checked", value: res.error, category: "hidden", severity: "yellow" }];
    const report = { format: "?", score: "yellow", findings, cleanable: false, notes: [res.error + " It was left unchanged."], gps: null };
    return { name: file.name, size: file.size, type: file.type, report, clean: null, error: "it couldn't be checked", remaining: [] };
  }
  const report = res.report;
  if (tooBig) {
    report.cleanable = false;
    report.notes.push("Larger than 200 MB: only the start was checked, and it is uploaded unchanged.");
  }
  let error = res.error;
  if (tooBig && report.score !== "green") error = "it is larger than 200 MB";
  // A fresh timestamp: the original's "last modified" date is metadata too.
  const clean = res.clean ? new File([res.clean], file.name, { type: file.type, lastModified: Date.now() }) : null;
  return { name: file.name, size: file.size, type: file.type, report, clean, error, remaining: res.remaining || [] };
}

// ---------- Face and plate blur (JPEG and PNG photos) ----------

const MAX_BLUR = 60 * 1024 * 1024;
const PREVIEW = 640;

async function detectFaces(file) {
  if (file.size > MAX_BLUR) return { ok: false, error: "This photo is too large to blur here." };
  const bytes = new Uint8Array(await file.arrayBuffer());
  const t = performance.now();
  const res = await runCore(bytes, false, { op: "detect", previewMax: PREVIEW });
  if (res.ok) res.ms = Math.round(performance.now() - t);
  return res;
}

async function blurFile(file, areas) {
  if (file.size > MAX_BLUR) return { ok: false, error: "This photo is too large to blur here." };
  const bytes = new Uint8Array(await file.arrayBuffer());
  const res = await runCore(bytes, false, { op: "blur", areas });
  if (!res.ok) return res;
  // Re-encoded without metadata; a fresh timestamp, like a clean copy.
  const type = file.type === "image/png" ? "image/png" : "image/jpeg";
  return { ok: true, file: new File([res.bytes], file.name, { type, lastModified: Date.now() }) };
}

function record(tabId, entries) {
  if (tabId == null) return;
  const list = tabs.get(tabId) || [];
  list.push(...entries);
  tabs.set(tabId, list.slice(-50));
  updateBadge(tabId);
}

function updateBadge(tabId) {
  const list = tabs.get(tabId) || [];
  if (!list.length) {
    browser.action.setBadgeText({ text: "", tabId });
    return;
  }
  const worst = list.reduce((w, f) => (RANK[f.report.score] > RANK[w] ? f.report.score : w), "green");
  browser.action.setBadgeText({ text: String(list.length), tabId });
  browser.action.setBadgeBackgroundColor({ color: COLORS[worst], tabId });
  browser.action.setBadgeTextColor?.({ color: "#ffffff", tabId });
}

browser.tabs.onUpdated.addListener((tabId, info) => {
  if (info.status === "loading" && info.url) {
    tabs.delete(tabId);
    updateBadge(tabId);
  }
});
browser.tabs.onRemoved.addListener((tabId) => tabs.delete(tabId));

browser.runtime.onMessage.addListener((msg, sender) => {
  const tabId = sender.tab ? sender.tab.id : null;
  switch (msg.type) {
    case "inspect":
      return Promise.all(msg.files.map(inspect)).then((results) => {
        record(tabId, results.map((r) => ({
          id: crypto.randomUUID(),
          name: r.name,
          size: r.size,
          report: r.report,
          error: r.error,
          outcome: "checking",
        })));
        return results;
      });
    case "outcome": {
      // The content script reports what was uploaded: clean, original or cancelled.
      const list = tabs.get(tabId) || [];
      for (const [name, outcome] of msg.outcomes) {
        const f = [...list].reverse().find((x) => x.name === name && x.outcome === "checking");
        if (f) f.outcome = outcome;
      }
      return Promise.resolve(true);
    }
    case "detect":
      return detectFaces(msg.file);
    case "blur":
      return blurFile(msg.file, msg.areas);
    case "tabFiles":
      return Promise.resolve(tabs.get(msg.tabId) || []);
    case "clearTab":
      tabs.delete(msg.tabId);
      updateBadge(msg.tabId);
      return Promise.resolve(true);
  }
});
