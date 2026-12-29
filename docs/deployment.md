# Running RustMapServer in an air-gapped network

Use the same version of the image and deployment files for your onshore GIS. On a connected host, pull `ghcr.io/ashapira/rustmapserver:0.7.0.standard-alpine` or [build the matching image](source.md#build-and-audit-the-image). Mirror it in your internal registry along with NGINX if you use Compose. The viewer, chart symbols, fonts and GDAL data are bundled. The site supplies the S-57 charts. No external map services or package downloads are needed at runtime.

Choose [Podman Desktop with NGINX](../deploy/compose/README.md) or [Rancher with Helm](../deploy/helm/rustmapserver/README.md). Both use the same YAML under `config.yaml` or Helm's `config` key. The container runs as 65532:65532 and starts `enc-server --config /config/config.yaml`. For single-layer use without YAML, see the [command-line guide](command-line.md).

| Mount | Contents | Access |
| --- | --- | --- |
| /config | config.yaml or Helm ConfigMap | Read only |
| /charts | Original S-57 deliveries and optional [world GeoPackage](basemap.md) | Read only, including traversal of parent directories |
| /cache | Dedicated private storage per server, persistent or pod-local | Read/write by UID 65532 |
| /opt/rustmapserver/samples/s63 | Optional test-only 5.1.zip | Read only |

For the scalable profile follow the [production operations guide](operations.md), including its maintenance procedure for deployments with more than one replica.

To enable the [world basemap and chart extents](basemap.md), place the prepared file at `/charts/basemaps/world.gpkg` and add `overview: {coastline: basemaps/world.gpkg}` alongside `sources`. Helm uses `config.overview`. Build the image from this source tree for this feature.

## Serve only the world map

Use a version 1 [world GeoPackage](basemap.md) under the read-only charts mount. This complete configuration requires no chart delivery or disk cache.

```yaml
server:
  listen: "0.0.0.0:8080"
  public_url: "http://127.0.0.1:8080"
  wmts: true
cache:
  enabled: false
overview:
  coastline: basemaps/world.gpkg
```

Open **World basemap** in the directory. To change the layer ID or title, set `overview.standalone.id` or `overview.standalone.title`. With Helm remove the default S-57 directory by setting `config.sources.local` to `null`. The server skips chart warming and the feature service if there are no S-57 sources. Enable disk caching with a private volume to reuse WMTS tiles.

## Configure the charts

The [default configuration](../deploy/image/config.yaml) scans `/charts` as `local`, enables WMTS and object search, and advertises HTTP loopback on port 8080. To customize the image, mount your YAML file read-only at `/config/config.yaml`. Change the public URL to the browser-facing address, including the external port if needed. It determines the links advertised to GIS clients. The examples serve the site at the host root.

```yaml
server:
  listen: "0.0.0.0:8080"
  public_url: "https://charts.intra.example:8443"
  wmts: true
  features: true
sources:
  noaa:
    title: NOAA exchange set
    catalog: /charts/delivery-02/noaa/ENC_ROOT/CATALOG.031
  mediterranean:
    directory: /charts/delivery-02/mediterranean
  harbor:
    cell: /charts/delivery-02/harbor/US5NY1BH.000
cache:
  enabled: true
  directory: /cache/s57
  disk_mib: 2048
  min_free_mib: 256
  memory_mib: 256
s63_sample:
  enabled: false
```

Remove any source you do not supply. Each key becomes a layer ID, with an optional display title. Use up to 96 ASCII letters, digits, dots, underscores or hyphens. The names `enc` and `enc_s63_test` are reserved. Each source takes exactly one path under `charts_root` (default `/charts`). Relative paths resolve from that root. Extract exchanges before mounting.

* **catalog** reads the binary cell files listed in CATALOG.031. Preserve its relative paths and filename case. Unlisted files are ignored.
* **directory** scans subdirectories for base cells and updates. Keep one delivery of a given cell per source. Put competing versions in separate sources.
* **cell** reads a single eight-character .000 base with matching numbered updates alongside it. Other cells in the folder stay out of this layer.

Missing paths, duplicate entries within a source, malformed inputs and incomplete update chains can prevent startup. Check the named source in the logs. The server validates chains independently. Updates and cancellations apply only within their source.

Use the configured source ID wherever a layer is required. For the example above, choose `noaa` in WMS or WMTS, open `/viewer?layer=noaa` and use `noaa.BOYLAT` for buoy features. The default image uses `local`. Specify `layer` on each configured warm-up area if you have multiple S-57 sources.

## Feature access

[Object search](services.md#search-chart-objects) and read-only OGC API Features at `/features/` are enabled by default. **Clients can download the full geometries and public attributes of every S-57 source.** The IHO test layer stays excluded. To disable search and vector downloads, set `features: false` under `server` in YAML or `config.server` in Helm and restart. Map and tile clients can still inspect individual objects with `GetFeatureInfo`.

To test access, follow the OGC API Features link in the layer directory and check that its URLs use the configured public address. Open a collection in your GIS client. In the viewer, zoom to level 10 or closer, search for a known class and check the highlight in each enabled map mode.

## Service settings

YAML mode supports the following optional fields under `server`. Put them under `config.server` in Helm. Unknown keys fail startup.

| Field | Default | Meaning |
|---|---|---|
| `wmts` | false | Serve WMTS tiles. The bundled image and deployment examples explicitly enable it. |
| `features` | true | Enable the viewer search control and OGC API Features for S-57 sources. |
| `workers` | 2 | Concurrent renders, identification and feature searches, 1 through 64 |
| `queue_size` | 8 | Maximum waiting render jobs, 0 through 1024. Zero rejects immediately. |
| `queue_timeout_ms` | 250 | Wait for a worker, 1 through 60000 ms. Exhaustion returns HTTP 503 with `Retry-After`. |
| `metrics_listen` | Disabled | Separate socket for Prometheus `/metrics`. The Helm Service uses `0.0.0.0:9090`. |
| `delivery` | `auto` | Delivery identifier for logs and `X-ENC-Revision`, 1 to 64 ASCII letters, digits, dots, hyphens or underscores. |

For ordinary WMTS tiles, only a cache miss that needs a new draw waits for a worker. Concurrent tile lookups are also capped at eight times the worker count. File-mode deployments attach a request ID and catalogue revision to responses. See [logging settings](operations.md#logs) for the environment variables.

## Presentation

With no presentation overrides, all image services and new viewers use the built-in Standard Display. Add named options alongside `server` and `sources` in YAML or under `config.presentation` in Helm.

```yaml
presentation:
  profiles:
    survey:
      show_groups: [soundings, depth_contours]
      quality: true
      text: important
```

This example adds the `survey` style to each layer. Set `presentation.default_profile: survey` to select it for everyone on first use. Validate spelling and units against the [API reference](presentation-api.md). Restart each replica with the same settings and verify `GET /presentation` and the advertised styles. When assigning a manual delivery identifier, change it for the new delivery.

Allow the viewer to load `presentation`, `presentation.js` and `presentation.css` under the same URL prefix. Preserve query parameters and `X-ENC-Presentation`, `X-ENC-Revision` and `X-ENC-Warnings` through the reverse proxy. Continue to respect the server's cache-control headers.

## Cache

The default disk limit is 2 GiB for the combined S-57 index, decoded cells and requested WMTS tiles. The cache evicts older entries to stay within the configured budget. The free-space reserve and memory budget are separate. Allow space for the reserve and filesystem overhead, for example a 4 GiB volume for this example. Use private local storage with file locking. Let the server create `s57` with mode 0700. Avoid shared writers. Check the home page and `/cache` for usage and the active limit. An empty JSON object indicates no active disk index. To run in memory, set `cache.enabled: false`. See [cache operation](cache.md).

The production Helm profile sets the decoded budget to 2048 MiB and warms each replica before readiness. The image, Compose and standalone Helm defaults keep 256 MiB with warming disabled. In a mounted YAML file use top-level `warmup: {enabled: true}` to opt in, or specify `warmup.areas` for known locations. See [automatic cache warming](operations.md#automatic-cache-warming) for details.

## Optional IHO test 5.1

The image and source distribution contain no IHO test archive. Review the [test-use notice](../deploy/image/IHO-TEST-NOTICE.txt) before preparing a copy. On an authorized workstation, use Python 3 with a locally supplied Appendix 1 v1.5 ZIP. Omitting the second argument downloads that archive from the IHO and requires internet access.

```sh
python3 tools/sample.py 5.1.zip /fixtures/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip
```

The tool checks the source checksum and extracts the test subset. The expected SHA-256 for `5.1.zip` is `14329b5a82525c9cc17d42160a7be40278ac933bbf20ae0498961a1d7b381a56`. Mount its directory read-only at `/opt/rustmapserver/samples/s63` using the [Compose override](../deploy/compose/README.md#optional-iho-test-51) or [Helm claim](../deploy/helm/rustmapserver/README.md#optional-iho-test-51). Set `s63_sample.enabled: true` and recreate the workload. The server checks the exact mounted bytes before exposing `enc_s63_test` without a login. If the file is missing or changed, the server warns and continues serving valid S-57 sources. The normal deployment needs no sample or external authentication service.

Keep the sample for application testing only. The two Norwegian cells show the expected expired test permit warning SSE 25. **Never use them for navigation.** See the [IHO test-use notice](../deploy/image/IHO-TEST-NOTICE.txt). Disable the sample after testing and follow the notice for retention of test copies. The switch cannot load purchased charts. The [command-line test importer](command-line.md#iho-test-exchanges-and-access) requires its own access policy. Protected and mixed responses stay out of the S-57 disk cache. Disable response caching and disk buffering at the proxy, prevent swap and core dumps, and restrict site access to the intended audience.

## Verify and update

Images built from this tree include an [offline manual](../viewer/manual/index.html).
Serve `/manual/` and its assets through the same proxy as the viewer. Check **Save offline**
and open the saved file with networking disabled. To retrieve the folder with the server
stopped, use `podman cp CONTAINER:/usr/share/doc/enc-server/manual ./rustmap-manual`
and open `rustmap-manual/index.html`.

1. Wait for `/healthz` to return `ready`. Allow extra time on the first start. Check startup logs for each source and the cache.
2. Open `/` from a browser without internet access. Verify layer counts and any warnings. Open WMS 1.1.1, WMS 1.3.0 and, if enabled, WMTS 1.0.0 GetCapabilities. Check the advertised public URL and names.
3. Choose **Open viewer** for a source. Check that it opens in a new tab. The selector uses loaded cells and scales, preferring an overview when available. Switch cells, compare WMS and WMTS and click objects for details. Check the response time and download size after panning. For the sample, open `/viewer?layer=enc_s63_test` and verify both cells and the warnings.
4. Repeat a tile request after restarting. Check that the existing cache is reused and the limit matches the file. The read-only endpoints `/layers` and `/cells/{layer}` report the published inventory.
5. Stage future deliveries in a new directory alongside the active one. Keep the current files unchanged while serving. Update the paths and restart the container or upgrade the Helm release. File mode ignores SIGHUP. Check the inventory again. Roll back by restoring the previous config and delivery and restarting. A single instance has a brief outage during restart.

See the [local verification record and site checklist](offline-checks.md) for the test images, fixtures and checks to repeat in the air-gapped environment.
