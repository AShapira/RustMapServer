"""Extra HTTP regression checks for the NOAA cache trial. Run after bench.py prepare."""

import argparse
import hashlib
import json
import os
import signal
import statistics
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from bench import CHANGE, LARGE, burst, chart, counters, launch, proc, switch, tile
from score_cache import verify


def exercise(binary, lab, pool, folder, cached):
    delivery = lab / "base"
    root = Path(json.loads((lab / "dataset.json").read_text())["source"])
    assert delivery.is_dir() and root.is_dir()
    assert not (delivery / "US5NY1AI/US5NY1AI.001").exists()
    assert (root / "US5NY1AI/US5NY1AI.001").exists()
    switch(folder, delivery)
    args = ["--workers", "4", "--charts", folder / "live", "--cache-mib", "256"]
    if cached:
        cache = folder / "cache"
        cache.mkdir(mode=0o700)
        args.extend(["--cache-dir", cache, "--cache-stats"])
    out = {"binary": hashlib.sha256(binary.read_bytes()).hexdigest()}
    with launch(binary, args, False) as (base, child, wait):
        # Make the changed area hot. Check an old request during indexing, then
        # require a visible change once the new catalogue has been published.
        queries = [chart(CHANGE, 768, 640), ("wmts", tile(-73.61, 40.54, 14))]
        before = burst(pool, base, queries)
        switch(folder, root)
        child.send_signal(signal.SIGHUP)
        during = burst(pool, base, queries)
        wait("Chart catalogue reloaded")
        after = burst(pool, base, queries)
        assert (
            during["hash"] == before["hash"] and after["hash"][0] != before["hash"][0]
        )
        out["reload"] = [before, during, after]

        # Four clients request the same New York view nine times. Include
        # the first burst on the new catalogue and report all HTTP errors.
        ny = chart(LARGE[0])
        out["ny"] = [burst(pool, base, [ny] * 4) for _ in range(9)]
        durations = sorted(t for b in out["ny"] for t in b["ms"])
        out.update(median_ms=statistics.median(durations), p95_ms=durations[34])

        # Deliberate overload stays separate from the four-client timings.
        pressure = burst(pool, base, [ny] * 12)
        assert 200 in pressure["status"] and 503 in pressure["status"]
        for code, digest in zip(pressure["status"], pressure["hash"]):
            assert (code == 503 and digest is None) or (
                code == 200 and digest == out["ny"][0]["hash"][0]
            )
        out["overload"] = pressure
        out["recovery"] = [burst(pool, base, [ny, queries[1]])]
        assert out["recovery"][0]["hash"] == [out["ny"][0]["hash"][0], after["hash"][1]]
        out.update(proc(child.pid))
        if cached:
            out["final"] = counters(child, wait)
            assert out["final"]["TILE_HITS"] >= 2 and out["final"]["DRAWS"] == 2
    return out


def warm_pairs(lab, original, server):
    """Alternate a memory-resident four-client view between two live instances."""
    root = Path(json.loads((lab / "dataset.json").read_text())["source"])
    args = ["--workers", "4", "--charts", root, "--cache-mib", "256"]
    data = {"affinity": sorted(os.sched_getaffinity(0)), "pairs": []}
    for name, binary in (("original", original), ("cached", server)):
        data[name] = hashlib.sha256(binary.read_bytes()).hexdigest()
    with (
        ThreadPoolExecutor(4) as pool,
        tempfile.TemporaryDirectory(dir=lab) as store,
        launch(original, args, False) as (base, *_),
        launch(server, [*args, "--cache-dir", store, "--cache-stats"], False) as (
            candidate,
            child,
            wait,
        ),
    ):
        addresses = {"original": base, "cached": candidate}
        requests = [chart(LARGE[0])] * 4
        warm = [{"ny": [burst(pool, url, requests)]} for url in addresses.values()]
        verify(warm, ["ny"])
        data["warmup"] = warm
        data["before"] = counters(child, wait)
        for n in range(5):
            order = list(addresses) if n % 2 == 0 else list(reversed(addresses))
            pair = {}
            for name in order:
                batch = [burst(pool, addresses[name], requests) for _ in range(9)]
                latencies = sorted(x for b in batch for x in b["ms"])
                pair[name] = {
                    "ny": batch,
                    "median_ms": statistics.median(latencies),
                    "p95_ms": latencies[34],
                }
            verify(list(pair.values()), ["ny"])
            data["pairs"].append(pair)
            print(n + 1, *(pair[k]["median_ms"] for k in addresses), flush=True)
        data["after"] = counters(child, wait)
        for key in ["CELL_HITS", "DECODES", "WRITES"]:
            assert data["before"][key] == data["after"][key]
    (lab / "final").mkdir(exist_ok=True)
    (lab / "final/warm.json").write_text(json.dumps(data, indent=1))


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--work", type=Path, required=True)
    cli.add_argument("--original", type=Path, required=True)
    cli.add_argument("--server", type=Path, default=Path("target/release/enc-server"))
    cli.add_argument(
        "--warm", action="store_true", help="Compare steady four-client use"
    )
    args = cli.parse_args()
    lab = args.work.resolve()
    if args.warm:
        warm_pairs(lab, args.original.resolve(), args.server.resolve())
        return
    data = {"affinity": sorted(os.sched_getaffinity(0))}
    with ThreadPoolExecutor(12) as pool:
        for arm, binary in [("original", args.original), ("cached", args.server)]:
            with tempfile.TemporaryDirectory(dir=lab) as temp:
                item = exercise(
                    binary.resolve(), lab, pool, Path(temp), arm == "cached"
                )
                data[arm] = item
                print(
                    arm,
                    item["median_ms"],
                    item["p95_ms"],
                    item["overload"]["status"],
                    flush=True,
                )
    verify([data["original"], data["cached"]], ["reload", "ny", "recovery"])
    (lab / "final").mkdir(exist_ok=True)
    (lab / "final/load.json").write_text(json.dumps(data, indent=1))


if __name__ == "__main__":
    main()
