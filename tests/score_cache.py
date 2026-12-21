"""Validate pixel parity and calculate the predeclared paired performance gates."""

import argparse
import csv
import json
import math
from pathlib import Path
from statistics import median


def p95(record):
    durations = sorted(i["ms"][0] for i in record["pan"])
    return durations[math.ceil(len(durations) * 0.95) - 1]


def rate(record):
    return sum(b["status"].count(200) for b in record["tiles"]) / sum(
        b["sec"] for b in record["tiles"]
    )


def verify(arms, keys):
    for key in keys:
        baseline = arms[0][key]
        for arm in arms:
            other = arm[key]
            if len(other) != len(baseline):
                raise ValueError(f"{key}: mismatched request counts")
            for i, (left, right) in enumerate(zip(baseline, other)):
                if (
                    left["hash"] != right["hash"]
                    or set(right["status"]) != {200}
                    or None in right["hash"]
                    or len(right["status"]) != len(right["hash"])
                ):
                    raise ValueError(
                        f"{key} request {i}: image difference or failed response"
                    )


def scores(folder):
    rows = []
    builds = set()

    def add(name, n, a, b, throughput=False):
        gain = b / a - 1 if throughput else 1 - b / a
        rows.append(
            {
                "metric": name,
                "pair": n,
                "control": a,
                "candidate": b,
                "gain_pct": 100 * gain,
                "passed": b >= 1.2 * a if throughput else b <= 0.8 * a,
            }
        )

    for n in range(1, 6):
        for mode in ("index", "cells", "tiles"):
            pair = json.loads((folder / f"{mode}{n}" / "results.json").read_text())
            builds.add(pair["binary"])
            a, b = pair["off"], pair["on"]
            for record in [a, b, pair["fill"]]:
                if record["final"]["PEAK_DISK"] > 2048 * 2**20:
                    raise ValueError("quota exceeded")
            if mode == "index":
                verify([a, b], ["changed"])
                if b["final"]["IMPORTS"] != 1 or b["initial"]["INDEX_HITS"] != 7280:
                    raise ValueError("update did not reuse the expected chains")
                for field in ("ready", "reload"):
                    add(field + "_s", n, a[field], b[field])
            elif mode == "cells":
                verify([a, b], ["pan", "warmup", "hot"])
                verify([a, {"warmup": pair["fill"]["first"]}], ["warmup"])
                if len(a["pan"]) != 100:
                    raise ValueError("expected 100 WMS revisits")
                if (
                    b["after"]["CELL_HITS"] <= b["before"]["CELL_HITS"]
                    or not b["after"]["EVICT_RAM"]
                ):
                    raise ValueError(
                        "trace must exercise disk cell reuse after eviction"
                    )
                add("wms_p95_ms", n, p95(a), p95(b))
            else:
                shared = pair["share"]
                verify([a, shared, b], ["tiles", "single"])
                verify([a, pair["fill"]], ["tiles"])
                if b["after"]["DRAWS"] or b["after"]["TILE_HITS"] != 120:
                    raise ValueError("tile reuse was not observed")
                add("sharing_tiles_s", n, rate(a), rate(shared), True)
                add("disk_tiles_s", n, rate(shared), rate(b), True)
    for name in ("combined1/results.json", "manifest.json", "load.json"):
        extra = folder / name
        if extra.exists():
            data = json.loads(extra.read_text())
            if name == "manifest.json":
                builds.add(data["trial_binary"])
            elif name == "load.json":
                builds.add(data["cached"]["binary"])
            else:
                builds.add(data["binary"])
    if len(builds) != 1:
        raise ValueError("Mixed builds across trials")
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--csv", type=Path)
    args = parser.parse_args()
    rows = scores(args.folder)
    if args.csv:
        with args.csv.open("w", newline="") as output:
            writer = csv.DictWriter(output, fieldnames=list(rows[0]))
            writer.writeheader()
            writer.writerows(rows)
    failed = []
    for metric in dict.fromkeys(row["metric"] for row in rows):
        group = [row for row in rows if row["metric"] == metric]
        control, trial, gain = [
            median(row[field] for row in group)
            for field in ("control", "candidate", "gain_pct")
        ]
        passed = sum(x["passed"] for x in group)
        if passed < 4:
            failed.append(metric)
        print(
            f"{metric}: {control:.3f} -> {trial:.3f} | median paired gain {gain:.1f}% | {passed}/5"
        )
    combined = args.folder / "combined1" / "results.json"
    if combined.exists():
        data = json.loads(combined.read_text())
        original = args.folder / "original.json"
        if original.exists():
            verify(
                [json.loads(original.read_text()), data["on"]],
                ["changed", "maps", "pan", "tiles"],
            )
        for arm in ["fill", "off", "on", "ram", "defaults"]:
            if data[arm]["final"]["PEAK_DISK"] > 2048 * 2**20:
                raise ValueError("combined trial exceeded quota")
        if data["on"]["final"]["TILE_HITS"] != 96:
            raise ValueError("combined trial missed warm tiles")
        verify(
            [data[k] for k in ("off", "on", "fill", "ram")],
            ["changed", "pan", "tiles", "maps", "hot"],
        )
        verify([data["on"], data["defaults"]], ["changed", "maps", "tiles", "hot"])
        verify([{"pan": data["on"]["pan"][:12]}, data["defaults"]], ["pan"])
        for k in ("fill", "off", "on", "ram", "defaults"):
            r = data[k]
            print(
                k,
                "ready/reload(s), p95(ms), tiles/s, CPU(s), peak RSS/disk(MiB):",
                *[
                    round(v, 2)
                    for v in (
                        r["ready"],
                        r["reload"],
                        p95(r),
                        rate(r),
                        r["cpu_s"],
                        r["peak_kib"] / 1024,
                        r["final"]["PEAK_DISK"] / 2**20,
                    )
                ],
            )

    stress = args.folder / "load.json"
    if stress.exists():
        sample = json.loads(stress.read_text())
        verify([sample["original"], sample["cached"]], ["reload", "ny", "recovery"])
        for name in ("original", "cached"):
            arm = sample[name]
            old, during, new = [r["hash"] for r in arm["reload"]]
            if during != old or new[0] == old[0]:
                raise ValueError("reload transition did not match")
            codes = arm["overload"]["status"]
            if len(codes) != 12 or set(codes) != {200, 503}:
                raise ValueError("expected a bounded worker rejection and recovery")
            print(name, "overload HTTP 503 responses:", codes.count(503), "of 12")
    warm = args.folder / "warm.json"
    if warm.exists():
        data = json.loads(warm.read_text())
        verify(data["warmup"], ["ny"])
        for pair in data["pairs"]:
            verify([pair["original"], pair["cached"]], ["ny"])
        for key in ["CELL_HITS", "DECODES", "WRITES"]:
            if data["before"][key] != data["after"][key]:
                raise ValueError("warm comparison did not fit in memory")
        for key in ("median_ms", "p95_ms"):
            print(
                "four-client warm WMS",
                key,
                *(
                    round(median(p[arm][key] for p in data["pairs"]), 2)
                    for arm in ("original", "cached")
                ),
            )
    if failed:
        raise SystemExit("Below threshold: " + ", ".join(failed))


if __name__ == "__main__":
    main()
