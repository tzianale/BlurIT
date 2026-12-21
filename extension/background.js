// BlurIt background: runs the Rust core (WebAssembly) on files sent by the content script.
// No network access: the only fetch is the extension's own .wasm file.

const ready = wasm_bindgen({ module_or_path: browser.runtime.getURL("wasm/blurit_wasm_bg.wasm") });

const MAX_CLEAN = 200 * 1024 * 1024; // bigger files are only checked, never rewritten
const HEAD = 16 * 1024 * 1024;       // how much of a big file is checked
const COLORS = { green: "#2e7d32", yellow: "#c98a00", red: "#c62828" };
const RANK = { green: 0, yellow: 1, red: 2 };

const tabs = new Map(); // tabId -> [{ name, size, report, outcome }]

async function inspect(file) {
  await ready;
  const tooBig = file.size > MAX_CLEAN;
  const bytes = new Uint8Array(await (tooBig ? file.slice(0, HEAD) : file).arrayBuffer());
  const report = JSON.parse(wasm_bindgen.analyze(bytes));
  let clean = null;
  let error = null;
  if (tooBig) {
    report.cleanable = false;
    report.notes.push("Larger than 200 MB: only the start was checked, and it is uploaded unchanged.");
  }
  if (report.score !== "green") {
    if (report.cleanable) {
      try {
        const out = wasm_bindgen.clean(bytes);
        // A fresh timestamp: the original's "last modified" date is metadata too.
        clean = new File([out], file.name, { type: file.type, lastModified: Date.now() });
      } catch (e) {
        error = String((e && e.message) || e);
      }
    } else {
      error = report.notes[0] || "BlurIt can't clean this file type yet.";
    }
  }
  return { name: file.name, size: file.size, type: file.type, report, clean, error };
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
    case "tabFiles":
      return Promise.resolve(tabs.get(msg.tabId) || []);
    case "clearTab":
      tabs.delete(msg.tabId);
      updateBadge(msg.tabId);
      return Promise.resolve(true);
  }
});
