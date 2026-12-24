# Offline world basemap

The optional basemap puts land, sea, major lakes and wide rivers behind every configured S-57 source. The viewer opens at **Catalog extent**. Use **World** for the entire Web Mercator map or select a cell to see its chart. Direct links such as `/viewer?layer=noaa&area=US5NY1AI` still open the selected chart.

An outline shows a cell whose chart would be too small to read. A cell compiled at 1:50,000 draws through 1:200,000 with the default multiplier of 4. Zoom out further and only its bounding box remains. This applies to overview cells too. The renderer draws all boxes first, then charts from coarse to fine using their actual coverage and exclusions.

**Click inside a chart box** to zoom to a covered part of the cell at a reliable scale. If boxes overlap, hover over a cell in the list or use Tab to highlight its extent on the map. Click the cell or press Enter to zoom. The most detailed charts come first, with ties sorted by cell ID. Press Escape to dismiss the list. Where a chart covers a box, clicking still inspects chart objects.

## Build the file

Use the original Overture release directory containing both `theme=base/type=land/` and `theme=base/type=water/` GeoParquet partitions. The preparation host needs Python 3.11 or later, a Shapely build with GEOS 3.12 or later, and a local work directory. The server needs only the finished GeoPackage. It never connects to Overture or object storage.

```sh
python3 -m venv .venv-basemap
.venv-basemap/bin/python -m pip install -r tools/requirements-basemap.txt
.venv-basemap/bin/python tools/build_basemap.py \
  --source /mnt/overture/release/2026-07-22.0 \
  --scratch /work/overture-2026-07-22 \
  --output /staging/world.gpkg --workers 4
```

### Choose a coordinate system

The default output is **EPSG:3857** (Web Mercator), the coordinate system used by both viewer modes. The builder generalizes in longitude and latitude, clips land to the Web Mercator tile grid at approximately ±85.051129° and projects the finished polygons. The tile checkpoints work with either output CRS. Choose `--crs EPSG:4326` when building from Overture for full polar coverage.

Convert an existing package built by this utility without fetching Overture again. This example retains the five default levels, rebuilds the spatial indexes and leaves the original file in place.

```sh
.venv-basemap/bin/python tools/build_basemap.py \
  --source /staging/world.gpkg --output /staging/world-3857.gpkg --crs EPSG:3857
```

The converter reads the source CRS from each GeoPackage table, including older builds. If the CRS already matches, it copies the selected geometries directly. Converting a clipped package back to EPSG:4326 cannot restore areas beyond the cutoff. Keep the original geographic file if those areas matter.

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
  --scratch /work/overture-2026-07-22 --output /staging/world.gpkg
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
```

Only `coastline` is required. Use the appropriate attribution for your source. Keep the file immutable while serving and restart with a new delivery when changing it. At startup the server detects EPSG:3857 or EPSG:4326 for each configured polygon layer, checks its spatial index and hashes the file for cache invalidation. No CRS setting is needed in YAML. Without `overview`, the original viewer startup, chart-only map and scale rules remain in place. The protected test layer stays separate.

The viewer requests `ENC_OVERVIEW=true`. WMS and WMTS clients can append this parameter to GetMap, GetTile and the matching GetFeatureInfo request. This produces an opaque background even for a transparent map request. Use the same parameter when identifying features so the visible chart scale limit also applies to picking. The layer directory and `/cells/{id}` expose the attribution and multiplier. No basemap features are added to OGC API Features.

## Scale levels

A single GeoPackage holds indexed MultiPolygon tables. The renderer reads one level per request with a rectangular spatial filter in the layer's own CRS. When the request and layer CRS match, the renderer maps vertices directly to pixels. For other requests it reprojects the selected polygons before drawing them. The utility and server default to five generalized levels. The finest, `land_detailed`, supplies the background at all close zooms. This setting only affects the background and leaves chart geometry unchanged.

| Table | Minimum scale denominator | Generalization tolerance in degrees | 2026-07-22.0 EPSG:3857 size incl. index |
| --- | ---: | ---: | ---: |
| land_world | 100,000,000 | 0.2 | 1.32 MiB |
| land_coarse | 25,000,000 | 0.05 | 4.62 MiB |
| land_medium | 5,000,000 | 0.01 | 33.89 MiB |
| land_fine | 500,000 | 0.001 | 365.77 MiB |
| land_detailed | 0 | 0.0002 | 1,084.02 MiB |

The first matching minimum wins. Mercator requests use nominal projected resolution divided by 0.28 mm so all tiles at one zoom use the same shoreline. Geographic requests use ground scale at the view centre. Chart visibility always uses ground scale. The builder simplifies shared land and water edges together and fixes partition boundaries. It subdivides dense geometry for selective R-tree queries. The two widest levels merge 2° partitions into 20° blocks and simplify again at half tolerance to reduce per-feature overhead. Tolerances are simplification parameters, not guaranteed positional accuracy.

### Choose the package size

The default five-level world package measured **1.45 GiB** in EPSG:3857 and **1.46 GiB** in EPSG:4326 for Overture 2026-07-22.0. When SQLite has DBSTAT support, each layer in the JSON report includes its allocated `bytes` and the portion used by its R-tree in `index_bytes`.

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

For another indexed EPSG:3857 or EPSG:4326 polygon GeoPackage, set the ordered list to match its own table names and scales. Each layer must contain land with water cut out, split at the antimeridian, and the final minimum must be zero.

## Check a build

Run `.venv-basemap/bin/python tests/basemap.py` to exercise synthetic Overture partitions, a lake crossing four tiles, a river, an island, both projection directions, polar clipping and indexed read-back. Add `--cell /path/to/US5NY1AI.000` with a release binary available to test WMS, WMTS, date-line wrapping, inspection and cache invalidation. Use the [same no-swap test environment](offline-checks.md) as other HTTP tests.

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
