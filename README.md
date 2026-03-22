# BlurIt

A Firefox extension that inspects files you select on any webpage and shows you what metadata they contain — before you upload them. Warns about privacy-sensitive data like GPS coordinates, author identity, and embedded EXIF.

## Features

- Scans files when you select them in any file input on any website
- Shows metadata in a clean popup with expandable file cards
- Warns about GPS coordinates, author/artist info, and EXIF data
- Badge counter on the extension icon shows how many files were scanned on the current page
- Optional system notifications when metadata is detected
- Persistent scan history that survives browser restarts
- Lifetime counter tracking total files scanned

## Supported Formats

| Format | What it extracts |
|--------|-----------------|
| JPEG | EXIF: Make, Model, Software, DateTime, Artist, Copyright, GPS coordinates |
| PNG | tEXt, iTXt, zTXt text chunks |
| PDF | Author, Title, Subject, Keywords, Creator, Producer, dates |
| WebP | EXIF / XMP presence |
| HEIC/HEIF | File type validation, EXIF presence |
| TIFF | EXIF presence |
| GIF | Comment extension blocks |

## Privacy

All file processing happens entirely in your browser. No data is sent to any server. No network requests are made. Scan history is stored locally using `browser.storage.local` and can be cleared at any time from the popup.

## Permissions

- **storage** — persist scan history and notification preference across browser restarts
- **notifications** — optional system notifications when metadata is found (can be toggled off)

## Install

**From AMO:** *(coming soon)*

**Manual (for development):**
1. Open `about:debugging` in Firefox
2. Click "This Firefox" > "Load Temporary Add-on"
3. Select the `manifest.json` file from this directory

## License

MIT
