#!/usr/bin/env bash
# Regenerates samples/ with real tools (ImageMagick, exiftool, LibreOffice, Ghostscript).
# Each file's expected findings are listed in samples/README.md.
set -euo pipefail
cd "$(dirname "$0")/.."
S=samples
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
mkdir -p $S/jpeg $S/png
ex() { exiftool -q -overwrite_original "$@"; }

# A photo-like base image: gradient, shapes, text.
magick -size 640x480 gradient:'#3a7bd5-#f0c27b' \
  -fill '#2d6a4f' -draw 'circle 200,300 260,360' \
  -fill white -draw 'rectangle 380,120 560,260' \
  -fill black -pointsize 28 -annotate +400,200 'BlurIt' "$T/base.png"

# --- JPEG ---
magick "$T/base.png" -strip -quality 90 $S/jpeg/clean.jpg

cp $S/jpeg/clean.jpg $S/jpeg/camera.jpg
ex -Make=Canon '-Model=Canon EOS R6' -Software='GIMP 2.10' \
   '-DateTimeOriginal=2026:07:14 10:31:02' $S/jpeg/camera.jpg

cp $S/jpeg/clean.jpg $S/jpeg/gps.jpg
ex -Make=Apple '-Model=iPhone 15 Pro' \
   -GPSLatitude=47.3717 -GPSLatitudeRef=N -GPSLongitude=8.5390 -GPSLongitudeRef=E \
   -GPSAltitude=408 $S/jpeg/gps.jpg

cp $S/jpeg/clean.jpg $S/jpeg/full.jpg
magick "$T/base.png" -resize 160x120 "$T/thumb.jpg"
ex -Make=Sony -Model=ILCE-7M4 '-Artist=Alexis Example' '-Copyright=Alexis Example' \
   -SerialNumber=4821190 -LensSerialNumber=0012345 -ImageUniqueID=8f2a77c0e1b54b1d \
   -LensModel='FE 24-70mm F2.8 GM II' '-DateTimeOriginal=2026:05:01 18:00:00' \
   -GPSLatitude=46.2044 -GPSLatitudeRef=N -GPSLongitude=6.1432 -GPSLongitudeRef=E \
   '-XMP-dc:Creator=Alexis Example' '-Comment=shot for the website' \
   '-ThumbnailImage<='"$T/thumb.jpg" $S/jpeg/full.jpg

# Cropped image whose EXIF thumbnail still shows the whole original.
magick "$T/base.png" -crop 240x180+340+100 +repage -strip -quality 90 $S/jpeg/cropped-thumb.jpg
ex -Software='Photos 9.0' '-ThumbnailImage<='"$T/thumb.jpg" $S/jpeg/cropped-thumb.jpg

# Rotated photo: cleaning must keep the orientation.
cp $S/jpeg/clean.jpg $S/jpeg/rotated.jpg
ex -Orientation#=6 -Make=Google '-Model=Pixel 9' $S/jpeg/rotated.jpg

# Colour profile must survive cleaning.
magick "$T/base.png" -strip -profile /usr/share/color/icc/colord/AdobeRGB1998.icc \
  -quality 90 $S/jpeg/icc.jpg 2>/dev/null || magick "$T/base.png" -strip -quality 90 $S/jpeg/icc.jpg

# --- PNG ---
magick "$T/base.png" -strip -define png:exclude-chunks=date,time $S/png/clean.png
cp $S/png/clean.png $S/png/text.png
ex '-PNG:Author=Alexis Example' '-PNG:Comment=draft for the client' \
   '-PNG:Software=Adobe Photoshop 25.0' '-XMP-dc:Creator=Alexis Example' $S/png/text.png
cp $S/png/clean.png $S/png/exif.png
ex -Make=Apple '-Model=iPhone 15 Pro' \
   -GPSLatitude=47.3717 -GPSLatitudeRef=N -GPSLongitude=8.5390 -GPSLongitudeRef=E $S/png/exif.png

# --- WebP and TIFF ---
mkdir -p $S/webp $S/tiff
magick "$T/base.png" -strip -quality 85 $S/webp/clean.webp
cp $S/webp/clean.webp $S/webp/gps.webp
ex -Make=Samsung '-Model=Galaxy S25' '-Artist=Alexis Example' \
   -GPSLatitude=47.3717 -GPSLatitudeRef=N -GPSLongitude=8.5390 -GPSLongitudeRef=E \
   '-XMP-dc:Creator=Alexis Example' $S/webp/gps.webp
magick "$T/base.png" -strip -compress lzw $S/tiff/clean.tif
cp $S/tiff/clean.tif $S/tiff/scan.tif
ex -Make=Epson '-Model=Perfection V600' '-Artist=Alexis Example' -HostComputer=alexis-laptop \
   -SerialNumber=X4K8001234 -GPSLatitude=46.95 -GPSLatitudeRef=N -GPSLongitude=7.44 -GPSLongitudeRef=E \
   '-XMP-dc:Creator=Alexis Example' '-IPTC:By-line=Alexis Example' $S/tiff/scan.tif

# --- HEIF, PDF, Office ---
python3 scripts/make_samples_extra.py $S "$T"
cp $S/heic/clean.heic $S/heic/photo.heic
ex -Make=Apple '-Model=iPhone 16 Pro' -LensMake=Apple -SerialNumber=F17XK2 \
   -GPSLatitude=46.2044 -GPSLatitudeRef=N -GPSLongitude=6.1432 -GPSLongitudeRef=E \
   '-XMP-dc:Creator=Alexis Example' $S/heic/photo.heic
# exiftool writes PDF changes as an incremental update: the old values stay in the file.
cp $S/pdf/info.pdf $S/pdf/revised.pdf
ex '-PDF:Author=Sam Other' '-PDF:Title=Final offer' $S/pdf/revised.pdf

mkdir -p $S/office
for f in review plain; do
  soffice --headless --convert-to docx --outdir "$T" "$T/$f.fodt" >/dev/null 2>&1
done
soffice --headless --convert-to xlsx --outdir "$T" "$T/hidden.fods" >/dev/null 2>&1
soffice --headless --convert-to pptx --outdir "$T" "$T/notes.fodp" >/dev/null 2>&1
cp "$T/review.docx" "$T/plain.docx" "$T/hidden.xlsx" "$T/notes.pptx" $S/office/

echo "samples written to $S/"
