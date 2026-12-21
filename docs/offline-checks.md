# Air-gapped deployment verification

## 0.2.0 object search candidate, 21 December 2026

The YAML deployment passed all 40 Rust tests with fixtures, the configured HTTP and Chromium tests, and the hardened legacy HTTP regression. Chromium found Woodsburgh Channel Buoy A34, selected it, retained its highlight after switching to WMTS, cleared results, capped a sounding search at 25 and blocked searches below zoom 10. WMS-only mode also passed. The IHO sample had no search control or feature collection. A local Podman build with networking disabled served the search script, the A34 feature, WMS and WMTS to a separate client on its isolated network.

GDAL's OAPIF driver discovered 80 collections across one named source and `enc` on US5NY1BH. A bounding-box query with two features per page returned A34 and subsequent buoy records. The OGC API Features 1.0 executable test suite 1.9 reported 203 passes, zero failures and 94 skips. Skips covered optional totals and timestamps, boxes with no results and the unadvertised CRS extension. This was a local interoperability check. No certification was requested.

With 7,114 active NOAA cells, one named catalogue plus `enc`, and disk caching off, the release binary exposed 272 collections. On RHEL 10 in WSL, startup took 21.00 s and resident memory at readiness was 97.7 MiB. The baseline at `614f0b9` took 20.75 s and used 94.1 MiB. These are individual runs with warm filesystem caches. The [A34 viewport query](../README.md#search-chart-objects) with a limit of 26 took 199 ms on an empty decoded-cell cache and a median 0.59 ms over ten repeats. A concurrent 768 × 640 WMS render and search took 87 ms and 0.91 ms respectively.

## 0.1.1 candidate, 21 December 2026

The Linux amd64 Podman archive decreased from about 303 MiB to 59 MiB. The 0.1.1 archive passed the ten-layer file check. Syft 1.58.0 identified 13 Alpine packages and 165 Rust components. The inventory adds GDAL 3.13.4, PROJ 9.9.1 and GDAL's bundled libgeotiff 1.7.4. Grype 0.124.0 with its 20 December database reported zero findings for both the candidate archive and the completed SBOM. A separate test inventory with GDAL 3.12.4 triggered the High threshold. Reproduce with the [image audit commands](source.md#build-and-audit-the-image). Results apply to that build and database.

All 36 Rust tests passed against the image toolchain with local NOAA and IHO exchanges. The configured HTTP suite passed, including warm restarts and cache limits. A separate client sharing the isolated network namespace of the read-only image verified readiness, capabilities, GetMap and GetTile with the S-63 sample disabled, missing and present. The missing mount produced a warning. The mounted sample exposed both expected cells. No chart data was included in the image.

Run `python3 tests/image_http.py http://127.0.0.1:8080` from a client that can reach a running candidate with a writable cache and the US5NY1BH fixture. Add `--sample` when the optional IHO sample is enabled and mounted. This test does not require an in-image shell.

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

Build the release binary first. For the HTTP regression, provide a fixture directory containing the folders US5NY1AI (edition 5, base plus update 1), US5NY1BH (edition 5, base) and the CATALOG.031 from the US5NY1BH delivery. Use the original published IHO ZIP. The browser option requires Python Playwright and an installed Chromium. Omit it for standard-library HTTP checks.

```sh
python3 tools/sample.py /tmp/iho51.zip /fixtures/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip
python3 tests/configured.py --noaa /fixtures/ENC_ROOT --asset /tmp/iho51.zip --browser
python3 tests/viewer.py https://charts.intra.example:8443/
```

## Site acceptance still required

* Run Podman Desktop with real Windows binds and an empty image cache using only the internal registry. Test from a second workstation with the site CA and no internet access. Verify both service URLs and the absence of public pulls or external viewer requests.
* Install the chart in the Rancher-managed cluster. Verify the registry secret, actual storage ownership, ingress TLS, warning headers, response caching policy and probe timing. Exercise restart, upgrade and rollback against the site's claims.
* For each endpoint, follow the [deployment checks](deployment.md). Record the deployed image digests, delivery identifiers and layer counts. Check cold and warm starts, a changed delivery, a conflicting version and restoration of the previous inventory and map content.
