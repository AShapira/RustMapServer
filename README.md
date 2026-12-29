# RustMapServer

RustMapServer lets GIS teams view, search and inspect S-57 electronic navigational charts (ENCs). Use the built-in web viewer or connect over WMS, WMTS or OGC API Features. With the image and charts on site, the server runs offline.

**For onshore use only.** RustMapServer is not an Electronic Chart Display and Information System (ECDIS). Do not use it for navigation.

## Standard Alpine prerelease

**For isolated evaluation with trusted data.** The `0.7.0.standard-alpine` image uses Alpine’s `sqlite-libs` with FTS5 enabled. Review the [security exception](docs/source.md#standard-alpine-prerelease) for CVE-2026-154739 and CVE-2026-154740 before use. The application still reports `0.7.0`. The [stable 0.7.0 image](https://github.com/AShapira/RustMapServer/releases/tag/0.7.0) omits FTS5.

## Offline manual

The 0.7.0 image includes the [illustrated manual](viewer/manual/index.html).
Choose **Manual** in the layer directory or viewer, or visit [the local manual](http://127.0.0.1:8080/manual/).
It covers chart review, the Overture basemap, deployment and JavaScript clients for WMS, WMTS and OGC API Features.
Choose **Save offline** for a single HTML file with embedded illustrations, or **Print / PDF** for paper.
Without a running server, open `viewer/manual/index.html` or copy the entire
`/usr/share/doc/enc-server/manual/` directory out of the image and open `index.html`.

## Run locally

Use Podman on Linux amd64. Extract your S-57 charts into `./charts`, keeping each `.000` base cell with its numbered updates. The container needs read access as UID 65532. S-63 support is limited to [IHO test data](docs/deployment.md#optional-iho-test-51).

```sh
podman volume create --ignore --uid 65532 --gid 65532 rustmap-cache
podman run --rm --read-only -p 127.0.0.1:8080:8080 \
  -v "$PWD/charts:/charts:ro" -v rustmap-cache:/cache \
  ghcr.io/ashapira/rustmapserver:0.7.0.standard-alpine
```

Open [the layer directory](http://127.0.0.1:8080/) and select **Open viewer** for **Local charts**. Click the map to inspect an object. Use **Chart settings** to show soundings, change depth units or adjust the display. Press Ctrl+C in the terminal to stop the server.

**Before sharing the service**, review [data access](docs/deployment.md#feature-access). Object search and S-57 vector downloads are enabled by default. Set `features: false` under `server` in YAML to disable both.

## Documentation

- [Offline world basemap, borders, city and country names, and chart extents](docs/basemap.md)
- [Viewer guide](docs/presentation.md) · [GIS connections and queries](docs/services.md) · [Display profiles and API](docs/presentation-api.md)
- [Deployment and offline use](docs/deployment.md) · [Compose](deploy/compose/README.md) · [Helm](deploy/helm/rustmapserver/README.md) · [Operations](docs/operations.md)
- [Build from source](docs/source.md) · [Command line](docs/command-line.md) · [Verification](docs/offline-checks.md) · [Presentation design](docs/presentation-design.md)

[GPL-3.0-or-later](LICENSE) · [Notices and credits](NOTICE.md)
