const HINTS = {
  clean: "Files are cleaned automatically before upload.",
  ask: "BlurIt asks before uploading a file that reveals something.",
  never: "BlurIt does nothing on this site.",
};
const SCORE_TEXT = { red: "Personal data", yellow: "Some details", green: "Nothing found" };
const OUTCOME_TEXT = {
  clean: "Clean copy uploaded",
  auto: "Cleaned automatically",
  original: "Original uploaded",
  cancelled: "Upload cancelled",
  checking: "Waiting for your choice",
  "downloaded clean copy": "Clean copy downloaded",
  blurred: "Blurred copy uploaded",
  "downloaded blurred copy": "Blurred copy downloaded",
  "nothing found": "",
};

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

async function main() {
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  let host = "";
  try { host = new URL(tab.url).hostname; } catch (e) {}
  document.getElementById("host").textContent = host || "this page";

  const buttons = document.querySelectorAll(".rules button");
  const { rules = {} } = await browser.storage.local.get("rules");
  const show = (rule) => {
    buttons.forEach((b) => {
      const on = b.dataset.rule === rule;
      b.classList.toggle("on", on);
      b.setAttribute("aria-checked", String(on));
    });
    document.getElementById("rule-hint").textContent = HINTS[rule];
  };
  show(rules[host] || "ask");
  buttons.forEach((b) => {
    b.disabled = !host;
    b.onclick = async () => {
      const { rules = {} } = await browser.storage.local.get("rules");
      if (b.dataset.rule === "ask") delete rules[host];
      else rules[host] = b.dataset.rule;
      await browser.storage.local.set({ rules });
      show(b.dataset.rule);
    };
  });

  const files = await browser.runtime.sendMessage({ type: "tabFiles", tabId: tab.id });
  const list = document.getElementById("file-list");
  document.getElementById("empty").hidden = files.length > 0;
  if (files.length) {
    const flagged = files.filter((f) => f.report.score !== "green").length;
    document.getElementById("summary").textContent =
      `${files.length} file${files.length > 1 ? "s" : ""}` + (flagged ? `, ${flagged} flagged` : "");
  }
  for (const f of [...files].reverse()) {
    const card = el("div", "file " + f.report.score);
    const head = el("div", "file-head");
    head.append(el("strong", "name", f.name), el("span", "pill " + f.report.score, SCORE_TEXT[f.report.score]));
    card.append(head);
    if (OUTCOME_TEXT[f.outcome]) card.append(el("div", "outcome", OUTCOME_TEXT[f.outcome]));
    if (f.report.findings.length) {
      const ul = el("ul");
      const seen = new Set();
      const gps = f.report.gps;
      if (gps) {
        const li = el("li", "red");
        li.append(el("span", "label", "GPS position"), el("span", "value", `${gps.lat.toFixed(5)}, ${gps.lon.toFixed(5)}`));
        ul.append(li);
      }
      const rank = { red: 0, yellow: 1 };
      for (const x of [...f.report.findings].sort((a, b) => (rank[a.severity] ?? 2) - (rank[b.severity] ?? 2))) {
        if (gps && x.label === "GPS position") continue;
        if (seen.has(x.label + x.value)) continue;
        seen.add(x.label + x.value);
        const li = el("li", x.severity);
        li.append(el("span", "label", x.label), el("span", "value", x.value));
        ul.append(li);
      }
      card.append(ul);
    }
    const loc = f.report.location;
    if (loc) {
      let text = `Taken near ${loc.place}`;
      if (loc.km >= 1) text += ` (${loc.km} km away)`;
      if (loc.town) text += `, ${loc.town_km} km from ${loc.town}`;
      card.append(el("p", "where-text", text));
      const svg = new DOMParser().parseFromString(loc.svg, "image/svg+xml").documentElement;
      if (svg && svg.nodeName === "svg") {
        svg.setAttribute("width", "100%");
        svg.removeAttribute("height");
        svg.classList.add("map");
        card.append(document.importNode(svg, true));
      }
    }
    for (const n of f.report.notes) card.append(el("p", "note", n));
    list.append(card);
  }
}

main();
