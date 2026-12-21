#!/usr/bin/env python3
"""Packs GeoNames places and Natural Earth lines into the binary files the core embeds.

    curl the sources into data/raw/ (see data/README.md), then:
    python3 -I scripts/make-geodata.py data/raw data

places.bin.z  zlib of: "BLP2", u32 count, u32 countries, NUL-terminated country names,
              count x (i32 lat*1e5, i32 lon*1e5, u32 population, u32 name offset,
              u16 country), then NUL-terminated place names. Sorted by latitude.
lines.bin.z   zlib of: "BLL1", u32 count, count x (u8 kind, u32 points, i32 bbox[4] (1e4 deg),
            points x (i32 lon*1e4, i32 lat*1e4)). kind: 0 coast, 1 border, 2 lake.
"""
import io
import json
import zlib
import struct
import sys
import zipfile
from pathlib import Path

raw, out = Path(sys.argv[1]), Path(sys.argv[2])

countries = {}
for line in (raw / "countryInfo.txt").read_text(encoding="utf-8").splitlines():
    if line.startswith("#") or not line.strip():
        continue
    cols = line.split("\t")
    countries[cols[0]] = cols[4]

places = []
with zipfile.ZipFile(raw / "cities1000.zip") as z:
    with z.open("cities1000.txt") as f:
        for line in io.TextIOWrapper(f, encoding="utf-8"):
            c = line.rstrip("\n").split("\t")
            name, lat, lon, cc, pop = c[1], float(c[4]), float(c[5]), c[8], int(c[14] or 0)
            places.append((round(lat * 1e5), round(lon * 1e5), pop, name, countries.get(cc, cc)))
places.sort()

country_list = sorted({p[4] for p in places})
country_idx = {c: i for i, c in enumerate(country_list)}
names = bytearray()
recs = bytearray()
for lat, lon, pop, name, country in places:
    recs += struct.pack("<iiIIH", lat, lon, min(pop, 2**32 - 1), len(names), country_idx[country])
    names += name.encode("utf-8") + b"\0"
header = b"BLP2" + struct.pack("<II", len(places), len(country_list))
header += b"".join(c.encode("utf-8") + b"\0" for c in country_list)
(out / "places.bin.z").write_bytes(zlib.compress(header + recs + names, 9))


def lines_of(path, kind):
    g = json.loads((raw / path).read_text(encoding="utf-8"))
    for feat in g["features"]:
        geom = feat["geometry"]
        t, coords = geom["type"], geom["coordinates"]
        if t == "LineString":
            yield kind, coords
        elif t == "MultiLineString":
            yield from ((kind, c) for c in coords)
        elif t == "Polygon":
            yield from ((kind, ring) for ring in coords)
        elif t == "MultiPolygon":
            for poly in coords:
                yield from ((kind, ring) for ring in poly)


buf = bytearray()
count = 0
for kind, path in [(0, "ne_50m_coastline.geojson"), (1, "ne_10m_admin_0_boundary_lines_land.geojson"), (2, "ne_10m_lakes.geojson"), (2, "ne_10m_lakes_europe.geojson")]:
    for k, pts in lines_of(path, kind):
        q = [(round(x * 1e4), round(y * 1e4)) for x, y in pts]
        xs, ys = [p[0] for p in q], [p[1] for p in q]
        buf += struct.pack("<BIiiii", k, len(q), min(xs), min(ys), max(xs), max(ys))
        for x, y in q:
            buf += struct.pack("<ii", x, y)
        count += 1
(out / "lines.bin.z").write_bytes(zlib.compress(b"BLL1" + struct.pack("<I", count) + buf, 9))
print(f"{len(places)} places, {count} lines")
