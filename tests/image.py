"""Check every layer of a docker-save archive, including files deleted later."""
import json
from pathlib import PurePosixPath
import sys
import tarfile


def check(path):
    seen = set()
    total = 0
    with tarfile.open(path) as image:
        manifest, = json.load(image.extractfile("manifest.json"))
        layers = manifest["Layers"]
        for name in layers:
            with tarfile.open(fileobj=image.extractfile(name), mode="r|*") as layer:
                for member in layer:
                    p = PurePosixPath(member.name)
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
                "config/config.yaml"}
    required.update("usr/share/doc/enc-server/" + name for name in
                    ["LICENSE", "NOTICE.md", "DejaVu-LICENSE.txt", "crates/index.txt",
                     "debian-sources.txt", "portrayal/COPYING"])
    if required - seen:
        raise ValueError(f"Missing files: {sorted(required - seen)}")
    print(f"Checked {len(layers)} layers, {total} regular files")


if __name__ == "__main__":
    check(sys.argv[1])
