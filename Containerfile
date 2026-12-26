FROM docker.io/library/alpine@sha256:4982316723c1242097cdb63f1362899011d8f95168da8a619a774453b7d9e1c1 AS toolchain
RUN apk add --no-cache build-base cmake ninja-build pkgconf sqlite-dev sqlite json-c-dev \
    tiff-dev zlib-dev python3 curl rust cargo cargo-auditable
WORKDIR /source

FROM toolchain AS native
RUN curl -fsSL --retry 4 -o proj.tar.gz https://download.osgeo.org/proj/proj-9.9.1.tar.gz \
    && curl -fsSL --retry 4 -o gdal.tar.gz https://github.com/OSGeo/gdal/releases/download/v3.13.4/gdal-3.13.4.tar.gz
RUN apk add --no-cache linux-headers
COPY deploy/image/native.sh /source/
RUN sh native.sh

FROM toolchain AS rust
RUN apk add --no-cache clang23 clang23-libclang
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && touch src/main.rs && cargo fetch --locked

# Temporary runtime library until Alpine fixes CVE-2026-154739 and CVE-2026-154740.
FROM toolchain AS sqlite
COPY deploy/image/sqlite.sh /source/
RUN sh sqlite.sh

FROM docker.io/library/alpine@sha256:4982316723c1242097cdb63f1362899011d8f95168da8a619a774453b7d9e1c1 AS rootfs
# Build a fresh APK root. Retain the APK database for auditing.
RUN mkdir /runtime && apk --no-cache --root /runtime --initdb --no-scripts \
    --keys-dir /etc/apk/keys --repositories-file /etc/apk/repositories \
    add alpine-release musl libstdc++ zlib json-c tiff

FROM rust AS build
COPY --from=native /native /native
ENV PKG_CONFIG_PATH=/native/lib/pkgconfig LD_LIBRARY_PATH=/native/lib \
    GDAL_DATA=/native/share/gdal S57_CSV=/native/share/gdal PROJ_DATA=/native/share/proj \
    PROJ_NETWORK=OFF GDAL_PAM_ENABLED=NO LIBCLANG_PATH=/usr/lib/llvm23/lib
# gdal 0.19 predates GDAL 3.13. Match the UInt8 rename and the new
# INIT_RASTERIO_EXTRA_ARG default in this isolated build only.
RUN cd /root/.cargo/registry/src/*/gdal-0.19.0/src/raster \
    && sed -i 's/GDALDataType::GDT_Byte/GDALDataType::GDT_UInt8/g' types.rs \
    && sed -i '/^            bUseOnlyThisScale:/a\            bOperateInBufType: 1,' rasterband.rs
COPY tools/dictionary.py tools/notices.py tools/
COPY licenses/ licenses/
RUN python3 tools/dictionary.py /native/share/gdal > /source/dictionary.json \
    && python3 tools/notices.py /source/notices
COPY src/ src/
COPY viewer/ viewer/
COPY portrayal/upstream/ portrayal/upstream/
COPY portrayal/style-library.zip portrayal/
RUN cargo auditable build --release --locked --offline --features generate-bindings
COPY --from=native /source/gdal/frmts/gtiff/libgeotiff/geotiff.h /source/
RUN grep -Fxq '#define LIBGEOTIFF_VERSION 1740' /source/geotiff.h \
    && mkdir -p /runtime/usr/lib /runtime/usr/share/gdal /runtime/usr/share/proj \
    && cp -a /native/lib/libgdal.so.* /native/lib/libproj.so.* /runtime/usr/lib/ \
    && cp /native/share/gdal/s57*.csv /runtime/usr/share/gdal/ \
    && cp /native/share/proj/proj.db /native/share/proj/proj.ini /runtime/usr/share/proj/

FROM scratch
COPY --from=rootfs /runtime/ /
COPY --from=sqlite /runtime/ /
COPY --from=build /runtime/ /
COPY --from=build /source/target/release/enc-server /usr/local/bin/enc-server
COPY --from=build /source/dictionary.json /opt/rustmapserver/dictionary.json
COPY --from=build /source/notices/ /usr/share/doc/enc-server/crates/
COPY --from=build /source/geotiff.h /usr/share/doc/enc-server/native/
COPY --from=build /native/licenses/ /usr/share/doc/enc-server/native/
COPY viewer/manual/ /usr/share/doc/enc-server/manual/
COPY deploy/image/config.yaml /config/config.yaml
COPY LICENSE NOTICE.md DejaVu-LICENSE.txt deploy/image/IHO-TEST-NOTICE.txt /usr/share/doc/enc-server/
COPY portrayal/upstream/COPYING portrayal/upstream/manifest.json /usr/share/doc/enc-server/portrayal/
ARG VERSION=0.7.0
ARG REVISION=unknown
LABEL org.opencontainers.image.source="https://github.com/AShapira/RustMapServer" \
      org.opencontainers.image.url="https://github.com/AShapira/RustMapServer/releases/tag/${VERSION}" \
      org.opencontainers.image.licenses="GPL-3.0-or-later" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${REVISION}"
ENV GDAL_DATA=/usr/share/gdal S57_CSV=/usr/share/gdal GDAL_PAM_ENABLED=NO PROJ_NETWORK=OFF PROJ_DATA=/usr/share/proj
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/enc-server"]
CMD ["--config", "/config/config.yaml"]
