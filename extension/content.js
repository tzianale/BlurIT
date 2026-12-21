// BlurIt content script: catches files before the page sees them (file picker,
// drag-and-drop, paste), asks the background what they leak, and hands the page
// either a clean copy or the original. It never drops an upload by itself: if
// anything fails, the original goes through.
(() => {
  if (window.__bluritLoaded) return;
  window.__bluritLoaded = true;

  const host = location.hostname;
  let rule = "ask"; // "clean" | "ask" | "never"
  let replaying = false; // true while we re-dispatch an event ourselves
  let bypassOnce = false; // let the next drop/paste through untouched
  const pending = new WeakSet();

  browser.storage.local.get("rules").then((d) => {
    rule = ((d.rules || {})[host]) || "ask";
  });
  browser.storage.onChanged.addListener((ch) => {
    if (ch.rules) rule = ((ch.rules.newValue || {})[host]) || "ask";
  });

  const isFileInput = (el) => el instanceof HTMLInputElement && el.type === "file";
  const realTarget = (e) => (e.composedPath && e.composedPath()[0]) || e.target;

  function replay(fn) {
    replaying = true;
    try { fn(); } finally { replaying = false; }
  }

  // ---------- Deciding what to upload ----------

  // Returns { files } (what to hand the page) or { cancel: true }.
  async function decide(files) {
    let results;
    try {
      results = await withTimeout(browser.runtime.sendMessage({ type: "inspect", files }), 60000);
    } catch (e) {
      toast("BlurIt couldn't check this file, so it was left unchanged.");
      return { files };
    }
    const flagged = results.some((r) => r.report.score !== "green");
    let choice;
    if (!flagged) {
      choice = { files, outcome: "nothing found" };
    } else if (rule === "clean") {
      const out = results.map((r, i) => r.clean || files[i]);
      const cleaned = results.filter((r) => r.clean).length;
      if (cleaned) toast(`BlurIt removed hidden data from ${cleaned} file${cleaned > 1 ? "s" : ""}.`);
      const failed = results.find((r) => r.report.score !== "green" && !r.clean);
      if (failed) toast(`${failed.name}: uploaded unchanged, because ${failed.error}`);
      choice = { files: out, outcome: "auto" };
    } else {
      choice = await panel(results, files);
    }
    const outcomes = results.map((r, i) => [
      r.name,
      choice.cancel ? "cancelled" : choice.outcome === "nothing found" ? "nothing found"
        : choice.files[i] === files[i] ? "original" : "clean",
    ]);
    browser.runtime.sendMessage({ type: "outcome", outcomes }).catch(() => {});
    return choice;
  }

  function withTimeout(p, ms) {
    return Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error("timeout")), ms))]);
  }

  function toFileList(files) {
    const dt = new DataTransfer();
    for (const f of files) dt.items.add(f);
    return dt;
  }

  // ---------- File picker ----------

  function onPick(e) {
    if (replaying || rule === "never") return;
    const input = realTarget(e);
    if (!isFileInput(input) || !input.files || input.files.length === 0) return;
    e.stopImmediatePropagation();
    if (pending.has(input)) return; // the second event of the input/change pair
    pending.add(input);
    const files = Array.from(input.files);
    decide(files).then((choice) => {
      if (choice.cancel) {
        input.value = "";
        return;
      }
      if (choice.files.some((f, i) => f !== files[i])) input.files = toFileList(choice.files).files;
      replay(() => {
        input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
        input.dispatchEvent(new Event("change", { bubbles: true }));
      });
    }).finally(() => pending.delete(input));
  }
  window.addEventListener("input", onPick, true);
  window.addEventListener("change", onPick, true);

  // ---------- Drag and drop ----------

  window.addEventListener("drop", (e) => {
    if (replaying || rule === "never") return;
    const dt = e.dataTransfer;
    if (!dt || !dt.files || dt.files.length === 0) return;
    const target = realTarget(e);
    if (isFileInput(target)) return; // the browser fills the input; onPick handles it
    if (bypassOnce) { bypassOnce = false; return; }
    e.preventDefault();
    e.stopImmediatePropagation();
    const files = Array.from(dt.files);
    const init = {
      bubbles: true, cancelable: true, composed: true,
      clientX: e.clientX, clientY: e.clientY, screenX: e.screenX, screenY: e.screenY,
      ctrlKey: e.ctrlKey, shiftKey: e.shiftKey, altKey: e.altKey, metaKey: e.metaKey,
    };
    decide(files).then((choice) => {
      if (choice.cancel) return;
      const ev = new DragEvent("drop", { ...init, dataTransfer: toFileList(choice.files) });
      replay(() => target.dispatchEvent(ev));
      if (!ev.defaultPrevented) {
        // The page relied on the browser's own drop handling, which a re-sent event can't trigger.
        bypassOnce = true;
        toast("This page didn't take the file from BlurIt. Drop it again to upload it unchanged.");
      }
    });
  }, true);

  // ---------- Paste ----------

  const canReplayPaste = (() => {
    try {
      const dt = new DataTransfer();
      dt.items.add(new File(["x"], "x.txt", { type: "text/plain" }));
      const ev = new ClipboardEvent("paste", { clipboardData: dt });
      return !!(ev.clipboardData && ev.clipboardData.files.length === 1);
    } catch (e) {
      return false;
    }
  })();

  window.addEventListener("paste", (e) => {
    if (replaying || rule === "never") return;
    const cd = e.clipboardData;
    if (!cd || !cd.files || cd.files.length === 0) return;
    if (bypassOnce) { bypassOnce = false; return; }
    const files = Array.from(cd.files);
    if (!canReplayPaste) {
      // Can't hand the page a different file: warn instead, without blocking.
      browser.runtime.sendMessage({ type: "inspect", files }).then((results) => {
        const bad = results.filter((r) => r.report.score !== "green");
        if (bad.length) panel(results, files, { warnOnly: true });
      }).catch(() => {});
      return;
    }
    e.preventDefault();
    e.stopImmediatePropagation();
    const target = realTarget(e);
    decide(files).then((choice) => {
      if (choice.cancel) return;
      const ev = new ClipboardEvent("paste", {
        bubbles: true, cancelable: true, composed: true, clipboardData: toFileList(choice.files),
      });
      replay(() => target.dispatchEvent(ev));
      if (!ev.defaultPrevented) {
        bypassOnce = true;
        toast("This page didn't take the file from BlurIt. Paste again to upload it unchanged.");
      }
    });
  }, true);

  // ---------- In-page UI (closed shadow root, so the page can't read or style it) ----------

  let ui = null;
  function root() {
    if (ui) return ui;
    const hostEl = document.createElement("blurit-panel");
    hostEl.style.cssText = "all: initial; position: fixed; z-index: 2147483647; right: 16px; bottom: 16px;";
    const shadow = hostEl.attachShadow({ mode: "closed" });
    const style = document.createElement("style");
    style.textContent = CSS;
    shadow.append(style);
    (document.body || document.documentElement).append(hostEl);
    ui = shadow;
    return ui;
  }

  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }

  function toast(text) {
    const r = root();
    const t = el("div", "toast", text);
    r.append(t);
    setTimeout(() => t.remove(), 6000);
  }

  const SCORE_TEXT = { red: "Reveals personal data", yellow: "Reveals some details", green: "Nothing found" };

  // Shows the files and their findings; resolves with the user's choice.
  function panel(results, files, opts = {}) {
    return new Promise((resolve) => {
      const r = root();
      const box = el("section", "panel");
      box.setAttribute("role", "dialog");
      box.setAttribute("aria-label", "BlurIt");
      box.append(el("h2", null, opts.warnOnly ? "This pasted file reveals data" : "Before you upload"));

      for (const res of results) {
        const card = el("div", "file " + res.report.score);
        const head = el("div", "file-head");
        head.append(el("span", "dot"), el("strong", "name", res.name));
        card.append(head, el("div", "verdict", SCORE_TEXT[res.report.score]));
        const ul = el("ul");
        const seen = new Set();
        for (const f of res.report.findings) {
          const key = f.label + f.value;
          if (seen.has(key)) continue;
          seen.add(key);
          const li = el("li", f.severity);
          li.append(el("span", "label", f.label + ": "), el("span", "value", f.value));
          ul.append(li);
        }
        if (ul.children.length > 6) {
          const extra = ul.children.length - 5;
          while (ul.children.length > 5) ul.lastChild.remove();
          ul.append(el("li", "more", `and ${extra} more`));
        }
        card.append(ul);
        if (res.report.score !== "green" && !res.clean) {
          card.append(el("p", "warn", `Can't be cleaned: ${res.error}`));
        }
        box.append(card);
      }

      const actions = el("div", "actions");
      const done = (choice) => { box.remove(); resolve(choice); };
      if (opts.warnOnly) {
        const ok = el("button", "primary", "OK");
        ok.onclick = () => done({ files });
        actions.append(ok);
      } else {
        const anyClean = results.some((x) => x.clean);
        if (anyClean) {
          const clean = el("button", "primary", "Upload clean copy");
          clean.onclick = () => done({ files: results.map((x, i) => x.clean || files[i]), outcome: "clean" });
          actions.append(clean);
        }
        const orig = el("button", anyClean ? "secondary" : "primary", "Upload original");
        orig.onclick = () => done({ files, outcome: "original" });
        const cancel = el("button", "link", "Cancel");
        cancel.onclick = () => done({ cancel: true });
        actions.append(orig, cancel);
      }
      box.append(actions);
      r.append(box);
      box.querySelector("button")?.focus();
    });
  }

  const CSS = `
    :host { all: initial; }
    * { box-sizing: border-box; font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; }
    .panel, .toast {
      width: 340px; max-height: 70vh; overflow: auto; margin-top: 8px;
      background: #fff; color: #1d2430; border-radius: 10px;
      box-shadow: 0 8px 28px rgba(0,0,0,.22), 0 0 0 1px rgba(0,0,0,.06);
      font-size: 13px; line-height: 1.4;
    }
    .panel { padding: 14px 16px 12px; }
    .toast { padding: 10px 14px; background: #1d2430; color: #fff; }
    h2 { margin: 0 0 10px; font-size: 15px; font-weight: 650; color: #3d6cb3; }
    .file { border-left: 4px solid #2e7d32; padding: 6px 0 6px 10px; margin-bottom: 10px; }
    .file.yellow { border-color: #c98a00; } .file.red { border-color: #c62828; }
    .file-head { display: flex; align-items: center; gap: 6px; }
    .dot { width: 9px; height: 9px; border-radius: 50%; background: #2e7d32; flex: none; }
    .yellow .dot { background: #c98a00; } .red .dot { background: #c62828; }
    .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .verdict { color: #5b6472; font-size: 12px; margin: 2px 0 4px; }
    ul { margin: 0; padding: 0 0 0 16px; }
    li { margin: 2px 0; overflow-wrap: anywhere; }
    li.red .label { color: #c62828; font-weight: 600; }
    li.more { list-style: none; color: #5b6472; margin-left: -16px; }
    .warn { margin: 6px 0 0; color: #8a4b00; font-size: 12px; }
    .actions { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; margin-top: 4px; }
    button { font: inherit; border-radius: 7px; padding: 7px 12px; cursor: pointer; border: 1px solid transparent; }
    .primary { background: #3d6cb3; color: #fff; font-weight: 600; }
    .primary:hover { background: #335b98; }
    .secondary { background: #fff; color: #1d2430; border-color: #c5cbd5; }
    .secondary:hover { background: #f0f1f3; }
    .link { background: none; color: #5b6472; padding: 7px 4px; }
    button:focus-visible { outline: 2px solid #3d6cb3; outline-offset: 2px; }
  `;
})();
