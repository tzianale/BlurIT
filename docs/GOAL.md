# Goal: BlurIt 2.0

Rewrite BlurIt as a Rust core compiled to WebAssembly with a thin Firefox extension around it,
so that it doesn't only **show** what a file leaks but **removes** it before the upload, without
the file ever leaving the browser.

## Ground rules

- **Nothing leaves the machine.** No network requests, no analytics, no remote models. This
  stays true for every feature below, including the map and the face blur.
- **The Rust core does all file work:** reading, scoring, stripping, blurring. JavaScript only
  wires up the page, the popup and the settings.
- **Never break an upload.** If BlurIt can't clean a file, the original goes through unchanged
  and the user sees why.
- **Clean means lossless where possible:** remove metadata segments, don't re-encode pixels.
  Re-encoding happens only for the blur.

## Features

### 1. Upload a clean copy
When a selected file contains metadata, BlurIt offers **Upload clean copy** and swaps the file
in the input for the stripped version before the page reads it.

Done when:
- JPEG, PNG, WebP, HEIC, PDF and Office files (docx/xlsx/pptx) can be cleaned.
- The page receives the clean file through both the file picker and drag-and-drop.
- The cleaned file opens normally and the core finds no metadata left in it.

### 2. Site rules
Per-site setting: **always clean**, **always ask** (default) or **never touch**.

Done when:
- Rules are set from the popup for the current site and listed in settings.
- On "always clean" sites, files are cleaned with no prompt; on "never touch" sites, BlurIt does nothing.

### 3. Location preview
If a photo has GPS data, show the nearest place and a small offline map: "Taken near
Bahnhofstrasse, Zürich".

Done when:
- The place name comes from a dataset shipped with the extension: no geocoding service, no map tiles.
- Coordinates are shown in decimal degrees and on a simple map drawn from bundled outlines.

### 4. Risk score
Each file gets **red**, **yellow** or **green**. The icon badge shows the worst score on the page.

- **Red:** GPS, a person's name (author, artist, last modified by), device serial numbers, hidden content (feature 5).
- **Yellow:** camera or software model, dates, editing history.
- **Green:** nothing found.

Done when:
- The score rules live in one place in the core and are tested.
- The popup shows why each file got its colour.

### 5. Hidden content
Detect content the user can't see but the recipient can:

- **JPEG:** an embedded thumbnail that differs from the main image, e.g. an uncropped original.
- **PDF:** hidden text layers, text under black boxes, form data, attachments.
- **Office:** tracked changes, comments, hidden sheets or slides, speaker notes.

Done when each case is reported as red and removed by **Upload clean copy** where the format
allows it. If it can't be removed, it's still reported.

### 6. Face and plate blur
Detect faces and licence plates in a photo and offer to blur them before the upload.

Done when:
- Detection runs locally with a small model bundled with the extension.
- The user sees the detected areas, can untick any of them, and uploads the blurred copy.
- A typical phone photo is processed in under 3 seconds.

### 7. Device fingerprint warning
Warn when a photo carries body or lens serial numbers or a unique device ID, which can tie
photos posted on separate accounts to the same camera.

Done when these fields are detected in JPEG, HEIC and TIFF, scored red, and always stripped
by **Upload clean copy**.

### 8. Pasted files
Check images and files pasted into a page, not only those selected or dropped.

Done when pasted files are scored like any other file. Where the page allows it, the clean copy
is what gets pasted; otherwise BlurIt warns before the upload.

## Order

1. Rust core: parsers and stripping for JPEG and PNG, risk score (4), device serials (7), tests.
2. Extension shell: file picker, drag-and-drop and paste (8), clean copy (1).
3. Site rules (2), more formats (PDF, HEIC, WebP, Office), hidden content (5).
4. Location preview (3).
5. Face and plate blur (6).

## Quality bar

- Every parser is tested on real sample files and fuzzed: malformed files must never crash
  the extension or hang a tab.
- Large files (1 GB videos) don't freeze the page: read only what each format needs.
- Published on addons.mozilla.org, with the build steps for the WebAssembly part.
