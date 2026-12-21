#!/usr/bin/env python3
"""End-to-end test: BlurIt as a temporary add-on in Firefox, driven by Selenium.

Checks which bytes a page receives through the file picker, drag-and-drop and paste,
for each choice in the panel and each site rule. Run scripts/build.sh first.

    python3 e2e/run.py
"""
import base64
import functools
import os
import hashlib
import http.server
import json
import subprocess
import sys
import threading
import tempfile
import time
from pathlib import Path

from selenium import webdriver
from selenium.webdriver.common.action_chains import ActionChains
from selenium.webdriver.common.keys import Keys

ROOT = Path(__file__).resolve().parent.parent
UUID = "3c1b6f2e-8d7a-4b5e-9f10-b1a2b3c4d5ee"
ADDON_ID = "blurit@shilahunter.proton.me"
CLI = ROOT / "target/release/blurit"

failures = []


def check(name, ok, detail=""):
    print(("PASS " if ok else "FAIL ") + name + (f"  ({detail})" if detail and not ok else ""))
    if not ok:
        failures.append(name)


def sha(b):
    return hashlib.sha256(b).hexdigest()


def clean_sha(path):
    with tempfile.TemporaryDirectory() as t:
        out = Path(t) / "clean"
        subprocess.run([CLI, "clean", path, "-o", out], capture_output=True, check=True)
        return sha(out.read_bytes())


def serve():
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(ROOT))
    handler.log_message = lambda *a: None
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    global BASE
    BASE = f"http://127.0.0.1:{srv.server_address[1]}"
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def received(d, n, timeout=10):
    end = time.time() + timeout
    while time.time() < end:
        r = d.execute_script("return window.received")
        if len(r) >= n:
            return r
        time.sleep(0.1)
    return d.execute_script("return window.received")


def open_page(d):
    d.get(f"{BASE}/e2e/page.html")
    time.sleep(0.3)


def pick(d, rel):
    d.find_element("id", "picker").send_keys(str(ROOT / rel))


def press(d, *keys, wait=1.5):
    time.sleep(wait)  # the panel appears once the background has checked the file
    ActionChains(d).send_keys(*keys).perform()


def set_rule(d, rule):
    """Set the site rule from an extension page (opened via Firefox's chrome context)."""
    url = f"moz-extension://{UUID}/popup/popup.html"
    before = set(d.window_handles)
    with d.context(d.CONTEXT_CHROME):
        d.execute_script(
            "gBrowser.selectedTab = gBrowser.addTab(arguments[0], "
            "{triggeringPrincipal: Services.scriptSecurityManager.getSystemPrincipal()});",
            url,
        )
    time.sleep(0.5)
    main_handle = d.current_window_handle
    tab = (set(d.window_handles) - before).pop()
    d.switch_to.window(tab)
    d.execute_async_script(
        "const [r, done] = arguments;"
        "browser.storage.local.set({rules: r ? {'127.0.0.1': r} : {}}).then(() => done());",
        rule if rule != "ask" else None,
    )
    d.close()
    d.switch_to.window(main_handle)


def extension_page(d, script, *args):
    """Runs an async script in an extension page (opened via Firefox's chrome context)."""
    url = f"moz-extension://{UUID}/popup/popup.html"
    before = set(d.window_handles)
    with d.context(d.CONTEXT_CHROME):
        d.execute_script(
            "gBrowser.selectedTab = gBrowser.addTab(arguments[0], "
            "{triggeringPrincipal: Services.scriptSecurityManager.getSystemPrincipal()});",
            url,
        )
    time.sleep(0.5)
    main_handle = d.current_window_handle
    d.switch_to.window((set(d.window_handles) - before).pop())
    try:
        return d.execute_async_script(script, *args)
    finally:
        d.close()
        d.switch_to.window(main_handle)


def received_bytes(d, i):
    b64 = d.execute_async_script(
        "const [i, done] = arguments; const r = new FileReader();"
        "r.onload = () => done(r.result.split(',')[1]); r.readAsDataURL(window.receivedFiles[i]);",
        i,
    )
    return base64.b64decode(b64)


def cli(*args):
    return subprocess.run([CLI, *map(str, args)], capture_output=True, text=True)


# Detection and blur on a full-size phone photo, in the extension's own worker.
WORKER_TIMING = """
const [b64, done] = arguments;
const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
const w = new Worker("/worker.js");
const run = (msg, transfer) => new Promise((ok) => { w.onmessage = (e) => ok(e.data); w.postMessage(msg, transfer); });
(async () => {
  await run({ id: 0, bytes: new Uint8Array([0]) }, []);  // load the core first
  let t = performance.now();
  const det = await run({ id: 1, op: "detect", bytes: bytes.slice(), previewMax: 640 }, []);
  const detectMs = performance.now() - t;
  t = performance.now();
  const bl = await run({ id: 2, op: "blur", bytes, areas: det.areas || [] }, []);
  const blurMs = performance.now() - t;
  w.terminate();
  done({ ok: det.ok && bl.ok, found: (det.areas || []).length, detectMs, blurMs, error: det.error || bl.error });
})();
"""


def main():
    os.environ["MOZ_REMOTE_ALLOW_SYSTEM_ACCESS"] = "1"  # test-only: lets the driver open extension pages
    subprocess.run(["cargo", "build", "-q", "--release", "-p", "blurit-cli"], cwd=ROOT, check=True)
    srv = serve()
    opts = webdriver.FirefoxOptions()
    opts.add_argument("-headless")
    opts.set_preference("extensions.webextensions.uuids", json.dumps({ADDON_ID: UUID}))
    opts.set_preference("devtools.console.stdout.content", True)
    opts.set_preference("devtools.console.stdout.chrome", True)
    downloads = Path(tempfile.mkdtemp())
    opts.set_preference("browser.download.folderList", 2)
    opts.set_preference("browser.download.dir", str(downloads))
    opts.set_preference("browser.download.useDownloadDir", True)
    opts.set_preference("browser.download.always_ask_before_handling_new_types", False)
    log = ROOT / "target/e2e-firefox.log"
    service = webdriver.FirefoxService(log_output=str(log))
    d = webdriver.Firefox(options=opts, service=service)
    try:
        d.install_addon(str(ROOT / "dist/blurit.zip"), temporary=True)
        full = "samples/jpeg/full.jpg"
        orig, clean = sha((ROOT / full).read_bytes()), clean_sha(ROOT / full)

        # Ask (default): the panel offers clean copy / original / cancel.
        open_page(d)
        pick(d, full)
        press(d, Keys.ENTER)
        r = received(d, 1)
        check("picker, ask, clean copy", len(r) == 1 and r[0]["sha"] == clean, r)

        open_page(d)
        pick(d, full)
        press(d, Keys.TAB, Keys.ENTER)
        r = received(d, 1)
        check("picker, ask, original", len(r) == 1 and r[0]["sha"] == orig, r)

        open_page(d)
        pick(d, full)
        press(d, Keys.TAB, Keys.TAB, Keys.ENTER)
        time.sleep(1)
        r = d.execute_script("return window.received")
        value = d.execute_script("return document.getElementById('picker').value")
        check("picker, ask, cancel", r == [] and value == "", (r, value))

        # While the panel is open, the page sees no file in the input.
        open_page(d)
        pick(d, full)
        time.sleep(1.5)
        n = d.execute_script("return document.getElementById('picker').files.length")
        check("picker, original hidden while deciding", n == 0, n)
        ActionChains(d).send_keys(Keys.ENTER).perform()
        received(d, 1)

        # A file input inside a closed shadow root.
        open_page(d)
        host = d.find_element("id", "shadowhost")
        ActionChains(d).move_to_element(host).click().perform()  # the user touches the component
        d.execute_script("window.shadowInput.dispatchEvent(new Event('focus'))")
        shadow_input = d.execute_script("return window.shadowInput")
        shadow_input.send_keys(str(ROOT / full))
        press(d, Keys.ENTER)
        r = received(d, 1)
        check("closed shadow root, ask, clean copy",
              len(r) == 1 and r[0]["sha"] == clean and r[0]["via"] == "shadow", r)

        open_page(d)
        pick(d, "samples/jpeg/clean.jpg")
        r = received(d, 1, timeout=5)
        check("picker, nothing found, no panel",
              len(r) == 1 and r[0]["sha"] == sha((ROOT / "samples/jpeg/clean.jpg").read_bytes()), r)

        open_page(d)
        d.execute_script("simulateDrop(arguments[0])", "/" + full)
        press(d, Keys.ENTER)
        r = received(d, 1)
        check("drop, ask, clean copy", len(r) == 1 and r[0]["sha"] == clean and r[0]["via"] == "drop", r)

        # Face and plate blur: find, untick one face, blur and upload.
        with tempfile.TemporaryDirectory() as t:
            big = Path(t) / "phone.jpg"
            subprocess.run(["magick", ROOT / "samples/blur/people.jpg", "-resize", "4032x3024!", big], check=True)
            res = extension_page(d, WORKER_TIMING, base64.b64encode(big.read_bytes()).decode())
        print(f"     4032x3024 photo: detect {res['detectMs']:.0f} ms, blur {res['blurMs']:.0f} ms")
        check("blur, 4032x3024 photo detected and blurred in under 3 s",
              res["ok"] and res["found"] >= 2 and res["detectMs"] + res["blurMs"] < 3000, res)

        people = "samples/blur/people.jpg"
        open_page(d)
        pick(d, people)
        time.sleep(1.5)
        ActionChains(d).key_down(Keys.SHIFT).send_keys(Keys.TAB).key_up(Keys.SHIFT).perform()
        press(d, Keys.ENTER, wait=0.2)  # "Hide faces and plates"
        # Untick "Face 1"; past "Face 2" and "Text" (unticked by default) to "Blur and upload".
        press(d, Keys.SPACE, Keys.TAB, Keys.TAB, Keys.TAB, wait=4)
        press(d, Keys.ENTER, wait=0.3)
        r = received(d, 1, timeout=15)
        ok = len(r) == 1 and r[0]["sha"] not in (sha((ROOT / people).read_bytes()), clean_sha(ROOT / people))
        check("picker, blur and upload", ok, r)
        if ok:
            with tempfile.TemporaryDirectory() as t:
                out = Path(t) / "blurred.jpg"
                out.write_bytes(received_bytes(d, 0))
                left = cli("faces", out).stdout
                check("blurred upload keeps only the unticked face", left.count("Face ") == 1, left)
                check("blurred upload has no metadata", cli("check", out).returncode == 0, cli("check", out).stdout)

        # Always clean: no panel.
        set_rule(d, "clean")
        open_page(d)
        pick(d, full)
        r = received(d, 1)
        check("picker, always clean", len(r) == 1 and r[0]["sha"] == clean, r)

        open_page(d)
        d.execute_script("simulateDrop(arguments[0])", "/" + full)
        r = received(d, 1)
        check("drop, always clean", len(r) == 1 and r[0]["sha"] == clean, r)

        for doc in ["samples/pdf/hidden.pdf", "samples/office/review.docx", "samples/heic/photo.heic"]:
            open_page(d)
            pick(d, doc)
            r = received(d, 1)
            check(f"picker, always clean, {Path(doc).suffix}", len(r) == 1 and r[0]["sha"] == clean_sha(ROOT / doc), r)

        png = "samples/png/text.png"
        open_page(d)
        pick(d, png)
        r = received(d, 1)
        check("picker, always clean, PNG", len(r) == 1 and r[0]["sha"] == clean_sha(ROOT / png), r)

        # Never touch: the page gets the original straight away.
        set_rule(d, "never")
        open_page(d)
        pick(d, full)
        r = received(d, 1, timeout=3)
        check("picker, never touch", len(r) == 1 and r[0]["sha"] == orig, r)
        set_rule(d, "ask")

        # Paste: headless Firefox's clipboard only holds text, so a pasted file is tested
        # on the harness page, which runs the real extension scripts in the page itself.
        def harness():
            d.get(f"{BASE}/e2e/harness.html")
            time.sleep(0.5)

        harness()
        d.execute_script("pasteFile(arguments[0])", "/" + full)
        time.sleep(1.5)
        check("paste from disk, held while BlurIt asks", d.execute_script("return window.received") == [])
        press(d, Keys.TAB, Keys.ENTER, wait=0)  # "Paste original"
        d.execute_script("pasteFile(arguments[0])", "/" + full)
        r = received(d, 1)
        check("paste again uploads the original", len(r) == 1 and r[0]["sha"] == orig, r)

        harness()
        d.execute_script("pasteFile(arguments[0])", "/" + full)
        press(d, Keys.ENTER)  # "Download clean copy"
        got = None
        for _ in range(50):
            files = [f for f in downloads.iterdir() if not f.name.endswith(".part")]
            if files:
                got = sha(files[0].read_bytes())
                break
            time.sleep(0.2)
        check("paste, download clean copy", got == clean, got)
        time.sleep(0.5)
        check("paste, nothing reaches the page after download", d.execute_script("return window.received") == [])

        harness()
        d.execute_script("pasteFile(arguments[0])", "/samples/jpeg/clean.jpg")
        time.sleep(1.5)
        d.execute_script("pasteFile(arguments[0])", "/samples/jpeg/clean.jpg")
        r = received(d, 1)
        check("paste, nothing found, second paste goes through", len(r) == 1, r)

        # Location preview: place name and an offline map drawn by the core.
        harness()
        d.execute_script("pasteFile(arguments[0])", "/samples/jpeg/gps.jpg")
        time.sleep(2)
        text = d.execute_script("return panelText()")
        check("panel shows where a photo was taken",
              "Taken near Zürich" in text and d.execute_script("return panelHas('.where svg path')"), text)
        press(d, Keys.ESCAPE, wait=0)

        # Popup: the files of the page, with score, findings and the map.
        d.get(f"{BASE}/e2e/popup-harness.html?files=/samples/jpeg/gps.jpg,/samples/office/review.docx")
        n = d.execute_async_script("popupReady.then(arguments[0])")
        text = d.execute_script("return document.body.innerText")
        check("popup lists files with score and place",
              n == 2 and "Personal data" in text and "Taken near" in text and "Blurred copy uploaded" in text, text[:300])

        harness()
        d.execute_script("pasteFile(arguments[0], true)", "/" + full)
        r = received(d, 1, timeout=3)
        check("paste of browser-made image data is not held", len(r) == 1, r)
    finally:
        d.quit()
        srv.shutdown()
    print(f"\n{'All passed' if not failures else str(len(failures)) + ' failed: ' + ', '.join(failures)}")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
