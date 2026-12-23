# Source for RustMapServer releases

Use the [0.5.0 source tag](https://github.com/AShapira/RustMapServer/tree/0.5.0) to build the code used for the published image. The Git tree contains `Cargo.lock`. Fetch the locked crates on a connected machine before building offline.

```sh
git clone --branch 0.5.0 --depth 1 https://github.com/AShapira/RustMapServer.git
cd RustMapServer
cargo fetch --locked
```

For an air-gapped deployment, you can [mirror the published image](deployment.md) instead of building at the site.

## Build the server

The release checks use Rust 1.100.1. Install a C linker, pkg-config and GDAL development files with the S-57 driver. From the project root, run the following commands after fetching dependencies.

```sh
cargo build --release --offline --locked
cargo test --release --offline --locked
target/release/enc-server --version
python3 tools/notices.py target/third-party
```

For a local server, follow the [command-line guide](command-line.md). See the [verification guide](offline-checks.md#repeat-from-a-source-checkout) for chart-based tests.

## Build and audit the image

The [Containerfile](../Containerfile) targets Linux amd64. Build it online with Podman or Docker. It uses an Alpine 3.25 toolchain pinned by digest and current signed Alpine packages. The runtime contains a separate minimal APK root with musl, the C++ runtime, SQLite, JSON-C, zlib, TIFF and their dependencies. Its APK database identifies the installed versions. [Alpine aports](https://gitlab.alpinelinux.org/alpine/aports/-/tree/3.25-stable) provides package recipes and source references.

The build verifies the SHA-256 hashes in [native.sh](../deploy/image/native.sh), compiles PROJ without network or TIFF support and enables S-57 alongside GDAL's mandatory drivers. It uses Alpine's TIFF library without the TIFF command-line tools. The server only opens S-57. The image generates bindings against GDAL 3.13 headers and adapts two raster definitions in the isolated gdal 0.19.0 source copy. Native development builds can continue using the crate's prebuilt GDAL 3.4–3.12 bindings.

```sh
mkdir -p target/audit
podman build -f Containerfile -t localhost/rustmapserver:0.5.0 .
podman save -o target/audit/release.tar localhost/rustmapserver:0.5.0
sh tools/scan-tools.sh target/audit/bin
export PATH="$PWD/target/audit/bin:$PATH"
grype db update
grype db status
python3 tests/scan_image.py target/audit/release.tar target/audit
```

The check inspects every layer, verifies Alpine and Rust package detection and adds GDAL, PROJ and bundled libgeotiff to Syft's inventory. It scans both the archive and that SBOM. High and Critical matches, including unfixed findings, block release. Keep the JSON reports, scan date and archive hash together. Database changes and different scanners can change the result. Repeat the check before deployment. Runtime operation requires no downloads.

## Validate the deployment

The chart tests use Helm, Python 3 with PyYAML, Kubeconform and Promtool. Run them on a connected Linux amd64 build host. Kubeconform retrieves Kubernetes and Prometheus Operator schemas. The dashboard checks parse the PromQL queries with concrete namespace and release labels.

```sh
sh tools/deployment-tools.sh target/deployment/bin
export PATH="$PWD/target/deployment/bin:$PATH"
python3 tests/deployment.py
```

## Rebuild the style archive

The pinned OpenCPN inputs, file hashes and license are in `portrayal/upstream`. The generator uses Python and Pillow. For 0.1.0 the original bytes were reproduced using Python 3.14.10 and Pillow 13.0.0. PNG compression may differ across builds of the image libraries.

```sh
python3 tools/style_library.py
cmp target/portrayal/style-library.zip portrayal/style-library.zip
```

The compiler writes 2,877 resources for three palettes, including patterns, line styles and vector-only symbols. Its 218 source classes include presentation-library entries beyond the user-selectable S-57 classes. The Rust renderer reads the five source lookup tables from the pinned XML. To change styles, review the generator output and replace `portrayal/style-library.zip` before building. Application testing with external charts is described in the [offline checks](offline-checks.md).
