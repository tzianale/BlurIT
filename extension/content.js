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
        : choice.files[i] === files[i] ? "original" : choice.files[i] === r.clean ? "clean" : "blurred",
    ]);
    browser.runtime.sendMessage({ type: "outcome", outcomes }).catch(() => {});
    if (choice.files) {
      try {
        choice.files = await Promise.all(choice.files.map((f, i) => forPage(f, files[i])));
      } catch (e) {
        // A copy was chosen but couldn't be handed over: send nothing rather than the original.
        console.error("BlurIt:", e);
        toast("BlurIt couldn't give this page the clean copy, so nothing was uploaded.");
        return { cancel: true };
      }
    }
    return choice;
  }

  function withTimeout(p, ms) {
    return Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error("timeout")), ms))]);
  }

  // Files and lists the page can read. A File made in this content script stays behind
  // Firefox's Xray wall ("Permission denied" for the page), so clean copies are copied
  // into the page by structured clone. Nothing here calls a constructor or method the
  // page could have replaced: `window.DataTransfer` is the Xray view, not the page's.
  async function forPage(file, original) {
    if (file === original) return original;
    if (typeof cloneInto !== "function") return file;
    return cloneInto(file, window);
  }
  // Firefox records who added each item to a DataTransfer and hides items added by an
  // extension from the page, so a list for a re-sent drop must be filled through the
  // page's own DataTransfer methods. They are taken now, at document_start, before any
  // page script could replace them, and called with this script's own Reflect.
  const pageDT = (() => {
    try {
      const w = window.wrappedJSObject;
      return {
        make: w.DataTransfer,
        items: Object.getOwnPropertyDescriptor(w.DataTransfer.prototype, "items").get,
        add: w.DataTransferItemList.prototype.add,
      };
    } catch (e) {
      return null;
    }
  })();
  function toFileList(files) {
    if (!pageDT || typeof XPCNativeWrapper !== "function") {
      const dt = new window.DataTransfer();
      for (const f of files) dt.items.add(f);
      return dt;
    }
    const dt = Reflect.construct(pageDT.make, []);
    const items = Reflect.apply(pageDT.items, dt, []);
    for (const f of files) Reflect.apply(pageDT.add, items, [f]);
    return XPCNativeWrapper(dt); // read it back through the Xray view, not the page's getters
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
      // BlurIt itself failed before anyone chose a copy: don't lose the upload, hand the
      // page the original. (A chosen copy that can't be delivered never gets here: decide
      // returns cancel for it.)
      console.error("BlurIt:", err);
      toast("BlurIt couldn't check this file, so it was uploaded unchanged.");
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
    const svg = svgNode(loc.svg);
    if (svg) {
      svg.setAttribute("width", "100%");
      svg.removeAttribute("height");
      box.append(svg);
    }
    return box;
  }

  const SCORE_TEXT = { red: "Personal data", yellow: "Some details", green: "Nothing found" };
  const RANK = { red: 0, yellow: 1 };

  // BlurIt's mark: a mosaic going from blurred to sharp.
  const MARK = (() => {
    const op = [[.28, .45, .62], [.45, .62, .82], [.62, .82, 1]];
    let cells = "";
    for (let r = 0; r < 3; r++) {
      for (let c = 0; c < 3; c++) {
        cells += `<rect x="${6.5 + c * 6.8}" y="${6.5 + r * 6.8}" width="5.6" height="5.6" rx="1.2" fill="#fafaf7" fill-opacity="${op[r][c]}"/>`;
      }
    }
    return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="20" height="20" aria-hidden="true"><rect width="32" height="32" rx="8" fill="#16181d"/>${cells}</svg>`;
  })();
  function svgNode(text) {
    const svg = new DOMParser().parseFromString(text, "image/svg+xml").documentElement;
    return svg && svg.nodeName === "svg" ? document.importNode(svg, true) : null;
  }

  // Shows the files and their findings; resolves with the user's choice.
  function panel(results, files, opts = {}) {
    return new Promise((resolve) => {
      const r = root();
      const box = el("section", "panel");
      box.setAttribute("role", "dialog");
      box.setAttribute("aria-label", "BlurIt");
      const top = el("div", "top");
      const mark = svgNode(MARK);
      if (mark) top.append(mark);
      top.append(el("h2", null, opts.paste ? "Before you paste this file" : "Before you upload"));
      box.append(top);
      if (opts.paste) {
        box.append(el("p", "hint", "Firefox doesn't let BlurIt swap a pasted file. Download a clean copy and upload that, or paste the original again."));
      }

      for (const res of results) {
        const card = el("div", "file");
        const head = el("div", "file-head");
        head.append(el("strong", "name", res.name), el("span", "pill " + res.report.score, SCORE_TEXT[res.report.score]));
        card.append(head);
        const ul = el("ul");
        const seen = new Set();
        // Latitude, longitude and other GPS fields become one line with the position.
        const gps = res.report.gps;
        if (gps) {
          const li = el("li", "red");
          li.append(el("span", "label", "GPS position"), el("span", "value", `${gps.lat.toFixed(5)}, ${gps.lon.toFixed(5)}`));
          ul.append(li);
        }
        const sorted = [...res.report.findings].sort((a, b) => (RANK[a.severity] ?? 2) - (RANK[b.severity] ?? 2));
        for (const f of sorted) {
          if (gps && f.label === "GPS position") continue;
          const key = f.label + f.value;
          if (seen.has(key)) continue;
          seen.add(key);
          const li = el("li", f.severity);
          li.append(el("span", "label", f.label), el("span", "value", f.value));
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
        if (BLURRABLE.has(res.report.format) && (res.size || 0) <= 60 * 1024 * 1024) {
          card.append(blurOffer(files[results.indexOf(res)], (plan) => {
            plans.set(results.indexOf(res), plan);
            renderActions();
          }));
        }
        box.append(card);
      }

      // Faces and plates the user chose to hide, per file: index -> { areas, on[] }.
      const plans = new Map();
      const toBlur = () => [...plans].filter(([, p]) => p.on.some(Boolean));
      const actions = el("div", "actions");
      const done = (choice) => { box.remove(); resolve(choice); };
      let busy = false;

      // Clean copies, with the chosen photos blurred instead (they're re-encoded
      // without metadata too). Returns null if blurring failed.
      async function finalFiles() {
        const out = results.map((x, i) => x.clean || files[i]);
        for (const [i, p] of toBlur()) {
          const areas = p.areas.filter((_, k) => p.on[k]);
          let res;
          try {
            res = await withTimeout(browser.runtime.sendMessage({ type: "blur", file: files[i], areas }), 60000);
          } catch (e) {
            res = { ok: false, error: "it took too long" };
          }
          if (!res.ok) {
            toast(`${files[i].name}: couldn't blur, because ${res.error}`);
            return null;
          }
          out[i] = res.file;
        }
        return out;
      }
      function working(btn, text) {
        busy = true;
        btn.disabled = true;
        btn.textContent = text;
      }

      function renderActions() {
        if (busy) return;
        actions.replaceChildren();
        const blurring = toBlur().length > 0;
        if (opts.paste) {
          const cleanable = results.filter((x) => x.clean);
          if (cleanable.length || blurring) {
            const dl = el("button", "primary", blurring ? "Download blurred copy" : "Download clean copy");
            dl.onclick = async () => {
              working(dl, blurring ? "Blurring…" : "Saving…");
              const out = await finalFiles();
              busy = false;
              if (!out) return renderActions();
              out.forEach((f, i) => { if (f !== files[i]) download(f); });
              toast("Saved. Upload the copy from your downloads instead.");
              done({ outcome: blurring ? "downloaded blurred copy" : "downloaded clean copy" });
            };
            actions.append(dl);
          }
          const orig = el("button", cleanable.length || blurring ? "secondary" : "primary", "Paste original");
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
          if (anyClean || blurring) {
            const clean = el("button", "primary", blurring ? "Blur and upload" : "Upload clean copy");
            clean.onclick = async () => {
              working(clean, blurring ? "Blurring…" : "Uploading…");
              const out = await finalFiles();
              busy = false;
              if (!out) return renderActions();
              done({ files: out, outcome: blurring ? "blurred" : "clean" });
            };
            actions.append(clean);
          }
          const orig = el("button", anyClean || blurring ? "secondary" : "primary", "Upload original");
          orig.onclick = () => done({ files, outcome: "original" });
          const cancel = el("button", "link", "Cancel");
          cancel.onclick = () => done({ cancel: true });
          actions.append(orig, cancel);
        }
      }
      renderActions();
      box.append(actions);
      r.append(box);
      box.querySelector(".actions button")?.focus();
    });
  }

  // ---------- Face and plate blur ----------

  const BLURRABLE = new Set(["JPEG", "PNG"]);

  // A button that finds faces and plates, then shows them on a preview where each one
  // can be unticked. Calls onPlan({ areas, on }) whenever the selection changes.
  function blurOffer(file, onPlan) {
    const wrap = el("div", "blur");
    const btn = el("button", "secondary small", "Hide faces, plates and text");
    wrap.append(btn);
    btn.onclick = async () => {
      btn.disabled = true;
      btn.textContent = "Looking…";
      let res;
      try {
        res = await withTimeout(browser.runtime.sendMessage({ type: "detect", file }), 60000);
      } catch (e) {
        res = { ok: false, error: "it took too long" };
      }
      btn.remove();
      const focusActions = () => wrap.closest(".panel")?.querySelector(".actions button")?.focus();
      if (!res.ok) {
        wrap.append(el("p", "warn", `Can't look for faces: ${res.error}`));
        return focusActions();
      }
      if (!res.areas.length) {
        wrap.append(el("p", "hint", "No faces, plates or text found."));
        return focusActions();
      }
      await showAreas(wrap, res, onPlan);
    };
    return wrap;
  }

  // Faces and plates start ticked. Text starts unticked (photos are full of harmless
  // signs and logos) and has one checkbox for all of it; single boxes can still be
  // toggled on the preview.
  async function showAreas(wrap, res, onPlan) {
    const on = res.areas.map((a) => a.kind !== "text");
    const plan = { areas: res.areas, on };
    const bmp = await createImageBitmap(new Blob([res.preview], { type: "image/jpeg" }));
    const scale = bmp.width / res.width;
    const canvas = el("canvas", "preview");
    canvas.width = bmp.width;
    canvas.height = bmp.height;
    const ctx = canvas.getContext("2d");
    const n = { face: 0, plate: 0 };
    const names = res.areas.map((a) => (a.kind === "text" ? "Text" : `${a.kind === "face" ? "Face" : "Plate"} ${++n[a.kind]}`));
    const textIdx = res.areas.map((a, k) => (a.kind === "text" ? k : -1)).filter((k) => k >= 0);

    // The preview shows the result: a mosaic over ticked faces, a flat fill over ticked
    // plates and text, and a dashed outline around what will stay.
    const tiny = document.createElement("canvas");
    function draw() {
      ctx.imageSmoothingEnabled = true;
      ctx.drawImage(bmp, 0, 0);
      res.areas.forEach((a, k) => {
        const [x, y, w, h] = [a.x * scale, a.y * scale, a.w * scale, a.h * scale];
        if (on[k] && a.kind === "face") {
          tiny.width = 6;
          tiny.height = Math.max(1, Math.round((6 * h) / w));
          tiny.getContext("2d").drawImage(canvas, x, y, w, h, 0, 0, tiny.width, tiny.height);
          ctx.imageSmoothingEnabled = false;
          ctx.drawImage(tiny, 0, 0, tiny.width, tiny.height, x, y, w, h);
          ctx.imageSmoothingEnabled = true;
        } else if (on[k]) {
          ctx.fillStyle = "rgba(60,62,68,.92)";
          ctx.fillRect(x, y, w, h);
        }
        ctx.lineWidth = 1.5;
        ctx.setLineDash(on[k] ? [] : [4, 3]);
        ctx.strokeStyle = on[k] ? "rgba(255,255,255,.9)" : "rgba(255,255,255,.75)";
        ctx.strokeRect(x, y, w, h);
      });
    }
    let textBox = null;
    function sync() {
      boxes.forEach((cb, k) => { if (cb) cb.checked = on[k]; });
      if (textBox) {
        const count = textIdx.filter((k) => on[k]).length;
        textBox.checked = count === textIdx.length;
        textBox.indeterminate = count > 0 && count < textIdx.length;
      }
      draw();
      onPlan(plan);
    }
    canvas.addEventListener("click", (e) => {
      const r = canvas.getBoundingClientRect();
      const px = ((e.clientX - r.left) * canvas.width) / r.width / scale;
      const py = ((e.clientY - r.top) * canvas.height) / r.height / scale;
      // The smallest box under the pointer, so a plate inside a larger area can be picked.
      let k = -1;
      res.areas.forEach((a, i) => {
        if (px >= a.x && px <= a.x + a.w && py >= a.y && py <= a.y + a.h && (k < 0 || a.w * a.h < res.areas[k].w * res.areas[k].h)) k = i;
      });
      if (k >= 0) {
        on[k] = !on[k];
        sync();
      }
    });

    const list = el("div", "areas");
    const chip = (text, checked, onChange) => {
      const label = el("label", "chip");
      const cb = el("input");
      cb.type = "checkbox";
      cb.checked = checked;
      cb.onchange = () => onChange(cb.checked);
      label.append(cb, document.createTextNode(text));
      list.append(label);
      return cb;
    };
    const boxes = res.areas.map((a, k) => (a.kind === "text" ? null : chip(names[k], true, (v) => { on[k] = v; sync(); })));
    if (textIdx.length) {
      textBox = chip(`Text (${textIdx.length})`, false, (v) => { textIdx.forEach((k) => { on[k] = v; }); sync(); });
    }
    wrap.append(el("p", "hint", "The preview shows what will be hidden. Click a box to change it."), canvas, list);
    sync();
    list.querySelector("input")?.focus();
  }

  const CSS = `
    :host { all: initial;
      --ink: #16181d; --ink-2: #4a4f59; --ink-3: #6b707a; --paper: #fbfaf7; --line: #e4e2dc;
      --track: #efede8; --red: #b3261e; --red-bg: #fbe9e7; --amber: #8a5a00; --amber-bg: #fbf0d9;
      --green: #1f6b45; --green-bg: #e3f2e9; --warn: #7a4b00; --focus: #2f5fd0; }
    @media (prefers-color-scheme: dark) {
      :host { --ink: #ecebe6; --ink-2: #b9bac0; --ink-3: #9a9ca4; --paper: #1d1e23; --line: #33353d;
        --track: #2a2c33; --red: #ff8a80; --red-bg: #3a1f1d; --amber: #f2c46d; --amber-bg: #3a2f17;
        --green: #7fd1a3; --green-bg: #18322a; --warn: #f2c46d; --focus: #8fb0ff; }
    }
    * { box-sizing: border-box; font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; }
    .panel, .toast {
      width: 352px; max-height: 78vh; overflow: auto; margin-top: 8px;
      background: var(--paper); color: var(--ink); border-radius: 14px;
      box-shadow: 0 12px 36px rgba(0,0,0,.24), 0 0 0 1px rgba(0,0,0,.07);
      font-size: 13px; line-height: 1.45;
    }
    .panel { padding: 14px 16px 14px; }
    .toast { padding: 10px 14px; background: #16181d; color: #f6f5f1; border-radius: 10px; }
    .top { display: flex; align-items: center; gap: 8px; margin-bottom: 12px; }
    .top svg { flex: none; border-radius: 5px; box-shadow: 0 0 0 1px var(--line); }
    h2 { margin: 0; font-size: 14px; font-weight: 650; letter-spacing: -0.01em; }
    .file { padding: 10px 0 12px; border-top: 1px solid var(--line); }
    .file-head { display: flex; align-items: center; gap: 8px; margin-bottom: 6px; }
    .name { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
    .pill { margin-left: auto; flex: none; font-size: 11px; font-weight: 600; padding: 2px 8px; border-radius: 99px; }
    .pill.red { color: var(--red); background: var(--red-bg); }
    .pill.yellow { color: var(--amber); background: var(--amber-bg); }
    .pill.green { color: var(--green); background: var(--green-bg); }
    ul { list-style: none; margin: 0; padding: 0; }
    li { display: flex; gap: 8px; padding: 3px 0; overflow-wrap: anywhere; }
    .label { flex: 0 0 44%; color: var(--ink-3); }
    .value { flex: 1; min-width: 0; }
    li.red .label { color: var(--red); font-weight: 600; }
    li.more { color: var(--ink-3); }
    .hint { margin: 0 0 10px; color: var(--ink-3); font-size: 12px; }
    .where { margin: 10px 0 2px; }
    .where-text { margin: 0 0 6px; font-weight: 600; }
    .where svg { display: block; border-radius: 8px; border: 1px solid var(--line); max-width: 100%; height: auto; }
    .warn { margin: 8px 0 0; color: var(--warn); font-size: 12px; }
    .blur { margin-top: 10px; }
    .blur .hint { margin: 0 0 6px; }
    .preview { display: block; width: 100%; height: auto; border-radius: 8px; cursor: pointer; }
    .areas { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 8px; }
    .chip { display: inline-flex; align-items: center; gap: 5px; padding: 3px 10px 3px 6px; border-radius: 99px;
      background: var(--track); font-size: 12px; cursor: pointer; }
    .chip input { margin: 0; accent-color: var(--ink); }
    .actions { display: flex; gap: 6px; align-items: center; flex-wrap: wrap; padding-top: 12px; border-top: 1px solid var(--line); }
    button { font: inherit; border-radius: 9px; padding: 7px 12px; cursor: pointer; border: 1px solid transparent; }
    .primary { background: var(--ink); color: var(--paper); font-weight: 600; }
    .primary:hover { opacity: .88; }
    .secondary { background: transparent; color: var(--ink); border-color: var(--line); }
    .secondary:hover { background: var(--track); }
    .link { background: none; color: var(--ink-3); padding: 7px 2px; margin-left: auto; }
    .link:hover { color: var(--ink); }
    button:focus-visible, .chip:focus-within { outline: 2px solid var(--focus); outline-offset: 2px; }
    button:disabled { opacity: .6; cursor: progress; }
    .small { padding: 5px 11px; font-size: 12px; }
  `;
})();
