# S-57 disk cache

The Linux server can reuse S-57 data across restarts. In [YAML mode](deployment.md), disk caching defaults to enabled. Mount a private volume at `/cache`. A single-instance deployment can reuse a persistent volume. The [scalable Helm profile](operations.md) uses a separate disposable volume in each pod. The server creates `/cache/s57` and uses `cache.disk_mib` (2048), `cache.min_free_mib` (256) and a separate `cache.memory_mib` (256 for standalone installations, 2048 for production). Production replicas [warm their own caches before readiness](operations.md#automatic-cache-warming). The [command-line server](command-line.md) defaults to memory only. Original charts remain read-only in either mode. No offline conversion or tile seeding is required.

## Run locally

[Build the release binary](source.md#build-the-server). Pick a new private directory on a local filesystem, outside chart, permit and ACL paths. The first command creates a fresh directory in your home folder. Record the path and reuse it on subsequent starts.

```sh
cache=$(mktemp -d "$HOME/enc-s57.XXXXXXXX")
printf '%s\n' "$cache"
./run-cached "$cache" --charts /charts/ENC_ROOT --wmts \
  --disk-cache-mib 2048 --cache-min-free-mib 10240 --cache-stats
```

The launcher keeps swap and core dumps disabled and grants file writes only inside the supplied directory. It requires a systemd user session, Linux Landlock, util-linux with Landlock support and an accessible `/proc/self/fd`. The first argument is the cache path. When invoking the binary directly, pass `--cache-dir PATH` and provide equivalent isolation.

Use a trusted private directory owned by the service account (mode 0700). One instance owns it at a time. The server marks an empty directory with `.rustmap-s57-v1`. It refuses to adopt a nonempty unmarked store. A second instance falls back to RAM. Never share this directory with untrusted writers or chart providers. Checksums detect damage, not malicious replacement.

| Option | Default | Purpose |
| --- | --- | --- |
| `--cache-dir` | absent | Enable the Linux disk store |
| `--disk-cache-mib` | 2048 | Combined allowance for all disk entries and pending writes |
| `--cache-min-free-mib` | 10240 | Leave this much space free when admitting a write |
| `--cache-parts` | `index,cells,tiles` | Select a comma-separated subset of disk caches |
| `--cache-mib` | 256 | Existing decoded S-57 memory budget, independent of disk |
| `--workers` | 2 | Concurrent render slots. Disk tile hits do not use a render slot |
| `--no-tile-sharing` | off | Disable sharing for overlapping public tile draws |
| `--cache-stats` | off | Enable aggregate JSON counters on stderr via SIGUSR1 |

With stats enabled, send `kill -USR1 PID` to the server process. Only use this signal with the option enabled. Counters are per process, including across reloads. `INDEX_HITS` counts reused chains, including cancellations. `IMPORTS` counts metadata reads via GDAL. `CELL_HITS`, `DECODES`, `RAM_HITS` and `EVICT_RAM` describe cell reuse. For public update review, `REVIEW_BUILDS` counts comparisons started and `REVIEW_HITS` counts correction overlays loaded from disk. Reusing a resident overlay increments neither counter. `JOINED` counts requests sharing a draw, `DRAWS` counts public WMTS renders and `TILE_HITS` counts disk PNG hits. Check `SKIPS`, `CORRUPT`, `WRITE_ERRORS`, `disk_bytes` and `PEAK_DISK` for storage pressure.

## Container deployment with CLI options

Use a fresh local host directory and an existing read-only chart directory. This example maps the current rootless Podman user to the image's UID and GID 65532 without changing host ownership. The container root stays read-only. Mount only the cache read-write.

```sh
cache=$(mktemp -d "$HOME/enc-s57.XXXXXXXX")
chartDir=$(realpath /charts/ENC_ROOT)
podman build -f Containerfile -t localhost/enc-server:cache .
podman run --rm --name enc-cached --read-only --read-only-tmpfs=false \
  --userns=keep-id:uid=65532,gid=65532 --user 65532:65532 \
  --cap-drop=all --security-opt=no-new-privileges --ulimit core=0:0 \
  --memory=2g --memory-swap=2g -p 127.0.0.1:8080:8080 \
  -v "$chartDir:/charts:ro" -v "$cache:/cache:rw" localhost/enc-server:cache \
  --listen 0.0.0.0:8080 --public-url http://127.0.0.1:8080 \
  --charts /charts --wmts --cache-dir /cache --disk-cache-mib 2048
```

On SELinux hosts use storage already labeled for the container or arrange appropriate access to the dedicated directories. Check the filesystem free-space reserve inside the container. To roll back, remove the cache options and writable mount or use `./run-readonly`. The source exchange needs no changes.

## What happens during use

- **Index.** The server still enumerates the delivery and reads each numbered member in order. Matching SHA-256 chain digests and import versions allow reuse of validated coverage, exclusions, scale, edition and update metadata or a cancellation. File handles and the spatial tree are rebuilt. An unchanged restart still costs source I/O.
- **Cells.** On a RAM miss, verify the source against the live catalogue. Reuse ordered features, numerical coordinates including sounding depths, attributes and completed edges. Recalculate the RAM charge. A miss falls back to GDAL. WMS always draws a fresh viewport.
- **Update review.** Only a draw with `update_review` enabled needs correction geometry. The first such draw for an updated public cell loads a separate record from the cells cache or compares the current cell with the preceding state. The record is tied to the same chart, update chain and importer version. Concurrent draws share the result. The overlay counts toward the cell's RAM charge and leaves memory with it. A cached tile can be served without loading either record.
- **Tiles.** Concurrent public requests can share one 640 × 640 draw for an aligned 2 × 2 tile group above zoom zero. Each requested 256 × 256 PNG has its own key. Only requested tiles are saved. Zoom zero uses one tile. In-flight work is bounded and shared across authorized callers only.
- **Protected layers.** Pure S-63 and mixed requests bypass persistent caches. They retain seat checks, grants and warning banners. Shared import and rendering code never writes chart data. Every request checks authorization before lookup. Client and proxy response caching stays disabled.
- **Updates.** Restart file-mode deployments to pick up new source paths. In CLI mode supply immutable versioned directories or ZIPs and send SIGHUP after switching deliveries. Changed cells get fresh keys. The complete catalogue fingerprint and portrayal revision invalidate tiles, including neighbors affected by labels or coverage changes. A late write remains tied to its original generation. Preserve the current source until outstanding requests finish. A bad update keeps the previous public catalogue. Existing access and S-63 suspension rules still apply.
- **Storage.** Files are disposable versioned binary records with bounded lengths and checksums. Successful writes publish by same-directory rename. One writer accounts for temporary space and evicts least recently used entries, preferring cells and tiles over index records. Recency is process-local. Oversized records, low space, corruption or failed writes fall back to verified inputs. Invalid source data still fails validation. The disk budget cannot make a single cell fit an undersized RAM budget.

## Presentation and tile identity

The cache key includes the chart generation, renderer revision and assets, palette, full resolved presentation settings, effective UTC viewing date and tile coordinates. Ordered sets remove differences in list order. Two style names with the same effective values can share the same tile. The public tile record stores the contour and correction summary with the PNG so a hit supplies the same `X-ENC-Presentation` header.

Only settings matching a [configured or built-in profile](presentation-api.md) are eligible for disk tiles. Arbitrary overrides still use the public decoded-cell cache and can share identical concurrent renders. This limits the number of persistent variations from user input. A new UTC day selects new keys for profiles that follow today. Older entries leave through normal eviction.

Allow memory for temporary GDAL data, two feature sets during the first uncached review and per-draw depth indexes alongside the configured retained-cell budget. Keep enough room in that budget for each reviewed cell and its overlay.

## Verify cache correctness

Run `cargo test --release --locked` on Linux to check disk quotas, eviction, corruption recovery, tile identity and concurrent requests sharing one metatile draw. The [full Rust suite](offline-checks.md#repeat-from-a-source-checkout) also checks decoded chart data after restart and WMS and WMTS recovery when all render workers are busy.

For a comparison using a single server build, use the NOAA US5NY1AI edition 5 base and update 1. The [live test](../tests/live.py) copies the inputs to a temporary directory and creates a private 16 MiB disk cache. It checks the map during reload, then compares WMS and four concurrent WMTS requests against a RAM-only instance with tile sharing disabled. PNGs and `X-ENC-Presentation` reports must match on cold requests, warm reads and after restart. The test also checks that picks skip comparison, concurrent review draws share a single comparison and a restart reuses its result.

```sh
cargo build --release --locked
systemd-run --user --scope --quiet -p MemorySwapMax=0 \
  python3 tests/live.py --server target/release/enc-server \
  --noaa /fixtures/ENC_ROOT/US5NY1AI --hardened --cached
```

The [configured HTTP test](offline-checks.md#http-and-browser-checks) switches between the base and updated chart with enough RAM for one version. Revisiting the first view must reuse the decoded cell on disk and return the same map. For latency and throughput measurements, use the [capacity test](operations.md#capacity-acceptance) with representative site data.

## Historical NOAA cache benchmark

The original trial used the 14 November 2026 NOAA snapshot with 7,114 active cells. The table shows medians across five paired trials on RHEL 10 under WSL. The largest gains came from reusing previously cached data. First visits still require chart decoding, and the tile throughput figures reflect repeated loopback requests.

| Workload | Control | With optimization |
| --- | ---: | ---: |
| Restart to readiness | 24.953 s | 1.178 s |
| Reload to first updated map | 26.097 s | 1.850 s |
| WMS revisit p95 | 603.3 ms | 202.8 ms |
| WMTS with shared rendering | 44.4 tiles/s | 55.1 tiles/s |
| WMTS with persisted tiles | 55.1 tiles/s | 1,671.8 tiles/s |

The [benchmark archive](benchmarks/noaa-cache-2026-11-14.tar.gz) preserves the original report, workload manifest, raw measurements and paired scores. To check pixel hashes and reproduce the scores without downloading charts, run these commands from the repository root.

```sh
work=$(mktemp -d)
tar -xzf docs/benchmarks/noaa-cache-2026-11-14.tar.gz -C "$work"
python3 tests/score_cache.py "$work/noaa-cache" --csv "$work/replayed.csv"
cmp "$work/noaa-cache/pairs.csv" "$work/replayed.csv"
```

## Repeat the experiment

Use a dedicated scratch directory, Python 3 with Pillow, and the retained 14 November 2026 NOAA snapshot with 7,280 base files. The fixture expects 7,114 active cells and US5NY1AI edition 5, update 1. A different snapshot requires reviewing the fixture counts and changed map first.

```sh
cargo build --release --locked
work=$(mktemp -d)
root=/fixtures/noaa/ENC_ROOT
python3 tests/bench.py prepare --work "$work" --charts "$root"
python3 tests/bench.py all --work "$work" --charts "$root"
python3 tests/score_cache.py "$work/final" --csv "$work/pairs.csv"
```

`prepare` copies numbered inputs into scratch storage with one update withheld. The driver switches a private symlink for reloads. Do not modify the original delivery. Each arm uses an ephemeral loopback server. Each trial gets a separate store with its own 2 GiB limit. Allow space for the source copy, the retained trial stores and the 10 GiB reserve. Use a new work directory for a rerun. The driver retains evidence and scratch files so you can inspect them.

For individual runs replace `all` with `index`, `cells`, `tiles` or `combined`. Select one independent pair with `--pair 1` through `--pair 5`. Use `original --server /path/to/uncached/enc-server` for the pre-change control. Run each pair on the same CPU set, keeping concurrent pairs on separate physical cores. Restarting a process does not flush the OS file cache.

For supplementary four-client tests, keep a copy of the original executable. After preparing the same work directory run both commands below. The first checks reload under traffic and deliberate worker overload. The second compares five alternating rounds after the same New York view is resident in RAM. Both write results in the work directory under `final`. Run the scorer again to include them.

```sh
python3 tests/cache_load.py --work "$work" --original /path/to/uncached/enc-server
python3 tests/cache_load.py --work "$work" --original /path/to/uncached/enc-server --warm
```

For hardened HTTP checks add `--cached` to the [command-line regression](offline-checks.md#command-line-regression). The harness creates a temporary private store and grants the child write access there only. Repeat without `--cached` for strict mode.
