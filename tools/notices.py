"""Collect the locked Linux Rust dependency notices for binary distribution."""
import json
from pathlib import Path
import shutil
import subprocess
import sys


def collect(out):
    host = next(line.split()[1] for line in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--format-version", "1", "--locked", "--offline",
        "--filter-platform", host, "--features", "generate-bindings",
    ]))
    extra = {"gdal": "georust-gdal-MIT.txt", "gdal-sys": "georust-gdal-MIT.txt",
             "rstar": "rstar-MIT.txt"}
    out.mkdir(parents=True, exist_ok=True)
    with (out / "index.txt").open("w", encoding="utf-8") as index:
        for pkg in sorted(metadata["packages"], key=lambda p: (p["name"], p["version"])):
            if not pkg["source"]:
                continue
            name, version = pkg["name"], pkg["version"]
            dest = out / f"{name}-{version}"
            dest.mkdir(exist_ok=True)
            root = Path(pkg["manifest_path"]).parent
            files = [p for p in root.iterdir() if p.is_file() and p.name.lower().startswith(
                ("license", "licence", "copying", "notice", "copyright"))]
            if not files and name in extra:
                files = [Path("licenses") / extra[name]]
            if not files:
                raise ValueError(f"Missing license for {name} {version}")
            for path in files:
                shutil.copyfile(path, dest / path.name)
            print(name, version, pkg["license"], f"https://crates.io/crates/{name}/{version}", file=index)


if __name__ == "__main__":
    collect(Path(sys.argv[1]))
