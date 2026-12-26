# Offline world basemap

The optional basemap puts land, sea, major lakes and wide rivers behind every configured S-57 source. Build with `--with-divisions` to include country borders, country names and major cities in the same file.

Choose **World basemap** in Available layers to browse the world without chart objects or cell outlines. The [standalone viewer](http://127.0.0.1:8080/viewer?layer=basemap) starts at World extent. **Basemap settings** controls borders and names when available. For chart data choose an S-57 source. Its viewer opens at **Catalog extent**. Use **World** for the entire Web Mercator map or select a cell to see its chart. Direct links such as `/viewer?layer=noaa&area=US5NY1AI` still open the selected chart.

To open a particular stretch of water, use `area=longitude,latitude,zoom` with a basemap layer. For example, `/viewer?layer=noaa&area=-2.38,49.42,9` opens the Channel Islands at zoom 9. Coordinates are in degrees and zoom is an integer from 0 to 22.

An outline shows a cell whose chart would be too small to read. A cell compiled at 1:50,000 draws through 1:200,000 with the default multiplier of 4. Zoom out further and only its bounding box remains. This applies to overview cells too. The renderer draws all boxes first, then charts from coarse to fine using their actual coverage and exclusions.

**Click inside a chart box** to zoom to a covered part of the cell at a reliable scale. If boxes overlap, hover over a cell in the list or use Tab to highlight its extent on the map. Click the cell or press Enter to zoom. The most detailed charts come first, with ties sorted by cell ID. Press Escape to dismiss the list. Where a chart covers a box, clicking still inspects chart objects.

## Build the file

Use the original Overture release directory containing both `theme=base/type=land/` and `theme=base/type=water/` GeoParquet partitions. The command below also reads `type=division/`, `type=division_boundary/` and `type=division_area/` under `theme=divisions/` from the same release. Omit `--with-divisions` for land and water alone. The preparation host needs Python 3.11 or later, a Shapely build with GEOS 3.12 or later, and a local work directory. The server needs only the finished GeoPackage. It never connects to Overture or object storage.

```sh
python3 -m venv .venv-basemap
.venv-basemap/bin/python -m pip install -r tools/requirements-basemap.txt
.venv-basemap/bin/python tools/build_basemap.py \
  --source /mnt/overture/release/2026-07-22.0 \
  --scratch /work/overture-2026-07-22 \
  --output /staging/world.gpkg --with-divisions --workers 4
```

The server and converter require `format_version: 1` in the GeoPackage's `basemap_metadata` table. Rebuild older packages, including those made with 0.6.0, from the original Overture release before upgrading the server.

To add territorial limits or change the perspective on a version 1 package, reuse the land layers and rebuild all Divisions data from the matching release. This skips reading and processing the original land and water partitions. The builder checks the release identifier, CRS, water thresholds and selected level tolerances, and writes a new package with fresh spatial indexes.

```sh
.venv-basemap/bin/python tools/build_basemap.py \
  --source /mnt/overture/release/2026-07-22.0 --with-divisions \
  --reuse-land /staging/world.gpkg --output /staging/world-territorial.gpkg
```

### Borders and names

Solid lines show land borders. Blue dashes show shared maritime borders at every zoom. Outer territorial limits join them from zoom 5. WMS uses the equivalent zoom based on horizontal resolution. Dots indicate unresolved disputes of either kind. The **Maritime borders** switch controls both types of maritime line.

The builder preserves shared borders from `division_boundary`. For each visible country or dependency it pairs the full territorial polygon (`is_territorial=true`, `is_land=false`) with its land-only counterpart by `division_id`. It extracts the exterior rings, removes shared lines, land, date-line cuts and duplicate edges, then generalizes the remaining limits at each selected level. It skips the world-spanning rectangular envelope for Antarctica. The border tables store only the resulting lines. An `outer_limit` value of 1 identifies an added segment and its `source_id` refers to the corresponding area. Each level's report includes `outer_limit_rows`.

For example, Guernsey's territorial polygon supplies the missing arc west and north of the island. Jersey's shared borders already close its outline. These lines follow [Overture's approximate territorial extents](https://docs.overturemaps.org/guides/divisions/). The builder infers no offshore distances or exclusive economic zones. Use the overview for context only.

By default, the builder keeps the general view of a dispute. To apply a country's perspective, add a two-letter code such as `--perspective CA` alongside `--with-divisions` when building from the original release. The builder checks the code against country and dependency records. It keeps records without a perspective restriction, includes `accepted_by` variants only for listed countries and excludes `disputed_by` variants for listed countries. An explicitly accepted variant uses the usual land or maritime line style. A code cannot resolve a dispute where Overture supplies no alternative. The local 2026-07-22.0 country boundaries had no country-specific alternatives. See the [Overture boundary schema](https://docs.overturemaps.org/schema/reference/divisions/division_boundary/).

Place names use English when available and fall back to the primary name. The builder deduplicates by Wikidata ID where possible. Country names appear at zooms 1 through 6, with larger populations first. National and territory capitals use a ring marker and bold text. Other cities use a dot. The first matching row sets the minimum zoom. Meeting either threshold is enough.

| Zoom | Overture prominence | Population | Other eligible places |
| ---: | ---: | ---: | --- |
| 2 | 97 | 8,000,000 | |
| 3 | 93 | 3,000,000 | |
| 4 | 88 | 1,000,000 | |
| 5 | 85 | 500,000 | All remaining national and territory capitals |
| 6 | 80 | 250,000 | |

The builder also admits unclassified localities with at least one million inhabitants and prominence of at least 70. This includes large cities with no Overture city classification. A large population alone cannot qualify a borough or district. At each zoom the renderer places the highest-ranked names first and skips labels that would overlap. WMTS tiles share the same placement decisions across tile boundaries. WMS uses the equivalent zoom based on horizontal resolution.

### Choose a coordinate system

The default output is **EPSG:3857** (Web Mercator), the coordinate system used by both viewer modes. The builder generalizes in longitude and latitude, clips land to the Web Mercator tile grid at approximately ±85.051129° and projects the finished polygons. The tile checkpoints work with either output CRS. Choose `--crs EPSG:4326` when building from Overture for full polar coverage.

Convert an existing package built by this utility without fetching Overture again. This example retains the five default levels, rebuilds the spatial indexes and leaves the original file in place.

```sh
.venv-basemap/bin/python tools/build_basemap.py \
  --source /staging/world.gpkg --output /staging/world-3857.gpkg --crs EPSG:3857
```

The converter reads the source CRS from each GeoPackage table. It automatically retains the selected levels' borders, both place tables and the original perspective when present. Leave off both Divisions flags during conversion. Adding Divisions or changing perspective requires a new build from Overture. If the CRS already matches, the converter copies the selected geometries directly. Converting a clipped package back to EPSG:4326 cannot restore areas beyond the cutoff. Keep the original geographic file if those areas matter.

### Source settings

A local directory, a mounted network share and an S3 release prefix use the same layout. For an S3-compatible store, set environment variables or pass a private dotenv file. For example, a file compatible with the Sedona demo can contain the following settings.

```dotenv
OVERTURE_RELEASE_URI=s3a://overture/release/2026-07-22.0
S3_ENDPOINT=https://object-store.example
S3_REGION=us-east-1
S3_PATH_STYLE_ACCESS=true
S3_SSL_ENABLED=true
```

```sh
.venv-basemap/bin/python tools/build_basemap.py --env-file /private/overture.env \
  --scratch /work/overture-2026-07-22 --output /staging/world.gpkg --with-divisions
```

Supply `S3_ACCESS_KEY` and `S3_SECRET_KEY` together, plus `S3_SESSION_TOKEN` when needed, or use the AWS SDK's credential chain. An explicit `--source` wins over `OVERTURE_RELEASE_URI` and `OVERTURE_RELEASE_DIR`. Both `s3://` and `s3a://` work. Process environment variables override dotenv entries. Keep credentials out of source URIs, the server config and the charts mount.

The utility reads physical land (`subtype=land`, `class=land`) and subtracts polygonal lakes, reservoirs, generic water and rivers. The default cutoffs are approximately 10 km² for inland water and 100 m of average width for rivers. Change them with `--min-lake-km2` and `--min-river-width-m`. Area uses latitude-adjusted planar coordinates. River width uses twice the area divided by the estimated perimeter, so thresholds are approximate for long and irregular features. Line features receive no artificial width.

Use a dedicated scratch directory per immutable release. Reruns reuse source partitions and completed tiles, keyed by source path, size, modification time and build options. For a failed final write, move the incomplete `*.partial.gpkg` aside before retrying. The builder checks SQLite integrity, geometry type, CRS, validity, index counts and coordinate counts before publishing. The adjacent JSON report records the source release, CRS, thresholds, layer counts, final size, duration of the last invocation and SHA-256. Each projected layer records how many rows touched the polar cutoff and how many required geometry repair after reprojection. The builder omits empty results. Keep the report with the delivery. Scratch files are disposable after verification.

## Configure the server

Build the [server or image](source.md) from this tree. Put the file under the read-only `charts_root` and add the following at the same level as `sources` in your existing YAML. In Helm use `config.overview`.

```yaml
overview:
  coastline: basemaps/world.gpkg
  scale_multiplier: 4
  attribution: "Overture Maps · © OpenStreetMap contributors (ODbL)"
  standalone:
    enabled: true
    id: basemap
    title: World basemap
```

Only `coastline` is required. Use the appropriate [Overture attribution](https://docs.overturemaps.org/attribution/) for the release. The viewer includes additional Divisions credits in **Chart settings → Basemap**. Keep the file immutable while serving and restart with a new delivery when changing it. At startup the server checks the format, geometry types, row counts, spatial indexes and common CRS, then hashes the file for cache invalidation. No CRS setting is needed in YAML. Without `overview`, the original viewer startup, chart-only map and scale rules remain in place. The protected test layer stays separate.

The optional `standalone` section above shows the defaults. The layer ID must be distinct from every chart source ID, ignoring case. Set `overview.standalone.enabled: false` to keep the background behind S-57 charts and hide its independent entry. A [basemap-only installation](deployment.md#serve-only-the-world-map) needs no S-57 source. No conversion is needed for existing version 1 packages.

Request the independent layer using WMS `LAYERS=basemap` or WMTS `LAYER=basemap`. It accepts the four overlay switches directly. The chart viewer requests `ENC_OVERVIEW=true`. WMS and WMTS chart clients can append this parameter to GetMap, GetTile and the matching GetFeatureInfo request. This produces an opaque background even for a transparent map request. Use the same parameter when identifying features so the visible chart scale limit also applies to picking. The layer directory and `/cells/{id}` expose the attribution and multiplier. No basemap features are added to OGC API Features.

When `overview.divisions` is true, the renderer draws all four overlays by default underneath chart boxes and chart coverage. Use the [viewer controls](presentation.md#show-borders-and-names) or [four WMS and WMTS parameters](presentation-api.md#control-the-offline-basemap) to hide individual overlays. Turning all four off leaves the land, water and chart boxes visible. The tile cache distinguishes the selected combinations.

## Scale levels

A single GeoPackage holds indexed MultiPolygon land tables. With Divisions, each land table has a matching indexed MultiLineString table, such as `borders_world` for `land_world`. The renderer reads one level per request with a rectangular spatial filter in the layer's own CRS. When the request and layer CRS match, the renderer maps vertices directly to pixels. For other requests it reprojects selected geometry before drawing. The server loads the two small indexed Point tables, `countries` and `cities`, once at startup. The utility and server default to five generalized levels. The finest, `land_detailed`, supplies the background at all close zooms. This setting only affects the background and leaves chart geometry unchanged.

| Table | Minimum scale denominator | Tolerance in degrees | Land with index | Borders with index |
| --- | ---: | ---: | ---: | ---: |
| land_world | 100,000,000 | 0.2 | 1.32 MiB | 0.41 MiB |
| land_coarse | 25,000,000 | 0.05 | 4.62 MiB | 0.63 MiB |
| land_medium | 5,000,000 | 0.01 | 33.91 MiB | 1.45 MiB |
| land_fine | 500,000 | 0.001 | 365.79 MiB | 5.96 MiB |
| land_detailed | 0 | 0.0002 | 1,084.05 MiB | 14.77 MiB |

The first matching minimum wins. Mercator requests use nominal projected resolution divided by 0.28 mm so all tiles at one zoom use the same shoreline. Geographic requests use ground scale at the view centre. Chart visibility always uses ground scale. The builder simplifies shared land and water edges together and fixes partition boundaries. It subdivides dense geometry for selective R-tree queries. The two widest levels merge 2° partitions into 20° blocks and simplify again at half tolerance to reduce per-feature overhead. Tolerances are simplification parameters, not guaranteed positional accuracy.

### Choose the package size

The table shows measurements for Overture 2026-07-22.0 in EPSG:3857. The default five-level world package grew from **1.45 GiB** to **1.48 GiB** with Divisions, an increase of 23.74 MiB. Adding outer limits to a package that already included shared borders and labels accounted for 6.36 MiB. The file contains 2,452 city points including 248 capitals (0.36 MiB) and 219 country labels (0.05 MiB). The detailed level covers 374 distinct land boundaries, 183 shared maritime boundaries and outer limits from 208 territorial areas. Dense lines are split into smaller segments to limit how much geometry a close-up query reads. When SQLite has DBSTAT support, each layer in the JSON report includes its allocated `bytes` and the portion used by its R-tree in `index_bytes`.

To convert an existing six-level GeoPackage produced by this utility, run the following command in the preparation environment. It copies the five default layers into a new file, rebuilds their indexes and checks the result. It leaves the original package intact and needs no Overture input.

```sh
python tools/build_basemap.py --source world.gpkg --output compact.gpkg
```

Set `overview.coastline` to the compact package, remove any explicit six-level `overview.levels` override and restart. If the compact file replaces the previous file at the same path, stop the server before replacing it.

Use `--levels` with any nonempty subset of `world,coarse,medium,fine,detailed,full`. The optional `full` level preserves the unsimplified shoreline after water subtraction and partitioning. It needs the original Overture release or an existing package containing that layer. For example, the following command creates a six-level package.

```sh
python tools/build_basemap.py --source /mnt/overture/release/2026-07-22.0 \
  --levels world,coarse,medium,fine,detailed,full --output world-full.gpkg
```

For non-default selections, the utility prints matching server YAML. Update `overview.coastline` and `overview.levels` together. The finest selected layer always gets `min_scale: 0` without changing its geometry. When both `detailed` and `full` are selected, `land_detailed` starts at 100,000 and `land_full` covers closer zooms.

## Check a build

Run `.venv-basemap/bin/python tests/basemap.py` to exercise synthetic Overture partitions, water features, both projection directions, polar clipping, boundary perspectives, city selection and indexed read-back. Add `--cell /path/to/US5NY1AI.000` with a release binary available to test WMS, WMTS, the four visibility switches, date-line wrapping, inspection and cache invalidation. Use the [same no-swap test environment](offline-checks.md) as other HTTP tests.

### Local cost of adding outer territorial limits

Two instances of the same release build used five-level EPSG:3857 packages with shared boundaries and names. The second package also included outer limits. Each server had four workers, one river chart and tile caching disabled. The table shows median request times over loopback, including PNG transfer, with 11 alternating requests per server after one warm-up. With maritime borders disabled, the PNGs matched byte for byte in all 11 views tested. These measurements depend on hardware and the requested area.

| View | Shared borders only | With outer limits |
| --- | ---: | ---: |
| WMS Channel Islands, 920 × 740 | 4.84 ms | 5.00 ms |
| WMTS near Guernsey, zoom 9 | 2.37 ms | 2.48 ms |
| WMTS Fiji, zoom 8 | 2.19 ms | 2.37 ms |
| WMS world, EPSG:3857, 1024 × 1024 | 15.18 ms | 17.54 ms |
| WMS New York Harbor, 768 × 512 | 3.59 ms | 3.56 ms |

### Earlier comparison of shared borders and names

Two release servers ran on loopback with four workers, tile caching disabled, one river chart and five-level EPSG:3857 packages from the same release. The baseline used the previous server and land-only package. Each time is the median of 11 requests after one warm-up, alternating server order, including PNG transfer. With all four switches turned off on the new server, the resulting PNGs matched the baseline byte for byte in all eight views.

| View | Land and water | With Divisions |
| --- | ---: | ---: |
| WMS world, EPSG:4326, 1024 × 512 | 11.67 ms | 14.38 ms |
| WMS world, EPSG:3857, 1024 × 1024 | 12.36 ms | 14.99 ms |
| WMTS at 80°W 44°N, zoom 2 | 6.94 ms | 8.13 ms |
| WMS Great Lakes, 1200 × 640 | 118.30 ms | 121.20 ms |
| WMTS off Long Island, zoom 7 | 13.89 ms | 14.17 ms |
| WMS Bergen, 768 × 512 | 12.50 ms | 12.59 ms |
| WMS New York, 768 × 512 | 4.60 ms | 4.66 ms |
| WMS New York Harbor, 768 × 512 | 3.42 ms | 3.45 ms |

### Local comparison of EPSG:4326 levels

The optional six-level Overture 2026-07-22.0 build read 64 original land and water partitions (53.65 GiB), used 6.6 GiB of scratch space and produced a 4,620,713,984-byte GeoPackage. Allow additional space for temporary files. Its six levels contain about 75 thousand, 281 thousand, 1.88 million, 22.3 million, 69.2 million and 188.8 million vertices respectively. On this host, opening the package and one small chart took about 2.4 seconds, including hashing the package.

Two release servers ran on loopback with four workers each and disk caching off. Both opened the same package and a single river chart outside the regional views. One used `coarse,medium,fine,full` and one used all six. Each row shows the median of 11 sequential requests per server after one warm-up, alternating server order. The times include PNG transfer. Catalog size, filesystem and hardware affect these results.

| View | Four levels | Six levels |
| --- | ---: | ---: |
| WMS world, 1024 × 512 | 33.9 ms | 11.7 ms |
| WMTS at 80°W 44°N, zoom 2 | 27.6 ms | 9.3 ms |
| WMS Bergen, 768 × 512, `4.8,60.15,5.8,60.55` | 23.0 ms | 12.1 ms |
| WMS New York, 768 × 512, `-74.3,40.5,-73.7,40.9` | 6.7 ms | 5.1 ms |
| WMS harbor at full detail, 768 × 512, `-74.07,40.65,-74,40.72` | 3.8 ms | 3.7 ms |

The world and detailed tables reduced work at their respective scales. The close harbor view selected the same full-detail table in both configurations.
