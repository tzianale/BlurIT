document.addEventListener("change", async (event) => {
    if (event.target.type !== "file") return;

    const files = event.target.files;
    for (let fi = 0; fi < files.length; fi++) {
        const pageFile = files[fi];

        // Read file as data URL (string), then decode to ArrayBuffer.
        // This completely breaks Firefox's Xray wrapper chain — strings
        // are always copied across compartments, so the resulting
        // ArrayBuffer is guaranteed to be in our content-script world.
        const fileData = await new Promise((resolve, reject) => {
            const reader = new FileReader();
            reader.onload = () => {
                const dataUrl = reader.result;
                const base64 = dataUrl.substring(dataUrl.indexOf(",") + 1);
                const bin = atob(base64);
                const buf = new ArrayBuffer(bin.length);
                const view = new Uint8Array(buf);
                for (let i = 0; i < bin.length; i++) view[i] = bin.charCodeAt(i);
                resolve(buf);
            };
            reader.onerror = reject;
            reader.readAsDataURL(pageFile);
        });
        const fileName = pageFile.name;
        const fileType = pageFile.type;
        const fileSize = pageFile.size;

        const result = {
            name: fileName,
            size: fileSize,
            type: fileType,
            metadata: {},
            warnings: [],
        };

        // Pass the raw ArrayBuffer directly to extractors
        // (NOT file.arrayBuffer() which can trigger Xray errors)
        switch (fileType) {
            case "application/pdf":
                result.metadata = PDFExtractMetadata(fileData);
                break;
            case "image/jpeg":
                result.metadata = JPEGExtractMetadata(fileData);
                break;
            case "image/png":
                result.metadata = PNGExtractMetadata(fileData);
                break;
            case "image/webp":
                result.metadata = WebPExtractMetadata(fileData);
                break;
            case "image/heic":
            case "image/heif":
                result.metadata = HEIFExtractMetadata(fileData);
                break;
            case "image/tiff":
                result.metadata = TIFFExtractMetadata(fileData);
                break;
            case "image/gif":
                result.metadata = GIFExtractMetadata(fileData);
                break;
            default:
                result.metadata = { info: "No extractor for this file type" };
                break;
        }

        const m = result.metadata;
        if (m.gps) result.warnings.push("File contains GPS location data");
        if (m.Artist || m.Author || m.author) result.warnings.push("File contains author/artist identity");
        if (m.exifPresent) result.warnings.push("File contains EXIF metadata (may include GPS)");

        console.log("BlurIt:", result);

        try {
            browser.runtime.sendMessage({ type: "metadata", data: result });
        } catch (e) {}
    }
});



// ===================== Extractors =====================

function PDFExtractMetadata(buffer) {
    try {
        const text = new TextDecoder().decode(new Uint8Array(buffer));
        const field = (name) => (text.match(new RegExp(`\\/${name}\\s*\\((.*?)\\)`)) || [, null])[1];
        return {
            format: "PDF",
            Author: field("Author"),
            Title: field("Title"),
            Subject: field("Subject"),
            Keywords: field("Keywords"),
            Creator: field("Creator"),
            Producer: field("Producer"),
            CreationDate: field("CreationDate"),
            ModDate: field("ModDate"),
        };
    } catch (e) {
        return { format: "PDF", error: e.message };
    }
}

function JPEGExtractMetadata(buffer) {
    try {
        const data = new DataView(buffer);

        let offset = 2;
        let tiffStart = -1;

        while (offset < data.byteLength - 3) {
            if (data.getUint8(offset) !== 0xFF) break;
            const marker = data.getUint8(offset + 1);
            const segmentLength = data.getUint16(offset + 2);

            if (marker === 0xE1 &&
                data.getUint8(offset + 4) === 0x45 &&
                data.getUint8(offset + 5) === 0x78 &&
                data.getUint8(offset + 6) === 0x69 &&
                data.getUint8(offset + 7) === 0x66 &&
                data.getUint8(offset + 8) === 0x00 &&
                data.getUint8(offset + 9) === 0x00
            ) {
                tiffStart = offset + 10;
                break;
            }
            offset += 2 + segmentLength;
        }

        if (tiffStart === -1) return { format: "JPEG", info: "No EXIF data found" };

        const byteOrder = data.getUint16(tiffStart);
        if (byteOrder !== 0x4949 && byteOrder !== 0x4D4D) return { format: "JPEG", info: "Invalid TIFF byte order" };
        const le = byteOrder === 0x4949;

        if (data.getUint16(tiffStart + 2, le) !== 0x002A) return { format: "JPEG", info: "Invalid TIFF magic" };

        const ifd0Offset = data.getUint32(tiffStart + 4, le);
        const tags = readIFD(data, tiffStart, tiffStart + ifd0Offset, le);

        const EXIF_TAG_MAP = {
            0x010F: "Make", 0x0110: "Model", 0x0131: "Software",
            0x0132: "DateTime", 0x9003: "DateTimeOriginal", 0x9004: "DateTimeDigitized",
            0x013B: "Artist", 0x8298: "Copyright",
        };

        const result = { format: "JPEG" };
        for (const [id, name] of Object.entries(EXIF_TAG_MAP)) {
            if (tags[id] !== undefined) result[name] = tags[id];
        }

        const gpsIFDOffset = tags[0x8825];
        if (gpsIFDOffset !== undefined) {
            const gpsTags = readIFD(data, tiffStart, tiffStart + gpsIFDOffset, le);
            const gps = {};
            const GPS_TAG_MAP = {
                0x0001: "LatitudeRef", 0x0002: "Latitude",
                0x0003: "LongitudeRef", 0x0004: "Longitude",
                0x0005: "AltitudeRef", 0x0006: "Altitude",
                0x001D: "DateStamp",
            };
            for (const [id, name] of Object.entries(GPS_TAG_MAP)) {
                if (gpsTags[id] === undefined) continue;
                const val = gpsTags[id];
                if (id == 0x0002 || id == 0x0004) {
                    gps[name] = `${val[0]}\u00B0 ${val[1]}' ${val[2].toFixed(2)}"`;
                } else {
                    gps[name] = val;
                }
            }
            if (Object.keys(gps).length > 0) result.gps = gps;
        }

        return result;
    } catch (e) {
        return { format: "JPEG", error: e.message };
    }
}

function readIFD(data, tiffStart, ifdOffset, le) {
    const tags = {};
    const count = data.getUint16(ifdOffset, le);
    for (let i = 0; i < count; i++) {
        const entry = ifdOffset + 2 + i * 12;
        const tagId = data.getUint16(entry, le);
        const type = data.getUint16(entry + 2, le);
        const num = data.getUint32(entry + 4, le);
        tags[tagId] = readTagValue(data, tiffStart, entry + 8, type, num, le);
    }
    return tags;
}

function readTagValue(data, tiffStart, inlineOffset, type, count, le) {
    const TYPE_SIZE = { 1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 7: 1, 9: 4, 10: 8 };
    const size = (TYPE_SIZE[type] ?? 1) * count;
    const dataOffset = size > 4
        ? data.getUint32(inlineOffset, le) + tiffStart
        : inlineOffset;

    switch (type) {
        case 2: {
            let s = "";
            for (let i = 0; i < count - 1; i++)
                s += String.fromCharCode(data.getUint8(dataOffset + i));
            return s.trim();
        }
        case 3: {
            if (count === 1) return data.getUint16(dataOffset, le);
            return Array.from({ length: count }, (_, i) => data.getUint16(dataOffset + i * 2, le));
        }
        case 4: {
            if (count === 1) return data.getUint32(dataOffset, le);
            return Array.from({ length: count }, (_, i) => data.getUint32(dataOffset + i * 4, le));
        }
        case 5: {
            const rational = (off) => {
                const n = data.getUint32(off, le);
                const d = data.getUint32(off + 4, le);
                return d !== 0 ? n / d : 0;
            };
            if (count === 1) return rational(dataOffset);
            return Array.from({ length: count }, (_, i) => rational(dataOffset + i * 8));
        }
        case 1:
        case 7:
            if (count === 1) return data.getUint8(dataOffset);
            return Array.from({ length: count }, (_, i) => data.getUint8(dataOffset + i));
        default:
            return null;
    }
}

function PNGExtractMetadata(buffer) {
    try {
        const data = new DataView(buffer);
        let offset = 8;
        const fields = {};

        while (offset + 12 <= buffer.byteLength) {
            const length = data.getUint32(offset);
            if (offset + 12 + length > buffer.byteLength) break;

            const type =
                String.fromCharCode(data.getUint8(offset + 4)) +
                String.fromCharCode(data.getUint8(offset + 5)) +
                String.fromCharCode(data.getUint8(offset + 6)) +
                String.fromCharCode(data.getUint8(offset + 7));

            if (type === "tEXt") {
                const raw = new Uint8Array(buffer.slice(offset + 8, offset + 8 + length));
                const nullIdx = raw.indexOf(0);
                if (nullIdx !== -1) {
                    const key = new TextDecoder().decode(raw.slice(0, nullIdx));
                    const val = new TextDecoder().decode(raw.slice(nullIdx + 1));
                    fields[key] = val;
                }
            } else if (type === "zTXt") {
                const raw = new Uint8Array(buffer.slice(offset + 8, offset + 8 + length));
                const nullIdx = raw.indexOf(0);
                if (nullIdx !== -1) {
                    const key = new TextDecoder().decode(raw.slice(0, nullIdx));
                    fields[key] = "(compressed data)";
                }
            } else if (type === "iTXt") {
                const raw = new Uint8Array(buffer.slice(offset + 8, offset + 8 + length));
                const nullIdx = raw.indexOf(0);
                if (nullIdx !== -1) {
                    const key = new TextDecoder().decode(raw.slice(0, nullIdx));
                    const compressionFlag = raw[nullIdx + 1];
                    let pos = nullIdx + 3;
                    pos = raw.indexOf(0, pos);
                    if (pos !== -1) {
                        pos = raw.indexOf(0, pos + 1);
                        if (pos !== -1) {
                            const textData = raw.slice(pos + 1);
                            fields[key] = compressionFlag === 1
                                ? "(compressed data)"
                                : new TextDecoder().decode(textData);
                        }
                    }
                }
            }

            if (type === "IEND") break;
            offset += 12 + length;
        }

        for (const key of Object.keys(fields)) {
            if (fields[key].length > 300) {
                fields[key] = fields[key].substring(0, 300) + "...";
            }
        }

        return { format: "PNG", ...fields };
    } catch (e) {
        return { format: "PNG", error: e.message };
    }
}

function WebPExtractMetadata(buffer) {
    try {
        const ascii = new TextDecoder().decode(new Uint8Array(buffer));
        return {
            format: "WebP",
            exifPresent: ascii.includes("Exif"),
            xmpPresent: ascii.includes("XMP"),
        };
    } catch (e) {
        return { format: "WebP", error: e.message };
    }
}

function HEIFExtractMetadata(buffer) {
    try {
        const ascii = new TextDecoder().decode(new Uint8Array(buffer.slice(0, 2048)));
        return {
            format: "HEIF",
            validHEIC: ascii.includes("ftypheic") || ascii.includes("ftypheif"),
            exifPresent: ascii.includes("Exif"),
        };
    } catch (e) {
        return { format: "HEIF", error: e.message };
    }
}

function TIFFExtractMetadata(buffer) {
    try {
        const ascii = new TextDecoder().decode(new Uint8Array(buffer));
        return {
            format: "TIFF",
            exifPresent: ascii.includes("Exif"),
        };
    } catch (e) {
        return { format: "TIFF", error: e.message };
    }
}

function GIFExtractMetadata(buffer) {
    try {
        const bytes = new Uint8Array(buffer);
        const comments = [];

        let pos = 6;
        const packed = bytes[pos + 4];
        const hasGCT = (packed & 0x80) !== 0;
        const gctSize = hasGCT ? 3 * (1 << ((packed & 0x07) + 1)) : 0;
        pos += 7 + gctSize;

        while (pos < bytes.length) {
            if (bytes[pos] === 0x3B) break;
            if (bytes[pos] === 0x21) {
                const label = bytes[pos + 1];
                pos += 2;
                if (label === 0xFE) {
                    let comment = "";
                    while (pos < bytes.length) {
                        const blockSize = bytes[pos++];
                        if (blockSize === 0) break;
                        for (let i = 0; i < blockSize && pos < bytes.length; i++) {
                            comment += String.fromCharCode(bytes[pos++]);
                        }
                    }
                    if (comment) comments.push(comment);
                } else {
                    while (pos < bytes.length) {
                        const blockSize = bytes[pos++];
                        if (blockSize === 0) break;
                        pos += blockSize;
                    }
                }
            } else if (bytes[pos] === 0x2C) {
                pos += 9;
                const imgPacked = bytes[pos];
                const hasLCT = (imgPacked & 0x80) !== 0;
                const lctSize = hasLCT ? 3 * (1 << ((imgPacked & 0x07) + 1)) : 0;
                pos += 1 + lctSize;
                pos++;
                while (pos < bytes.length) {
                    const blockSize = bytes[pos++];
                    if (blockSize === 0) break;
                    pos += blockSize;
                }
            } else {
                pos++;
            }
        }

        return {
            format: "GIF",
            Comment: comments.length > 0 ? comments.join("\n") : null,
        };
    } catch (e) {
        return { format: "GIF", error: e.message };
    }
}
