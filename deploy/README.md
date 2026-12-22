# RustMapServer deployment examples

See the [production operations guide](../docs/operations.md) for the scalable Helm profile, monitoring, load testing and maintenance.

Start with the [configuration guide](../docs/deployment.md). Use either the [Podman Desktop stack](compose/README.md) or the [Rancher Helm chart](helm/rustmapserver/README.md) and [site values](helm/rustmapserver/values-rancher.yaml). Package the chart from the repository root with `helm package deploy/helm/rustmapserver`. The [test record](../docs/offline-checks.md) separates local results from the remaining site checks.

The examples use placeholder internal Artifactory image references. Supply your own chart data, TLS credentials and storage. IHO test 5.1 requires a separate, optional read-only mount. See its [usage notice](image/IHO-TEST-NOTICE.txt).
