# Source for RustMapServer releases

The [release list](https://github.com/AShapira/RustMapServer/releases) pairs each image digest with its tag. For [0.1.0](https://github.com/AShapira/RustMapServer/releases/tag/0.1.0), use `RustMapServer-0.1.0-source.tar.gz` for the reviewed Git tree plus the locked Rust crates and Cargo source configuration. The automatic GitHub source downloads contain the Git tree alone.

## Build the server

Use Rust 1.100.1, a C linker, pkg-config and GDAL development files with the S-57 driver. From the expanded source archive run the following commands. For an ordinary Git checkout first fetch the locked dependencies online with `cargo fetch --locked`.

```sh
cargo build --release --offline --locked
cargo test --release --offline --locked
target/release/enc-server --version
python3 tools/notices.py target/third-party
```

The [Containerfile](../Containerfile) builds the Linux amd64 image online. It includes the feature dictionary produced by `tools/dictionary.py` from GDAL data and the notices for the Rust build. Debian components keep their own licenses. The image records Debian source package names and versions in `/usr/share/doc/enc-server/debian-sources.txt`. Use the [Debian source archive](https://snapshot.debian.org/) with these exact versions. The application requires no runtime downloads.

## Rebuild the style archive

The pinned OpenCPN inputs, file hashes and license are in `portrayal/upstream`. The generator uses Python and Pillow. For 0.1.0 the original bytes were reproduced using Python 3.14.10 and Pillow 13.0.0. PNG compression may differ across builds of the image libraries.

```sh
python3 tools/style_library.py
cmp target/portrayal/style-library.zip portrayal/style-library.zip
```

The compiler writes 218 object classes across three palettes. To change styles, review the generator output and replace `portrayal/style-library.zip` before building. Application testing with external charts is described in the [offline checks](offline-checks.md).
