"""Check every layer of a docker-save archive, including files deleted later."""
import hashlib
import json
from pathlib import PurePosixPath
import sys
import tarfile

SQLITE_VERSION = "3.55.0"
SQLITE_LIB = f"usr/lib/libsqlite3.so.{SQLITE_VERSION}"
SQLITE_LINK = "usr/lib/libsqlite3.so.0"
SQLITE_CHECK = "usr/share/doc/enc-server/native/sqlite-no-fts5.sha256"


def check(path):
    seen = set()
    sqlite = {}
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
                    if p.name.startswith("libsqlite3.so") or str(p) == SQLITE_CHECK:
                        if str(p) in sqlite:
                            raise ValueError(f"Duplicate SQLite file: {p}")
                        if str(p) == SQLITE_LINK and member.issym():
                            sqlite[SQLITE_LINK] = member.linkname
                        elif str(p) == SQLITE_CHECK and member.isfile():
                            sqlite[SQLITE_CHECK] = layer.extractfile(member).read().decode().strip()
                        elif str(p) == SQLITE_LIB and member.isfile():
                            library = layer.extractfile(member).read()
                            if b"fts5" in library.lower() or b"ENABLE_RTREE" not in library:
                                raise ValueError("Unexpected SQLite features")
                            sqlite[SQLITE_LIB] = hashlib.sha256(library).hexdigest()
                        else:
                            raise ValueError(f"Unexpected SQLite file: {p}")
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
    if (sqlite.get(SQLITE_LINK) != PurePosixPath(SQLITE_LIB).name
            or SQLITE_LIB not in sqlite
            or sqlite.get(SQLITE_CHECK) != f"{sqlite[SQLITE_LIB]}  {SQLITE_LIB}"):
        raise ValueError("Runtime SQLite does not match the library tested without FTS5")
    print(f"Checked {len(layers)} layers, {total} regular files")
    return seen, sqlite[SQLITE_LIB]


if __name__ == "__main__":
    check(sys.argv[1])
