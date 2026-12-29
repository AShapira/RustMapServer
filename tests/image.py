"""Check every layer of a docker-save archive, including files deleted later."""
import json
from pathlib import PurePosixPath
import re
import sys
import tarfile


def check(path):
    seen = set()
    sqlite = set()
    link = None
    total = 0
    with tarfile.open(path) as image:
        manifest, = json.load(image.extractfile("manifest.json"))
        layers = manifest["Layers"]
        for name in layers:
            with tarfile.open(fileobj=image.extractfile(name), mode="r|*") as layer:
                for member in layer:
                    p = PurePosixPath(member.name)
                    if p.name in {"sh", "bash", "busybox", "apk", "apt", "dpkg", "tiffcrop"} and (
                            p.parent.name in {"bin", "sbin"}):
                        raise ValueError(f"Unexpected executable in {name}: {p}")
                    if p.name.startswith(("libcurl", "libxml2", "libexpat", "libgssapi", "libkrb5")):
                        raise ValueError(f"Unexpected network or XML dependency in {name}: {p}")
                    if p.name.startswith("libsqlite3.so"):
                        if str(p) in sqlite:
                            raise ValueError(f"Duplicate SQLite file: {p}")
                        if str(p) == "usr/lib/libsqlite3.so.0" and member.issym():
                            link = member.linkname
                        elif not (member.isfile() and re.fullmatch(r"usr/lib/libsqlite3\.so\.\d+\.\d+\.\d+", str(p))):
                            raise ValueError(f"Unexpected SQLite file: {p}")
                        sqlite.add(str(p))
                    if not member.isfile():
                        continue
                    total += 1
                    seen.add(str(p))
                    if (p.name.lower() in {"5.1.zip", "permit.txt", "catalog.031",
                                          "iho.pub", ".env", "chart-users.json", "privkey.pem"}
                            or p.suffix.lower() in {".000", ".001", ".pfx", ".p12", ".key"}
                            or set(p.parts) & {".runtime", ".git", "ENC_ROOT", "charts"}
                            or str(p).startswith("opt/rustmapserver/samples/")):
                        raise ValueError(f"Unexpected file in {name}: {p}")
    required = {"usr/local/bin/enc-server", "opt/rustmapserver/dictionary.json",
                "config/config.yaml", "usr/share/proj/proj.db", "etc/alpine-release",
                "usr/share/gdal/s57attributes.csv", "usr/share/gdal/s57objectclasses.csv"}
    required.update("usr/share/doc/enc-server/" + name for name in
                    ["LICENSE", "NOTICE.md", "DejaVu-LICENSE.txt", "crates/index.txt",
                     "native/GDAL.txt", "native/PROJ.txt", "native/geotiff.h", "portrayal/COPYING"])
    required.update("usr/share/doc/enc-server/manual/" + name for name in
                    ["index.html", "manual.css", "manual.js", "chart.jpg", "search.jpg",
                     "settings.jpg", "waters.jpg"])
    if required - seen:
        raise ValueError(f"Missing files: {sorted(required - seen)}")
    if not link or sqlite != {"usr/lib/libsqlite3.so.0", f"usr/lib/{link}"} or len(sqlite) != 2:
        raise ValueError("Expected one SQLite library and its runtime link")
    print(f"Checked {len(layers)} layers, {total} regular files")
    return seen


if __name__ == "__main__":
    check(sys.argv[1])
