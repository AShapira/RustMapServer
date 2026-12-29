# Operating RustMapServer

Use the 0.7.0 Helm chart with the matching image `ghcr.io/ashapira/rustmapserver:0.7.0.standard-alpine`. Mirror the tested image and packaged chart to the site, pin the image digest and retain the last working values and data. The [single-server Podman instructions](../deploy/compose/README.md) and [single-replica Helm instructions](../deploy/helm/rustmapserver/README.md) still apply. Use the procedure below for multiple replicas.

## Before installation

- Confirm the chart PVC supports concurrent reads from all target nodes, for example ROX or RWX. The pod always mounts it read-only. Check UID 65532 traversal, I/O bandwidth and available space. Every new pod scans the delivery at startup. Use explicit versioned paths. A recursive scan of the entire PVC would include staged deliveries.
- Provide an ingress with TLS, authentication or equivalent site access controls. Only approved users should reach the application. Use the browser-facing HTTPS origin as `config.server.public_url`. Object search and bulk vector access are enabled by default. Set `config.server.features: false` if users may not download S-57 data. Keep the optional IHO sample out of production.
- Disable proxy caching, disk buffering, automatic retry storms and query-string logging. Preserve `X-ENC-Revision`, `X-Request-Id`, `X-ENC-Presentation`, `X-ENC-Warnings` and `Retry-After`. Start with an 8 KiB request-line limit, 30 s upstream timeout and a short connect timeout. Size rate limits per authenticated client using measured traffic. Allow four concurrent tile requests per viewer and avoid grouping clients behind one shared proxy IP. Test failure and recovery with the actual ingress. Where supported, allow at most one upstream failover for idempotent GETs on connection failure, timeout or 502. Exclude render overload responses from immediate proxy retries.
- Verify Metrics Server with `kubectl top pods -n maps`. Confirm Prometheus Operator, kube-state-metrics and kubelet container metrics are available. Provide a CNI enforcing NetworkPolicy and adjust both peer selectors for the site. Verify the labels of the ingress controller and the actual Prometheus pods. Network policies are additive. Test access from allowed and unrelated pods.
- Budget capacity for 3 to 12 replicas. Each requests two CPUs, 3 GiB RAM and 3 GiB ephemeral storage. Limits are 4 GiB RAM and 4 GiB ephemeral storage with no CPU limit. At the maximum the scheduler needs 24 CPUs, 36 GiB RAM and 36 GiB ephemeral storage before other workloads. Leave headroom for actual memory usage, logs and node pressure. Arrange capacity across nodes. Hostname spreading is best effort.
- Each pod has a disk-backed 3 GiB `emptyDir` with a 2 GiB S-57 budget and a 256 MiB free-space reserve. Leave space for metadata and logs. A replacement pod starts cold. The separate 2 GiB decoded-cell budget is shared across ordinary layers in one process. It excludes catalogue, GDAL, rendering and HTTP buffers.

### Automatic cache warming

The [production profile](../deploy/helm/rustmapserver/values-production.yaml) includes the large-catalogue settings and enables warming on every startup, including autoscaling and restarts. Three pods request 9 GiB of RAM. Twelve can consume up to 48 GiB. Remove any old `config.cache.memory_mib: 256` override from existing site files to inherit the production size. The former `values-large-catalog.yaml` overlay is redundant. Check the [local measurements](offline-checks.md) and size the deployment for your working set.

With an empty `config.warmup.areas` list, the server samples up to twelve covered centres at zooms 14 and 15. It takes turns across named S-57 sources in ID order, sampling covered cells from evenly spaced groups in each source. This is a starting point for an unknown workload. For predictable traffic, specify the actual busy areas in the site file. This list replaces the sample. Use the [ten-area NOAA example](../deploy/helm/rustmapserver/values-noaa-warmup.yaml) only with matching coverage.

```yaml
config:
  warmup:
    enabled: true
    areas:
      - {longitude: -74.00, latitude: 40.67, zoom: 14, layer: noaa}
      - {longitude: -122.435, latitude: 37.81, zoom: 14, layer: noaa}
```

Supply up to 16 centres in degrees, with longitude from −180 to 180, latitude from −85 to 85 and an integer zoom from 2 to 21. Set `layer` to a configured S-57 source ID. You may omit it only with exactly one S-57 source. Tile keys are layer-specific. The IHO sample never participates. With only the sample configured, automatic warming is skipped.

Each replica uses the configured default presentation profile and day palette for warm-up. It renders WMS views at the selected zoom and one level closer. The views cover up to 1152 × 768 pixels to allow some panning. This fills the decoded-cell cache used by WMS and WMTS. With WMTS and an active disk store it also requests the matching PNG tiles, one group of up to four at a time. These internal operations use the normal render pool and cache budgets. They contribute to cache and worker metrics and are excluded from client HTTP counts. Disk writes remain best effort. Check the disk fallback, skip and eviction counters. Other locations, zooms and styles load on demand. For recurring display combinations, [publish named profiles](presentation-api.md#configure-the-server) to enable disk tile reuse. A date change selects new tile keys for profiles following the UTC day.

During warming, `/livez` and the private metrics listener work. `/readyz`, `/healthz` and client requests return 503 with `Retry-After`. An empty automatic selection, a target outside the layer's chart bounds or a render failure stops startup before readiness. Check the area index in the logs, adjust the list or set `config.warmup.enabled=false` to skip warming. Watch for `Cache warm-up complete` and `Catalogue ready`. The gauges `rustmap_warmup_areas`, `rustmap_warmup_tiles` and `rustmap_warmup_seconds` describe the completed run. `rustmap_startup_seconds` includes loading and warming. Budget for both when setting probe timeouts and the minimum replica count.

## Install and observe

From the chart directory, prepare `site.yaml` from `values-rancher.yaml` and edit the registry, claims, TLS, versioned sources, `config.server.delivery` and network peers. Apply the site file after the production overlay. Leave `cache.type` as `emptyDir`. Its old `existingClaim` value is ignored. Check the rendered ConfigMap, ports and policies.

```sh
helm lint . -f values-production.yaml -f site.yaml
helm template charts . -n maps -f values-production.yaml -f site.yaml
helm upgrade --install charts . -n maps -f values-production.yaml -f site.yaml \
  --wait --timeout 15m
kubectl -n maps rollout status deployment/charts
kubectl -n maps get pods,hpa,pdb -o wide
kubectl -n maps logs -l app.kubernetes.io/instance=charts --prefix --tail=50
```

If migrating from the single PVC deployment, keep its existing claim for rollback. Perform a maintenance shutdown using the original delivery before introducing multiple replicas and the new cache type. Confirm the chart PVC supports multi-node reads and use the matching chart and application image together. Never manually scale a deployment using the single writable cache claim.

The CPU HPA targets 65% of requested CPU and stabilizes scale-down for five minutes. When enabled, the controller owns replica count. For fixed sizing set `autoscaling.enabled=false` and `replicaCount` explicitly. The disruption budget tolerates one voluntary eviction. A `Recreate` rollout of pod template changes, including image changes, has planned downtime. Reserve a maintenance window. The startup probe allows ten minutes. Increase `startup.failureThreshold` and Helm timeout together for large datasets.

Use `/readyz` for routing, `/livez` for process health and `/healthz` for existing clients. The HTTP listener starts after catalogue loading. SIGTERM marks the process unready, returns 503 to new application requests, allows two seconds for endpoint changes and drains existing requests. Kubernetes gives the container 60 seconds in total. Ordinary saturation does not make a pod unhealthy.

### Logs

Applications write one JSON record per event to standard error in Helm and Compose. Match `request_id` to the response's `X-Request-Id`. A successful request includes `operation`, `status` and `duration_ms` through response creation. Successful probes and expected readiness failures during warm-up and shutdown are suppressed in logs. The server records HTTP errors independently of success sampling. Check the ingress logs for failures that never reach the application. The cluster log agent supplies pod and namespace labels, retention and rotation. Keep application logs internal. Startup diagnostics can identify named sources and paths.

| Helm value | Environment variable | Purpose |
|---|---|---|
| `logging.format` | `RUSTMAP_LOG_FORMAT` | `json` or `text`. Direct binary runs default to text. |
| `logging.level` | `RUSTMAP_LOG_LEVEL` | `error`, `warn`, `info` (default), `debug` or `trace` |
| `logging.successPercent` | `RUSTMAP_LOG_SUCCESS_PERCENT` | Integer 0 through 100. Helm and Compose use 10. Direct runs default to 0. |

### Metrics and alerts

The production profile sets `config.server.metrics_listen` to `0.0.0.0:9090`. Only the metrics Service routes to that listener. The application Service and ingress use port 8080. Metrics are unauthenticated within the permitted monitoring network. Do not expose them publicly.

```sh
kubectl -n maps port-forward service/charts-metrics 19090:9090
# From another terminal
curl -fsS http://127.0.0.1:19090/metrics
```

Set `monitoring.labels` to match your operator's ServiceMonitor and PrometheusRule selectors. Ensure Prometheus watches the application namespace. Verify one target per ready pod with `namespace`, `pod` and `rustmap_release` labels. Without the operator, disable `monitoring.serviceMonitor` and `monitoring.rules`. Configure Prometheus to discover individual endpoints of the metrics Service every 30 seconds and copy its `rustmap_release` label. Scraping the load-balanced address would alternate between processes. Import the rendered rule groups into the site's rule manager.

Import [grafana.json](../deploy/monitoring/grafana.json) in Grafana, select the Prometheus data source, namespace and release. Inspect per-pod startup, revision, latency, throughput, worker saturation, queue wait, RAM and disk cache activity, pod resources and HPA. HTTP timing covers one request. Use the load client to measure a complete view. Container filesystem metrics vary by runtime. Monitor node disk pressure and kubelet volume accounting separately. Disk cache usage only covers the cache.

Route alerts through the site's Alertmanager. Thresholds are under `monitoring.alerts`. During planned maintenance the chart removes the release's rules and HPA. Silence any additional site-level alerts for that window.

| Symptom | Action |
|---|---|
| No replicas or missing scrape | Check startup logs, PVC access, probe budget, selector labels and network policy. Confirm the expected delivery. |
| 5xx or full render queue | Separate render rejections from data errors. Check CPU, autoscaler targets, pending pods and cache misses. Respect `Retry-After`. |
| High RAM misses and evictions | Increase `config.cache.memory_mib` with the request and limit. Re-test the same geographic mix. More replicas can duplicate a cold working set. |
| HPA at maximum | Check per-pod CPU versus requested CPU, memory and node capacity. Raise the ceiling only after testing. Increase minimum replicas for startup bursts. |
| High memory, OOM or restart loop | Check concurrent large WMS renders and native memory overhead. Reduce workers or increase memory and repeat the workload. |
| Disk fallback, skips or write errors | Check `rustmap_cache_disk_active`, space, inode limits and private directory ownership. The disk budget normally fills and evicts. Clear disposable data only while its writer is stopped. |

## Change a delivery without overlapping versions

Stage an immutable directory alongside the current delivery. Prepare `next.yaml` as a complete copy of `site.yaml` with new source paths and a new short `config.server.delivery` identifier. Validate the delivery in an isolated installation first. Keep the previous files unchanged through rollback verification. Never overwrite live files.

Run each phase separately. Stop on any failed check. Use the **current** site file for the first step.

```sh
helm upgrade charts . -n maps -f values-production.yaml -f site.yaml \
  --set maintenance=stopped --wait --timeout 15m
kubectl -n maps get pods -l app.kubernetes.io/instance=charts
kubectl -n maps get endpointslices -l kubernetes.io/service-name=charts
```

Confirm zero pods, no serving endpoints and no release HPA. Wait for terminating pods to disappear. The normal Service deliberately selects no pods in both maintenance phases.

```sh
helm upgrade charts . -n maps -f values-production.yaml -f next.yaml \
  --set maintenance=verify --wait --timeout 15m
kubectl -n maps get pods -l app.kubernetes.io/instance=charts
kubectl -n maps port-forward deployment/charts 18080:8080
```

The `rustmap_catalogue_cells` gauge counts active S-57 cells once per source, including copies present in multiple sources. The RAM gauges report the shared cache once. Check every replica has the same `rustmap_delivery_info` revision, expected cell count and warnings. From a second terminal inspect `http://127.0.0.1:18080/readyz`, `/layers`, `/cells/{layer}`, both capabilities documents and known WMS and WMTS views. Check the revision header and compare known changed features.

Use a pod-specific port forward to investigate a discrepancy.

Check warm-up completion on every replica before reopening. Use a pod-specific port forward for a short test of the first client requests at the configured locations. A zero client warm-up includes cold misses in the results.

```sh
python3 tests/capacity.py http://127.0.0.1:18080 --layer noaa --sessions 16 --active 16 \
  --area -74.00 40.67 14 --area -122.435 37.81 14 --warmup 0 --seconds 60
```

Check first-attempt failures, RAM evictions and response times before reopening. During ordinary scale-out, plan enough baseline capacity to serve traffic while new pods load and warm.

The revision includes a digest of the loaded catalogues. The built-in viewer discards an unfinished mosaic if the revision changes. Refresh viewer and external GIS sessions after maintenance.

```sh
helm upgrade charts . -n maps -f values-production.yaml -f next.yaml \
  --set maintenance=normal --wait --timeout 15m
kubectl -n maps get hpa,pdb
```

Verify through the site ingress, retain the deployed values and record the revision. For rollback, repeat the stopped phase using the deployed values, wait for zero pods, then verify and reopen with the previous values and image. Keep the Service isolated if a check fails. A direct Helm rollback can reopen traffic before verification.

## Capacity acceptance

Run the [standard-library client](../tests/capacity.py) from a separate machine with a trusted site CA against staging. Set `--layer` to the source ID (default `local`). Select multiple populated areas representative of the site. Each `--area` is longitude, latitude and integer zoom. Without these arguments the client selects up to twelve cell centers at zoom 14. Use a fixed list when comparing runs.

```sh
python3 tests/capacity.py https://charts.intra.example --layer noaa \
  --area -74.00 40.67 14 --area -122.435 37.81 14 --area -73.69 40.61 15 \
  > capacity.json
```

The default initializes 300 stateless sessions by requesting the viewer and chart inventory. Fifty users navigate at staggered five-second intervals. Half request a 768 × 640 WMS map. Half request every tile of an equivalent WMTS mosaic, four at a time. The client pans, zooms, revisits locations, checks PNG dimensions and revision, and retries 503s with the viewer's backoff. Measurements include retries and time to receive the entire view. This measures HTTP delivery and excludes browser painting. Status 0 indicates a transport failure.

Keep the default five-minute warm-up and 30-minute measurement for acceptance. Each mode must complete at least 99% of scheduled views and have a successful-view p95 at most two seconds. The command exits nonzero on a missed target. Also inspect the first-attempt failures, retries and missed scheduling deadlines. Require stable resource usage and no OOMs or unexpected restarts. Record the image digest, dataset revision, resource limits, node count, replica history and Grafana time range.

Repeat with cold pods, a single popular location, distributed areas and a traffic spike using `--active 100 --seconds 300`. During a separate resilience run, remove one staging pod, monitor readiness and recovery, and verify scale-up and eventual scale-down. Test a failed delivery and rollback in a separate maintenance exercise. Short runs such as `--warmup 10 --seconds 60` are smoke tests only.
