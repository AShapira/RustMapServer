"""Check production and standalone chart behavior and the monitoring assets."""
import json
from pathlib import Path
import subprocess
import tempfile

import yaml

CHART = Path("deploy/helm/rustmapserver")
SITE = ["-f", CHART / "values-rancher.yaml"]
PROD = ["-f", CHART / "values-production.yaml", *SITE]


def render(args=(), *values, reject=None):
    cmd = ["helm", "template", "charts", CHART, "-n", "maps", *args]
    for value in values:
        cmd += ["--set", value]
    run = subprocess.run(cmd, text=True, capture_output=True)
    if reject:
        assert run.returncode and reject in run.stderr, run.stderr
        return
    assert not run.returncode, run.stderr
    subprocess.run(["kubeconform", "-strict", "-summary", "-kubernetes-version", "1.32.0",
                    "-schema-location", "default", "-schema-location",
                    "https://raw.githubusercontent.com/datreeio/CRDs-catalog/main/"
                    "{{.Group}}/{{.ResourceKind}}_{{.ResourceAPIVersion}}.json"],
                   input=run.stdout, text=True, check=True)
    docs = [doc for doc in yaml.safe_load_all(run.stdout) if doc]
    result = {doc["kind"] if doc["kind"] != "Service" else doc["metadata"]["name"]: doc["spec"]
              for doc in docs if "spec" in doc}
    result["config"] = yaml.safe_load(next(doc["data"]["config.yaml"] for doc in docs
                                           if doc["kind"] == "ConfigMap"))
    return result


def check():
    for args in ([], SITE, PROD):
        subprocess.run(["helm", "lint", CHART, *args], check=True)
    for args in ([], SITE):
        single = render(args)
        assert single["config"]["server"]["features"] is True
        assert single["config"]["presentation"] == {"profiles": {}}
        assert single["config"]["cache"]["memory_mib"] == 256
        assert not single["config"]["warmup"]["enabled"]
        dep = single["Deployment"]
        assert dep["replicas"] == 1 and dep["strategy"]["type"] == "Recreate"
        assert "persistentVolumeClaim" in dep["template"]["spec"]["volumes"][-1]
        assert "charts-metrics" not in single
    for path in ["deploy/image/config.yaml", "deploy/compose/config/config.yaml"]:
        assert yaml.safe_load(Path(path).read_text())["server"]["features"] is True
    harbor = render([], "config.presentation.profiles.harbor.depth_shades=4",
                    "config.presentation.profiles.harbor.water_coloring=per_cell")
    assert harbor["config"]["presentation"]["profiles"]["harbor"]["depth_shades"] == 4
    assert harbor["config"]["presentation"]["profiles"]["harbor"]["water_coloring"] == "per_cell"
    render([], "config.presentation.profiles.harbor.depth_shades=3", reject="depth_shades")
    render([], "config.presentation.profiles.harbor.water_coloring=bad", reject="water_coloring")
    world = render([], "config.sources.local=null", "config.overview.coastline=world.gpkg",
                   "config.overview.standalone.id=earth", "config.overview.standalone.title=Land and sea")
    assert not world["config"]["sources"]
    assert world["config"]["overview"]["standalone"] == {"id": "earth", "title": "Land and sea"}
    render([], "config.overview.coastline=world.gpkg", "config.overview.standalone.id=bad/id", reject="id")
    prod = render(PROD)
    assert prod["config"]["server"]["features"] is True
    assert render(PROD, "config.server.features=false")["config"]["server"]["features"] is False
    assert prod["config"]["cache"]["memory_mib"] == 2048
    assert prod["config"]["warmup"] == {"enabled": True, "areas": []}
    assert "replicas" not in prod["Deployment"]
    hpa = prod["HorizontalPodAutoscaler"]
    assert (hpa["minReplicas"], hpa["maxReplicas"]) == (3, 12)
    assert hpa["metrics"][0]["resource"]["target"]["averageUtilization"] == 65
    assert prod["PodDisruptionBudget"]["maxUnavailable"] == 1
    pod = prod["Deployment"]["template"]["spec"]
    assert pod["terminationGracePeriodSeconds"] == 60
    assert pod["topologySpreadConstraints"][0]["topologyKey"] == "kubernetes.io/hostname"
    volumes = {v["name"]: v for v in pod["volumes"]}
    assert volumes["charts"]["persistentVolumeClaim"]["readOnly"]
    assert volumes["cache"]["emptyDir"] == {"sizeLimit": "3Gi"}
    c = pod["containers"][0]
    assert c["resources"]["requests"]["memory"] == "3Gi"
    assert c["resources"]["limits"]["memory"] == "4Gi"
    assert c["startupProbe"]["httpGet"]["path"] == "/readyz"
    assert c["readinessProbe"]["httpGet"]["path"] == "/readyz"
    assert c["livenessProbe"]["httpGet"]["path"] == "/livez"
    assert "cpu" not in c["resources"]["limits"]
    assert [p["port"] for p in prod["charts"]["ports"]] == [8080]
    assert prod["charts-metrics"]["ports"][0]["port"] == 9090
    assert prod["ServiceMonitor"]["endpoints"][0]["port"] == "metrics"
    assert len(prod["NetworkPolicy"]["ingress"]) == 2
    assert prod["Ingress"]["rules"][0]["http"]["paths"][0]["backend"]["service"]["name"] == "charts"
    for state, count in [("stopped", 0), ("verify", 3)]:
        stage = render(PROD, f"maintenance={state}")
        assert stage["Deployment"]["replicas"] == count
        assert "HorizontalPodAutoscaler" not in stage and "PrometheusRule" not in stage
        assert stage["charts"]["selector"]["rustmapserver/maintenance"] == "isolated"
        assert stage["NetworkPolicy"]["ingress"][0]["ports"][0]["port"] == "metrics"
    large = render([*PROD, "-f", CHART / "values-large-catalog.yaml"])
    assert large["config"] == prod["config"]
    assert large["Deployment"] == prod["Deployment"]
    noaa = render([*PROD, "-f", CHART / "values-noaa-warmup.yaml"])
    assert len(noaa["config"]["warmup"]["areas"]) == 10
    assert all(a["layer"] == "noaa" for a in noaa["config"]["warmup"]["areas"])
    fixed = render(PROD, "autoscaling.enabled=false", "replicaCount=4",
                   "monitoring.serviceMonitor=false", "monitoring.rules=false")
    assert fixed["Deployment"]["replicas"] == 4 and "ServiceMonitor" not in fixed
    assert "HorizontalPodAutoscaler" not in fixed and "PrometheusRule" not in fixed
    ram = render(PROD, "config.cache.enabled=false", "config.warmup.enabled=false")
    assert not ram["config"]["warmup"]["enabled"]
    assert all(v["name"] != "cache" for v in ram["Deployment"]["template"]["spec"]["volumes"])
    render([], "logging.successPercent=101", reject="successPercent")
    render([], "config.server.queue_timeout_ms=0", reject="queue_timeout_ms")
    render(PROD, "config.warmup.areas[0].latitude=100", reject="latitude")
    render([], "replicaCount=2", reject="single cache PVC")
    render([], "autoscaling.enabled=true", reject="single cache PVC")
    render(PROD, "autoscaling.maxReplicas=2", reject="replica bounds")
    render(PROD, "resources.requests.cpu=0", reject="CPU requests")
    render([], "monitoring.serviceMonitor=true", reject="metrics_listen")
    render(PROD, "maintenance=oops", reject="maintenance must")
    dashboard = json.loads(Path("deploy/monitoring/grafana.json").read_text())
    with tempfile.TemporaryDirectory() as tmp:
        # Parse every dashboard expression with concrete label and interval values.
        checks = []
        for panel in dashboard["panels"]:
            for target in panel["targets"]:
                expr = target["expr"].replace("$namespace", "maps").replace("$release", "charts")
                expr = expr.replace("${release:regex}", "charts").replace("$__rate_interval", "5m")
                checks.append({"record": f"dashboard_check_{len(checks)}", "expr": expr})
        groups = prod["PrometheusRule"]["groups"]
        groups.append({"name": "dashboard", "rules": checks})
        file = Path(tmp) / "rules.yaml"
        file.write_text(yaml.safe_dump({"groups": groups}))
        subprocess.run(["promtool", "check", "rules", file], check=True)


if __name__ == "__main__":
    check()
