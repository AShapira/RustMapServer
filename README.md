# RustMapServer

This is the standalone Rust ENC server from [geoserver-enc-plugin 0.11.0](https://github.com/AShapira/geoserver-enc-plugin/tree/01bb888540a2bdb20118c7422956ec8c88e6cf20/standalone). The Cargo package now lives at the project root. Its embedded styles and symbols are in `portrayal/`. Supply your own S-57 exchanges separately.

`enc-server` serves electronic navigational charts as PNG images over WMS 1.1.1 and 1.3.0. An optional WMTS 1.0.0 endpoint serves tiles from the same Rust renderer. The container reads a YAML file at startup and enables a bounded Linux disk cache by default. The legacy command-line mode uses memory unless you specify a cache directory. It runs independently of GeoServer.

**Input support.** YAML sources accept S-57 catalogs, directories and individual cells. The legacy CLI serves its S-57 directory or ZIP as `enc`. The `enc_s63_test` layer accepts the official IHO S-63 software-test exchanges. It verifies installation-bound permits, supplier certificates, signatures, checksums and update eligibility before rendering. **Purchased S-63 charts still require a production OEM integration and supplier authorization for this installation, its users and image-serving rights.** The shipped test identity and trust profile are restricted to published IHO test transfers. [IHO protection scheme and OEM materials](https://iho.int/en/enc-data-protection-s-57)

**New in RustMapServer 0.5.0** — The viewer, WMS and WMTS start in Standard Display with two water shades, metres, a 30 m safety contour and optional soundings off. Choose **Chart settings** to change common options or **Advanced settings** for individual chart classes, depths, labels, symbols, survey quality, dates and correction review. [Viewer guide](docs/presentation.md) · [Profiles and API](docs/presentation-api.md) · [Design and standards](docs/presentation-design.md). **Not for navigation.**

RustMapServer opens each viewer in a new tab and enables S-57 object search and OGC API Features by default. The footer shows response time, the number and total size of displayed images or tiles, and disk cache usage against its limit. The browser measures from the first map request through drawing the completed view, including retries.

**Upgrading from 0.3.0** — The server no longer creates the combined “All charts” layer in YAML mode. Replace `enc` in bookmarks, map requests, feature collection IDs and warm-up settings with a source ID from `/layers`. The default image uses `local`. See the [deployment guide](docs/deployment.md#configure-the-charts) and [production operations guide](docs/operations.md).

## Run the 0.5.0 release

Pull the Linux amd64 image from GitHub Container Registry or [build it locally](#build-online-and-run-a-minimal-cli-smoke-test-with-podman-desktop). The following Bash example serves extracted S-57 cells from a local `charts` directory. Place the chart files there before starting the server. Use a new cache volume on first installation.

```sh
podman pull ghcr.io/ashapira/rustmapserver:0.5.0
podman volume create --uid 65532 --gid 65532 rustmap-cache
podman run --rm --read-only -p 127.0.0.1:8080:8080 \
  -v "$PWD/charts:/charts:ro" -v rustmap-cache:/cache \
  ghcr.io/ashapira/rustmapserver:0.5.0
```

Open [the layer directory](http://127.0.0.1:8080/) for GetCapabilities links and viewers. The default config scans `/charts` recursively. Mount a custom YAML file at `/config/config.yaml` to specify individual cells, catalogs, directories and cache limits. Charts must be readable by UID 65532. **Do not use this server for navigation.**

[Object search and OGC API Features](#search-chart-objects) allow clients to download S-57 vector data. Set `server.features: false` in YAML to disable both before exposing a service intended only for map and pixel queries.

The [standalone web client demo](examples/enc-map/README.md) discovers chart layers through GetCapabilities, displays WMS maps and optional WMTS tiles, and identifies chart objects on click. It runs locally with Python 3 and a modern browser, including on an air-gapped network.

## Air-gapped deployment

Use the [deployment guide](docs/deployment.md), [Podman Desktop Compose example with NGINX](deploy/compose/README.md) or [Rancher Helm chart](deploy/helm/rustmapserver/README.md). Once the images are in your internal registry, mount `/config` and `/charts` read-only and a dedicated writable volume at `/cache`. Open the server root for layer counts, service capabilities and chart viewers. A restart applies changes.

For application testing, [mount IHO test 5.1 separately](docs/deployment.md#optional-iho-test-51) as a read-only volume. In YAML mode `s63_sample.enabled: true` enables automatic access to that verified sample only. Read the [test-use notice](deploy/image/IHO-TEST-NOTICE.txt). The optional command-line test importer and local Python viewers below retain their separate access requirements.

## Build online and run a minimal CLI smoke test with Podman Desktop

On Windows or macOS, complete Podman Desktop onboarding and start the Podman machine under **Settings → Resources**. On Linux, use the local Podman engine. Open a terminal at the repository root and run the following in PowerShell, Bash or Zsh. The build downloads the toolchain image and dependencies and compiles the release binary in the container. [Podman machine setup](https://podman-desktop.io/docs/podman/creating-a-podman-machine)

```sh
podman info
podman build -f Containerfile -t localhost/rustmapserver:0.5.0 .
```

If the Windows WSL machine pulls the base image but the build reports `Could not resolve host: cdn.alpinelinux.org`, retry with the machine’s network for the build steps. Use the regular run command below to serve the charts. [Podman build networking](https://docs.podman.io/en/latest/markdown/podman-build.1.html#network-mode)

```sh
podman build --network=host -f Containerfile -t localhost/rustmapserver:0.5.0 .
```

Create a `data/podman-charts` directory in the checkout and extract one or more S-57 exchanges into it. For the map example below, download the NOAA Long Beach to Atlantic Beach cell and extract its ZIP into that directory. The server scans subdirectories, so an `ENC_ROOT` folder inside the mount is fine. Keep each `.000` base cell and its numbered updates together. [Download the sample cell from NOAA](https://charts.noaa.gov/ENCs/US5NY1BH.zip) · [NOAA S-57 chart catalogue](https://charts.noaa.gov/ENCs/ENCs.shtml)

Set the chart directory in **Windows PowerShell** for a checkout on a local drive. The default WSL Podman machine accepts Windows drive paths. [Podman on Windows](https://github.com/podman-container-tools/podman/blob/main/docs/tutorials/podman-for-windows.md#volume-mounting)

```powershell
$chartDir = (Resolve-Path '.\data\podman-charts').Path
```

On **macOS or Linux**, use the following in Bash or Zsh. On macOS, keep the chart directory under your home folder or another path shared with the Podman machine.

```sh
chartDir="$(cd data/podman-charts && pwd)"
```

Start the server with this command in either shell. The image runs as UID 65532, so its user needs read access to the chart files and traversal access to the mounted directories. The command mounts the originals and container root filesystem read-only, disables container swap with equal memory limits, and publishes port 8080 on this workstation. On SELinux-enforcing Linux, use `:ro,Z` for a dedicated chart directory that Podman can relabel. [Podman volume and resource options](https://docs.podman.io/en/latest/markdown/podman-run.1.html)

```sh
podman run -d --name enc-server --read-only --read-only-tmpfs=false --cap-drop=all --security-opt=no-new-privileges --ulimit core=0:0 --memory=2g --memory-swap=2g -p 127.0.0.1:8080:8080 -v "${chartDir}:/charts:ro" localhost/rustmapserver:0.5.0 --listen 0.0.0.0:8080 --public-url http://127.0.0.1:8080 --charts /charts
```

Open the health check in a browser. It returns `ready` when indexing finishes. Then open the sample map to see a 768 × 640 PNG of the New York cell. For your own charts, connect QGIS to `http://127.0.0.1:8080/wms`, add the `enc` layer and zoom to its extent. One layer serves all the cells in the mount. [Health check](http://127.0.0.1:8080/healthz) · [WMS capabilities](http://127.0.0.1:8080/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities) · [Sample map](http://127.0.0.1:8080/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=enc&STYLES=day&SRS=EPSG:4326&BBOX=-73.710,40.600,-73.665,40.625&WIDTH=768&HEIGHT=640&FORMAT=image/png)

The running container and its logs also appear under **Containers** in Podman Desktop. To enable WMTS on the next launch, append `--wmts` to the command. Stop and remove the example container when finished.

```sh
podman stop enc-server
podman rm enc-server
```

### If Windows cannot reach localhost

With a WSL-backed Podman machine, check the service from inside the VM first. Substitute your machine name if it differs from `podman-machine-default`.

```powershell
podman machine ssh podman-machine-default 'curl -fsS http://127.0.0.1:8080/healthz'
```

If this prints `ready` but the Windows browser cannot connect, open a second PowerShell window and forward the Windows loopback port through the machine’s SSH connection. Leave it open while using the same WMS URL. Press Ctrl+C to close the tunnel.

```powershell
$vm = (podman machine inspect podman-machine-default | ConvertFrom-Json)[0]
ssh.exe -N -o ExitOnForwardFailure=yes -L 127.0.0.1:8080:127.0.0.1:8080 -i $vm.SSHConfig.IdentityPath -p $vm.SSHConfig.Port "$($vm.SSHConfig.RemoteUsername)@127.0.0.1"
```

## Build and serve

### Local RHEL 10 development

If the original checkout is alongside this directory, you can reuse its cached Rust toolchain, GDAL installation and NOAA sample. In Bash, run these commands from the RustMapServer directory. The subshell keeps the environment changes local and the build output stays in this project.

```sh
(
  set -e
  project=$PWD
  cd ../geoserver-enc-plugin
  source .runtime/enc-rust/env
  unset CARGO_TARGET_DIR
  charts=$PWD/data/US5NY1BH.zip
  cd "$project"
  cargo build --release --locked --offline
  ./run-readonly --charts "$charts" --wmts --listen 127.0.0.1:8080
)
```

### Native build with system dependencies

Build from the repository root with Rust, a C linker and the GDAL development package and S57 driver. The Linux validation used Rust 1.100.1 and GDAL 3.11.5. Cargo locks the Rust dependencies. The binary embeds the portrayal catalogue, palettes and fonts. A runtime installation needs the GDAL shared library and its matching read-only S-57 dictionaries.

```sh
cargo build --release --locked
./run-readonly --charts /charts/ENC_ROOT --wmts --listen 127.0.0.1:8080
```

The Linux launcher uses a systemd user scope with `MemorySwapMax=0`, checks the effective scope setting, disables core dumps, and uses util-linux `setpriv` with Landlock to deny filesystem writes before starting the server. The binary also disables Linux process dumps. Set `ENC_SERVER_BIN` when installing it elsewhere. For containers or hosts with a different service manager, run the release binary with equivalent controls, read-only originals, no swap, no crash dumps and no writable chart or cache volumes. Where GDAL uses a separate dictionary directory, set `GDAL_DATA` or `S57_CSV` to its read-only path. At an HTTPS reverse proxy, turn off response caching and buffering to temporary files and pass the Authorization header.

Point a GIS client at `http://127.0.0.1:8080/wms`. The map request below uses the same NOAA Long Beach to Atlantic Beach cell as the Podman Desktop example.

```text
/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities
/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS=enc&STYLES=day&CRS=EPSG:4326&BBOX=40.600,-73.710,40.625,-73.665&WIDTH=768&HEIGHT=640&FORMAT=image/png
/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetCapabilities
```

- **WMS** supports `GetCapabilities`, `GetMap` and `GetFeatureInfo`, palettes `day` (default), `dusk` and `night`, named presentation profiles and a maximum image size of 4096×4096. Supported coordinate systems are EPSG:3857, EPSG:4326 and CRS:84. WMS 1.3.0 takes latitude first for EPSG:4326. WMS 1.1.1 and CRS:84 take longitude first.
- **WMTS** supports KVP `GetCapabilities`, `GetTile` and `GetFeatureInfo`, PNG format, the same styles and the `WebMercatorQuad` matrix set at zooms 0–22. The server renders ordinary chart tiles from a shared 2×2 layout with a gutter. Standalone protected tiles include their warnings in the image. Overlapping S-57 requests can share a draw, and the optional disk store can serve previously rendered S-57 tiles.
- **Legacy CLI deployment** defaults to loopback. Set `--public-url https://maps.example.org/charts/` when a proxy publishes the service under another origin or prefix. The public interface exposes raster images, capabilities and chart object information. Use `/healthz` for readiness.

## Configure the chart display

Use `GET /presentation` to discover the built-in Standard profile, server profiles and supported options. Append `&ENC_SHOW_GROUPS=soundings,depth_contours&ENC_SAFETY_CONTOUR=8&ENC_SAFETY_DEPTH=7` to a map, tile or matching inspection request to show additional depths with independent thresholds. HTTP and YAML thresholds always use metres. For a saved configuration see [presentation profiles](docs/presentation-api.md#configure-the-server).

## Search chart objects

YAML deployments enable search by default. **Anyone with access to the API can retrieve the complete geometries and attributes of all ordinary S-57 sources.** An explicit `server.features: false` still disables the service and the search control. Remove that override to enable both and restart. The legacy CLI and the IHO S-63 test layer have no feature service.

Open a chart viewer, zoom to level 10 or closer and choose **Search objects**. Select an object type and optionally enter part of its name. **Search** finds objects intersecting the current map area, including objects hidden by display scale. The first 25 matches appear in cyan. Select a row to fit the object and highlight it in amber. Use **Clear** to remove matches. The same search works over WMS and WMTS. Click the chart for the separate pixel inspection tool.

Connect an OGC API Features client to [the service landing page](http://127.0.0.1:8080/features/). The [OpenAPI document](http://127.0.0.1:8080/features/api) describes the filters and [collections](http://127.0.0.1:8080/features/collections) lists the available layer and class combinations. For example, this search finds Woodsburgh Channel Buoy A34 on NOAA cell US5NY1BH in the default `local` layer.

```sh
curl 'http://127.0.0.1:8080/features/collections/local.BOYLAT/items?bbox=-73.710,40.600,-73.665,40.625&nameContains=A34'
ogrinfo -ro OAPIF:http://127.0.0.1:8080/features/ local.BOYLAT -so
```

- **Collections** use `{layer}.{class}` IDs. Each source contributes its own active cells and object types. The cell selector moves the map within the layer. It does not restrict searches to that cell.
- **Filters** include an optional west,south,east,north `bbox` in WGS 84 longitude/latitude. West greater than east crosses the date line. A six-value box uses the same horizontal test on 2D geometry. Objects have no temporal geometry, so valid `datetime` filters include them all. The `nameContains` extension matches literal text in `OBJNAM` or `NOBJNM`, ignoring case.
- **Paging** defaults to 25 features per response and caps `limit` at 1,000. Follow the `next` link until it disappears. The server can return smaller pages for large geometries. Without a bounding box a search can span the entire catalogue. The viewer's zoom threshold applies only to the viewer.
- **GeoJSON** contains full geometry, public S-57 attributes, chart cell, edition, update, compilation scale and sounding depth where applicable. Each decoded part of a multipart record has its own ID and `self` link. IDs include the cell version. Restart pagination after chart updates.

## Identify chart objects

`GetFeatureInfo` returns the objects at an image pixel. Use the same layer, style, presentation options, version, extent and size as the displayed image. Pixel indices start at zero in the upper left. A WMS request includes `QUERY_LAYERS` and `INFO_FORMAT`. WMS 1.1.1 uses `X` and `Y`, WMS 1.3.0 uses `I` and `J`. A WMTS request uses the displayed tile address, `INFOFORMAT`, and `I` and `J` within that 256 by 256 tile.

These examples enable soundings and inspect a NOAA US5NY1AI sounding near Long Island in the default YAML layer. Substitute `enc` for the legacy CLI. The WMS 1.3.0 example uses latitude first.

```text
/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetFeatureInfo&LAYERS=local&QUERY_LAYERS=local&STYLES=day&CRS=EPSG:4326&BBOX=40.569001,-73.596716,40.573001,-73.592716&WIDTH=401&HEIGHT=401&FORMAT=image/png&I=200&J=200&INFO_FORMAT=application/json&FEATURE_COUNT=8&ENC_SHOW_GROUPS=soundings
/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetFeatureInfo&LAYER=local&STYLE=day&TILEMATRIXSET=WebMercatorQuad&TILEMATRIX=16&TILECOL=19370&TILEROW=24674&FORMAT=image/png&I=125&J=75&INFOFORMAT=application/json&FEATURE_COUNT=8&ENC_SHOW_GROUPS=soundings
```

- Formats include `application/json`, `text/plain`, `text/html` and `application/vnd.ogc.gml`. JSON returns a FeatureCollection with a longitude/latitude `query`, a `warnings` array and matching features. Point geometries have longitude/latitude coordinates. Lines and areas have null geometry and a `geometry_type` property. Properties include the class, chart cell, edition, update, scale, record attributes and sounding depth where available.
- `FEATURE_COUNT` defaults to one per queried layer and accepts 1 through 50. `BUFFER` sets the search radius in pixels from 0 through 32, default 8. Both are supported for WMTS as extensions. The viewer uses 16 matches and an 18-pixel radius.
- Click a symbol anchor, line or area. The search ranks nearby point objects first, then lines, then containing areas. It uses coverage, exclusions, display scale and portrayal rules. Text offsets, the painted extent of a symbol and individual label collisions are outside this geometric test. An empty search returns a successful response with no features.
- Feature requests use the decoded cell cache. The server never stores the query response. The verified sample in file mode includes object access. In legacy CLI mode, only authenticated grants with `s63_feature_info: true` can query IHO test cells. Protected tile queries also require `s63_tiles: true`. The same seat, authorized cell, warning, reload and memory-only rules apply.

### Local NOAA viewer (legacy CLI)

Start the server on `127.0.0.1:8790` with `--charts` and `--wmts` enabled. Run `python3 viewer/noaa.py` and open [the interactive viewer](http://127.0.0.1:8789/). The viewer uses the public `enc` layer. Set `GDAL_DATA` or pass `--gdal-data PATH` to decode S-57 codes. The optional `--cache-dir PATH` and `--catalogue-report FILE` show current cache size and NOAA snapshot details. Use the same cache path as the server. Only the Rust server writes to it.

Click a feature or press Enter with the map focused to inspect its center. Use the previous and next buttons for overlapping objects. Switch between WMS and WMTS to repeat the same pick. Press Escape to close the panel.

### IHO S-63 test viewer (legacy CLI)

For the local IHO Appendix 1 test 5.1 exchange, run the server under `run-readonly` on `127.0.0.1:8788` with `--wmts`, the test archive, the comparison S-57 cell and an access file. Grant only the desired test cells to the local viewer credential. Set `s63_feature_info` to true for object queries. Set `s63_tiles` to true as well for WMTS. Both permissions default to false.

Run `python3 -B viewer/noaa.py --iho-token-file /private/viewer-token --gdal-data /path/to/gdal-data` under the same no-swap, no-dump and read-only controls. This is a local, single-user test proxy. It reads a bearer token server-side and attaches it to requests to 127.0.0.1:8788. Anyone able to access the local proxy can use the viewer's grants. Keep the token private and do not forward or publish the viewer port.

Open [the S-63 test viewer](http://127.0.0.1:8787/iho) for Norwegian cell NO5F1615 or [the offshore depth area](http://127.0.0.1:8787/iho?area=NO4D0512). [The comparison page](http://127.0.0.1:8787/) supports WMS clicks on either chart. The charts and returned information are test data only. The [WMTS test viewer](http://127.0.0.1:8787/iho?mode=wmts) shows each distinct warning once at the bottom of the map, including SSE 25 for each expired test permit.

For protected WMTS GetTile requests, the viewer sends the optional request header `X-ENC-Warnings: viewport`. The server returns the complete 256×256 PNG with the warnings in a JSON array in the `X-ENC-Warnings` response header. An empty array means no protected cell contributed. The viewer requires that header and displays the combined warnings when the new map is ready. Clients that omit the request header still receive warnings drawn on each protected tile. WMS and GetFeatureInfo responses are unchanged.

## Optional S-57 disk cache for the legacy CLI

On Linux, create a dedicated private directory once and reuse that same path for each start. The launcher permits writes there while keeping chart sources read-only.

```sh
cache=$(mktemp -d "$HOME/enc-s57.XXXXXXXX")
./run-cached "$cache" --charts /charts/ENC_ROOT --wmts --disk-cache-mib 2048 --cache-stats
```

The 2 GiB disk budget covers catalogue metadata, decoded S-57 cells and requested WMTS tiles. The default 256 MiB RAM budget is separate. S-63 and mixed maps stay memory-only. Run `./run-readonly` without cache options for the original strict mode.

See [configuration, storage and deployment](docs/cache.md) and the [NOAA benchmark summary and archive](docs/cache.md#historical-noaa-cache-benchmark).

## Protected test exchanges and access with the legacy CLI

Download the original Appendix 1 v1.5 ZIP from the IHO. The archive opens test 5.1, including an encrypted base and update. An already extracted official test directory can select test 5.1, 5.3 or 7.2, including the alternate edition/key and multiple signing suppliers. Point `--s63-test` at its `Encrypted` directory with the original suite hierarchy, or at a self-contained test delivery with `ENC_ROOT`, `INFO`, `IHO.PUB` and `PERMIT.TXT`. Archive input requires no extraction. [IHO test ZIP](https://iho.int/uploads/user/pubs/standards/s-63/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip)

```sh
./run-readonly --charts /charts/public.zip \
  --s63-test /charts/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip \
  --access /config/chart-users.json --wmts
```

The access file holds one SHA-256 hash per individual bearer token. The following example grants one user WMS imagery for one of the two cells in test 5.1. Supply a 64-digit hexadecimal digest in place of the placeholder and provision the corresponding high-entropy token to that user. An access file also protects the ordinary chart layer. `--s63-test` requires an access file.

```json
{
  "protected_seats": 1,
  "clients": [
    {
      "token_sha256": "<SHA-256 of the individual bearer token>",
      "s63_cells": ["NO4D0512"],
      "s63_tiles": false,
      "s63_feature_info": false
    }
  ]
}
```

Clients send `Authorization: Bearer <token>` on every map, tile, feature information and capabilities request. Each user sees the protected coverage granted to them. The server counts a credential as one active seat during rendering and for 120 seconds after its last protected request. Separate installations would need coordinated seat accounting and their own supplier-approved identity arrangements. Protected tiles also require `s63_tiles: true`. All responses include `Cache-Control: private, no-store`.

The test importer checks the supplier’s catalogue, the signed transfer contents and the cell permit before it lets GDAL build a private chart model. It disposes of decrypted exchange buffers after conversion, including on error. Permit expiry and the latest supplied product listing determine visible SSE 25 and SSE 27 warnings. A map that cannot fit the required warning returns an OGC exception. The current test profile handles full product listings and the supplied subscription permits. Production use also needs operational trust and installation provisioning, the applicable supplier’s product-history and cancellation lifecycle, and validation under its terms. [S-63 edition 1.2(.2), sections 10–11](https://iho.int/uploads/user/pubs/standards/s-63/S-63_Ed1.2.2_FINAL.pdf#page=65) · [IHO OEM agreement](https://iho.int/uploads/user/Services%20and%20Standards/ENC_ECDIS/data_protection/S-63_S-100_OEM_Agreement_v3.0.docx)

For a commercial installation, an alternative to enrolling as an OEM is an authorized headless decoder supplied by an OEM. Luciad documents installation-specific cell permits and an indexed S-57 model. Its runtime was unavailable for this implementation. Qualification requires the supplier’s rights for self-hosted WMS, the licensed runtime and a representative exchange, followed by the same read-only, no-swap and display-warning checks as the test implementation. [Luciad decoder](https://dev.luciad.com/portal/productDocumentation/LuciadFusion/docs/articles/tutorial/s63/decoding_s63.html) · [Luciad OEM model](https://dev.luciad.com/portal/productDocumentation/LuciadFusion/docs/articles/guide/s63/s63_protection_scheme.html)

## Updates and resource use

Supply each complete base/update chain together. At startup the server verifies the chain, builds a geographic coverage index, and fingerprints the source data. It loads selected cells on demand and draws them coarse to fine using their coverage and exclusion polygons. Read-only ZIP members are decompressed directly into memory. The byte-bounded decoded-cell cache defaults to 256 MiB. Catalogue metadata, native GDAL scratch space, raster surfaces and concurrent renders require additional RAM. A single cell larger than the cache budget returns a diagnostic and a service error. `--workers` limits simultaneous render jobs.

In YAML mode, stage a new delivery and restart the container. In legacy CLI mode on Unix, replace the originals as a complete delivery and send `SIGHUP` to the server process. Immutable versioned source directories or ZIPs keep previous generations readable while new originals are being verified. The server publishes validated replacements together. Bad updates retain the previous ordinary chart catalogue. A malformed access policy suspends access. Protected imagery is suspended while a replacement is being validated and following a failed reload. A corrected delivery and a new `SIGHUP` restore service. A restart verifies the originals and reuses eligible metadata when disk caching is enabled.

## Verification

See the [offline verification record](docs/offline-checks.md) for test scope, commands and the site acceptance checklist.

Run the release build above before the live test. The default Rust suite needs no charts. For all tests, set the three paths below to the external exchanges. The reference scenes use US5NY1BH, US5CA1CK and US5CA6EE under the same ENC_ROOT. The recorded images and scene definitions are in [tests/fixtures/portrayal](tests/fixtures/portrayal).

```sh
cargo test --release --locked

ENC_S57_TEST_ROOT=/fixtures/US5NY1AI \
IHO_S63_TEST_ARCHIVE=/fixtures/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip \
ENC_REFERENCE_EXCHANGES=/fixtures/noaa/ENC_ROOT \
cargo test --release --locked -- --include-ignored

systemd-run --user --scope --quiet -p MemorySwapMax=0 \
  python3 tests/live.py --server target/release/enc-server \
  --noaa /fixtures/US5NY1AI --iho /fixtures/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip \
  --hardened --check-pixels
```

The NOAA update regression uses the recorded edition 5 base and update 1. The optional image regression checks seven Standard Display scenes and compares explicit four-shade settings with the saved OpenCPN and plugin captures. See the [presentation checks](docs/offline-checks.md#enc-presentation). The live client simulates deliveries outside the server, exercises authorization, invalid and valid updates and restarts, and checks axis order. `--check-pixels` uses Pillow to verify warning banners and compare four adjacent WMTS tiles against their shared WMS layout.

### Results from the original project

On the original project’s 7,114-cell NOAA catalogue, a fresh release process with a warm OS file cache indexed the sources in 21.3 seconds. With the default 256 MiB cell budget, a 1000×800 New York WMS image took 782 ms on first request and 111–116 ms on repeats. The continental view took 424 ms and 53 ms respectively. Peak process RSS during those renders was 411 MiB. Two simultaneous overview and New York requests completed during a 21.6-second catalogue rebuild. Peak observed RSS during replacement was 591 MiB. These measurements describe the original test host and workload.

The WMS 1.1.1 capabilities passed the OGC DTD. The WMS 1.3.0 and WMTS 1.0.0 capabilities passed their OGC XML schemas.

Across seven recorded NOAA scenes, between 84.4% and 98.5% of pixels matched the existing plugin within 12 levels per RGB channel. OpenCPN agreement ranged from 78.0% to 95.0%. Label placement, compound light sectors and contextual isolated dangers remain approximate. The intended use is shore GIS. The service has not undergone formal S-52/ECDIS or OGC conformance certification. [Repository portrayal comparisons](https://github.com/AShapira/geoserver-enc-plugin/blob/01bb888540a2bdb20118c7422956ec8c88e6cf20/docs/portrayal-2026-11-17.md)

RustMapServer is distributed under [GPL-3.0-or-later](LICENSE). See [corresponding source and build instructions](docs/source.md). Distributions must retain the OpenCPN-derived portrayal notices and the license for the embedded DejaVu fonts. [Project notices](NOTICE.md) · [Font license](DejaVu-LICENSE.txt)
