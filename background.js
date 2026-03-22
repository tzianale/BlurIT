let results = [];
let notifEnabled = true;
let totalScanned = 0; // lifetime counter — never resets
let tabCounts = {}; // per-tab file count for badge

// Load persisted state on startup
browser.storage.local.get(["results", "notifEnabled", "totalScanned"]).then((data) => {
    if (data.results) results = data.results;
    if (data.notifEnabled !== undefined) notifEnabled = data.notifEnabled;
    if (data.totalScanned !== undefined) totalScanned = data.totalScanned;
});

function saveState() {
    browser.storage.local.set({ results, notifEnabled, totalScanned });
}

// Reset badge when a tab navigates
browser.tabs.onUpdated.addListener((tabId, changeInfo) => {
    if (changeInfo.status === "loading") {
        tabCounts[tabId] = 0;
        browser.action.setBadgeText({ text: "", tabId });
    }
});

browser.tabs.onRemoved.addListener((tabId) => {
    delete tabCounts[tabId];
});

browser.runtime.onMessage.addListener((message, sender) => {
    if (message.type === "metadata") {
        results.push(message.data);
        totalScanned++;
        saveState();

        // Per-tab badge
        if (sender.tab) {
            const tabId = sender.tab.id;
            tabCounts[tabId] = (tabCounts[tabId] || 0) + 1;
            browser.action.setBadgeText({ text: String(tabCounts[tabId]), tabId });
            browser.action.setBadgeBackgroundColor({ color: "#e06030" });
        }

        // System notification
        if (notifEnabled) {
            const d = message.data;
            const hasWarnings = d.warnings && d.warnings.length > 0;
            browser.notifications.create({
                type: "basic",
                iconUrl: "icons/icon-96.png",
                title: hasWarnings ? "BlurIt — Metadata Warning" : "BlurIt — File Scanned",
                message: hasWarnings
                    ? d.name + ": " + d.warnings.join(", ")
                    : d.name + ": No sensitive metadata found",
            });
        }
        return;
    }

    if (message.type === "getResults") {
        return Promise.resolve({ results, totalScanned });
    }

    if (message.type === "clearResults") {
        results = [];
        saveState();
        return Promise.resolve(true);
    }

    if (message.type === "getNotifEnabled") {
        return Promise.resolve(notifEnabled);
    }

    if (message.type === "setNotifEnabled") {
        notifEnabled = message.value;
        saveState();
        return Promise.resolve(true);
    }

});
