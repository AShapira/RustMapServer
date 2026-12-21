# NOAA S-57 cache trial

**Keep the catalogue index, decoded cells, shared WMTS draws and persisted public tiles.** Each component reached the agreed 20% improvement in at least four of five paired trials. Keep the disk store opt-in. The strongest results apply to revisiting areas, restarting the process and repeating tiles. First use still pays to read and process the original charts.

## Paired measurements

| Comparison | Control median | Candidate median | Median paired gain | Pairs meeting 20% |
| --- | ---: | ---: | ---: | ---: |
| Unchanged restart to readiness | 24.953 s | 1.178 s | 95.2% less time | 5/5 |
| One update through first changed map | 26.097 s | 1.850 s | 92.9% less time | 5/5 |
| WMS revisit p95 | 603.3 ms | 202.8 ms | 66.5% less time | 5/5 |
| In-flight tile sharing, no saved PNGs | 44.4 tiles/s | 55.1 tiles/s | 24.7% more throughput | 4/5 |
| Persisted PNGs with sharing on both sides | 55.1 tiles/s | 1,671.8 tiles/s | 30.2 times the throughput | 5/5 |

Each gain is the median of five within-pair changes. Dividing the displayed medians can give a slightly different number. See [per-pair scores](pairs.csv) and [the workload and build manifest](manifest.json). A response with an error or different decoded RGBA pixels fails the comparison.

**Index.** A fresh cache took a median 25.15 s to populate. Subsequent starts reused 7,280 chain records, including 166 cancellations. Reload changed one numbered update and required one GDAL metadata import. The driver switched a private delivery link, sent SIGHUP, waited for the replacement and fetched the affected map. The source hashes were still checked.

**Cells.** Each pair used an initial 12-area pass and 100 shifted WMS requests at 384 x 320. The disk arm reused 558 decoded cells through the warmup and measured sequence, with zero full cell decodes. The control had 558 decodes. All 500 measured revisit images matched. Already hot New York requests remained close to their original cost. The pooled hot median was 129 ms without disk cells and 133 ms with them, with changes in both directions across pairs.

**Tiles.** Six areas supplied 30 groups of four aligned WebMercatorQuad tiles at zoom 14. The driver warmed the source cells with a matching WMS request before each group and timed each burst to completion. Shared rendering reduced 120 draws to 30. Its weakest pair gained 11.4% and missed the threshold. The saved-tile arm restarted, recorded 120 disk hits and performed zero draws in each pair. Rates cover the HTTP bursts only and exclude setup, WMS warmup and client-side pixel comparison. Results on loopback with exact repeat requests are not a forecast for arbitrary Internet traffic.

## Combined replay

One additional replay used four workers on four physical cores and a 256 MiB cell budget unless noted. Its 24 tile groups followed the WMS trace without the per-group WMS warmup used above. The results below are checks of the whole system. The paired measurements above decide eligibility.

| Configuration | Startup | Reload | WMS p95 | Tiles/s | CPU seconds | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Original executable | 20.57 s | 22.54 s | 618 ms | 10.4 |  |  |
| New build, disk and sharing off | 20.51 s | 22.87 s | 638 ms | 10.9 | 93.6 | 1,124 MiB |
| All features, empty store | 22.61 s | 1.27 s | 234 ms | 21.2 | 43.8 | 1,566 MiB |
| All features after restart | 1.09 s | 1.22 s | 177 ms | 2,152 | 14.2 | 533 MiB |
| RAM only, 1,024 MiB, sharing off | 20.63 s | 22.58 s | 247 ms | 12.4 | 63.7 | 2,652 MiB |

CPU is cumulative process time through the trace. The original run omitted the final six hot-map requests, so its CPU and RSS figures are available separately in [the original control](original.json). The [combined raw measurements](combined1/results.json) include a shorter two-worker check. The restarted configuration reused all 96 requested PNGs and made no additional cache writes. Map and tile pixels matched the original control, including before and after the known update.

**Costs and limits.** The initial combined fill added 2.1 s at startup and reached a higher peak RSS than the new memory-only control. It wrote 7,486 entries. The peak store was 426.6 MiB of the 2,048 MiB allowance, covering this working set and the catalogue. This does not represent a precomputed national tile pyramid. The first New York, San Francisco and continental maps took 758, 741 and 430 ms on fill, versus 786, 702 and 427 ms with disk and sharing off. The same three maps after restart took 324, 302 and 172 ms. A larger RAM-only cache helped revisits but still needed to rebuild on restart.

## Load and recovery checks

All 4,883 recorded map and tile responses in the paired, combined and original trials returned HTTP 200. The four-client tile burst p95 across individual requests was 132.4 ms without sharing, 112.8 ms with sharing and 2.3 ms with the PNGs on disk. In the separate single-client tile check, the corresponding medians were 121.0, 124.9 and 0.7 ms. A single request cannot benefit from a simultaneous neighbor.

In the [reload and overload check](load.json), the old WMS map and WMTS tile remained available during a catalogue rebuild. The updated map appeared after publication. Both executables agreed on every successful image. With four workers and twelve simultaneous New York map requests, each executable returned four images and eight HTTP 503 responses. A subsequent map and tile both succeeded. These intentional rejections were excluded from the performance trials.

A four-client New York replay immediately after the update took a median 112.0 ms on the original build and 131.2 ms with caching. The p95 values were 787.4 and 747.5 ms, respectively. To check the difference, [five more paired runs](warm.json) alternated the two servers with this view already in RAM. Each run issued nine bursts of four maps per server. The median of run medians was 110.1 ms on the original and 110.5 ms with caching. The median of run p95 values was 158.9 and 125.6 ms. No disk cell reads, decodes or cache writes occurred during those timed bursts. There was no consistent improvement in typical response time for a view already in RAM.

## Reproduction and checks

The retained NOAA snapshot is from 14 November 2026. It includes 7,114 active cells. Tests ran on RHEL 10 under WSL with no OS file-cache flush. The matched arms alternated order. Index and WMS pairs used one CPU per pair with parallel trials on separate cores. The four-client WMTS pairs used separate four-core sets. CPU placement is recorded under `affinity`. Workloads shared the host and filesystem. Timings vary with scheduling and disk activity. The first exploratory runs were excluded when two WMS trials shared a CPU. All paired results here use the same release binary.

Use the [benchmark instructions](../../docs/cache.md#repeat-the-experiment) to rerun the workload. To verify saved images by hash and recompute the scores without chart inputs, run this command from the repository root.

```sh
python3 tests/score_cache.py evidence/noaa-cache
```

Each numbered folder contains one pair in `results.json`, including the first fill, per-request times, HTTP status, decoded pixel hashes, counters and resource readings. Example records cover [index](index1/results.json), [WMS](cells1/results.json) and [WMTS](tiles1/results.json). No source charts, S-63 data, tokens or rendered images are included in these records.

The locked release tests and hardened HTTP tests covered strict and cached operation, malformed and valid updates, authorization, S-63 warnings, mixed layers and restarts. The cached HTTP suite also ran as UID 65532 in an isolated Linux user namespace. The container image was not built or run in this trial.
