document.addEventListener("change", (event) => {
    if (event.target.type === "file") {
        for (const file of event.target.files) {
            console.log(`📂 File picked: ${file.name}`);
            console.log(`   Size: ${file.size} bytes`);
            console.log(`   Type: ${file.type}`);

            switch (file.type) {
                case "application/pdf":
                    PDFExtractMetadata(file);
                    break;

                case "image/jpeg":
                    JPEGExtractMetadata(file);
                    break;

                case "image/png":
                    PNGExtractMetadata(file);
                    break;

                case "image/webp":
                    WebPExtractMetadata(file);
                    break;

                case "image/heic":
                case "image/heif":
                    HEIFExtractMetadata(file);
                    break;

                case "image/tiff":
                    TIFFExtractMetadata(file);
                    break;

                case "image/gif":
                    GIFExtractMetadata(file);
                    break;

                default:
                    console.log("❓ No extractor defined for this file type");
                    break;
            }
        }
    }
});


async function PDFExtractMetadata(file) {
    const text = await file.text();

    console.log("Author:", (text.match(/\/Author\s*\((.*?)\)/) || [,"Unknown"])[1]);
    console.log("Title:", (text.match(/\/Title\s*\((.*?)\)/) || [,"Unknown"])[1]);
    console.log("Subject:", (text.match(/\/Subject\s*\((.*?)\)/) || [,"Unknown"])[1]);
    console.log("Keywords:", (text.match(/\/Keywords\s*\((.*?)\)/) || [,"Unknown"])[1]);
    console.log("Creator:", (text.match(/\/Creator\s*\((.*?)\)/) || [,"Unknown"])[1]);
    console.log("Producer:", (text.match(/\/Producer\s*\((.*?)\)/) || [,"Unknown"])[1]);
    console.log("CreationDate:", (text.match(/\/CreationDate\s*\((.*?)\)/) || [,"Unknown"])[1]);
    console.log("ModDate:", (text.match(/\/ModDate\s*\((.*?)\)/) || [,"Unknown"])[1]);
}

async function JPEGExtractMetadata(file) {
    const buffer = await file.arrayBuffer();
    const bytes = new Uint8Array(buffer);
    const ascii = new TextDecoder().decode(bytes);

    console.log("Camera Make:", (ascii.match(/Make\0+([^]+?)\0/) || [,"Unknown"])[1].trim());
    console.log("Camera Model:", (ascii.match(/Model\0+([^]+?)\0/) || [,"Unknown"])[1].trim());
    console.log("Software:", (ascii.match(/Software\0+([^]+?)\0/) || [,"Unknown"])[1].trim());
    console.log("DateTimeOriginal:", (ascii.match(/DateTimeOriginal\0+([^]+?)\0/) || [,"Unknown"])[1].trim());
    console.log("GPS Info:", ascii.includes("GPS") ? "Present" : "None");
}


async function PNGExtractMetadata(file) {
    const buffer = await file.arrayBuffer();
    const data = new DataView(buffer);
    let offset = 8;

    console.log("PNG Metadata:");

    while (offset < buffer.byteLength) {
        const length = data.getUint32(offset);
        const type =
            String.fromCharCode(data.getUint8(offset + 4)) +
            String.fromCharCode(data.getUint8(offset + 5)) +
            String.fromCharCode(data.getUint8(offset + 6)) +
            String.fromCharCode(data.getUint8(offset + 7));

        if (type === "tEXt" || type === "iTXt" || type === "zTXt") {
            const chunkData = new Uint8Array(buffer, offset + 8, length);
            const text = new TextDecoder().decode(chunkData);
            console.log(`   ${type}: ${text}`);
        }

        offset += 12 + length;
    }
}

async function WebPExtractMetadata(file) {
    const buffer = await file.arrayBuffer();
    const ascii = new TextDecoder().decode(new Uint8Array(buffer));

    console.log("WebP EXIF:", ascii.includes("Exif") ? "Present" : "None");
    console.log("WebP XMP:", ascii.includes("XMP") ? "Present" : "None");
}


async function HEIFExtractMetadata(file) {
    const buffer = await file.arrayBuffer();
    const ascii = new TextDecoder().decode(new Uint8Array(buffer.slice(0, 2048)));

    console.log("HEIC File:", ascii.includes("ftypheic") || ascii.includes("ftypheif") ? "Yes" : "No");
    console.log("EXIF Metadata:", ascii.includes("Exif") ? "Present" : "None");
}


async function TIFFExtractMetadata(file) {
    const buffer = await file.arrayBuffer();
    const ascii = new TextDecoder().decode(new Uint8Array(buffer));

    console.log("TIFF Metadata:", ascii.includes("Exif") ? "EXIF present (GPS possible)" : "None detected");
}



async function GIFExtractMetadata(file) {
    const buffer = await file.arrayBuffer();
    const ascii = new TextDecoder().decode(new Uint8Array(buffer));

    const commentMatch = ascii.match(/Comment(.{0,50})/);
    console.log("GIF Comment:", commentMatch ? commentMatch[1].trim() : "None");
}