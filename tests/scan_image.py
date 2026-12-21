"""Inspect and scan the exact docker-save archive, including source-built libraries."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess

from image import check


def inventory(archive, out):
    files = check(archive)
    if archive.stat().st_size >= 303 * 1024 * 1024:
        raise ValueError("Archive is no smaller than 0.1.0")
    data = json.loads(subprocess.check_output(
        ["syft", f"docker-archive:{archive}", "-o", "syft-json"]))
    packages = data["artifacts"]
    expected = {"apk": {"musl", "libstdc++", "tiff", "sqlite-libs", "json-c", "zlib"},
                "rust-crate": {"enc-server", "zip", "gdal", "gdal-sys"}}
    for kind, required in expected.items():
        names = {p["name"] for p in packages if p["type"] == kind}
        if required - names:
            raise ValueError(f"Incomplete {kind} inventory: {sorted(required - names)}")
        print(f"{len(names)} distinct {kind} names")
    if data["distro"]["id"] != "alpine":
        raise ValueError("Alpine was not identified")

    # Syft does not identify these source builds as APKs. Use the real ELF names
    # and the version from the bundled libgeotiff header, verified during build.
    def add_native(name, version, path):
        purl = f"pkg:generic/{name}@{version}"
        packages.append({
            "id": hashlib.sha256(purl.encode()).hexdigest()[:16],
            "name": name, "version": version, "type": "binary",
            "foundBy": "rustmapserver-native", "locations": [{"path": "/" + path}],
            "licenses": [], "language": "c++", "purl": purl,
            "cpes": [{"cpe": f"cpe:2.3:a:osgeo:{name}:{version}:*:*:*:*:*:*:*",
                      "source": "user-specified"}],
        })

    for name in ("gdal", "proj"):
        pattern = re.compile(rf"usr/lib/lib{name}\.so\.\d+\.(\d+\.\d+\.\d+)")
        match, = (m for path in files if (m := pattern.fullmatch(path)))
        add_native(name, match[1], match[0])
        if name == "gdal":
            add_native("libgeotiff", "1.7.4", match[0])
    out.write_text(json.dumps(data, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("reports", type=Path)
    args = parser.parse_args()
    args.reports.mkdir(parents=True, exist_ok=True)
    sbom = args.reports / "image.syft.json"
    inventory(args.archive, sbom)
    # Scan the archive independently too, so an inventory regression cannot
    # silently discard a finding. Save all severities even when the gate fails.
    failed = False
    for name, target in [("image", f"docker-archive:{args.archive}"), ("sbom", f"sbom:{sbom}")]:
        report = args.reports / f"{name}.grype.json"
        with report.open("w") as output:
            result = subprocess.run(["grype", target, "--fail-on", "high", "-o", "json"],
                                    stdout=output)
        if result.returncode not in (0, 2):
            result.check_returncode()
        findings = json.loads(report.read_text())["matches"]
        print(f"{name}: {len(findings)} findings")
        for match in findings:
            vuln = match["vulnerability"]
            print(vuln["severity"], vuln["id"], match["artifact"]["name"])
        failed |= result.returncode != 0
    if failed:
        raise SystemExit("High or Critical vulnerabilities found")


if __name__ == "__main__":
    main()
