"""The normal gate stays strict. The published variant has one narrow exception."""
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from scan_image import scan
from standard_alpine import review, TAG

REVISION = "a" * 40
IMAGE = "sha256:" + "b" * 64
REF = f"refs/tags/{TAG}"
META = {"imageID": IMAGE, "os": "linux", "architecture": "amd64",
        "labels": {"org.opencontainers.image.version": TAG,
                   "org.opencontainers.image.revision": REVISION}}
APK = {"id": "sqlite-test", "name": "sqlite-libs", "type": "apk", "version": "3.54.1-r1",
       "purl": "pkg:apk/alpine/sqlite-libs@3.54.1-r1?arch=x86_64&upstream=sqlite"}


def finding(cve="CVE-2026-154739", severity="High", **changes):
    return {"vulnerability": {"id": cve, "severity": severity}, "artifact": {**APK, **changes}}


class ImageScan(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch("builtins.print"))
        self.root = Path(self.enterContext(TemporaryDirectory()))
        sbom = {"source": {"metadata": META}, "artifacts": [APK]}
        (self.root / "image.syft.json").write_text(json.dumps(sbom))
        self.report = {"source": {"target": META}, "matches": [
            finding(), finding("CVE-2026-154740"), finding("other", "Medium")]}
        for name in ("image", "sbom"):
            (self.root / f"{name}.grype.json").write_text(json.dumps(self.report))

    def test_exact_prerelease(self):
        self.assertEqual(review(self.root, REF, REVISION, IMAGE, 2),
                         {"CVE-2026-154739", "CVE-2026-154740"})
        for args in (("refs/tags/0.7.0", REVISION, IMAGE, 2), (REF, "c" * 40, IMAGE, 2),
                     (REF, REVISION, "sha256:" + "d" * 64, 2), (REF, REVISION, IMAGE, 1)):
            with self.subTest(args=args), self.assertRaises(ValueError):
                review(self.root, *args)

    def test_clean_scans_need_no_exception(self):
        for name in ("image", "sbom"):
            path = self.root / f"{name}.grype.json"
            path.write_text(json.dumps({**self.report, "matches": []}))
        self.assertEqual(review(self.root, REF, REVISION, IMAGE, 0), set())
        with self.assertRaises(ValueError):
            review(self.root, REF, REVISION, IMAGE, 2)

    def test_either_report_can_block(self):
        for name in ("image", "sbom"):
            path = self.root / f"{name}.grype.json"
            original = path.read_bytes()
            path.unlink()
            with self.assertRaises(FileNotFoundError):
                review(self.root, REF, REVISION, IMAGE, 2)
            for change in ({"ignoredMatches": [finding()]}, {"matches": None},
                           {"source": {"target": {**META, "imageID": "wrong"}}},
                           *({"matches": [m]} for m in (
                               finding("other"), finding(severity="Critical"), finding(type="binary"),
                               finding(name="other"), finding(version="other"), finding(purl="other")))):
                path.write_text(json.dumps({**self.report, **change}))
                with self.subTest(name=name, change=change), self.assertRaises(ValueError):
                    review(self.root, REF, REVISION, IMAGE, 2)
            path.write_bytes(original)

    def test_scanner_error_is_fatal(self):
        with patch("subprocess.run", return_value=subprocess.CompletedProcess([], 1)):
            with self.assertRaises(subprocess.CalledProcessError):
                scan("sbom:test", self.root / "report.json")

    def test_remaining_high_or_critical_always_blocks(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "report.json"
            for severity in ("Medium", "High", "Critical", "Low"):
                other = finding(severity=severity)
                original = json.dumps({"matches": [other]})

                def grype(cmd, stdout):
                    stdout.write(original)
                    return subprocess.CompletedProcess(cmd, 0)

                with self.subTest(severity=severity), patch("subprocess.run", grype):
                    _, blocked = scan("sbom:test", path)
                    self.assertEqual(blocked, severity in {"High", "Critical"})
                    self.assertEqual(path.read_text(), original)


if __name__ == "__main__":
    unittest.main()
