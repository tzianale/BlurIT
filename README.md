# BlurIt

A Firefox extension that shows what a file reveals about you before you upload it, then removes it.

<img src="docs/screenshot.png" alt="Left: BlurIt's panel before an upload, with the GPS position, owner name, a map of where the photo was taken and two faces ready to blur. Right: the popup with the site rule and the files checked on the page." width="640">

- **Checks** every file you pick, drop or paste on any site: GPS position, names, camera and lens serial numbers, hidden content (red); camera model, software, dates, editing history (yellow). The toolbar badge shows the worst file on the page; the popup says why.
- **Cleans** JPEG, PNG, WebP, HEIC, TIFF, PDF and Word/Excel/PowerPoint files without re-encoding them, and uploads the clean copy instead. PDFs lose invisible and covered text, comments, attachments and earlier versions; Office files lose comments, tracked changes and authors.
- **Shows where** a photo was taken, on a map drawn from bundled data.
- **Blurs** faces, licence plates and text in photos. Faces and plates are ticked for you; text is one click. The preview shows exactly what will be hidden.
- **Per site**: always clean, always ask (default), or never touch, set from the popup.

Everything runs on your machine. BlurIt makes no network requests. If a file can't be cleaned, the original is uploaded and BlurIt tells you why. Firefox doesn't let an extension swap a pasted file, so for a paste BlurIt offers a clean copy to download.

## Build

Needs Rust with the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.130:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130
scripts/build.sh        # builds the core to WebAssembly in extension/wasm/ and packs dist/blurit.zip
```

That is the build the Firefox Add-ons store needs from the source: the WebAssembly in the package comes from `core/` and `wasm/` this way. The models and map data are bundled from `models/` and `data/`.

To try it: `about:debugging` → This Firefox → Load Temporary Add-on → `extension/manifest.json`.

## Test

```sh
cargo test                    # parsers and cleaners on the files in samples/
python3 e2e/run.py            # the add-on in headless Firefox (needs selenium, geckodriver)
scripts/fuzz.sh 600           # cargo-fuzz, 10 minutes per target (needs nightly)
cargo run -p blurit-cli -- check photo.jpg   # the core from the command line
```

## Credits

Face, plate and text models: [OpenCV zoo](https://github.com/opencv/opencv_zoo) YuNet (MIT), LPD-YuNet and PP-OCRv3 detection (Apache-2.0). Places: [GeoNames](https://www.geonames.org) (CC BY 4.0). Coasts, borders and lakes: [Natural Earth](https://www.naturalearthdata.com).

## License

MIT
