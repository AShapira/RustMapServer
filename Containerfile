FROM docker.io/library/rust:1.100.1-slim-trixie AS deps
RUN apt-get update \
    && apt-get install -y --no-install-recommends libgdal-dev pkg-config python3 ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /source
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && touch src/main.rs && cargo fetch --locked
COPY tools/dictionary.py tools/notices.py tools/
COPY licenses/ licenses/
RUN python3 tools/dictionary.py /usr/share/gdal > /source/dictionary.json \
    && python3 tools/notices.py /source/notices

FROM deps AS build
COPY src/ src/
COPY viewer/ viewer/
COPY portrayal/upstream/ portrayal/upstream/
COPY portrayal/style-library.zip portrayal/
RUN cargo build --release --locked --offline

FROM docker.io/library/debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends libgdal36 gdal-data proj-data \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /source/target/release/enc-server /usr/local/bin/enc-server
COPY --from=build /source/dictionary.json /opt/rustmapserver/dictionary.json
COPY --from=build /source/notices/ /usr/share/doc/enc-server/crates/
COPY deploy/image/config.yaml /config/config.yaml
COPY LICENSE NOTICE.md DejaVu-LICENSE.txt deploy/image/IHO-TEST-NOTICE.txt /usr/share/doc/enc-server/
COPY portrayal/upstream/COPYING portrayal/upstream/manifest.json /usr/share/doc/enc-server/portrayal/
RUN dpkg-query -W -f='${source:Package} ${source:Version}\n' | sort -u > /usr/share/doc/enc-server/debian-sources.txt
ARG VERSION=0.1.0
ARG REVISION=unknown
LABEL org.opencontainers.image.source="https://github.com/AShapira/RustMapServer" \
      org.opencontainers.image.url="https://github.com/AShapira/RustMapServer/releases/tag/${VERSION}" \
      org.opencontainers.image.licenses="GPL-3.0-or-later" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${REVISION}"
ENV GDAL_DATA=/usr/share/gdal S57_CSV=/usr/share/gdal GDAL_PAM_ENABLED=NO PROJ_NETWORK=OFF
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/enc-server"]
CMD ["--config", "/config/config.yaml"]
