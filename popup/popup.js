document.addEventListener("DOMContentLoaded", async () => {
    const fileListEl = document.getElementById("file-list");
    const emptyEl = document.getElementById("empty");
    const clearBtn = document.getElementById("clear-btn");
    const counterEl = document.getElementById("counter-number");
    const notifToggle = document.getElementById("notif-toggle");

    // Load notification preference
    try {
        const stored = await browser.runtime.sendMessage({ type: "getNotifEnabled" });
        notifToggle.checked = stored !== false;
    } catch (e) {}

    notifToggle.addEventListener("change", () => {
        browser.runtime.sendMessage({ type: "setNotifEnabled", value: notifToggle.checked });
    });

    // Load results
    let data;
    try {
        data = await browser.runtime.sendMessage({ type: "getResults" });
    } catch (e) {
        return;
    }

    const results = data ? data.results : [];
    const totalScanned = data ? data.totalScanned : 0;

    const counterDetailEl = document.getElementById("counter-detail");
    updateCounter(counterEl, counterDetailEl, results || [], totalScanned);

    if (!results || results.length === 0) return;

    emptyEl.style.display = "none";

    for (let i = results.length - 1; i >= 0; i--) {
        fileListEl.appendChild(buildFileCard(results[i], i === results.length - 1));
    }

    clearBtn.addEventListener("click", async () => {
        await browser.runtime.sendMessage({ type: "clearResults" });
        fileListEl.textContent = "";
        emptyEl.style.display = "";
        updateCounter(counterEl, counterDetailEl, [], totalScanned);
    });
});

function updateCounter(el, detailEl, results, totalScanned) {
    const current = results.length;
    const withData = results.filter((r) => {
        if (!r.metadata) return false;
        const keys = Object.keys(r.metadata).filter((k) => k !== "format" && k !== "info");
        return keys.length > 0;
    }).length;

    el.textContent = totalScanned;

    if (current === 0) {
        detailEl.textContent = "";
    } else {
        const parts = [current + " in history"];
        if (withData > 0) parts.push(withData + " with metadata");
        detailEl.textContent = parts.join(" \u00B7 ");
    }
}

function buildFileCard(result, expandFirst) {
    const card = document.createElement("div");
    card.className = "file-card";

    const hasGPS = result.metadata && result.metadata.gps;
    const hasWarnings = result.warnings && result.warnings.length > 0;

    if (hasGPS) card.classList.add("has-gps");
    else if (hasWarnings) card.classList.add("has-warnings");

    // --- Summary row ---
    const summary = document.createElement("div");
    summary.className = "file-summary";

    const arrow = document.createElement("span");
    arrow.className = "file-expand";
    arrow.textContent = "\u25B6";

    const name = document.createElement("span");
    name.className = "file-name";
    name.textContent = result.name;
    name.title = result.name;

    const badges = document.createElement("span");
    badges.className = "file-badges";

    if (result.metadata && result.metadata.format) {
        badges.appendChild(makeBadge(result.metadata.format, "badge-format"));
    }

    if (hasGPS) {
        badges.appendChild(makeBadge("GPS", "badge-gps"));
    } else if (hasWarnings) {
        badges.appendChild(makeBadge(result.warnings.length + " warn", "badge-warning"));
    } else {
        badges.appendChild(makeBadge("clean", "badge-clean"));
    }

    const size = document.createElement("span");
    size.className = "file-size";
    size.textContent = formatSize(result.size);

    summary.appendChild(arrow);
    summary.appendChild(name);
    summary.appendChild(badges);
    summary.appendChild(size);

    // --- Detail panel ---
    const detail = document.createElement("div");
    detail.className = "file-detail";

    if (result.type) {
        const typeLabel = document.createElement("span");
        typeLabel.className = "file-type-label";
        typeLabel.textContent = result.type;
        detail.appendChild(typeLabel);
    }

    if (hasWarnings) {
        for (const w of result.warnings) {
            const warn = document.createElement("div");
            warn.className = "warning-line";
            warn.textContent = "\u26A0 " + w;
            detail.appendChild(warn);
        }
    }

    const meta = result.metadata;
    if (meta && meta.error) {
        const p = document.createElement("p");
        p.className = "error";
        p.textContent = "Error: " + meta.error;
        detail.appendChild(p);
    } else if (meta) {
        renderMetadata(detail, meta);
    }

    summary.addEventListener("click", () => {
        card.classList.toggle("expanded");
    });

    card.appendChild(summary);
    card.appendChild(detail);

    if (expandFirst) card.classList.add("expanded");

    return card;
}

function makeBadge(text, cls) {
    const b = document.createElement("span");
    b.className = "badge " + cls;
    b.textContent = text;
    return b;
}

function renderMetadata(container, meta) {
    const skip = new Set(["format", "gps"]);

    const mainFields = Object.entries(meta).filter(([k, v]) => !skip.has(k) && v !== null && v !== undefined);
    if (mainFields.length > 0) {
        const section = createSection(meta.format || "Metadata");
        for (const [key, val] of mainFields) {
            addRow(section, key, formatValue(val));
        }
        container.appendChild(section);
    }

    if (meta.gps) {
        const section = createSection("GPS Location");
        for (const [key, val] of Object.entries(meta.gps)) {
            addRow(section, key, formatValue(val));
        }
        container.appendChild(section);
    }
}

function createSection(title) {
    const div = document.createElement("div");
    div.className = "meta-section";
    const h2 = document.createElement("h2");
    h2.textContent = title;
    div.appendChild(h2);
    return div;
}

function addRow(section, key, value) {
    const row = document.createElement("div");
    row.className = "meta-row";
    const keySpan = document.createElement("span");
    keySpan.className = "meta-key";
    keySpan.textContent = key;
    const valSpan = document.createElement("span");
    valSpan.className = "meta-val";
    valSpan.textContent = String(value);
    row.appendChild(keySpan);
    row.appendChild(valSpan);
    section.appendChild(row);
}

function formatValue(val) {
    if (typeof val === "boolean") return val ? "Yes" : "No";
    if (Array.isArray(val)) return val.join(", ");
    return String(val);
}

function formatSize(bytes) {
    if (bytes < 1024) return bytes + " B";
    if (bytes < 1048576) return (bytes / 1024).toFixed(1) + " KB";
    return (bytes / 1048576).toFixed(1) + " MB";
}
