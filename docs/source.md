# Source for RustMapServer releases

Use the [0.7.1 source tag](https://github.com/AShapira/RustMapServer/tree/0.7.1) to build the code used for the published image. The Git tree contains `Cargo.lock`. Fetch the locked crates on a connected machine before building offline.

```sh
git clone --branch 0.7.1 --depth 1 https://github.com/AShapira/RustMapServer.git
cd RustMapServer
cargo fetch --locked
```

For an air-gapped deployment, you can [mirror the published image](deployment.md) instead of building at the site.

## Build the server

The release checks use Rust 1.100.1. Install a C linker, pkg-config and GDAL development files with the S-57 driver. The optional [offline basemap](basemap.md) also needs the GeoPackage vector driver with SQLite R-tree support. From the project root, run the following commands after fetching dependencies.

```sh
cargo build --release --offline --locked
cargo test --release --offline --locked
target/release/enc-server --version
python3 tools/notices.py target/third-party
```

For a local server, follow the [command-line guide](command-line.md). See the [verification guide](offline-checks.md#repeat-from-a-source-checkout) for chart-based tests.

## Build and audit the image

The [Containerfile](../Containerfile) targets Linux amd64. Build it online with Podman or Docker. It uses an Alpine 3.25 toolchain pinned by digest and current signed Alpine packages. The runtime contains a separate minimal APK root with musl, the C++ runtime, JSON-C, zlib, TIFF and their dependencies. Its APK database identifies the installed versions. [Alpine aports](https://gitlab.alpinelinux.org/alpine/aports/-/tree/3.25-stable) provides package recipes and source references.

The build verifies the SHA-256 hashes in [native.sh](../deploy/image/native.sh), compiles PROJ without network or TIFF support and enables the S-57, SQLite and GeoPackage vector drivers alongside GDAL's mandatory drivers. It uses Alpine's TIFF library without the TIFF command-line tools. The image generates bindings against GDAL 3.13 headers and adapts two raster definitions in the isolated gdal 0.19.0 source copy. Native development builds can continue using the crate's prebuilt GDAL 3.4–3.12 bindings.

```sh
mkdir -p target/audit
podman build -f Containerfile -t localhost/rustmapserver:0.7.1 .
podman save -o target/audit/release.tar localhost/rustmapserver:0.7.1
sh tools/scan-tools.sh target/audit/bin
export PATH="$PWD/target/audit/bin:$PATH"
grype db update
grype db status
python3 tests/scan_image.py target/audit/release.tar target/audit
```

The check inspects every layer, verifies Alpine and Rust package detection and adds SQLite, GDAL, PROJ and bundled libgeotiff to Syft's inventory. It scans both the archive and that SBOM. High and Critical findings, including unfixed findings, block release after the limited FTS5 assessment below. Keep the JSON reports, scan date and archive hash together. Database changes and different scanners can change the result. Repeat the check before deployment. Runtime operation requires no downloads.

### Temporary SQLite build

Since 0.7.0 the image replaces the runtime `sqlite-libs` package from 0.6.0 while waiting for Alpine fixes for [CVE-2026-154739](https://www.vulncheck.com/advisories/sqlite-through-3.55.0-heap-buffer-overflow-via-fts5-near-query) and [CVE-2026-154740](https://www.vulncheck.com/advisories/sqlite-through-3.55.0-heap-buffer-overflow-via-fts5-fts5mergeprefixlists). Both require FTS5. The server searches chart names in Rust. GeoPackage reads need SQLite's R-tree spatial indexes. Separately, the [basemap format](basemap.md#build-the-file) changed in 0.7.0. Rebuild files produced by 0.6.0 before upgrading.

[sqlite.sh](../deploy/image/sqlite.sh) verifies the [SQLite 3.55.0 source archive](https://sqlite.org/2026/sqlite-autoconf-3550000.tar.gz) and compiles a shared library with R-tree and column metadata. It omits the [optional FTS5 module](https://sqlite.org/compile.html#enable_fts5). The build checks the loaded library, creates an R-tree and requires SQLite to reject FTS5 table creation. The archive check verifies the library's checksum and the link used by GDAL and PROJ. This change applies only to the service image. The build tools, native server installations and Python basemap utility retain their own SQLite installations.

Keep the source archive with offline build materials. A direct image scan can miss a source-built library. The SBOM uses the standard SQLite version and CPE, so scanners can still report FTS5 advisories by version.

The scan saves the unfiltered `image.grype.json` and `sbom.grype.json` unchanged. Only the verified SQLite 3.55.0 library in `image.syft.json` receives a [checksum-specific OpenVEX assessment](https://oss.anchore.com/docs/guides/vulnerability/filter-results/#use-vex-documents). The five FTS5-only advisories are CVE-2026-152923, CVE-2026-154739, CVE-2026-154740, CVE-2026-154741 and CVE-2026-154742. The statements in `sqlite.openvex.json` classify the library as `not_affected` because the vulnerable code is absent.

Review `matches` and `ignoredMatches` in the separate `sbom.vex.grype.json`. The check requires every original match to be accounted for. It rejects any suppression outside those five IDs, the verified package identity and the tested library path. The archive scan receives no VEX document. All other High and Critical findings block publication. To reproduce the assessed SBOM scan from the local report directory, run the following command.

```sh
grype sbom:image.syft.json --vex sqlite.openvex.json --fail-on high -o json
```

Once Alpine ships a fixed package, remove the temporary SQLite stage, its copy step, script and build-context entries. Restore `sqlite-libs` in the runtime APK list and the required APK inventory. Retire the custom library checks, SBOM entry and FTS5 VEX assessment. Rebuild with fresh packages, rerun both scans and verify chart search and basemap rendering before switching back.

## Validate the deployment

The chart tests use Helm, Python 3 with PyYAML, Kubeconform and Promtool. Run them on a connected Linux amd64 build host. Kubeconform retrieves Kubernetes and Prometheus Operator schemas. The dashboard checks parse the PromQL queries with concrete namespace and release labels.

```sh
sh tools/deployment-tools.sh target/deployment/bin
export PATH="$PWD/target/deployment/bin:$PATH"
python3 tests/deployment.py
```

## Rebuild the style archive

The pinned OpenCPN inputs, file hashes and license are in `portrayal/upstream`. The generator writes 282 PNGs to `target/portrayal/style-library.zip`. Each palette (day, dusk and night) has 59 line graphics, 30 area patterns and 5 vector-only symbols. The Rust renderer reads bitmap symbols and lookup rules directly from the upstream atlases and XML.

Use Pillow 13.0.0 for the regression test. The test runs the generator twice in clean directories and requires identical ZIPs from the two runs. It checks the file names, counts, dimensions and decoded RGBA pixels against the bundled PNGs. Different compression libraries can encode identical pixels differently.

```sh
python3 tests/style_library.py
python3 tools/style_library.py
```

For an exact byte comparison, the checked-in archive used Python 3.14.10 and Pillow 13.0.0 with zlib-ng 2.3.3. After reviewing intentional changes, copy the generated ZIP to `portrayal/style-library.zip`, rerun the regression test and rebuild the server to embed it. The [offline checks](offline-checks.md) describe how to test with external charts.
