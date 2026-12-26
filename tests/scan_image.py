"""Inspect and scan the exact docker-save archive, including source-built libraries."""
import argparse
from collections import Counter
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import subprocess
import uuid

from image import SQLITE_LIB, SQLITE_VERSION, check

# Temporary, specific to the FTS5-free build in deploy/image/sqlite.sh.
FTS5_CVES = ("CVE-2026-152923", "CVE-2026-154739", "CVE-2026-154740",
             "CVE-2026-154741", "CVE-2026-154742")


def sqlite_purl(digest):
    if SQLITE_VERSION != "3.55.0" or not re.fullmatch("[0-9a-f]{64}", digest):
        raise ValueError("Review the SQLite build before issuing VEX")
    return f"pkg:generic/sqlite@{SQLITE_VERSION}?checksum=sha256:{digest}"


def openvex(digest, image_id):
    product = {"@id": sqlite_purl(digest), "hashes": {"sha-256": digest}}
    return {
        "@context": "https://openvex.dev/ns/v0.2.0",
        "@id": f"urn:uuid:{uuid.uuid4()}",
        "author": "https://github.com/AShapira/RustMapServer",
        "timestamp": datetime.now(timezone.utc).isoformat(),
        "version": 1,
        "statements": [{
            "vulnerability": {"name": cve, "@id": f"https://nvd.nist.gov/vuln/detail/{cve}"},
            "products": [product],
            "status": "not_affected",
            "justification": "vulnerable_code_not_present",
            "impact_statement": (
                f"RustMapServer image {image_id} ships /{SQLITE_LIB} built without FTS5. "
                "The tested library rejected FTS5 table creation and its SHA-256 matched "
                "the archived library. This advisory requires FTS5."
            ),
        } for cve in FTS5_CVES],
    }


def inventory(archive, out):
    files, digest = check(archive)
    if archive.stat().st_size >= 303 * 1024 * 1024:
        raise ValueError("Archive is no smaller than 0.1.0")
    data = json.loads(subprocess.check_output(
        ["syft", f"docker-archive:{archive}", "-o", "syft-json"]))
    packages = data["artifacts"]
    expected = {"apk": {"musl", "libstdc++", "tiff", "json-c", "zlib"},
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
    def add_native(name, version, path, *, vendor="osgeo", language="c++", purl=None):
        purl = purl or f"pkg:generic/{name}@{version}"
        packages.append({
            "id": hashlib.sha256(purl.encode()).hexdigest()[:16],
            "name": name, "version": version, "type": "binary",
            "foundBy": "rustmapserver-native", "locations": [{"path": "/" + path}],
            "licenses": [], "language": language, "purl": purl,
            "cpes": [{"cpe": f"cpe:2.3:a:{vendor}:{name}:{version}:*:*:*:*:*:*:*",
                      "source": "user-specified"}],
        })

    for name in ("gdal", "proj"):
        pattern = re.compile(rf"usr/lib/lib{name}\.so\.\d+\.(\d+\.\d+\.\d+)")
        match, = (m for path in files if (m := pattern.fullmatch(path)))
        add_native(name, match[1], match[0])
        if name == "gdal":
            add_native("libgeotiff", "1.7.4", match[0])

    # Keep SQLite visible to version-based scanners while the temporary
    # FTS5-free runtime replaces Alpine's sqlite-libs.
    if any(p["type"] == "apk" and p["name"] == "sqlite-libs" for p in packages):
        raise ValueError("Unexpected second SQLite installation from Alpine")
    add_native("sqlite", SQLITE_VERSION, SQLITE_LIB, vendor="sqlite", language="c",
               purl=sqlite_purl(digest))
    out.write_text(json.dumps(data, indent=2) + "\n")
    return digest, data["source"]["metadata"]["imageID"]


def scan(target, report, vex=None):
    cmd = ["grype", target, "--fail-on", "high", "-o", "json"]
    if vex:
        cmd.extend(["--vex", vex])
    with report.open("w") as output:
        result = subprocess.run(cmd, stdout=output)
    if result.returncode not in (0, 2):
        result.check_returncode()
    data = json.loads(report.read_text())
    print(f"{report.name}: {len(data['matches'])} findings")
    for match in data["matches"]:
        vuln = match["vulnerability"]
        print(vuln["severity"], vuln["id"], match["artifact"]["name"])
    blocked = any(m["vulnerability"]["severity"].lower() in {"high", "critical"}
                  for m in data["matches"])
    return data, result.returncode == 2 or blocked


def verify_vex(raw, reviewed, digest):
    """Require an exact accounting of every original match, including severities."""
    def key(match):
        v, a = match["vulnerability"], match["artifact"]
        return (v["id"], v["severity"], a["id"], a["name"], a["version"], a["purl"],
                tuple(loc["path"] for loc in a["locations"]))

    ignored = reviewed.get("ignoredMatches", [])
    if Counter(map(key, raw["matches"])) != Counter(map(key, reviewed["matches"] + ignored)):
        raise ValueError("VEX scan does not account for the original findings")
    for match in ignored:
        a = match["artifact"]
        if (match["vulnerability"]["id"] not in FTS5_CVES
                or a["name"] != "sqlite" or a["version"] != SQLITE_VERSION
                or a["type"] != "binary" or a["purl"] != sqlite_purl(digest)
                or [loc["path"] for loc in a["locations"]] != ["/" + SQLITE_LIB]
                or match["appliedIgnoreRules"] != [{"namespace": "vex", "vex-status": "not_affected"}]):
            raise ValueError("Unexpected suppression outside the verified FTS5 findings")
        print("VEX not affected:", match["vulnerability"]["id"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("reports", type=Path)
    args = parser.parse_args()
    args.reports.mkdir(parents=True, exist_ok=True)
    sbom = args.reports / "image.syft.json"
    digest, image_id = inventory(args.archive, sbom)
    # Keep both original reports verbatim. Only the augmented SBOM identifies
    # our source build by checksum. The independent image scan stays unfiltered.
    image, image_failed = scan(f"docker-archive:{args.archive}", args.reports / "image.grype.json")
    raw, _ = scan(f"sbom:{sbom}", args.reports / "sbom.grype.json")
    if image.get("ignoredMatches") or raw.get("ignoredMatches"):
        raise ValueError("Unexpected suppressions in unfiltered Grype reports")
    vex = args.reports / "sqlite.openvex.json"
    vex.write_text(json.dumps(openvex(digest, image_id), indent=2) + "\n")
    reviewed, sbom_failed = scan(f"sbom:{sbom}", args.reports / "sbom.vex.grype.json", vex)
    verify_vex(raw, reviewed, digest)
    if image_failed or sbom_failed:
        raise SystemExit("High or Critical vulnerabilities found")


if __name__ == "__main__":
    main()
