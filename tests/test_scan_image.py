"""Check the scope of the temporary FTS5 OpenVEX assessment."""
from copy import deepcopy
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from image import SQLITE_LIB
from scan_image import openvex, scan, sqlite_purl, verify_vex

DIGEST = "a" * 64


def finding():
    return {
        "vulnerability": {"id": "CVE-2026-154739", "severity": "High"},
        "artifact": {"id": "sqlite-test", "type": "binary", "name": "sqlite",
                     "version": "3.55.0", "purl": sqlite_purl(DIGEST),
                     "locations": [{"path": "/" + SQLITE_LIB}]},
    }


class ImageScan(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch("builtins.print"))

    def test_only_five_statements_for_tested_library(self):
        statements = openvex(DIGEST, "test")["statements"]
        self.assertEqual(len(statements), 5)
        self.assertEqual({s["vulnerability"]["name"] for s in statements}, {
            "CVE-2026-152923", "CVE-2026-154739", "CVE-2026-154740",
            "CVE-2026-154741", "CVE-2026-154742"})
        for statement in statements:
            self.assertEqual(statement["status"], "not_affected")
            self.assertEqual(statement["justification"], "vulnerable_code_not_present")
            product, = statement["products"]
            self.assertEqual(product["@id"], "pkg:generic/sqlite@3.55.0?checksum=sha256:" + DIGEST)
            self.assertEqual(product["hashes"], {"sha-256": DIGEST})

    def test_suppression_scope(self):
        def check(match):
            ignored = dict(match, appliedIgnoreRules=[{"namespace": "vex", "vex-status": "not_affected"}])
            verify_vex({"matches": [match]}, {"matches": [], "ignoredMatches": [ignored]}, DIGEST)

        check(finding())
        for section, key, value in [
                ("vulnerability", "id", "CVE-2026-999999"),
                ("artifact", "purl", sqlite_purl("b" * 64)),
                ("artifact", "name", "sqlite-libs"),
                ("artifact", "type", "apk"),
                ("artifact", "version", "3.55.1"),
                ("artifact", "locations", [{"path": "/another/library"}])]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                match = finding()
                match[section][key] = value
                check(match)

    def test_lost_or_downgraded_match_fails(self):
        raw = {"matches": [finding()]}
        changed = deepcopy(raw)
        changed["matches"][0]["vulnerability"]["severity"] = "Low"
        for report in ({"matches": []}, changed):
            with self.assertRaises(ValueError):
                verify_vex(raw, report, DIGEST)

    def test_remaining_high_or_critical_always_blocks(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "report.json"
            for severity in ("Medium", "High", "Critical", "Low"):
                other = finding()
                other["vulnerability"] = {"id": "CVE-2026-999999", "severity": severity}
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
