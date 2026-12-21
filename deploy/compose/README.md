# Podman Desktop with NGINX

Run these commands from the directory containing `compose.yaml` in PowerShell. Use a running Linux Podman machine with Compose installed. The deployment uses internal images only. Have the machine trust your internal registry CA and log in to Artifactory if required.

```powershell
podman info
podman compose version
Copy-Item .env.example .env
New-Item -ItemType Directory -Path charts
podman volume create --uid 65532 --gid 65532 rustmap-cache
```

Create the directories, environment file and private volume once on a fresh installation. Keep using the same volume on subsequent starts. If your Windows remote client cannot set volume ownership, run the volume creation command inside the same Podman machine under the same user via `podman machine ssh`. Only the cache needs write access.

1. Set `RUSTMAP_IMAGE` and `NGINX_IMAGE` in `.env` to fully qualified internal registry references. Use an NGINX image compatible with the standard NGINX layout and TLS. For another host port set `HTTPS_PORT` in `.env` and update the public URL.
2. Place the site's TLS chain at `tls/fullchain.pem` and private key at `tls/privkey.pem`. Match `server_name` in `nginx/default.conf` and `server.public_url` in `config/config.yaml` to the certificate and DNS. Only NGINX publishes a port. Its upstream is `charts:8080`.
3. Populate `charts` using the tree below, or edit `config/config.yaml` to match your files. Delete unused source entries. For an existing Windows chart folder replace `./charts:/charts:ro` with e.g. `"D:/ENC:/charts:ro"` on a drive shared with the Podman machine. On SELinux hosts use suitable labels for dedicated bind directories. Avoid relabeling shared data.
4. Use the [configuration and acceptance guide](../../docs/deployment.md) for cache sizing, version selection and test data restrictions.

```text
charts/
  delivery-02/
    noaa/ENC_ROOT/CATALOG.031
    noaa/ENC_ROOT/...             all referenced cells and updates
    mediterranean/...             extracted S-57 cells
    harbor/US5NY1BH.000           with any matching numbered updates
```

```powershell
podman compose config
podman compose up -d
podman compose logs charts
Invoke-RestMethod https://charts.intra.example:8443/healthz
```

Open [the directory](https://charts.intra.example:8443/) using the configured hostname. A temporary upstream error is possible while the catalog is indexing. For a chart delivery or YAML change, restart the application, then refresh NGINX's upstream address. Changes to volume mappings, ports or image references require recreating the services with `podman compose up -d --force-recreate`.

```powershell
podman compose restart charts
podman compose restart nginx
```

Use `podman compose down` to stop this stack. The external cache volume persists. Keep keys, environment files and ENC data out of source control.

## Optional IHO test 5.1

For authorized application testing, [prepare the sample](../../docs/deployment.md#optional-iho-test-51) outside the build. Put only `5.1.zip` in the ignored directory `s63` next to `compose.yaml`. Grant UID 65532 read access and set `s63_sample.enabled: true` in `config/config.yaml`. Apply the override whenever recreating this test stack.

```powershell
podman compose -f compose.yaml -f compose.s63.yaml config
podman compose -f compose.yaml -f compose.s63.yaml up -d --force-recreate
```

Open `/viewer?layer=enc_s63_test`. This exact sample is accessible to everyone who can reach the server. To remove it, set the flag to false, recreate with only `compose.yaml` and follow the test-use notice.
