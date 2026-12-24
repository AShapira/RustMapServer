#!/bin/sh
# Build only the native libraries used by the offline chart and basemap readers.
set -eu
export PATH=/usr/lib/ninja-build/bin:$PATH
mkdir -p /native/licenses
build() {
    name=$1 sha=$2
    shift 2
    echo "$sha  $name.tar.gz" | sha256sum -c -
    mkdir "$name"
    tar xzf "$name.tar.gz" --strip-components=1 -C "$name"
    cmake -G Ninja -S "$name" -B "$name-build" -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_INSTALL_PREFIX=/native -DCMAKE_INSTALL_LIBDIR=lib \
        -DCMAKE_PREFIX_PATH=/native -DBUILD_SHARED_LIBS=ON "$@"
    cmake --build "$name-build" --parallel "${BUILD_JOBS:-$(nproc)}"
    cmake --install "$name-build" --strip
}

build proj 26b62002f5ab5c8b0ea77172b7dcff32e01a69b080e473f3a3b8bf2de5e23fc6 \
    -DBUILD_APPS=OFF -DBUILD_TESTING=OFF -DENABLE_CURL=OFF -DENABLE_TIFF=OFF
cp proj/COPYING /native/licenses/PROJ.txt

build gdal 5322358853bffd5d62f1123cfffb54197cfef71fb750fc5b5d549ad795f005ca \
    -DBUILD_APPS=OFF -DBUILD_TESTING=OFF -DBUILD_PYTHON_BINDINGS=OFF \
    -DBUILD_JAVA_BINDINGS=OFF -DBUILD_CSHARP_BINDINGS=OFF \
    -DGDAL_BUILD_OPTIONAL_DRIVERS=OFF -DOGR_BUILD_OPTIONAL_DRIVERS=OFF \
    -DGDAL_USE_SQLITE3=ON -DOGR_ENABLE_DRIVER_SQLITE=ON -DOGR_ENABLE_DRIVER_GPKG=ON \
    -DOGR_ENABLE_DRIVER_S57=ON -DGDAL_USE_EXTERNAL_LIBS=OFF \
    -DGDAL_USE_INTERNAL_LIBS=OFF -DGDAL_USE_GEOTIFF_INTERNAL=ON -DGDAL_USE_JPEG12_INTERNAL=OFF \
    -DCMAKE_DISABLE_FIND_PACKAGE_ZSTD=ON -DGDAL_USE_ICONV=ON \
    -DGDAL_USE_TIFF=ON -DGDAL_USE_ZLIB=ON -DGDAL_USE_JSONC=ON
cp gdal/LICENSE.TXT /native/licenses/GDAL.txt
