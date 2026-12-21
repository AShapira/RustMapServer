"""Matched S-57 benchmark. See docs/cache.md for dataset and run commands."""

import argparse
import concurrent.futures
import contextlib
import hashlib
import io
import json
import os
import shutil
import signal
import statistics
import time
from pathlib import Path

from live import fetch, launch, tile
from PIL import Image

CLOCK = time.perf_counter
AREAS = [
    (-74.00, 40.67),
    (-122.435, 37.81),
    (-122.35, 47.60),
    (-71.045, 42.35),
    (-76.305, 36.91),
    (-80.135, 25.77),
    (-118.265, 33.745),
    (-76.575, 39.26),
    (-117.19, 32.70),
    (-90.055, 29.945),
    (-122.68, 45.55),
    (-74.075, 40.645),
]
CHANGE = (-73.65, 40.50, -73.575, 40.575)
LARGE = [
    (-74.06, 40.60, -73.94, 40.75),
    (-122.55, 37.74, -122.32, 37.88),
    (-126, 23, -65, 50),
]


def prepare(root, lab):
    lab.mkdir(mode=0o700, parents=True, exist_ok=True)
    before = lab / "base"
    before.mkdir()
    chain = hashlib.sha256()
    count = 0
    for f in sorted(root.rglob("*.[0-9][0-9][0-9]")):
        rel = f.relative_to(root)
        count += int(f.suffix == ".000")
        chain.update(
            str(rel).encode() + b"\0" + hashlib.sha256(f.read_bytes()).digest()
        )
        if f.name == "US5NY1AI.001":
            continue
        out = before / rel
        out.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(f, out)
    assert count == 7280 and (root / "US5NY1AI/US5NY1AI.001").exists()
    manifest = {
        "numbered_bases": count,
        "chain_hash": chain.hexdigest(),
        "areas": AREAS,
        "updated_cell": "US5NY1AI",
        "source": str(root),
    }
    (lab / "dataset.json").write_text(json.dumps(manifest, indent=2))
    print(manifest)


def chart(bbox, w=1000, h=800):
    return (
        "wms",
        {
            "SERVICE": "WMS",
            "REQUEST": "GetMap",
            "VERSION": "1.1.1",
            "LAYERS": "enc",
            "STYLES": "day",
            "SRS": "EPSG:4326",
            "BBOX": ",".join(map(str, bbox)),
            "WIDTH": w,
            "HEIGHT": h,
            "FORMAT": "image/png",
        },
    )


def group(i):
    x, y = AREAS[i % len(AREAS)]
    t = tile(x, y, 14)
    col = t["TILECOL"] // 2 * 2 + (i // len(AREAS) % 5 - 2) * 2
    row = t["TILEROW"] // 2 * 2 + (i // len(AREAS) // 5) * 2
    return [
        ("wmts", dict(t, TILECOL=col + dx, TILEROW=row + dy))
        for dx in (0, 1)
        for dy in (0, 1)
    ]


def request(base, q):
    start = CLOCK()
    try:
        data = fetch(base, *q)
    except AssertionError as exc:
        if "got 503" in str(exc):
            return 503, CLOCK() - start, b""
        raise
    return 200, CLOCK() - start, data


def pixels(data):
    if not data:
        return None
    with Image.open(io.BytesIO(data)) as im:
        return hashlib.sha256(im.convert("RGBA").tobytes()).hexdigest()


def proc(pid):
    d = Path("/proc") / str(pid)
    ticks = (d / "stat").read_text().split()
    peak = next(
        int(l.split()[1])
        for l in (d / "status").read_text().splitlines()
        if l.startswith("VmHWM:")
    )
    return {
        "cpu_s": (int(ticks[13]) + int(ticks[14])) / os.sysconf("SC_CLK_TCK"),
        "peak_kib": peak,
    }


def burst(pool, base, qs):
    start = CLOCK()
    results = list(pool.map(lambda q: request(base, q), qs))
    dt = CLOCK() - start
    return {
        "sec": dt,
        "ms": [round(r[1] * 1000, 3) for r in results],
        "status": [r[0] for r in results],
        "hash": [pixels(r[2]) for r in results],
    }


def trace(pool, base, areas=100):
    for i in range(areas):
        x, y = AREAS[i % len(AREAS)]
        x += i * 0.00001
        yield burst(
            pool, base, [chart((x - 0.012, y - 0.010, x + 0.012, y + 0.010), 384, 320)]
        )


def switch(lab, dest):
    tmp = lab / "next"
    tmp.symlink_to(dest)
    assert not (lab / "live").exists() or (lab / "live").is_symlink()
    tmp.replace(lab / "live")


def original(binary, lab, root):
    switch(lab, lab / "base")
    start = CLOCK()
    out = {}
    with (
        concurrent.futures.ThreadPoolExecutor(4) as pool,
        launch(binary, ["--workers", "4", "--charts", lab / "live"], False) as (
            base,
            child,
            wait,
        ),
    ):
        fetch(base, "healthz")
        out["ready"] = CLOCK() - start
        pre = burst(pool, base, [chart(CHANGE, 768, 640)])
        switch(lab, root)
        start = CLOCK()
        child.send_signal(signal.SIGHUP)
        wait("Chart catalogue reloaded")
        post = burst(pool, base, [chart(CHANGE, 768, 640)])
        assert pre["hash"] != post["hash"]
        out["reload"] = CLOCK() - start
        out["changed"] = [pre, post]
        out["maps"] = [burst(pool, base, [chart(b)]) for b in LARGE]
        out["pan"] = list(trace(pool, base))
        out["tiles"] = [burst(pool, base, group(i)) for i in range(24)]
        out.update(proc(child.pid))
    (lab / "final").mkdir(exist_ok=True)
    (lab / "final" / "original.json").write_text(json.dumps(out))
    print(
        out["ready"],
        out["reload"],
        out["peak_kib"],
        statistics.median(r["sec"] for r in out["pan"]),
    )


def counters(child, wait):
    child.send_signal(signal.SIGUSR1)
    return json.loads(wait("Cache stats ").split(" ", 2)[2])


@contextlib.contextmanager
def run(binary, source, store, parts="", workers=4, ram=256, extra=()):
    args = [
        "--workers",
        str(workers),
        "--charts",
        source,
        "--cache-stats",
        "--cache-mib",
        str(ram),
        *extra,
    ]
    if parts:
        args += [
            "--cache-dir",
            store,
            "--cache-parts",
            parts,
            "--disk-cache-mib",
            "2048",
            "--cache-min-free-mib",
            "10240",
        ]
    start = CLOCK()
    with launch(binary, args, False) as (base, child, wait):
        fetch(base, "healthz")
        record = {
            "ready": CLOCK() - start,
            "parts": parts,
            "workers": workers,
            "ram": ram,
            "extra": extra,
            "initial": counters(child, wait),
        }
        yield record, base, child, wait
        record.update(proc(child.pid), final=counters(child, wait))


def update(lab, root, base, child, wait, pool, r):
    image = chart(CHANGE, 768, 640)
    before = burst(pool, base, [image])
    switch(lab, root)
    start = CLOCK()
    child.send_signal(signal.SIGHUP)
    wait("Chart catalogue reloaded")
    r["publication"] = CLOCK() - start
    after = burst(pool, base, [image])
    r["reload"] = CLOCK() - start
    assert before["hash"] != after["hash"] and before["status"] == after["status"] == [
        200
    ]
    r["changed"] = [before, after]


def index_trial(binary, lab, root, folder, pool, n):
    store = folder / "cache"
    switch(folder, lab / "base")
    with run(binary, folder / "live", store, "index") as (fill, *_):
        assert fill["initial"]["IMPORTS"] == 7280
    output = {"fill": fill}
    for enabled in [True, False] if n % 2 else [False, True]:
        switch(folder, lab / "base")
        with run(binary, folder / "live", store, "index" if enabled else "") as (
            r,
            base,
            child,
            wait,
        ):
            assert r["initial"]["INDEX_HITS"] == (7280 if enabled else 0)
            update(folder, root, base, child, wait, pool, r)
        output["on" if enabled else "off"] = r
    return output


def cell_trial(binary, lab, root, folder, pool, n):
    store = folder / "cache"
    with run(binary, root, store, "index,cells") as (fill, base, child, wait):
        fill["first"] = list(trace(pool, base, len(AREAS)))
    output = {"fill": fill}
    for enabled in [True, False] if n % 2 else [False, True]:
        with run(binary, root, store, "index,cells" if enabled else "index") as (
            r,
            base,
            child,
            wait,
        ):
            r["warmup"] = list(trace(pool, base, len(AREAS)))
            r["before"] = counters(child, wait)
            r["pan"] = list(trace(pool, base))
            r["after"] = counters(child, wait)
            r["hot"] = [burst(pool, base, [chart(LARGE[0])]) for _ in range(6)]
        output["on" if enabled else "off"] = r
    return output


def execute(binary, lab, root, mode, n, trial):
    folder = lab / (mode + str(n))
    folder.mkdir(mode=0o700)
    (folder / "cache").mkdir(mode=0o700)
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        output = trial(binary, lab, root, folder, pool, n)
    output.update(
        binary=hashlib.sha256(binary.read_bytes()).hexdigest(),
        affinity=sorted(os.sched_getaffinity(0)),
    )
    (folder / "results.json").write_text(json.dumps(output))
    print(mode, n, "complete", flush=True)


def group_wms(q):
    t = q[0][1]
    edge = 20037508.342789244
    res = 2 * edge / (256 * (1 << t["TILEMATRIX"]))
    left = -edge + (256 * t["TILECOL"] - 64) * res
    top = edge - (256 * t["TILEROW"] - 64) * res
    _, params = chart([left, top - res * 640, left + res * 640, top], 640, 640)
    params["SRS"] = "EPSG:3857"
    return ("wms", params)


def tiles_trial(binary, lab, root, folder, pool, n):
    store = folder / "cache"
    groups = [
        group(i + offset * len(AREAS))
        for i in [0, 1, 2, 3, 4, 5]
        for offset in range(5)
    ]
    out = {}
    with run(binary, root, store, "index,tiles") as (fill, base, child, wait):
        fill["tiles"] = [burst(pool, base, g) for g in groups]
    out["fill"] = fill
    # The same sharing-enabled RAM run is both the endpoint for draw sharing
    # and the control for persisted tiles. Restart every arm.
    order = ["off", "share", "on"]
    for arm in list(reversed(order)) if n % 2 else order:
        parts = "index,tiles" if arm == "on" else "index"
        extra = ["--no-tile-sharing"] if arm == "off" else []
        with run(binary, root, store, parts, extra=extra) as (r, base, child, wait):
            r["tiles"] = []
            for g in groups:
                if request(base, group_wms(g))[0] != 200:
                    raise RuntimeError("failed to warm tile group")
                r["tiles"].append(burst(pool, base, g))
            r["after"] = counters(child, wait)
            r["single"] = [burst(pool, base, [g[0]]) for g in groups[:5]]
        out[arm] = r
    return out


def combined(binary, lab, root, folder, pool, n):
    store = folder / "cache"
    results = {}
    # An isolated process per mode. Build the 2 GiB cache in the first trial,
    # including both versions of the visible update fixture.
    for arm in ("fill", "off", "on", "ram", "defaults"):
        switch(folder, lab / "base")
        parts = "" if arm in ("off", "ram") else "index,cells,tiles"
        extra = ["--no-tile-sharing"] if not parts else []
        with run(
            binary,
            folder / "live",
            store,
            parts,
            workers=2 if arm == "defaults" else 4,
            ram=1024 if arm == "ram" else 256,
            extra=extra,
        ) as (r, base, child, wait):
            update(folder, root, base, child, wait, pool, r)
            r["maps"] = [burst(pool, base, [chart(b)]) for b in LARGE]
            r["pan"] = list(trace(pool, base, 12 if arm == "defaults" else 100))
            r["after"] = counters(child, wait)
            r["tiles"] = [burst(pool, base, group(i)) for i in range(24)]
            r["hot"] = [burst(pool, base, [chart(LARGE[0])]) for _ in range(6)]
        results[arm] = r
    return results


TRIALS = {
    "index": index_trial,
    "cells": cell_trial,
    "tiles": tiles_trial,
    "combined": combined,
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["prepare", "original", *TRIALS, "all"])
    parser.add_argument("--charts", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument(
        "--server", type=Path, default=Path("target/release/enc-server")
    )
    parser.add_argument("--pair", type=int, choices=range(1, 6))
    args = parser.parse_args()
    root = args.charts.resolve(strict=True)
    lab = args.work.resolve()
    binary = args.server.resolve()
    if lab.is_relative_to(root):
        parser.error("The work directory must be outside the source tree")
    if args.mode == "prepare":
        prepare(root, lab)
        return
    manifest = json.loads((lab / "dataset.json").read_text())
    if manifest["source"] != str(root):
        parser.error("Use the same chart source as in prepare")
    if args.mode == "original":
        original(binary, lab, root)
        return
    (lab / "final").mkdir(exist_ok=True)
    for mode, trial in TRIALS.items():
        if args.mode in ("all", mode):
            pairs = (
                [1]
                if mode == "combined"
                else ([args.pair] if args.pair else range(1, 6))
            )
            for i in pairs:
                execute(binary, lab, root, "final/" + mode, i, trial)


if __name__ == "__main__":
    main()
