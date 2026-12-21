"""Build a browser dictionary from the image's local GDAL data."""
import csv
import json
from pathlib import Path
import sys


def dictionaries(root):
    def rows(file, encoding="utf-8"):
        with (root / file).open(encoding=encoding, newline="") as f:
            yield from csv.DictReader(f)

    classes = {r["Acronym"]: r["ObjectClass"] for r in rows("s57objectclasses.csv")}
    names, codes, labels = {}, {}, {}
    for r in rows("s57attributes.csv"):
        names[r["Acronym"]] = r["Attribute"]
        codes[r["Code"]] = r["Acronym"]
    for r in rows("s57expectedinput.csv", "latin1"):
        if r["Code"] in codes:
            labels.setdefault(codes[r["Code"]], {})[r["ID"]] = r["Meaning"]
    return {"classes": classes, "names": names, "labels": labels}


if __name__ == "__main__":
    print(json.dumps(dictionaries(Path(sys.argv[1]))))
