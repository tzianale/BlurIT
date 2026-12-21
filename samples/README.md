# Samples

Made by `scripts/make-samples.sh` with ImageMagick and exiftool. Tests in `core/tests/` check
each file's findings and that its clean copy has none.

| File | Contains |
|---|---|
| `jpeg/clean.jpg`, `png/clean.png`, `jpeg/icc.jpg` | nothing (icc: colour profile, kept) |
| `jpeg/camera.jpg` | camera, software, date: yellow |
| `jpeg/gps.jpg`, `png/exif.png` | GPS: red |
| `jpeg/full.jpg` | names, serials, unique ID, GPS, lens, XMP, comment, thumbnail |
| `jpeg/cropped-thumb.jpg` | cropped image, thumbnail of the uncropped original |
| `jpeg/rotated.jpg` | orientation 6: kept after cleaning |
| `png/text.png` | text chunks and XMP with author and software |
