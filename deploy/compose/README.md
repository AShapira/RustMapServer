# Podman Desktop with NGINX

**Chart display in 0.5.0** — Standard Display starts with two water shades, a 30 m safety contour and spot soundings off. Configure [presentation profiles](../../docs/presentation-api.md#configure-the-server) under `presentation`.

**Upgrading to 0.4.0** — Use [named S-57 layers](../../docs/deployment.md#configure-the-charts) in place of the combined `enc` layer. Search and OGC API Features allow clients to download vector data by default. Set `server.features: false` to disable them.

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

## Logs and resource use on Podman Desktop

Open **Containers → the charts container → Logs**. For proxy startup and TLS issues, open the **nginx** container separately. NGINX access logging is disabled. In PowerShell from the Compose directory, use the following commands.

```powershell
podman compose logs --tail 100 charts
podman compose logs -f charts
podman compose logs nginx
podman stats --no-stream
podman info --format '{{ .Host.LogDriver }}'
```

The application writes JSON to container stderr. Podman manages the logs inside the Linux machine. There is no Windows log directory or log file in `rustmap-cache`. Compose may add prefixes and coloring. To export the original records before replacing a container, use its name or ID from Podman Desktop.

```powershell
$container = podman compose ps -q charts
podman logs $container 2>&1 | Set-Content -Encoding utf8 rustmapserver.log
```

Retention and rotation depend on the Podman logging driver. Container replacement can remove local history. Forward or export logs if they must survive replacement. The external volume retains disposable S-57 cache entries across replacements.

Set `RUSTMAP_LOG_LEVEL=info` and `RUSTMAP_LOG_SUCCESS_PERCENT=10` in `.env` for the defaults. Use `100` for temporary request diagnostics or `0` to suppress successful request logs. Error events remain enabled. Recreate the services after changing the environment. Correlate request logs with the `X-Request-Id` response header.

Compose continues to run one server with a 2 GiB memory limit and a 256 MiB decoded cache. [Automatic cache warming](../../docs/operations.md#automatic-cache-warming) is off by default. To opt in, add top-level `warmup: {enabled: true}` to `config/config.yaml` and restart. Keep the area list small enough to fit the memory budget. Monitor the charts container logs for `Cache warm-up complete`. The proxy returns 503 for map requests while the server warms.

YAML requests can wait up to 250 ms in a queue of eight jobs when both render workers are busy. `/readyz` and `/livez` are available through NGINX. A restart briefly interrupts service. The Compose file requests a 60-second stop grace period. Check the installed Compose provider's behavior and use `podman stop --time 60` with the container ID when a specific stop timeout is needed.

No monitoring stack is required. To enable optional local scraping, set `server.metrics_listen` to `"0.0.0.0:9090"` in `config/config.yaml` and add this mapping under the `charts` service in a local Compose override.

```yaml
services:
  charts:
    ports:
      - "127.0.0.1:19090:9090"
```

Recreate with `podman compose -f compose.yaml -f compose.metrics.yaml up -d --force-recreate` if the override is named `compose.metrics.yaml`. Check `http://127.0.0.1:19090/metrics`. Keep metrics on loopback. The default Compose setup publishes only NGINX and leaves the metrics listener disabled. The [operations guide](../../docs/operations.md) describes the log fields, application metrics and capacity test. Kubernetes resource panels require cluster data.
