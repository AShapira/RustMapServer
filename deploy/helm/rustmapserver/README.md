# RustMapServer for Rancher

**Chart display** — Standard Display starts with two water shades, a 30 m safety contour and spot soundings off. Configure [presentation profiles](../../../docs/presentation-api.md#configure-the-server) under `config.presentation`.

Each [configured S-57 source](../../../docs/deployment.md#configure-the-charts) has its own layer ID. Object search and vector downloads are enabled by default. Set `features: false` under `config.server` to disable both.

The chart installs one Deployment, a configuration ConfigMap, a ClusterIP Service on port 8080 and optionally an Ingress. It uses existing storage, an internal registry and the cluster's existing ingress controller. There are no chart dependencies or setup images.

## Publish the world basemap

Mount the prepared package on the read-only charts PVC. This example publishes **World basemap** alone. Keep your S-57 sources to publish both charts and the basemap. The standalone block shows the defaults. Set its `enabled` value to false only when you want a chart background without a separate map entry.

```yaml
config:
  sources:
    local: null
  overview:
    coastline: basemaps/world.gpkg
    standalone:
      enabled: true
      id: basemap
      title: World basemap
```

## Choose a profile

The default and `values-rancher.yaml` retain one replica with an existing disk cache PVC. The production overlay adds independent per-pod caches, CPU autoscaling, a disruption budget, topology spreading, ingress restrictions and a private metrics Service. Prepare the site configuration before installing. The production overlay expects a multi-node readable chart claim and site monitoring. Follow the [production operations guide](../../../docs/operations.md) for installation, network selectors, dashboard, alerting, sizing, controlled data updates and rollback.

```sh
helm template charts . -n maps -f values-production.yaml -f values-rancher.yaml
```

Production defaults to the large-catalogue profile. Each pod requests 3 GiB of memory, has a 4 GiB limit and uses a 2 GiB decoded cache. Remove smaller overrides from older site files. The previous `values-large-catalog.yaml` overlay remains compatible. Each production replica [warms its cache before readiness](../../../docs/operations.md#automatic-cache-warming). Set `config.warmup.areas` to match your busiest map views or leave it empty for automatic selection. The single-replica examples retain a 256 MiB decoded cache with warming disabled.

When packaging this chart for air-gapped use, supply the operations guide and [Grafana dashboard](../../monitoring/grafana.json) alongside it. The chart deploys no monitoring stack.

## Single-replica prerequisites

* Choose the target cluster and namespace. Supply the registry CA to the cluster nodes. Create the registry pull secret there if required. The sample uses `artifactory-pull`.
* Provide a populated chart PVC (`enc-data`, mounted read-only at `/charts`) and a distinct writable PVC (`rustmap-cache`, mounted at `/cache`). For the default 2 GiB limit, provision e.g. 4 GiB with file locking and single-writer access. UID/GID 65532 must be able to traverse and read the charts and create `/cache/s57` with mode 0700. Arrange ownership during provisioning. The pod does not chown shared files.
* Provide DNS, an ingress class and a TLS secret for the host. Configure the site ingress to pass the root path to the service, without map caching or disk response buffering. Use nodes with swap and core dumps disabled for the sample.
* Edit a copy of `values-rancher.yaml`. Set the internal repository and tag or `image.digest`, pull secrets, PVCs, ingress class, hostname and TLS secret. Set `config.server.public_url` to the matching external HTTPS URL. Use the browser-facing host, without a trailing service path.
* Match `config.sources` to your delivery on the chart PVC. The example sets `local: null` to remove the default recursive scan when Helm merges values. Keep this override when using explicit sources. Remove unused entries. The chart defaults to an S-57 directory only.

## Install or upgrade a single replica

Use the target cluster's Rancher kubeconfig. From this directory the following commands validate and apply the release to an existing namespace. You can replace `.` with the packaged `rustmapserver-0.7.0.tgz` path.

```sh
helm lint . -f values-rancher.yaml
helm template charts . -n maps -f values-rancher.yaml
helm upgrade --install charts . -n maps -f values-rancher.yaml --wait --timeout 12m
kubectl -n maps rollout status deployment/charts
kubectl -n maps logs deployment/charts
```

Alternatively, make the packaged chart available through the site's internal Helm repository. In Rancher select the target cluster, add that repository under Apps, choose RustMapServer in Charts, select the namespace and release name, and apply the edited values. Check the rendered image, claims, TLS host and ConfigMap before installing.

Open `https://charts.intra.example/` using your configured hostname and verify health, layer counts, warnings, capabilities and viewer rendering. The startup probe allows about ten minutes by default. Increase `startup.failureThreshold` and the Helm timeout together for slower catalogs.

Keep one replica when using the persistent cache PVC. Recreate stops the old pod before the new writer starts. A changed ConfigMap checksum triggers replacement on Helm upgrade. For data-only changes restart the workload in Rancher or run `kubectl -n maps rollout restart deployment/charts`. Keep the previous delivery until verified, so a Helm rollback can still find it. Uninstalling the chart leaves existing PVCs and Secrets in place.

## Optional IHO test 5.1

Both values files disable this sample by default. For application testing only, follow the [test-use notice](../../image/IHO-TEST-NOTICE.txt) and [preparation instructions](../../../docs/deployment.md#optional-iho-test-51). Provision a separate PVC in the same namespace with `5.1.zip` at its root, readable by UID 65532. Merge these keys into the site values, preserving the other `config` entries.

```yaml
s63Sample:
  existingClaim: iho-test-data
config:
  s63_sample:
    enabled: true
```

The Deployment mounts this PVC read-only at `/opt/rustmapserver/samples/s63`. Check `/viewer?layer=enc_s63_test` and the permit warning. Disable the flag and upgrade the release to detach the claim after testing. Handle the data according to the test-use notice.
