"""One publication decision for the 0.7.0 Alpine prerelease, after both raw scans."""
import json
import os
from pathlib import Path
import re
import sys

TAG = "0.7.0.standard-alpine"
ACCEPTED = {"CVE-2026-154739", "CVE-2026-154740"}


def review(reports, ref, revision, image_id, scan_exit):
    if (ref != f"refs/tags/{TAG}" or not re.fullmatch("[0-9a-f]{40}", revision)
            or not re.fullmatch("sha256:[0-9a-f]{64}", image_id)):
        raise ValueError("Unexpected prerelease identity")

    def check_image(meta):
        labels = meta["labels"]
        if (meta["imageID"] != image_id or meta["os"] != "linux" or meta["architecture"] != "amd64"
                or labels["org.opencontainers.image.version"] != TAG
                or labels["org.opencontainers.image.revision"] != revision):
            raise ValueError("Report does not describe the tagged image")

    sbom = json.loads((reports / "image.syft.json").read_text())
    check_image(sbom["source"]["metadata"])
    package, = (p for p in sbom["artifacts"] if p["name"] == "sqlite-libs")
    if (package["type"] != "apk" or not package["purl"].startswith(
            f'pkg:apk/alpine/sqlite-libs@{package["version"]}?')):
        raise ValueError("Expected Alpine sqlite-libs")

    accepted = set()
    for name in ("image.grype.json", "sbom.grype.json"):
        report = json.loads((reports / name).read_text())
        check_image(report["source"]["target"])
        if report.get("ignoredMatches") or not isinstance(report["matches"], list):
            raise ValueError(f"Invalid or filtered report: {name}")
        for match in report["matches"]:
            vuln, artifact = match["vulnerability"], match["artifact"]
            severity = vuln["severity"].lower()
            if severity in {"negligible", "low", "medium", "unknown"}:
                continue
            if (severity != "high" or vuln["id"] not in ACCEPTED
                    or any(artifact[k] != package[k] for k in ("id", "type", "name", "version", "purl"))):
                raise ValueError(f"Publication blocked: {vuln['id']} on {artifact['name']}")
            accepted.add(vuln["id"])
    if scan_exit != (2 if accepted else 0):
        raise ValueError("Scan result disagrees with the reports")
    for cve in sorted(accepted):
        print(f"::warning::Accepted High finding for {TAG} only: {cve} on {package['purl']}")
    return accepted


if __name__ == "__main__":
    review(Path(sys.argv[1]), os.environ["GITHUB_REF"], os.environ["GITHUB_SHA"],
           sys.argv[2], int(sys.argv[3]))
