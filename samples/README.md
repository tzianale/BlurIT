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

## blur/

Real photos for the face and plate detector, from Wikimedia Commons, scaled to 1600 px:

| File | Source | Licence |
|------|--------|---------|
| people.jpg | [!Policistky 17 10 2012.jpg](https://commons.wikimedia.org/wiki/File:!Policistky_17_10_2012.jpg) | CC0 |
| taxi.jpg | [Connexxion Taxi.jpg](https://commons.wikimedia.org/wiki/File:Connexxion_Taxi.jpg) | Public domain |
| truck.jpg | [DAF LF 45.160, Van der Krofts Party Rental.JPG](https://commons.wikimedia.org/wiki/File:DAF_LF_45.160,_Van_der_Krofts_Party_Rental.JPG) | CC0 |
