# RustMapServer for Rancher

The chart installs one Deployment, a configuration ConfigMap, a ClusterIP Service on port 8080 and optionally an Ingress. It uses existing storage, an internal registry and the cluster's existing ingress controller. There are no chart dependencies or setup images.

## Site prerequisites

* Choose the target cluster and namespace. Supply the registry CA to the cluster nodes. Create the registry pull secret there if required. The sample uses `artifactory-pull`.
* Provide a populated chart PVC (`enc-data`, mounted read-only at `/charts`) and a distinct writable PVC (`rustmap-cache`, mounted at `/cache`). For the default 2 GiB limit, provision e.g. 4 GiB with file locking and single-writer access. UID/GID 65532 must be able to traverse and read the charts and create `/cache/s57` with mode 0700. Arrange ownership during provisioning. The pod does not chown shared files.
* Provide DNS, an ingress class and a TLS secret for the host. Configure the site ingress to pass the root path to the service, without map caching or disk response buffering. Use nodes with swap and core dumps disabled for the sample.
* Edit a copy of `values-rancher.yaml`. Set the internal repository and tag or `image.digest`, pull secrets, PVCs, ingress class, hostname and TLS secret. Set `config.server.public_url` to the matching external HTTPS URL. Use the browser-facing host, without a trailing service path.
* Match `config.sources` to your delivery on the chart PVC. The example sets `local: null` to remove the default recursive scan when Helm merges values. Keep this override when using explicit sources. Remove unused entries. The chart defaults to an S-57 directory only.

## Install or upgrade

Use the target cluster's Rancher kubeconfig. From this directory the following commands validate and apply the release to an existing namespace. You can replace `.` with the packaged `rustmapserver-0.1.0.tgz` path.

```sh
helm lint . -f values-rancher.yaml
helm template charts . -n maps -f values-rancher.yaml
helm upgrade --install charts . -n maps -f values-rancher.yaml --wait --timeout 12m
kubectl -n maps rollout status deployment/charts
kubectl -n maps logs deployment/charts
```

Alternatively, make the packaged chart available through the site's internal Helm repository. In Rancher select the target cluster, add that repository under Apps, choose RustMapServer in Charts, select the namespace and release name, and apply the edited values. Check the rendered image, claims, TLS host and ConfigMap before installing.

Open `https://charts.intra.example/` using your configured hostname and verify health, layer counts, warnings, capabilities and viewer rendering. The startup probe allows about ten minutes by default. Increase `startup.failureThreshold` and the Helm timeout together for slower catalogs.

Keep one replica. Recreate stops the old pod before the new writer starts. A changed ConfigMap checksum triggers replacement on Helm upgrade. For data-only changes restart the workload in Rancher or run `kubectl -n maps rollout restart deployment/charts`. Keep the previous delivery until verified, so a Helm rollback can still find it. Uninstalling the chart leaves existing PVCs and Secrets in place.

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
