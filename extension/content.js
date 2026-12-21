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
  // After a page ignores a re-sent drop or paste, the same files may go through once,
  // unchanged, for 30 s. Tied to the event type and the exact files.
  let bypass = null; // { type, key, until }
  const pending = new WeakSet();
  const fileKey = (files) => Array.from(files).map((f) => `${f.name}|${f.size}|${f.type}`).join("/");
  function allowBypass(type, files) {
    bypass = { type, key: fileKey(files), until: Date.now() + 30000 };
  }
  function takeBypass(type, files) {
    const ok = bypass && bypass.type === type && bypass.until > Date.now() && bypass.key === fileKey(files);
    if (ok) bypass = null;
    return ok;
  }

  browser.storage.local.get("rules").then((d) => {
    rule = ((d.rules || {})[host]) || "ask";
  });
  browser.storage.onChanged.addListener((ch) => {
    if (ch.rules) rule = ((ch.rules.newValue || {})[host]) || "ask";
  });

  const isFileInput = (el) => el instanceof HTMLInputElement && el.type === "file";
  const realTarget = (e) => (e.composedPath && e.composedPath()[0]) || e.target;

  // Shadow DOM: "change" never leaves a shadow tree, and a closed tree hides its inputs
  // from listeners on window. So every shadow root the user touches gets the same
  // capture listeners as window (Firefox gives content scripts openOrClosedShadowRoot).
  const hooked = new WeakSet();
  function hookRoot(root) {
    if (!root || hooked.has(root)) return;
    hooked.add(root);
    root.addEventListener("input", onPick, true);
    root.addEventListener("change", onPick, true);
    let n = 0;
    for (const el of root.querySelectorAll("*")) {
      if (++n > 5000) break;
      if (el.openOrClosedShadowRoot) hookRoot(el.openOrClosedShadowRoot);
    }
  }
  function hookPath(e) {
    for (const node of e.composedPath ? e.composedPath() : []) {
      if (node instanceof Element && node.openOrClosedShadowRoot) hookRoot(node.openOrClosedShadowRoot);
    }
  }
  for (const type of ["pointerdown", "keydown", "focusin", "dragenter"]) {
    window.addEventListener(type, hookPath, true);
  }

  // The innermost element under a shadow host: at a point (drop) or with focus (paste).
  function deepTarget(e, point) {
    let t = realTarget(e);
    for (let i = 0; i < 32 && t && t.openOrClosedShadowRoot; i++) {
      const root = t.openOrClosedShadowRoot;
      const inner = point ? root.elementFromPoint(e.clientX, e.clientY) : root.activeElement;
      if (!inner || inner === t) break;
      t = inner;
    }
    return t;
  }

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
    for (const r of results) {
      if (r.error && r.report.score === "green") toast(`${r.name}: ${r.error} It was uploaded unchanged.`);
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
    if (choice.files) choice.files = await Promise.all(choice.files.map((f, i) => forPage(f, files[i])));
    return choice;
  }

  function withTimeout(p, ms) {
    return Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error("timeout")), ms))]);
  }

  // Files and lists the page can read. A File made in this content script stays behind
  // Firefox's Xray wall ("Permission denied" for the page), so clean copies are rebuilt
  // with the page's own constructors.
  const pageWin = window.wrappedJSObject || window;
  async function forPage(file, original) {
    if (file === original) return original;
    const bytes = new Uint8Array(await file.arrayBuffer());
    const opts = { type: file.type, lastModified: file.lastModified };
    if (typeof cloneInto !== "function") return new File([bytes], file.name, opts);
    return new pageWin.File(cloneInto([bytes], window), file.name, cloneInto(opts, window));
  }
  function toFileList(files) {
    const dt = new pageWin.DataTransfer();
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
    // Until the user decides, the page must not be able to read the original.
    input.files = new DataTransfer().files;
    decide(files).then((choice) => {
      if (choice.cancel) {
        input.value = "";
        return;
      }
      input.files = toFileList(choice.files).files;
      replay(() => {
        input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
        input.dispatchEvent(new Event("change", { bubbles: true }));
      });
    }).catch((err) => {
      // Never lose the upload: hand the page the original.
      console.error("BlurIt:", err);
      input.files = toFileList(files).files;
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
    const target = deepTarget(e, true);
    if (isFileInput(target)) return; // the browser fills the input; onPick handles it
    if (takeBypass("drop", dt.files)) return;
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
        allowBypass("drop", files);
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
    if (takeBypass("paste", cd.files)) return;
    const files = Array.from(cd.files);
    if (!canReplayPaste) {
      // Firefox can't hand the page a different pasted file. Image data copied from the
      // screen or a page is turned into a file by the browser and carries no metadata,
      // so it passes. A file copied from disk is held until the user has seen what it
      // reveals; pasting again lets it through.
      if (!fromDisk(cd, files)) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      holdPaste(files);
      return;
    }
    e.preventDefault();
    e.stopImmediatePropagation();
    const target = deepTarget(e, false);
    decide(files).then((choice) => {
      if (choice.cancel) return;
      const ev = new ClipboardEvent("paste", {
        bubbles: true, cancelable: true, composed: true, clipboardData: toFileList(choice.files),
      });
      replay(() => target.dispatchEvent(ev));
      if (!ev.defaultPrevented) {
        allowBypass("paste", files);
        toast("This page didn't take the file from BlurIt. Paste again to upload it unchanged.");
      }
    });
  }, true);

  function fromDisk(cd, files) {
    const types = Array.from(cd.types || []);
    if (types.includes("application/x-moz-file") || types.includes("text/uri-list")) return true;
    return files.some((f) => Date.now() - f.lastModified > 10000);
  }

  async function holdPaste(files) {
    let results;
    try {
      results = await withTimeout(browser.runtime.sendMessage({ type: "inspect", files }), 60000);
    } catch (e) {
      allowBypass("paste", files);
      toast("BlurIt couldn't check this file. Paste again to upload it unchanged.");
      return;
    }
    if (results.every((r) => r.report.score === "green")) {
      allowBypass("paste", files);
      toast("BlurIt found nothing in this file. Paste again to upload it.");
      return;
    }
    const choice = await panel(results, files, { paste: true });
    browser.runtime.sendMessage({
      type: "outcome",
      outcomes: results.map((r) => [r.name, choice.outcome || "cancelled"]),
    }).catch(() => {});
  }

  function download(file) {
    const a = document.createElement("a");
    a.href = URL.createObjectURL(file);
    a.download = file.name;
    (document.body || document.documentElement).append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 60000);
  }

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

  // "Taken near …" and the map, drawn by the core from bundled data (no map tiles).
  function locationBlock(loc) {
    if (!loc) return null;
    const box = el("div", "where");
    let text = `Taken near ${loc.place}`;
    if (loc.km >= 1) text += ` (${loc.km} km away)`;
    if (loc.town) text += `, ${loc.town_km} km from ${loc.town}`;
    box.append(el("p", "where-text", text));
    const svg = new DOMParser().parseFromString(loc.svg, "image/svg+xml").documentElement;
    if (svg && svg.nodeName === "svg") {
      svg.setAttribute("width", "100%");
      svg.removeAttribute("height");
      box.append(document.importNode(svg, true));
    }
    return box;
  }

  const SCORE_TEXT = { red: "Reveals personal data", yellow: "Reveals some details", green: "Nothing found" };

  // Shows the files and their findings; resolves with the user's choice.
  function panel(results, files, opts = {}) {
    return new Promise((resolve) => {
      const r = root();
      const box = el("section", "panel");
      box.setAttribute("role", "dialog");
      box.setAttribute("aria-label", "BlurIt");
      box.append(el("h2", null, opts.paste ? "Before you paste this file" : "Before you upload"));
      if (opts.paste) {
        box.append(el("p", "hint", "Firefox doesn't let BlurIt swap a pasted file. Download a clean copy and upload that, or paste the original again."));
      }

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
        const where = locationBlock(res.report.location);
        if (where) card.append(where);
        if (res.report.score !== "green" && !res.clean) {
          card.append(el("p", "warn", `Can't be cleaned: ${res.error}`));
        }
        if (res.clean && res.remaining && res.remaining.length) {
          const left = [...new Set(res.remaining.map((f) => `${f.label}: ${f.value}`))].join("; ");
          card.append(el("p", "warn", `The clean copy still has: ${left}. Remove it in the app that made the file.`));
        }
        box.append(card);
      }

      const actions = el("div", "actions");
      const done = (choice) => { box.remove(); resolve(choice); };
      if (opts.paste) {
        const cleanable = results.filter((x) => x.clean);
        if (cleanable.length) {
          const dl = el("button", "primary", "Download clean copy");
          dl.onclick = () => {
            cleanable.forEach((x) => download(x.clean));
            toast("Saved. Upload the clean copy from your downloads instead.");
            done({ outcome: "downloaded clean copy" });
          };
          actions.append(dl);
        }
        const orig = el("button", cleanable.length ? "secondary" : "primary", "Paste original");
        orig.onclick = () => {
          allowBypass("paste", files);
          toast("Paste again to upload the original.");
          done({ outcome: "original" });
        };
        const cancel = el("button", "link", "Cancel");
        cancel.onclick = () => done({ outcome: "cancelled" });
        actions.append(orig, cancel);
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
    .hint { margin: -4px 0 10px; color: #5b6472; font-size: 12px; }
    .where { margin: 6px 0 2px; }
    .where-text { margin: 0 0 4px; font-weight: 600; color: #c62828; }
    .where svg { display: block; border-radius: 6px; max-width: 100%; height: auto; }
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
