"""Check the bundled chart graphics against two clean generator runs."""
from collections import Counter
from io import BytesIO
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from zipfile import ZipFile

from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
ARCHIVE = ROOT / "portrayal/style-library.zip"
ASSET = re.compile(r"enc-library-v1/symbols/(day|dusk|night)_(line|pattern|symbol)_([A-Za-z0-9_]+)\.png")
COUNTS = {"line": 59, "pattern": 30, "symbol": 5}


class StyleLibraryTests(unittest.TestCase):
    def assets(self, archive):
        names = archive.namelist()
        self.assertEqual(len(names), 282)
        self.assertEqual(len(set(names)), len(names), "Duplicate ZIP entries")
        counts = Counter()
        for name in names:
            match = ASSET.fullmatch(name)
            self.assertIsNotNone(match, name)
            counts[match[1], match[2]] += 1
        for palette in ("day", "dusk", "night"):
            for kind, expected in COUNTS.items():
                self.assertEqual(counts[palette, kind], expected, (palette, kind))
        return set(names)

    def pixels(self, archive, name):
        with Image.open(BytesIO(archive.read(name))) as image:
            self.assertEqual(image.format, "PNG", name)
            return image.size, image.convert("RGBA").tobytes()

    def test_rebuild(self):
        with tempfile.TemporaryDirectory() as tmp:
            outputs = []
            for run in ("first", "second"):
                out = Path(tmp) / run
                subprocess.run([sys.executable, ROOT / "tools/style_library.py", "--out", out],
                               cwd=tmp, check=True)
                outputs.append(out / ARCHIVE.name)
                self.assertEqual(list(out.iterdir()), [outputs[-1]])
            self.assertTrue(outputs[0].read_bytes() == outputs[1].read_bytes(),
                            "Repeated builds produced different archives")
            # PNG compression can vary between machines. Compare decoded pixels.
            with ZipFile(ARCHIVE) as bundled, ZipFile(outputs[0]) as generated:
                names = self.assets(bundled)
                self.assertEqual(self.assets(generated), names)
                for name in sorted(names):
                    with self.subTest(name=name):
                        self.assertTrue(self.pixels(bundled, name) == self.pixels(generated, name),
                                        "Image dimensions or RGBA pixels changed")


if __name__ == "__main__":
    unittest.main()
