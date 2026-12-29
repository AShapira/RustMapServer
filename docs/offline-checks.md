# Air-gapped deployment verification

## 0.7.0.standard-alpine prerelease

Review the [variant security exception](source.md#standard-alpine-prerelease) and the two unfiltered reports from the [prerelease](https://github.com/AShapira/RustMapServer/releases/tag/0.7.0.standard-alpine). The historical results below refer to different images.

## 0.7.0 release candidate

The local Linux amd64 build passed the 12-layer archive check. Syft 1.58.0 and the native library inventory identified 191 components. Grype 0.124.0 with the 26 December 2026 database reported no matches in the direct image scan. The original SBOM scan reported two High and three Medium SQLite findings. The [OpenVEX assessment](https://github.com/AShapira/RustMapServer/blob/0.7.0/docs/source.md#temporary-sqlite-build) covered exactly those five FTS5 advisories for the verified library. No findings remained. Keep both original reports alongside the SBOM, OpenVEX document and assessed result from the [release](https://github.com/AShapira/RustMapServer/releases/tag/0.7.0).

All 66 Rust tests passed with external fixtures. The service checks covered object search, the offline manual examples, the standalone world basemap, chart and basemap configurations, and cache reuse after a restart. Three WMS maps and six WMTS tiles matched the previous SQLite build byte for byte. The packaged Helm chart passed schema and monitoring checks, including 40 rules.

## 0.6.0 release candidate

The Linux amd64 candidate passed the ten-layer archive check. Syft 1.58.0 and the native library inventory identified 191 components. Grype 0.124.0 with the 23 December 2026 database reported one Medium finding in both the image and its SBOM, CVE-2026-152923 in `sqlite-libs` 3.54.1-r1. The database listed no fixed version. Both scans had zero High or Critical findings and zero ignored matches. The [release assets](https://github.com/AShapira/RustMapServer/releases/tag/0.6.0) provide the separate CI reports for the published image.

All 65 Rust tests passed with the external fixtures. The browser and basemap checks covered EPSG:3857 and EPSG:4326, conversion in both directions, polar clipping, date-line wrapping, chart box selection and cache invalidation. The deployment checks validated Helm rendering, Kubernetes schemas and 40 monitoring rules.

## Published image 0.5.0

The [tag workflow](https://github.com/AShapira/RustMapServer/actions/runs/51268713953) published `ghcr.io/ashapira/rustmapserver:0.5.0` for Linux amd64 on 23 December 2026. The registry image ID matched the scanned software inventory and the revision matched [commit 0a3c80f](https://github.com/AShapira/RustMapServer/commit/0a3c80f983ca79ed13accce19b5b0195935aa6ef).

```text
ghcr.io/ashapira/rustmapserver@sha256:68c19bcdef5dba49d2778ece760730fbf28c606c7b965ecafcfe74caa6ef2475
```

The [image and software inventory scans](https://github.com/AShapira/RustMapServer/actions/runs/51268713953/artifacts/17637300301) reported the same Medium finding, [CVE-2026-152923](https://www.cve.org/CVERecord?id=2026-152923) in `sqlite-libs` 3.54.1-r1. Neither scan reported High or Critical findings. These results apply to Grype 0.124.0 with its 22 December 2026 database. [Repeat the scan](source.md#build-and-audit-the-image) with an updated database before deployment.

## ENC presentation

The 0.5.0 candidate passed all 55 Rust tests, including the external chart fixtures, and the locked offline release build, formatting and Clippy checks. Regenerating the style library reproduced the checked-in ZIP byte for byte. The configured HTTP and Chromium checks covered source-specific data, presentation discovery, profiles, concurrent settings, disk eligibility, display and pick agreement, mobile controls, persistence, reset and WMS-only operation. Helm rendering, schema rejection, Kubeconform and Prometheus rule checks passed. See the [design and test matrix](presentation-design.md#verification-and-limits).

The [seven Standard Display baselines](../tests/fixtures/portrayal/standard) use NOAA US5NY1BH, US5CA1CK and US5CA6EE. The scene comparison uses a 12-level tolerance per RGB channel and the recorded crop. Standard Display must exceed 99.5% agreement with its own stored images. For the separately recorded application comparisons, the test explicitly selects all objects, all text, four shades, 2/5/10 m cutoffs and a 5 m safety depth. Agreement ranged from 79.928% to 95.786% against OpenCPN and 84.596% to 97.029% against the plugin. All original comparison thresholds passed.

To review intentional image changes, create an empty directory outside the fixtures and set `ENC_CAPTURE_DIR` to it for the ignored `recorded_noaa_reference_scenes` test. Inspect the candidate images, replace only the intended Standard Display baselines and rerun with the variable unset. The [test instructions](#repeat-from-a-source-checkout) list the chart environment variables.

### Local latency sample

The release server ran with four workers, a warm decoded-cell cache and disk caching disabled. Each measurement includes a loopback HTTP request and PNG transfer. After one warm-up, 20 sequential requests per case gave these times. The [harbor profile](presentation-api.md#configure-the-server) adds soundings, contours, important text and four shades. The WMS request used US5NY1BH, EPSG:4326, bounds `-73.700,40.60,-73.675,40.625` and 768 × 640 pixels. The WMTS request used US5NY1AI at zoom 16, column 19370 and row 24674.

| Service | Profile | Median | 95th percentile |
| --- | --- | ---: | ---: |
| WMS | Standard | 20.44 ms | 21.60 ms |
| WMS | harbor | 21.29 ms | 22.28 ms |
| WMTS | Standard | 3.27 ms | 3.40 ms |
| WMTS | harbor | 3.57 ms | 3.73 ms |

These measurements describe two small chart views on the development host. Repeat the capacity checks below with site data and expected concurrency.

## 0.4.0 candidate, 23 December 2026

All 45 Rust tests passed with external chart fixtures. Formatting, Clippy, the hardened CLI with and without disk caching, and the YAML HTTP checks passed. The tests verified source-specific updates and cancellations, rejection of the former combined layer, default search, explicit opt-out, IHO exclusion, warm-up and cache metrics.

Chromium opened viewers in new tabs, searched for Woodsburgh Channel Buoy A34 and checked response statistics over WMS and WMTS. Tests covered retries, failed requests, rapid view changes and a simulated delivery change. The Wallonia viewer fit browser widths of 320, 390, 768 and 1142 pixels.

Helm, Kubeconform, Promtool and both Podman Compose configurations passed local checks. With two NOAA cells, a read-only Podman container exposed 47 feature collections. Recreating the container with its existing cache reproduced the WMS and WMTS maps and confirmed tile hits at two warmed zoom levels. For the published image, consult the scan reports attached to the release.

## 0.3.0 production candidate, 22 December 2026

All 44 Rust unit tests, including the external NOAA and IHO fixtures, and the logging integration test passed. The release build passed formatting and Clippy. Hardened CLI checks passed with and without disk caching. Chromium verified the hosted viewer and simulated a revision change in WMS and WMTS modes. File-mode tests verified log sampling, redaction, request IDs, the separate metrics port and SIGTERM readiness transitions.

A rootless Podman Compose check used a separate cache volume, a local certificate and NGINX on loopback. JSON logs appeared in the charts container. Restarting preserved the index, tile hits and image hashes. Public `/metrics` returned 404. Promtool accepted the internal scrape, eight alerts and 31 dashboard queries. Helm rendered standalone, production, large-catalogue, maintenance, fixed-replica and RAM-only configurations. Kubeconform validated Kubernetes 1.32 and monitoring resources. The final image check covered ten layers and 416 files. Grype reported no findings in the candidate archive or completed SBOM with its 20 December database.

### Baseline before automatic warming

Three Podman application containers shared the read-only 7,114-cell NOAA catalogue and had independent cache volumes. A local NGINX proxy used HTTPS and least connections. The client and containers shared one host. The client initialized 300 stateless sessions and scheduled 25 WMS and 25 WMTS users at five-second intervals. After warm-up, each run measured 600 views per mode over two minutes. Latencies cover completed views including retries.

| Per-container decoded cache / memory limit | Initial disk state | Warm-up | WMS completed | WMS p95 | WMTS completed | WMTS p95 |
|---|---|---|---|---|---|---|
| 256 MiB / 2 GiB | Empty | 45 s | 561/600 | 2446 ms | 593/600 | 1736 ms |
| 2 GiB / 4 GiB | Empty | 45 s | 600/600 | 163 ms | 600/600 | 86 ms |
| 2 GiB / 4 GiB | Reused | 60 s | 600/600 | 141 ms | 600/600 | 12 ms |

The smaller cache recorded 6,172 decoded-cell evictions across the three processes. The larger empty-disk run had none. Its first 45 seconds still completed only 184 of 225 views per mode. Budget for cold startup and warm representative areas before restoring traffic. These dimensions are now the [production defaults](../deploy/helm/rustmapserver/values-production.yaml). Repeat the [staging acceptance test](operations.md#capacity-acceptance) with site data.

```sh
python3 tests/capacity.py https://charts.intra.example --warmup 45 --seconds 120 \
  --area -74.00 40.67 14 --area -122.435 37.81 14 --area -122.35 47.60 14 \
  --area -71.045 42.35 14 --area -76.305 36.91 14 --area -80.135 25.77 14 \
  --area -118.265 33.73 14 --area -76.575 39.26 14 --area -73.69 40.61 15 \
  --area -90.055 29.945 14
```

During a separate 100-active-user stress test a replica restart and NGINX reload interrupted connections. WMS completed 400/450 views and WMTS completed 355/450. Afterward all 150 views completed in a 15-second recovery check using two locations. In another 100-active-user run one replica stopped while the proxy kept running. With one bounded upstream retry on connection failure, timeout or 502, all 900 views completed. The client saw 114 first-attempt errors, then recovered with 150 retries. Verify ingress endpoint removal and retry behavior on the target cluster.

### Automatic cache warming, 22 December 2026

The updated candidate passed 45 Rust unit tests, the logging integration test, HTTP and Chromium checks. In the fixture test the first client WMS view reused decoded cells and the first tile at each warmed zoom hit disk on both cold and reused volumes. A replica stopped during warming exited cleanly without announcing readiness. Helm and Kubeconform checked the production defaults with the site values applied last. Promtool validated eight alerts, 32 dashboard queries and the live scrape. The image and SBOM scans reported no findings with the local database.

On one fresh Podman container with the full NOAA catalogue, the automatic selection warmed 12 areas and 532 tiles in 11.3 s. Total startup took 45.3 s. This test exercised automatic selection without a configured list.

For the load test, three fresh containers used the production settings and the [ten NOAA areas](../deploy/helm/rustmapserver/values-noaa-warmup.yaml) matching the baseline workload. Each requested 432 tiles before readiness. Warming took 23.3–23.5 s per container and total startup took 66.3–68.7 s. During warming a direct probe observed HTTP 200 for `/livez`, HTTP 503 for `/readyz`, `/healthz`, `/layers` and `/wms`, and a working private metrics listener.

The same 300 sessions with 50 active users ran through HTTPS after all three replicas became ready. Use the baseline command with `--warmup 0 --seconds 45` for this check. In the first 45 seconds of load, WMS completed 225/225 views at 119 ms p95 and WMTS completed 225/225 at 11 ms p95. Neither mode needed retries. All 2,892 client tile requests hit disk. No replica reported decoded-cell evictions. Other areas and zooms may still be cold.

These local trials used development builds of the 0.3.0 candidate. The load generator, replica count and hardware were local. Rancher scheduling, HPA behavior, network policy enforcement, alert routing, Grafana import, real storage and the full 30-minute acceptance test still require site verification.

## 0.2.0 object search candidate, 21 December 2026

The YAML deployment passed all 40 Rust tests with fixtures, the configured HTTP and Chromium tests, and the hardened legacy HTTP regression. Chromium found Woodsburgh Channel Buoy A34, selected it, retained its highlight after switching to WMTS, cleared results, capped a sounding search at 25 and blocked searches below zoom 10. WMS-only mode also passed. The IHO sample had no search control or feature collection. A local Podman build with networking disabled served the search script, the A34 feature, WMS and WMTS to a separate client on its isolated network.

GDAL's OAPIF driver discovered 80 collections across one named source and `enc` on US5NY1BH. A bounding-box query with two features per page returned A34 and subsequent buoy records. The OGC API Features 1.0 executable test suite 1.9 reported 203 passes, zero failures and 94 skips. Skips covered optional totals and timestamps, boxes with no results and the unadvertised CRS extension. This was a local interoperability check. No certification was requested.

With 7,114 active NOAA cells, one named catalogue plus `enc`, and disk caching off, the release binary exposed 272 collections. On RHEL 10 in WSL, startup took 21.00 s and resident memory at readiness was 97.7 MiB. The baseline at `614f0b9` took 20.75 s and used 94.1 MiB. These are individual runs with warm filesystem caches. The [A34 viewport query](services.md#search-chart-objects) with a limit of 26 took 199 ms on an empty decoded-cell cache and a median 0.59 ms over ten repeats. A concurrent 768 × 640 WMS render and search took 87 ms and 0.91 ms respectively.

## 0.1.1 candidate, 21 December 2026

The Linux amd64 Podman archive decreased from about 303 MiB to 59 MiB. The 0.1.1 archive passed the ten-layer file check. Syft 1.58.0 identified 13 Alpine packages and 165 Rust components. The inventory adds GDAL 3.13.4, PROJ 9.9.1 and GDAL's bundled libgeotiff 1.7.4. Grype 0.124.0 with its 20 December database reported zero findings for both the candidate archive and the completed SBOM. A separate test inventory with GDAL 3.12.4 triggered the High threshold. Reproduce with the [image audit commands](source.md#build-and-audit-the-image). Results apply to that build and database.

All 36 Rust tests passed against the image toolchain with local NOAA and IHO exchanges. The configured HTTP suite passed, including warm restarts and cache limits. A separate client sharing the isolated network namespace of the read-only image verified readiness, capabilities, GetMap and GetTile with the S-63 sample disabled, missing and present. The missing mount produced a warning. The mounted sample exposed both expected cells. No chart data was included in the image.

## 0.1.0 pre-release checks

On RHEL 10 under WSL, a clean build reported `enc-server 0.1.0`. Formatting and Clippy passed. The chart-free suite passed 28 tests and skipped eight requiring external fixtures. All 36 passed with local exchanges and reference scenes. The HTTP tests exercised cached and in-memory operation, access control, reloads and pixel comparisons. Chromium tested WMS and WMTS, cell selection, object queries and both Norwegian test cells with external requests blocked.

A rootless Podman run used the rendered Rancher configuration, a read-only root, disposable chart and cache volumes and no external networking. With the sample disabled, missing and mounted, the server returned a 768 × 640 map and service capabilities. Missing data raised a warning and left the S-57 layers available. A changed sample was also rejected in the native tests. The local image passed `tests/image.py` against all nine layers. Both Compose configurations resolved. Helm lint passed and Kubeconform validated the default, site and sample manifests for Kubernetes 1.32. These checks did not install workloads on a site cluster.

## Historical checks before the standalone 0.1.0 release

These results refer to the earlier image with an embedded IHO sample. Release 0.1.0 uses an optional read-only mount. The test ran on RHEL 10.2 under WSL with rootless Podman 5.8.2, podman-compose 1.6.0, Rust 1.100.1 and Playwright Chromium. The final application image contains GDAL 3.10.3. These are local image identities for the test record. Use the digests provided by the site for actual deployment.

| Component | Tested image ID |
| --- | --- |
| RustMapServer 0.11.0 | `01ab67d0a00e69d39110ba1fab52cb1a659cfb15bbc6a2f763a8d532c8851a3e` |
| NGINX 1.31.2 Alpine | `ea51152ef8c480b999cee0271a288c698704b18483276119b1253e576ef3232f` |

The Compose fixture used local images, loopback HTTPS on port 19863, an isolated project network and disposable volumes in place of host bind mounts. The directory called mediterranean held a second distant NOAA fixture. No site charts, registry credentials or cluster access were needed.

| Check | Observed result |
| --- | --- |
| Rust tests and legacy HTTP tests | 36 tests passed including external fixtures. WMS, WMTS, protected access, pixel checks, restart and reload passed with disk caching enabled and disabled. |
| YAML inventories | Catalog, directory and individual cell published independently. Layer names, bounds and advertised public addresses matched capabilities. Invalid paths, duplicate keys and update gaps were rejected. |
| Versions | US5NY1AI edition 5, updates 0 and 1 verified. Tests covered a higher edition, equal copies, a simulated cancellation and an ambiguous tie. After conflict resolution the cell returned. |
| Viewers through NGINX | Fresh Chromium session with off-origin requests blocked. Verified service links, initial view, chart jumps, reset, both services and object queries. US5CA1CK edition 1 and US5NY1BH edition 5 opened at chart scale despite the distance. WMS-only mode and conflict notices checked on the native server. |
| IHO Appendix 1 v1.5, test 5.1 | NO5F1615 edition 4 update 1 and NO4D0512 edition 3 update 0. Automatic sample access, SSE 25, disabled and invalid asset cases, and no new persistent entries for protected or mixed requests verified. |
| Cache | Verified 0700 and 65532:65532, persistence across container replacement, cap reduction from 16 to 1 MiB and explicitly disabled operation. Native NOAA catalog run with 7,114 active cells took about 27 s initially and 1.4 s on a warm restart. Times depend on storage and fixture. |
| Isolated startup | With image pulling and networking disabled, the application returned the five expected layers over loopback and exited cleanly on SIGTERM. |
| Deployment files | Compose model resolved and NGINX configuration passed. Helm 3.19.3 linted default and Rancher values. Kubeconform 0.7.0 validated four rendered objects against Kubernetes 1.32. The packaged chart's rendered ConfigMap started the isolated application and advertised the configured HTTPS WMTS address. |

## Repeat from a source checkout

[Build the release binary](source.md#build-the-server) first. The default Rust suite needs no chart files. For the full suite, put NOAA cells US5NY1AI (edition 5 with update 1), US5NY1BH (edition 5 base), US5CA1CK and US5CA6EE under `/fixtures/ENC_ROOT`. Include the `CATALOG.031` from the US5NY1BH delivery. The [portrayal fixtures](../tests/fixtures/portrayal) contain the scene definitions and images. Supply the original IHO Appendix 1 v1.5 ZIP separately.

```sh
cargo test --release --locked

ENC_S57_TEST_ROOT=/fixtures/ENC_ROOT/US5NY1AI \
IHO_S63_TEST_ARCHIVE=/fixtures/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip \
ENC_REFERENCE_EXCHANGES=/fixtures/ENC_ROOT \
cargo test --release --locked -- --include-ignored
```

### Checks without charts

Run `python3 tests/test_image_http.py` to check readiness retries, timeouts and unexpected HTTP errors. Run `python3 tests/style_library.py` with Pillow 13.0.0 to verify the [bundled graphics](source.md#rebuild-the-style-archive). CI runs both checks.

### HTTP and browser checks

The configured test starts its own server and checks warm-up, eviction and reuse of decoded cells on disk. The viewer test targets an existing site. Browser checks require Python Playwright and an installed Chromium. Omit `--browser` from the configured test to run only the HTTP checks.

```sh
python3 tools/sample.py /tmp/iho51.zip /fixtures/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip
python3 tests/configured.py --noaa /fixtures/ENC_ROOT --asset /tmp/iho51.zip --browser
python3 tests/viewer.py https://charts.intra.example:8443/
```

To probe a running image, use `python3 tests/image_http.py http://127.0.0.1:8080` with a writable cache and US5NY1BH in the `local` layer. Use `--layer` for a different source ID and `--sample` when the optional IHO sample is enabled and mounted. The probe waits up to 120 seconds for `/readyz`, retrying connection failures and HTTP 503 during cache warming. Use `--ready-timeout 300` for a longer startup window. Other HTTP errors fail immediately.

### Command-line regression

The live test checks authorization, updates, restarts and axis order. On Linux, `--hardened` exercises filesystem restrictions inside a scope with swap disabled. The optional `--check-pixels` uses Pillow to check warning banners and compare adjacent tiles with WMS. Repeat with `--cached` to [compare RAM-only rendering with disk caching](cache.md#verify-cache-correctness).

```sh
systemd-run --user --scope --quiet -p MemorySwapMax=0 \
  python3 tests/live.py --server target/release/enc-server \
  --noaa /fixtures/ENC_ROOT/US5NY1AI --iho /fixtures/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip \
  --hardened --check-pixels
```

## Site acceptance still required

* Run Podman Desktop with real Windows binds and an empty image cache using only the internal registry. Test from a second workstation with the site CA and no internet access. Verify both service URLs and the absence of public pulls or external viewer requests.
* Install the chart in the Rancher-managed cluster. Verify the registry secret, actual storage ownership, ingress TLS, warning headers, response caching policy and probe timing. Exercise restart, upgrade and rollback against the site's claims.
* For each endpoint, follow the [deployment checks](deployment.md). Record the deployed image digests, delivery identifiers and layer counts. Check cold and warm starts, a changed delivery, a conflicting version and restoration of the previous inventory and map content.
