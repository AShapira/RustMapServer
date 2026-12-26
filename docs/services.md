# Connect a GIS client

Start with the [local server](../README.md#run-locally). Use the addresses below in QGIS or another GIS client. In a browser, open the [layer directory](http://127.0.0.1:8080/) for links to the viewers and service descriptions. Replace the loopback address with your site's public URL when connecting remotely.

| Service | GIS connection URL | Browser link |
| --- | --- | --- |
| WMS maps | `http://127.0.0.1:8080/wms` | [WMS 1.3.0](http://127.0.0.1:8080/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities) · [WMS 1.1.1](http://127.0.0.1:8080/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetCapabilities) |
| WMTS tiles | `http://127.0.0.1:8080/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetCapabilities` | [WMTS 1.0.0](http://127.0.0.1:8080/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetCapabilities) |
| OGC API Features | `http://127.0.0.1:8080/features/` | [Feature collections](http://127.0.0.1:8080/features/collections) |

The default image serves the `local` layer. With [custom YAML](deployment.md#configure-the-charts), each source ID is a layer. Find the IDs in `/layers` or the service's GetCapabilities response. The [command-line server](command-line.md) uses `enc` for S-57 charts.

## Display a map

The viewer shows the zoom level, current map scale and coordinate system beside the distance ruler. The scale uses ground resolution at the centre of the displayed map and a standard 0.28 mm pixel. It changes with latitude and zoom. The scale in the cell selector is the chart's compilation scale.

Add a WMS connection, select a layer and zoom to a covered area. A large extent may include gaps. Zoom in if detailed charts are missing. WMS returns PNG images up to 4096 × 4096 pixels in EPSG:3857, EPSG:4326 or CRS:84. WMTS serves 256 × 256 PNGs on the `WebMercatorQuad` grid at zoom levels 0–22 when enabled.

The independent **World basemap** appears in GetCapabilities and `/layers` with kind `Basemap` when published. Request it with WMS `LAYERS=basemap&STYLES=day` or WMTS `LAYER=basemap&STYLE=day`. Use the configured ID if renamed. It accepts day, dusk and night palettes and has no GetFeatureInfo or OGC API Features. [Try a world tile](http://127.0.0.1:8080/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetTile&LAYER=basemap&STYLE=day&TILEMATRIXSET=WebMercatorQuad&TILEMATRIX=0&TILECOL=0&TILEROW=0&FORMAT=image/png).

WMS draws in request order. Use `LAYERS=basemap,local&STYLES=day,day` to put charts on top. Reversing the order covers the chart with the opaque world map. For object details specify only chart IDs in `QUERY_LAYERS`. WMTS clients can stack separate tile layers.

If `/layers` advertises `overview` for an S-57 layer, append `&ENC_OVERVIEW=true` to WMS GetMap or WMTS GetTile requests and their corresponding GetFeatureInfo requests. This adds the [offline world background and out-of-scale cell extents](basemap.md). The built-in chart viewer enables it automatically. Without this flag, adding the independent layer leaves chart eligibility unchanged and draws no cell boxes.

When `overview.divisions` is true, [four independent switches](presentation-api.md#control-the-offline-basemap) control land borders, maritime borders, country names and cities. All four are enabled by default with the overview. Shared maritime borders appear at all zooms. Outer territorial limits appear from zoom 5 (or equivalent WMS horizontal resolution).

The following WMS 1.3.0 request covers part of NOAA cell US5NY1BH. For EPSG:4326, WMS 1.3.0 takes latitude first. WMS 1.1.1 and CRS:84 use longitude first.

```sh
curl -f 'http://127.0.0.1:8080/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS=local&STYLES=day&CRS=EPSG:4326&BBOX=40.600,-73.710,40.625,-73.665&WIDTH=768&HEIGHT=640&FORMAT=image/png' -o chart.png
```

Both services advertise day, dusk and night palettes and named display profiles. The [presentation endpoint](http://127.0.0.1:8080/presentation) lists all supported settings. See the [presentation examples](presentation-api.md#worked-requests) for custom depth settings and the [standalone web client](../examples/enc-map/README.md) for a separate browser integration.

## Search chart objects

In the viewer, zoom to level 10 or closer and choose **Search objects**. Select a class, optionally enter part of a name and choose **Search**. Select a result to zoom to its geometry. The viewer highlights up to 25 matches in cyan and the selected one in amber. The search covers the visible area of the layer, including objects hidden by display settings. Clicking the map keeps the search results open. Press Escape to dismiss object details and again to close search.

The read-only feature service exposes complete S-57 geometries and public attributes by default. Disable search and downloads with `server.features: false` in YAML. The IHO test layer and command-line mode have no feature service.

Use the [OpenAPI description](http://127.0.0.1:8080/features/api) to explore collections. For example, find Woodsburgh Channel Buoy A34 in US5NY1BH or inspect the collection with GDAL.

```sh
curl -f 'http://127.0.0.1:8080/features/collections/local.BOYLAT/items?bbox=-73.710,40.600,-73.665,40.625&nameContains=A34'
ogrinfo -ro OAPIF:http://127.0.0.1:8080/features/ local.BOYLAT -so
```

- Collection IDs use `{layer}.{class}`. GeoJSON includes geometry, attributes, cell, edition, update and compilation scale. Multipart records have a feature ID per decoded part.
- Supply `bbox` as west, south, east, north in WGS 84. A west value greater than east crosses the date line. Six-value boxes use the same horizontal test. Without a box, queries can span the catalogue.
- `nameContains` matches literal text in `OBJNAM` or `NOBJNM` regardless of case. The service treats features as having no temporal geometry, so a valid `datetime` filter includes them all. The viewer's presentation date applies to rendering and picking only.
- The default page size is 25 and the maximum `limit` is 1,000. Large geometries can shorten a page. Follow `next` links and restart pagination after chart updates because IDs include the cell version.

## Identify chart objects

Click a chart object in the viewer or send `GetFeatureInfo` using the same layer, style, image parameters and presentation options as the displayed map. Pixels start at zero in the upper left. The viewer ranks nearby points first, then lines and containing areas. Click the underlying geometry or symbol anchor. Text offsets and label collisions can affect what you see.

With `ENC_OVERVIEW=true` on a single S-57 layer, the JSON response can also include a top-level `cell_boxes` array where the click falls outside rendered chart coverage. Each entry has an `id` and a compilation scale denominator `scale`. Entries are sorted by increasing denominator, then cell ID. If no box contains the pixel centre, the closest outline within one image pixel can match. These navigation choices are separate from `features` and are independent of `FEATURE_COUNT` and `BUFFER`.

| Service | Pixel parameters | Additional parameters |
| --- | --- | --- |
| WMS 1.1.1 | `X`, `Y` | `QUERY_LAYERS`, `INFO_FORMAT` |
| WMS 1.3.0 | `I`, `J` | `QUERY_LAYERS`, `INFO_FORMAT` |
| WMTS 1.0.0 | `I`, `J` within the tile | `INFOFORMAT` |

For example, inspect a sounding in NOAA cell US5NY1AI. The request explicitly enables soundings because Standard Display hides them.

```text
/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetFeatureInfo&LAYERS=local&QUERY_LAYERS=local&STYLES=day&CRS=EPSG:4326&BBOX=40.569001,-73.596716,40.573001,-73.592716&WIDTH=401&HEIGHT=401&FORMAT=image/png&I=200&J=200&INFO_FORMAT=application/json&FEATURE_COUNT=8&ENC_SHOW_GROUPS=soundings
/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetFeatureInfo&LAYER=local&STYLE=day&TILEMATRIXSET=WebMercatorQuad&TILEMATRIX=16&TILECOL=19370&TILEROW=24674&FORMAT=image/png&I=125&J=75&INFOFORMAT=application/json&FEATURE_COUNT=8&ENC_SHOW_GROUPS=soundings
```

`FEATURE_COUNT` accepts 1–50 matches per layer and defaults to 1. `BUFFER` accepts a radius of 0–32 pixels and defaults to 8. The viewer uses 16 matches and 18 pixels. Both parameters are extensions for WMTS.

Choose `application/json`, `text/html`, `text/plain` or `application/vnd.ogc.gml`. JSON includes the query position, warnings and matching features. Points include coordinates. Lines and areas return null geometry and a `geometry_type` property. Use the feature service for full geometry. An empty result is a successful response.
