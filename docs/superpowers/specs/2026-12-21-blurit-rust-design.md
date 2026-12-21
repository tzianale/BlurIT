# BlurIt 2.0 design: Rust core, clean copies

## Intent

BlurIt 1.0 shows what a file leaks before you upload it, then lets you upload it anyway. 2.0
removes the leak: the page receives a clean copy. It also has to read as careful security
work, since the repo will be public next to the owner's e-ID research.

## Goals

1. Risk score (red / yellow / green) with reasons, for JPEG and PNG first, then PDF, HEIC,
   WebP, TIFF and Office files.
2. **Upload clean copy** for files from the file picker, drag-and-drop and paste.
3. Per-site rules: always clean, always ask (default), never touch.
4. Hidden content: JPEG thumbnail that differs from the image, PDF hidden text, text under
   black boxes, attachments, Office tracked changes, comments, hidden sheets, speaker notes.
5. Location preview from bundled data.
6. Face and licence-plate blur with a bundled model.

## Non-goals

- Chrome. Firefox only for now (manifest and code stay close enough to port later).
- Video and audio cleaning. Unknown formats are passed through with a "not checked" note.
- Street-level place names: the bundled data is towns and villages, not streets. Precise
  enough to show the risk, small enough to ship.

## Anti-goals (failure even if it works)

- Any network request from the extension.
- A broken upload: the page must always get a file, clean or original.
- A frozen tab on large or malformed files.
- Re-encoded pixels when only metadata was removed.

## Approaches considered

1. **Rust core in the background script, thin content script (chosen).** The content script
   catches the file, sends the bytes to the background, which runs the WASM core and returns
   the report and clean copy. One WASM instance, no page CSP issues, the page never sees our code.
2. Rust core in the content script. Faster for small files (no message copy), but WASM in
   content scripts depends on the page's CSP and loads one instance per frame.
3. Rust crates per format from crates.io for everything. Less code, but the stripping has to
   be byte-exact and lossless, and most crates only read. Chosen mix: hand-written parsers for
   the container formats (JPEG, PNG, WebP/RIFF, ISOBMFF/HEIC, TIFF/EXIF) where we must rewrite
   bytes, crates for the heavy formats (ZIP for Office, a PDF library, JPEG decode/encode and an
   ONNX runtime for the blur).

## Layout (builder's call, stated)

```
core/        blurit-core: parsers, findings, score, clean, location, blur. No I/O.
wasm/        blurit-wasm: wasm-bindgen wrapper, JSON in/out.
cli/         blurit: `blurit check FILE...`, `blurit clean FILE -o OUT` (testing and handy).
fuzz/        cargo-fuzz targets per format (nightly).
extension/   manifest, background, content script, popup, built wasm in extension/wasm/.
samples/     real sample files made with exiftool, ImageMagick, LibreOffice, Ghostscript.
scripts/     build.sh (wasm + extension zip), make-samples.sh, e2e test (Selenium + geckodriver).
data/        bundled place and outline data, with attribution.
```

## Core API

- `analyze(bytes, name, mime) -> Report { format, findings[], score, cleanable, note }`.
  A finding has a field, a display value, a category and a severity (red/yellow).
- `clean(bytes) -> Cleaned { bytes, removed[] }` or an error saying why it can't.
- After `clean`, `analyze` of the output must report no findings: tested for every sample.
- Location: `place_near(lat, lon) -> { name, country, km }` and `map_svg(lat, lon)`.
- Blur: `detect(bytes) -> boxes[]`, `blur(bytes, boxes) -> jpeg bytes`.

Format detection by magic bytes, not by the MIME type the page reports.

## Extension flow

- Content script listens in the capture phase on `window` for `input`/`change` on file
  inputs, `drop` and `paste` with files. It stops the event, reads the files (async, never
  more than the size cap into memory), asks the background, then:
  - **always clean:** swaps in the clean copies and re-dispatches the event.
  - **always ask:** if anything is red or yellow, shows a small in-page panel (shadow DOM)
    with the score, the reasons and **Upload clean copy** / **Upload original**.
  - **never touch:** nothing is intercepted.
- Files above 200 MB (my call) are not cleaned: analysed from the head and tail only and
  passed through with a note.
- Paste: Firefox ignores `clipboardData` in a synthetic paste event, so a pasted file can't
  be swapped. Image data the browser makes itself (screenshots) can't carry metadata and
  passes. A file pasted from disk is held and checked: nothing found, or "Paste original",
  lets the same file through on the next paste (30 s); "Download clean copy" saves it to
  upload instead. Found during the build, by test.
- Badge: worst score on the page as a coloured dot; popup lists files, reasons, the site
  rule, location preview and blur.

## Risk rules

- Red: GPS; person names (Artist, Author, Creator, LastModifiedBy, XMP dc:creator, PNG Author);
  camera body and lens serials, image unique ID; hidden content.
- Yellow: Make, Model, Software, lens model, dates, editing history (XMP history, Office
  revision count, PDF producer/creator tool), comments without names.
- Green: nothing found.

## Testing

- Unit tests per parser on generated real files in `samples/`.
- Round trip: `clean` then `analyze` finds nothing; cleaned images decode to identical pixels.
- Fuzz every parser and the cleaners; also a time limit per input in tests.
- End-to-end in Firefox (Selenium + geckodriver, temporary add-on): file input, drop and
  paste on a local test page, checking that the page receives the clean bytes.

## Left to the builder

Exact crates, data sources (with licences recorded in `data/README.md`), the blur model
(must be permissively licensed and bundled), and UI details within the existing popup style.

## Blur (added after the first build)

- Models, bundled and run with tract in the worker: YuNet (faces), LPD-YuNet (plates), PP-OCRv3 detection (text; finds text, doesn't read it).
- Faces and plates: whole photo plus four overlapping tiles at most 1600 px. Text: once, on the whole photo at 736 px.
- Faces get a mosaic; plates and text get one flat colour, because pixelated text can be read back.
- Faces and plates start ticked. Text starts unticked (photos are full of harmless signs and logos) with one checkbox for all of it; single boxes toggle on the preview, which shows the result.
- The blurred file is re-encoded without metadata, upright.

## Look

Ink-and-paper neutrals; colour only for the scores (tinted pills, no stripes); dark mode from the system. The mark is a 3x3 mosaic going from blurred to sharp.
