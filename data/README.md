# Bundled location data

Used offline by the location preview. Rebuild with `scripts/make-geodata.py` after
downloading the sources into `data/raw/`.

| File | Source | Licence |
|---|---|---|
| `places.bin.z` | [GeoNames](https://www.geonames.org/) `cities1000.zip` and `countryInfo.txt` | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| `lines.bin.z` | [Natural Earth](https://www.naturalearthdata.com/): 50m coastline, 10m land borders, 10m lakes and European lakes | Public domain |

Downloads:

```sh
cd data/raw
curl -LO https://download.geonames.org/export/dump/cities1000.zip
curl -LO https://download.geonames.org/export/dump/countryInfo.txt
for f in ne_50m_coastline ne_10m_admin_0_boundary_lines_land ne_10m_lakes ne_10m_lakes_europe; do
  curl -LO https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/$f.geojson
done
```
