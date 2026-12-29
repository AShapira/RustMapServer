# Command-line server

Use `--charts` to serve an S-57 directory or ZIP as a single layer named `enc`. This mode supports WMS, optional WMTS and pixel inspection. For the built-in viewer, named layers and object search, use the [default container setup](../README.md#run-locally) or [YAML configuration](deployment.md).

## Run on Linux

Install the [build dependencies](source.md#build-the-server) and run these commands from the repository root.

```sh
cargo build --release --locked
./run-readonly --charts /charts/ENC_ROOT --wmts --listen 127.0.0.1:8080
```

The Linux launcher uses a systemd user scope with `MemorySwapMax=0`, checks the effective scope setting, disables core dumps, and uses util-linux `setpriv` with Landlock to deny filesystem writes before starting the server. The binary also disables Linux process dumps. Set `ENC_SERVER_BIN` when installing it elsewhere. For containers or hosts with a different service manager, run the release binary with equivalent controls, read-only originals, no swap, no crash dumps and no writable chart or cache volumes. Where GDAL uses a separate dictionary directory, set `GDAL_DATA` or `S57_CSV` to its read-only path. At an HTTPS reverse proxy, turn off response caching and buffering to temporary files and pass the Authorization header.

Check [readiness](http://127.0.0.1:8080/healthz), then connect a [GIS client](services.md). Use `enc` as the layer ID in the map examples. Set `--public-url https://maps.example.org/charts/` when a proxy publishes the service under another origin or prefix. See [disk caching](cache.md#run-locally) for the optional `run-cached` launcher.

## Run with Podman Desktop

Start the Podman machine on Windows or macOS. On Linux, use the local Podman engine. Run these commands from the repository root in PowerShell, Bash or Zsh. The build requires internet access. [Podman machine setup](https://podman-desktop.io/docs/podman/creating-a-podman-machine)

```sh
podman info
podman build -f Containerfile -t localhost/rustmapserver:0.7.0.standard-alpine .
```

If the Windows WSL machine pulls the base image but the build reports `Could not resolve host: cdn.alpinelinux.org`, retry with the machine’s network for the build steps. Use the regular run command below to serve the charts. [Podman build networking](https://docs.podman.io/en/latest/markdown/podman-build.1.html#network-mode)

```sh
podman build --network=host -f Containerfile -t localhost/rustmapserver:0.7.0.standard-alpine .
```

Create a `data/podman-charts` directory in the checkout and extract one or more S-57 exchanges into it. For the map example below, download the NOAA Long Beach to Atlantic Beach cell and extract its ZIP into that directory. The server scans subdirectories, so an `ENC_ROOT` folder inside the mount is fine. Keep each `.000` base cell and its numbered updates together. [Download the sample cell from NOAA](https://charts.noaa.gov/ENCs/US5NY1BH.zip) · [NOAA S-57 chart catalogue](https://charts.noaa.gov/ENCs/ENCs.shtml)

Set the chart directory in **Windows PowerShell** for a checkout on a local drive. The default WSL Podman machine accepts Windows drive paths. [Podman on Windows](https://github.com/podman-container-tools/podman/blob/main/docs/tutorials/podman-for-windows.md#volume-mounting)

```powershell
$chartDir = (Resolve-Path '.\data\podman-charts').Path
```

On **macOS or Linux**, use Bash or Zsh. On macOS, keep the chart directory under your home folder or another path shared with the Podman machine.

```sh
chartDir="$(cd data/podman-charts && pwd)"
```

Start the server with this command in either shell. The image runs as UID 65532, so its user needs read access to the chart files and traversal access to the mounted directories. The command mounts the originals and container root filesystem read-only, disables container swap with equal memory limits, and publishes port 8080 on this workstation. On SELinux-enforcing Linux, use `:ro,Z` for a dedicated chart directory that Podman can relabel. [Podman volume and resource options](https://docs.podman.io/en/latest/markdown/podman-run.1.html)

```sh
podman run -d --name enc-server --read-only --read-only-tmpfs=false --cap-drop=all --security-opt=no-new-privileges --ulimit core=0:0 --memory=2g --memory-swap=2g -p 127.0.0.1:8080:8080 -v "${chartDir}:/charts:ro" localhost/rustmapserver:0.7.0.standard-alpine --listen 0.0.0.0:8080 --public-url http://127.0.0.1:8080 --charts /charts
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

## Updates and resource use

Supply each complete base/update chain together. At startup the server verifies the chain, builds a geographic coverage index, and fingerprints the source data. It loads selected cells on demand and draws them coarse to fine using their coverage and exclusion polygons. Read-only ZIP members are decompressed directly into memory. The byte-bounded decoded-cell cache defaults to 256 MiB. Catalogue metadata, native GDAL scratch space, raster surfaces and concurrent renders require additional RAM. A single cell larger than the cache budget returns a diagnostic and a service error. `--workers` limits simultaneous render jobs.

For command-line mode on Unix, replace the originals as a complete delivery and send `SIGHUP` to the server process. Immutable versioned source directories or ZIPs keep previous generations readable while new originals are being verified. The server publishes validated replacements together. Bad updates retain the previous ordinary chart catalogue. A malformed access policy suspends access. Protected imagery is suspended while a replacement is being validated and following a failed reload. A corrected delivery and a new `SIGHUP` restore service. A restart verifies the originals and reuses eligible metadata when disk caching is enabled.

## IHO test exchanges and access

S-63 support is limited to IHO software tests. The test importer cannot load purchased S-63 charts. For the optional sample in YAML mode, see [IHO test 5.1](deployment.md#optional-iho-test-51).

Download the original Appendix 1 v1.5 ZIP from the IHO. The archive opens test 5.1, including an encrypted base and update. An already extracted official test directory can select test 5.1, 5.3 or 7.2, including the alternate edition/key and multiple signing suppliers. Point `--s63-test` at its `Encrypted` directory with the original suite hierarchy, or at a self-contained test delivery with `ENC_ROOT`, `INFO`, `IHO.PUB` and `PERMIT.TXT`. Archive input requires no extraction. [IHO test ZIP](https://iho.int/uploads/user/pubs/standards/s-63/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip)

```sh
./run-readonly --charts /charts/public.zip \
  --s63-test /charts/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip \
  --access /config/chart-users.json --wmts
```

The access file holds one SHA-256 hash per individual bearer token. The example grants one user WMS imagery for one of the two cells in test 5.1. Supply a 64-digit hexadecimal digest in place of the placeholder and provision the corresponding high-entropy token to that user. An access file also protects the ordinary chart layer. `--s63-test` requires an access file.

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

Clients send `Authorization: Bearer <token>` on every map, tile, feature information and capabilities request. Each user sees the protected coverage granted to them. The server counts a credential as one active seat during rendering and for 120 seconds after its last protected request. Separate installations would need coordinated seat accounting and their own supplier-approved identity arrangements. Protected tiles require `s63_tiles: true`. To allow `GetFeatureInfo`, set `s63_feature_info: true` as well. Both grants are required for protected WMTS queries. All responses include `Cache-Control: private, no-store`.

The test importer checks the supplier’s catalogue, the signed transfer contents and the cell permit before it lets GDAL build a private chart model. It disposes of decrypted exchange buffers after conversion, including on error. Permit expiry and the latest supplied product listing determine visible SSE 25 and SSE 27 warnings. A map that cannot fit the required warning returns an OGC exception. The current test profile handles full product listings and the supplied subscription permits. [S-63 edition 1.2(.2), sections 10–11](https://iho.int/uploads/user/pubs/standards/s-63/S-63_Ed1.2.2_FINAL.pdf#page=65) · [IHO OEM agreement](https://iho.int/uploads/user/Services%20and%20Standards/ENC_ECDIS/data_protection/S-63_S-100_OEM_Agreement_v3.0.docx)

## Local browser viewers

### NOAA viewer

Start the server on `127.0.0.1:8790` with `--charts` and `--wmts` enabled. Run `python3 viewer/noaa.py` and open [the interactive viewer](http://127.0.0.1:8789/). The viewer uses the public `enc` layer. Set `GDAL_DATA` or pass `--gdal-data PATH` to decode S-57 codes. The optional `--cache-dir PATH` and `--catalogue-report FILE` show current cache size and NOAA snapshot details. Use the same cache path as the server. Only the Rust server writes to it.

Click a feature or press Enter with the map focused to inspect its center. Use the previous and next buttons for overlapping objects. Switch between WMS and WMTS to repeat the same pick. Press Escape to close the panel.

### Local IHO test viewer

For the local IHO Appendix 1 test 5.1 exchange, run the server under `run-readonly` on `127.0.0.1:8788` with `--wmts`, the test archive, the comparison S-57 cell and an access file. Grant only the desired test cells to the local viewer credential. Set `s63_feature_info` to true for object queries. Set `s63_tiles` to true as well for WMTS. Both permissions default to false.

Run `python3 -B viewer/noaa.py --iho-token-file /private/viewer-token --gdal-data /path/to/gdal-data` under the same no-swap, no-dump and read-only controls. This is a local, single-user test proxy. It reads a bearer token server-side and attaches it to requests to 127.0.0.1:8788. Anyone able to access the local proxy can use the viewer's grants. Keep the token private and do not forward or publish the viewer port.

Open [the S-63 test viewer](http://127.0.0.1:8787/iho) for Norwegian cell NO5F1615 or [the offshore depth area](http://127.0.0.1:8787/iho?area=NO4D0512). [The comparison page](http://127.0.0.1:8787/) supports WMS clicks on either chart. The charts and returned information are test data only. The [WMTS test viewer](http://127.0.0.1:8787/iho?mode=wmts) shows each distinct warning once at the bottom of the map, including SSE 25 for each expired test permit.

For protected WMTS GetTile requests, the viewer sends the optional request header `X-ENC-Warnings: viewport`. The server returns the complete 256×256 PNG with the warnings in a JSON array in the `X-ENC-Warnings` response header. An empty array means no protected cell contributed. The viewer requires that header and displays the combined warnings when the new map is ready. Clients that omit the request header still receive warnings drawn on each protected tile. WMS and GetFeatureInfo responses are unchanged.
