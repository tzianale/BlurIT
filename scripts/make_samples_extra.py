#!/usr/bin/env python3
"""Samples that need more than ImageMagick: HEIF, PDF and Office sources.

Called by make-samples.sh. HEIF: an ISOBMFF container with a JPEG-coded item (valid HEIF,
brand mif1) that exiftool then adds EXIF and XMP to. PDF: written by hand so each file holds
exactly the hidden content under test. Office: flat ODF sources that LibreOffice converts to
docx/xlsx/pptx.
"""
import struct
import sys
import zlib
from pathlib import Path

S = Path(sys.argv[1])
T = Path(sys.argv[2])


# ---------------- HEIF ----------------

def box(kind, payload):
    return struct.pack(">I", 8 + len(payload)) + kind + payload


def full_box(kind, version, flags, payload):
    return box(kind, struct.pack(">I", (version << 24) | flags) + payload)


def heif(jpeg: bytes) -> bytes:
    w, h = 640, 480
    ftyp = box(b"ftyp", b"mif1" + struct.pack(">I", 0) + b"mif1heic")
    hdlr = full_box(b"hdlr", 0, 0, b"\0\0\0\0pict" + b"\0" * 12 + b"\0")
    pitm = full_box(b"pitm", 0, 0, struct.pack(">H", 1))
    infe = full_box(b"infe", 2, 0, struct.pack(">HH", 1, 0) + b"jpeg" + b"Image\0")
    iinf = full_box(b"iinf", 0, 0, struct.pack(">H", 1) + infe)
    ispe = full_box(b"ispe", 0, 0, struct.pack(">II", w, h))
    ipco = box(b"ipco", ispe)
    ipma = full_box(b"ipma", 0, 0, struct.pack(">IHB", 1, 1, 1) + bytes([0x81]))
    iprp = box(b"iprp", ipco + ipma)

    def build(offset):
        iloc = full_box(b"iloc", 0, 0, bytes([0x44, 0x00]) + struct.pack(">H", 1)
                        + struct.pack(">HHHII", 1, 0, 1, offset, len(jpeg)))
        meta = full_box(b"meta", 0, 0, hdlr + pitm + iloc + iinf + iprp)
        return meta

    head = ftyp + build(0)
    offset = len(head) + 8
    return ftyp + build(offset) + box(b"mdat", jpeg)


# ---------------- PDF ----------------

def pdf(objects, root=1, info=None):
    """objects: list of bytes bodies, numbered from 1."""
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += f"{i} 0 obj\n".encode() + body + b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode()
    for o in offsets:
        out += f"{o:010d} 00000 n \n".encode()
    trailer = f"trailer\n<< /Size {len(objects) + 1} /Root {root} 0 R"
    if info:
        trailer += f" /Info {info} 0 R"
    out += (trailer + f" >>\nstartxref\n{xref}\n%%EOF\n").encode()
    return bytes(out)


def stream(data: bytes, compress=False, extra=b""):
    if compress:
        data = zlib.compress(data)
        extra += b" /Filter /FlateDecode"
    return b"<< /Length " + str(len(data)).encode() + extra + b" >>\nstream\n" + data + b"\nendstream"


FONT = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"
XMP = b"""<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xmp="http://ns.adobe.com/xap/1.0/"><dc:creator><rdf:Seq><rdf:li>Alexis Example</rdf:li></rdf:Seq></dc:creator><xmp:CreatorTool>Microsoft Word for Microsoft 365</xmp:CreatorTool></rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"""


def page_pdf(content: bytes, compress=False, extra_objs=(), catalog_extra=b"", page_extra=b"", info=None):
    # 1 catalog, 2 pages, 3 page, 4 font, 5 content, then extras (numbered from 6).
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R" + catalog_extra + b" >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 300] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R"
        + page_extra + b" >>",
        FONT,
        stream(content, compress),
        *extra_objs,
    ]
    info_num = None
    if info:
        objs.append(info)
        info_num = len(objs)
    return pdf(objs, info=info_num)


def make_pdfs():
    d = S / "pdf"
    d.mkdir(exist_ok=True)
    visible = b"BT /F1 18 Tf 40 240 Td (Quarterly report) Tj ET\n"
    (d / "clean.pdf").write_bytes(page_pdf(visible))

    info = (b"<< /Author (Alexis Example) /Creator (Microsoft Word) /Producer (macOS Quartz PDFContext)"
            b" /CreationDate (D:20261103100000+01'00') /Title (Offer draft) >>")
    (d / "info.pdf").write_bytes(page_pdf(
        visible, extra_objs=[stream(XMP, extra=b" /Type /Metadata /Subtype /XML")],
        catalog_extra=b" /Metadata 6 0 R", info=info))

    hidden = (visible
              + b"BT /F1 12 Tf 3 Tr 40 200 Td (OCR layer: invoice 4471 for Alexis Example) Tj ET\n"
              + b"BT /F1 12 Tf 0 Tr 40 150 Td (Account 8812-0041-77) Tj ET\n"
              + b"0 0 0 rg 35 140 200 25 re f\n")
    attachment = b"internal notes: do not share"
    extra = [
        stream(attachment, extra=b" /Type /EmbeddedFile"),                      # 6
        b"<< /Type /Filespec /F (notes.txt) /UF (notes.txt) /EF << /F 6 0 R >> >>",  # 7
        b"<< /Names [(notes.txt) 7 0 R] >>",                                       # 8
        b"<< /Type /Annot /Subtype /Text /Rect [300 250 320 270] /T (Alexis Example)"
        b" /Contents (Check the numbers with Sam before sending) >>",               # 9
    ]
    (d / "hidden.pdf").write_bytes(page_pdf(
        hidden, compress=True, extra_objs=extra,
        catalog_extra=b" /Names << /EmbeddedFiles 8 0 R >>", page_extra=b" /Annots [9 0 R]"))


# ---------------- Office (flat ODF -> LibreOffice) ----------------

NS = ('xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" '
      'xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" '
      'xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" '
      'xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" '
      'xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" '
      'xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" '
      'xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" '
      'xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" '
      'xmlns:dc="http://purl.org/dc/elements/1.1/" '
      'xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" '
      'xmlns:officeooo="http://openoffice.org/2009/office"')
META = ('<office:meta><dc:creator>Alexis Example</dc:creator>'
        '<meta:initial-creator>Alexis Example</meta:initial-creator>'
        '<dc:title>Offer draft</dc:title><meta:editing-duration>PT2H10M</meta:editing-duration>'
        '<meta:creation-date>2026-11-02T09:00:00</meta:creation-date></office:meta>')


def make_office_sources():
    (T / "review.fodt").write_text(f'''<?xml version="1.0" encoding="UTF-8"?>
<office:document {NS} office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text">
{META}
<office:body><office:text>
<text:tracked-changes>
 <text:changed-region text:id="ct1"><text:deletion><office:change-info><dc:creator>Alexis Example</dc:creator><dc:date>2026-11-03T10:00:00</dc:date></office:change-info><text:p>Our lowest price is 9000 CHF.</text:p></text:deletion></text:changed-region>
 <text:changed-region text:id="ct2"><text:insertion><office:change-info><dc:creator>Alexis Example</dc:creator><dc:date>2026-11-03T10:01:00</dc:date></office:change-info></text:insertion></text:changed-region>
</text:tracked-changes>
<text:p>The price is <text:change-start text:change-id="ct2"/>12000 CHF<text:change-end text:change-id="ct2"/>.<text:change text:change-id="ct1"/></text:p>
<text:p>Please review.<office:annotation><dc:creator>Alexis Example</dc:creator><dc:date>2026-11-03T11:00:00</dc:date><text:p>Do not tell them about the discount.</text:p></office:annotation></text:p>
</office:text></office:body></office:document>
''')
    (T / "plain.fodt").write_text(f'''<?xml version="1.0" encoding="UTF-8"?>
<office:document {NS} office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text">
<office:body><office:text><text:p>Hello.</text:p></office:text></office:body></office:document>
''')
    (T / "hidden.fods").write_text(f'''<?xml version="1.0" encoding="UTF-8"?>
<office:document {NS} office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.spreadsheet">
{META}
<office:automatic-styles><style:style style:name="hid" style:family="table"><style:table-properties table:display="false"/></style:style></office:automatic-styles>
<office:body><office:spreadsheet>
<table:table table:name="Prices"><table:table-row><table:table-cell office:value-type="string"><text:p>Price</text:p>
<office:annotation><dc:creator>Alexis Example</dc:creator><text:p>Margin is 40 percent</text:p></office:annotation></table:table-cell>
<table:table-cell office:value-type="float" office:value="12000"><text:p>12000</text:p></table:table-cell></table:table-row></table:table>
<table:table table:name="Costs" table:style-name="hid"><table:table-row><table:table-cell office:value-type="string"><text:p>Our cost</text:p></table:table-cell>
<table:table-cell office:value-type="float" office:value="7200"><text:p>7200</text:p></table:table-cell></table:table-row></table:table>
</office:spreadsheet></office:body></office:document>
''')
    (T / "notes.fodp").write_text(f'''<?xml version="1.0" encoding="UTF-8"?>
<office:document {NS} office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.presentation">
{META}
<office:automatic-styles><style:style style:name="hiddenpage" style:family="drawing-page"><style:drawing-page-properties presentation:visibility="hidden"/></style:style></office:automatic-styles>
<office:body><office:presentation>
<draw:page draw:name="Pitch"><draw:frame svg:x="2cm" svg:y="2cm" svg:width="20cm" svg:height="3cm"><draw:text-box><text:p>Our offer</text:p></draw:text-box></draw:frame>
<officeooo:annotation svg:x="1cm" svg:y="1cm"><dc:creator>Alexis Example</dc:creator><dc:date>2026-11-03T11:00:00</dc:date><text:p>Too expensive?</text:p></officeooo:annotation>
<presentation:notes><draw:frame presentation:class="notes" svg:x="2cm" svg:y="14cm" svg:width="17cm" svg:height="10cm"><draw:text-box><text:p>Say we can go down to 9000 if they push.</text:p></draw:text-box></draw:frame></presentation:notes></draw:page>
<draw:page draw:name="Backup" draw:style-name="hiddenpage"><draw:frame svg:x="2cm" svg:y="2cm" svg:width="20cm" svg:height="3cm"><draw:text-box><text:p>Internal cost breakdown</text:p></draw:text-box></draw:frame></draw:page>
</office:presentation></office:body></office:document>
''')


if __name__ == "__main__":
    (S / "heic").mkdir(exist_ok=True)
    (S / "heic" / "clean.heic").write_bytes(heif((S / "jpeg" / "clean.jpg").read_bytes()))
    make_pdfs()
    make_office_sources()
