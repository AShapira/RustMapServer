#!/usr/bin/env python3
"""Build an indexed basemap from Overture or convert an existing build."""
import argparse
import hashlib
import json
import math
import multiprocessing
import os
import shutil
import sqlite3
import time
from uuid import uuid4
from collections import defaultdict
from concurrent import futures
from pathlib import Path
from urllib.parse import urlsplit

import numpy as np
import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq
import pyogrio
import shapely as sh
from dotenv import dotenv_values
from pyarrow import fs
from pyproj import Transformer

import basemap_divisions as divisions

FORMAT_VERSION = 1
# Scale denominator (inclusive lower bound), coverage simplification in degrees.
LEVELS = {"world": (100_000_000, .2), "coarse": (25_000_000, .05),
          "medium": (5_000_000, .01), "fine": (500_000, .001),
          "detailed": (100_000, .0002), "full": (0, 0)}
DEFAULT_LEVELS = ("world", "coarse", "medium", "fine", "detailed")
GEOGRAPHIC = "EPSG:4326"
MERCATOR = "EPSG:3857"
WEB_LATITUDE = divisions.WEB_LATITUDE
TILE = 2
COLS = 360 // TILE


def flag(value):
    if value.lower() not in ("true", "false"):
        raise ValueError("Expected true or false for S3 option")
    return value.lower() == "true"


def storage(uri, env):
    if not uri.startswith(("s3://", "s3a://")):
        return fs.LocalFileSystem(), Path(uri).resolve().as_posix()
    loc = urlsplit(uri)
    if not loc.hostname or loc.username or loc.query or loc.fragment or loc.port:
        raise ValueError("Use a bucket and prefix without credentials in the source URI")
    access, secret = env.get("S3_ACCESS_KEY"), env.get("S3_SECRET_KEY")
    if bool(access) != bool(secret):
        raise ValueError("S3_ACCESS_KEY and S3_SECRET_KEY must be supplied together")
    endpoint = env.get("S3_ENDPOINT") or ""
    parsed = urlsplit(endpoint if "://" in endpoint else "//" + endpoint)
    if parsed.username or parsed.path.strip("/") or parsed.query or parsed.fragment:
        raise ValueError("S3_ENDPOINT must contain only scheme, host and optional port")
    ssl = flag(env.get("S3_SSL_ENABLED", str(parsed.scheme != "http")))
    scheme = "https" if ssl else "http"
    if parsed.scheme and parsed.scheme != scheme:
        raise ValueError("S3_ENDPOINT conflicts with S3_SSL_ENABLED")
    client = fs.S3FileSystem(
        access_key=access or None, secret_key=secret or None,
        session_token=(env.get("S3_SESSION_TOKEN") or None) if access else None,
        endpoint_override=parsed.netloc or None, region=env.get("S3_REGION") or None,
        scheme=scheme, force_virtual_addressing=not flag(env.get("S3_PATH_STYLE_ACCESS", "true")))
    return client, (loc.netloc + loc.path).rstrip("/")


def inputs(client, root, theme="base"):
    kinds = ("land", "water") if theme == "base" else ("division", "division_boundary", "division_area")
    for kind in kinds:
        prefix = f"{root}/theme={theme}/type={kind}"
        files = sorted((f for f in client.get_file_info(fs.FileSelector(prefix, recursive=True))
                        if f.is_file and f.path.endswith(".parquet")), key=lambda f: f.path)
        if not files:
            raise ValueError(f"Missing GeoParquet partitions for {theme}/{kind}")
        for f in files:
            yield kind, f.path, f.size, f.mtime_ns


def selected(batch, kind, min_lake, min_width):
    """Screen with scalar columns before decoding WKB. Never buffer lines."""
    sub = batch.column("subtype")
    if kind == "land":
        keep = pc.and_(pc.equal(sub, "land"), pc.equal(batch.column("class"), "land"))
    else:
        keep = pc.is_in(sub, value_set=pa.array(["lake", "reservoir", "water", "river"]))
    batch = batch.filter(keep)
    if not len(batch):
        return []
    if kind == "water":
        bbox = batch.column("bbox")
        width = (bbox.field("xmax").to_numpy() - bbox.field("xmin").to_numpy()) * 111.32
        height = (bbox.field("ymax").to_numpy() - bbox.field("ymin").to_numpy()) * 111.32
        river = pc.equal(batch.column("subtype"), "river").to_numpy(zero_copy_only=False)
        batch = batch.filter(river | (width * height >= min_lake))
    shapes = sh.from_wkb(batch.column("geometry").to_numpy(zero_copy_only=False))
    polygons = np.isin(sh.get_type_id(shapes), [3, 6])
    if kind == "water":
        river = pc.equal(batch.column("subtype"), "river").to_numpy(zero_copy_only=False)[polygons]
        shapes = shapes[polygons]
        # Approximate metric area and hydraulic width in each feature's local plane.
        bounds = sh.bounds(shapes)
        cos = np.cos(np.deg2rad((bounds[:, 1] + bounds[:, 3]) / 2))
        area = sh.area(shapes) * 111.32**2 * cos
        width_m = 2000 * area / np.maximum(sh.length(shapes) * 111.32 * np.sqrt(cos), 1e-12)
        shapes = shapes[np.where(river, width_m >= min_width, area >= min_lake)]
    elif not polygons.all():
        raise ValueError("Non-polygon physical land record")
    if not sh.is_valid(shapes).all() or sh.is_empty(shapes).any():
        raise ValueError(f"Invalid {kind} polygon")
    return shapes


def tile_box(i):
    x, y = (i % COLS) * TILE - 180, (i // COLS) * TILE - 90
    return sh.box(x, y, x + TILE, y + TILE)


def pieces(shapes):
    """Partition by exact bounds. Most source features belong to one tile."""
    if not len(shapes):
        return
    bounds = sh.bounds(shapes)
    if (np.abs(bounds) > [180, 90, 180, 90]).any():
        raise ValueError("Expected longitude/latitude coordinates")
    lo = np.floor((bounds[:, :2] + [180, 90]) / TILE).astype(int)
    hi = np.ceil((bounds[:, 2:] + [180, 90]) / TILE).astype(int) - 1
    inside = np.all(lo == hi, axis=1)
    ids = lo[:, 0] + lo[:, 1] * COLS
    yield from zip(ids[inside].tolist(), sh.to_wkb(shapes[inside]))
    for geom, (x0, y0), (x1, y1) in zip(shapes[~inside], lo[~inside], hi[~inside]):
        for y in range(y0, y1 + 1):
            for x in range(x0, x1 + 1):
                idx = int(y * COLS + x)
                part = geom.intersection(tile_box(idx))
                if part.area:
                    yield idx, part.wkb


def parquet(src, path):
    data = pq.ParquetFile(src, pre_buffer=False)
    geo = json.loads((data.schema_arrow.metadata or {}).get(b"geo", b"{}"))
    geom = geo.get("columns", {}).get("geometry", {})
    if geom.get("encoding") != "WKB" or (geom.get("crs") and
            str(geom["crs"].get("id", {}).get("code")) not in ("4326", "CRS84")):
        raise ValueError(f"Expected longitude/latitude GeoParquet WKB in {path}")
    return data


def stage_file(client, item, folder, args):
    kind, path, size, stamp = item
    signature = [1, path, size, stamp, TILE, args.min_lake_km2, args.min_river_width_m]
    if args.endpoint:
        signature.append(args.endpoint)
    key = hashlib.sha256(json.dumps(signature).encode()).hexdigest()
    name = folder / (key + ".sqlite")
    if not name.exists():
        tmp = name.with_suffix(f".{uuid4().hex}.partial")
        with client.open_input_file(path) as src, sqlite3.connect(tmp) as db:
            data = parquet(src, path)
            db.execute("PRAGMA journal_mode=OFF")
            db.execute("CREATE TABLE parts(tile INTEGER, geom BLOB)")
            for batch in data.iter_batches(batch_size=16384, use_threads=False,
                                           columns=["subtype", "class", "bbox", "geometry"]):
                shapes = selected(batch, kind, args.min_lake_km2, args.min_river_width_m)
                db.executemany("INSERT INTO parts VALUES (?,?)", pieces(shapes))
            db.execute("CREATE INDEX by_tile ON parts(tile)")
        db.close()
        tmp.replace(name)
    with sqlite3.connect(name) as db:
        return name, kind, dict(db.execute("SELECT tile,count(*) FROM parts GROUP BY tile"))


def stage(args, client, files, folder):
    folder.mkdir(parents=True, exist_ok=True)
    tiles = {}
    with futures.ThreadPoolExecutor(args.workers) as pool:
        jobs = [pool.submit(stage_file, client, item, folder, args) for item in files]
        for number, job in enumerate(futures.as_completed(jobs), 1):
            path, kind, counts = job.result()
            for tid in counts:
                tiles.setdefault(tid, []).append((kind, str(path)))
            print(f"Selected {number}/{len(files)} {kind} {sum(counts.values())} pieces", flush=True)
    return {k: sorted(v) for k, v in sorted(tiles.items())}


def options():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", help="Release directory, s3:// or s3a:// prefix, or a local "
                                   "GeoPackage previously created by this utility")
    p.add_argument("--env-file", type=Path)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--crs", type=str.upper, choices=[MERCATOR, GEOGRAPHIC], default=MERCATOR,
                   help="Output CRS (default %(default)s). Use EPSG:4326 for polar coverage.")
    p.add_argument("--scratch", type=Path)
    p.add_argument("--workers", type=int, default=4)
    p.add_argument("--with-divisions", action="store_true",
                   help="Include land and maritime borders, territorial limits, country names and major cities")
    p.add_argument("--reuse-land", type=Path, metavar="GPKG",
                   help="Reuse matching land levels from a local build of the same Overture release")
    p.add_argument("--perspective", type=str.upper, metavar="CC",
                   help="Use a two-letter country perspective for Overture Divisions")
    p.add_argument("--min-lake-km2", type=float, help="Overture lake area cutoff (default 10)")
    p.add_argument("--min-river-width-m", type=float, help="Overture river width cutoff (default 100)")
    p.add_argument("--levels", default=",".join(DEFAULT_LEVELS),
                   help="Comma-separated levels to keep (default %(default)s). "
                        "Add full to include unsimplified geometry at close zooms.")
    args = p.parse_args()
    env = {**(dotenv_values(args.env_file, interpolate=False) if args.env_file else {}), **os.environ}
    env = {k: v for k, v in env.items() if v is not None}
    uri, local = env.get("OVERTURE_RELEASE_URI"), env.get("OVERTURE_RELEASE_DIR")
    # The Sedona demo may point URI at the container mount and DIR at the host.
    if local and uri and not uri.startswith(("s3://", "s3a://")) and not Path(uri).exists():
        uri = local
    args.source = args.source or uri or local
    if not args.source:
        p.error("Specify --source or OVERTURE_RELEASE_URI")
    if args.env_file and not args.env_file.is_file():
        p.error("Missing --env-file")
    args.package = (not args.source.startswith(("s3:", "s3a:"))
                    and Path(args.source).suffix.lower() == ".gpkg")
    if args.with_divisions and args.package:
        p.error("Build divisions from an Overture release. Repacking preserves existing layers.")
    if args.reuse_land and not args.with_divisions:
        p.error("--reuse-land requires an Overture release and --with-divisions")
    if args.perspective is not None and not (args.with_divisions and len(args.perspective) == 2
                                             and args.perspective.isascii() and args.perspective.isalpha()):
        p.error("--perspective requires --with-divisions and a two-letter country code")
    if args.package and (args.min_lake_km2 is not None or args.min_river_width_m is not None):
        p.error("Water thresholds can only be changed when building from Overture")
    if args.min_lake_km2 is None:
        args.min_lake_km2 = 10
    if args.min_river_width_m is None:
        args.min_river_width_m = 100
    if not 1 <= args.workers <= 64 or not all(math.isfinite(v) and v >= 0 for v in
                                              (args.min_lake_km2, args.min_river_width_m)):
        p.error("Expected 1..64 workers and nonnegative water thresholds")
    levels = {name.strip() for name in args.levels.split(",")}
    if not levels <= LEVELS.keys():
        p.error("Select one or more levels from " + ",".join(LEVELS))
    args.levels = {k: v for k, v in LEVELS.items() if k in levels}
    # Cover the whole scale range without changing the simplification tolerance.
    finest = next(reversed(args.levels))
    args.levels[finest] = (0, args.levels[finest][1])
    args.scratch = args.scratch or args.output.parent / ".basemap-scratch"
    args.endpoint = env.get("S3_ENDPOINT") if args.source.startswith(("s3:", "s3a:")) else None
    args.release = env.get("OVERTURE_RELEASE") or args.source.rstrip("/").split("/")[-1]
    return args, env


def polygons(g):
    # An intersection at a tile boundary can also yield lines and points.
    if g.geom_type == "Polygon":
        return sh.MultiPolygon([g]) if not g.is_empty else sh.MultiPolygon()
    if g.geom_type == "MultiPolygon":
        return g
    if g.geom_type == "GeometryCollection":
        return sh.MultiPolygon([p for part in g.geoms for p in polygons(part).geoms])
    return sh.MultiPolygon()


def subdivide(g, depth=0):
    """Keep one intricate estuary from dominating every nearby R-tree lookup."""
    if g.is_empty:
        return
    if sh.get_num_coordinates(g) <= 32000 or depth >= 12:
        yield g
        return
    w, s, e, n = g.bounds
    if e - w > n - s:
        cuts = [(w, s, (w + e) / 2, n), ((w + e) / 2, s, e, n)]
    else:
        cuts = [(w, s, e, (s + n) / 2), (w, (s + n) / 2, e, n)]
    for b in cuts:
        yield from subdivide(polygons(g.intersection(sh.box(*b))), depth + 1)


def small_parts(g, box, threshold):
    parts = sh.get_parts(g)
    bounds = sh.bounds(parts)
    w, s, e, n = box.bounds
    # Never remove one side of a polygon split across a partition.
    tiny = ((sh.area(parts) < threshold) & (bounds[:, 0] > w) & (bounds[:, 2] < e)
            & (bounds[:, 1] > s) & (bounds[:, 3] < n))
    return parts[~tiny], parts[tiny]


def generalize(land, water, box, tolerance):
    if water.is_empty:
        return land
    # The second geometry is the complement of the first. Only the shared
    # shoreline can move, so independently processed tiles meet exactly.
    pair = sh.coverage_simplify([land, water], tolerance, simplify_boundary=False)
    if not sh.coverage_is_valid(pair):
        raise ValueError("Generalized coverage lost shared edges")
    if tolerance < .01:
        return polygons(pair[0])
    keep, _ = small_parts(pair[0], box, tolerance**2 / 4)
    _, holes = small_parts(pair[1], box, tolerance**2 / 4)
    if len(holes):
        return polygons(sh.disjoint_subset_union_all(np.concatenate([keep, holes])))
    return sh.MultiPolygon(keep)


def dissolve(parts):
    return sh.disjoint_subset_union_all(parts) if len(parts) > 1 else parts[0]


def build_tile(tid, sources, levels):
    groups = {"land": [], "water": []}
    for kind, path in sources:
        with sqlite3.connect(Path(path).as_uri() + "?mode=ro&immutable=1", uri=True) as db:
            groups[kind].extend(row[0] for row in db.execute(
                "SELECT geom FROM parts WHERE tile=?", (tid,)))
        db.close()
    if not groups["land"]:
        return {}
    box = tile_box(tid)
    land = dissolve(sh.from_wkb(groups["land"]))
    if groups["water"]:
        land = land.difference(dissolve(sh.from_wkb(groups["water"])))
    land = polygons(land)
    if land.is_empty:
        return {}
    full = land
    water = polygons(box.difference(land))
    if not land.is_valid:
        raise ValueError("Invalid land polygon")
    if not sh.coverage_is_valid([land, water]):
        # Nearly coincident clipped edges sometimes leave a microscopic sliver.
        # Snap only the generalization input and retain the source for land_full.
        land = polygons(sh.set_precision(land, 1e-10))
        water = polygons(box.difference(land))
        if not land.is_valid or not sh.coverage_is_valid([land, water]):
            raise ValueError("Invalid land and water coverage")
    rows = {}
    for name, (_, tol) in levels.items():
        shape = generalize(land, water, box, tol) if tol else full
        if not shape.is_valid:
            raise ValueError(f"Invalid {name} polygon")
        rows[name] = [(tid, int(sh.get_num_coordinates(p)), p.wkb) for p in subdivide(shape)]
    return rows


def prune(land, box, min_area):
    # Fill small holes, including islands within them. Inspect exterior area to
    # avoid dropping a narrow land bridge that encloses a large inland lake.
    parts = sh.get_parts(land)
    shells = sh.get_exterior_ring(parts)
    w, s, e, n = box.bounds
    bounds = sh.bounds(parts)
    inside = ((bounds[:, 0] > w) & (bounds[:, 2] < e)
              & (bounds[:, 1] > s) & (bounds[:, 3] < n))
    parts = parts[(sh.area(sh.polygons(shells)) >= min_area) | ~inside]
    if len(parts) == 0:
        return sh.MultiPolygon()
    rings, indices = sh.get_rings(parts, return_index=True)
    keep = (sh.area(sh.polygons(rings)) >= min_area) | np.r_[True, indices[1:] != indices[:-1]]
    return sh.MultiPolygon(sh.polygons(rings[keep], indices=indices[keep]))

# Merge 10 x 10 partitions for the two smallest-scale layers. At these
# scales the seams alone can otherwise cost more than the visible coastline.
BLOCK = 10


def overview_block(item):
    (level, tid), parts = item
    end = tid + (BLOCK - 1) * (COLS + 1)
    box = sh.box(*tile_box(tid).bounds[:2], *tile_box(end).bounds[2:])
    tolerance = LEVELS[level][1]
    land = polygons(sh.union_all(sh.from_wkb(parts)))
    land = prune(land, box, tolerance**2 / 4)
    if land.is_empty:
        return level, []
    water = polygons(box.difference(land))
    if not water.is_empty:
        land = polygons(sh.coverage_simplify([land, water], tolerance / 2,
                                              simplify_boundary=False)[0])
    if not land.is_valid:
        raise ValueError(f"Invalid {level} block {tid}")
    return level, [(tid, int(sh.get_num_coordinates(p)), p.wkb) for p in subdivide(land)]


def write_arrow(path, layer, table, crs, append=False):
    pyogrio.write_arrow(table, path, layer=layer, driver="GPKG",
                        geometry_type="MultiPolygon", geometry_name="geom", crs=crs,
                        append=append,
                        layer_options={"SPATIAL_INDEX": "YES", "GEOMETRY_NAME": "geom"})


class Writer:
    """Project only finished polygons so all output CRSs share geographic checkpoints."""
    def __init__(self, path, level, crs, source_crs=GEOGRAPHIC):
        self.path = path
        self.layer = "land_" + level
        self.crs = crs
        self.transformer = (Transformer.from_crs(source_crs, crs, always_xy=True)
                            if source_crs != crs else None)
        self.count = self.vertices = self.buffered = 0
        self.repaired = self.clipped = 0
        self.batch = []

    def add(self, rows):
        for tid, count, wkb in rows:
            self.batch.append((tid, count, wkb))
            self.buffered += len(wkb)
        if self.buffered >= 8 * 1024**2 or len(self.batch) >= 2048:
            self.flush()

    def flush(self):
        if not self.batch:
            return
        tids, counts, blobs = zip(*self.batch)
        self.write(pa.array(tids, type=pa.int32()), pa.array(blobs, type=pa.binary()), sum(counts))
        self.buffered = 0
        self.batch.clear()

    def write(self, ids, blobs, vertices):
        if self.transformer:
            shapes = sh.from_wkb(blobs.to_numpy(zero_copy_only=False))
            if self.crs == MERCATOR:
                # Intersect polygons, never clamp individual vertices at the poles.
                window = sh.box(-180, -WEB_LATITUDE, 180, WEB_LATITUDE)
                bounds = sh.bounds(shapes)
                polar = (bounds[:, 1] < -WEB_LATITUDE) | (bounds[:, 3] > WEB_LATITUDE)
                for i in np.flatnonzero(polar):
                    shapes[i] = polygons(shapes[i].intersection(window))
                self.clipped += int(polar.sum())
            shapes = sh.transform(shapes, self.transformer.transform, interleaved=False)
            # A nonlinear transform can cross straight edges or collapse tiny rings.
            for i in np.flatnonzero(~sh.is_valid(shapes)):
                shapes[i] = polygons(sh.make_valid(shapes[i], method="structure", keep_collapsed=False))
                self.repaired += 1
            keep = ~sh.is_empty(shapes)
            if not keep.any():
                return
            ids = ids.filter(keep)
            shapes = shapes[keep]
            blobs = pa.array(sh.to_wkb(shapes), type=pa.binary())
            vertices = int(sh.get_num_coordinates(shapes).sum())
        table = pa.table({"tile_id": ids, "geom": blobs})
        write_arrow(self.path, self.layer, table, self.crs, append=bool(self.count))
        self.count += len(ids)
        self.vertices += vertices

    def stats(self, minimum, tolerance):
        self.flush()
        if not self.count:
            raise ValueError(f"No land in {self.layer} within the output CRS")
        return {"rows": self.count, "vertices": self.vertices, "min_scale": minimum,
                "tolerance": tolerance, "clipped_rows": self.clipped, "repaired_rows": self.repaired}


def checkpoint(tid, sources, levels, directory):
    # The filename includes the source partition fingerprints and rendering parameters.
    signature = json.dumps([1, sources, levels]).encode()
    path = directory / f"{tid}-{hashlib.sha256(signature).hexdigest()}.arrow"
    if path.exists():
        return path
    rows = build_tile(tid, sources, levels)
    records = [(key, count, wkb) for key, parts in rows.items() for _, count, wkb in parts]
    schema = pa.schema([("level", pa.string()), ("vertices", pa.int64()), ("wkb", pa.binary())])
    table = pa.Table.from_arrays([pa.array([r[i] for r in records], type=field.type)
                                  for i, field in enumerate(schema)], schema=schema)
    tmp = path.with_suffix(f".{uuid4().hex}.partial")
    with pa.ipc.new_file(str(tmp), schema, options=pa.ipc.IpcWriteOptions(compression="zstd", use_threads=False)) as writer:
        writer.write_table(table)
    tmp.replace(path)
    return path


def write_layers(path, args, tiles):
    writers = {name: Writer(path, name, args.crs) for name in args.levels}
    directory = args.scratch / "tiles"
    directory.mkdir(exist_ok=True)
    paths, failed = {}, []
    # GEOS and Python spend appreciable time holding the interpreter lock
    # in dense archipelagos. Children read local checkpoints, never the S3 client.
    with futures.ProcessPoolExecutor(args.workers, mp_context=multiprocessing.get_context("spawn")) as pool:
        jobs = {pool.submit(checkpoint, tid, sources, args.levels, directory): tid
                for tid, sources in tiles.items() if any(k == "land" for k, _ in sources)}
        for i, job in enumerate(futures.as_completed(jobs), 1):
            tid = jobs[job]
            try:
                paths[tid] = job.result()
            except (ValueError, sh.errors.GEOSException) as exc:
                print(f"Tile {tid}: {exc}", flush=True)
                failed.append(tid)
            if i % 200 == 0:
                print(f"Processed {i}/{len(jobs)} tiles", flush=True)
    if failed:
        raise RuntimeError(f"Failed processing tiles {failed}")
    print("Writing indexed layers", flush=True)
    blocks = defaultdict(list)
    for tid, cache in sorted(paths.items()):
        with pa.ipc.open_file(str(cache)) as reader:
            for record in reader.read_all().to_pylist():
                name = record["level"]
                if name in ("world", "coarse"):
                    x, y = tid % COLS, tid // COLS
                    origin = (y - y % BLOCK) * COLS + x - x % BLOCK
                    blocks[name, origin].append(record["wkb"])
                else:
                    writers[name].add([(tid, record["vertices"], record["wkb"])])
    with futures.ThreadPoolExecutor(args.workers) as pool:
        for name, rows in pool.map(overview_block, blocks.items()):
            writers[name].add(rows)
    return {w.layer: w.stats(*args.levels[k]) for k, w in writers.items()}


def package_metadata(source):
    with sqlite3.connect(source.as_uri() + "?mode=ro", uri=True) as db:
        try:
            report = json.loads(db.execute("SELECT metadata FROM basemap_metadata").fetchone()[0])
        except (sqlite3.OperationalError, TypeError, ValueError) as exc:
            raise ValueError("Expected a GeoPackage created by build_basemap.py") from exc
    if report.get("format_version") != FORMAT_VERSION:
        raise ValueError("Unsupported basemap format. Rebuild from Overture.")
    return report


def copy_land(source, path, levels, crs, report):
    """Stream the selected WKB into a new file and rebuild its spatial indexes."""
    selected = {}
    for name, (minimum, _) in levels.items():
        layer = "land_" + name
        if layer not in report["layers"]:
            raise ValueError(f"Source package lacks {layer}")
        original = report["layers"][layer]
        with pyogrio.open_arrow(source, layer=layer, use_pyarrow=True, batch_size=64) as (meta, reader):
            src = meta["crs"]
            if src not in (GEOGRAPHIC, MERCATOR):
                raise ValueError(f"Unsupported source CRS for {layer}: {src}")
            print(f"Writing {layer} ({src} -> {crs})", flush=True)
            if src == crs:
                write_arrow(path, layer, reader, crs)
                selected[layer] = dict(original, min_scale=minimum)
            else:
                writer = Writer(path, name, crs, src)
                for batch in reader:
                    writer.write(batch.column("tile_id"), batch.column("geom"), None)
                selected[layer] = writer.stats(minimum, original["tolerance"])
    return selected


def copy_levels(source, path, levels, crs):
    report = package_metadata(source)
    report["layers"] = copy_land(source, path, levels, crs, report)
    if report["divisions"]:
        report["divisions"] = divisions.copy(source, path, levels, crs)
    return report


def validate(path, layers, crs):
    with sqlite3.connect(path.as_uri() + "?mode=ro", uri=True) as db:
        if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
            raise ValueError("GeoPackage integrity check failed")
        for layer, expected in layers.items():
            spec = db.execute("SELECT column_name, geometry_type_name, srs_id "
                              "FROM gpkg_geometry_columns WHERE table_name=?", (layer,)).fetchone()
            if spec != ("geom", divisions.geometry_type(layer).upper(), int(crs.split(":")[1])):
                raise ValueError(f"Unexpected geometry column for {layer}")
            count = db.execute(f'SELECT count(*) FROM "rtree_{layer}_geom"').fetchone()[0]
            if count != expected["rows"] or not count:
                raise ValueError(f"Missing or incomplete spatial index for {layer}")
            vertices = rows = 0
            with pyogrio.open_arrow(path, layer=layer, use_pyarrow=True, batch_size=64) as (_, reader):
                for batch in reader:
                    geoms = sh.from_wkb(batch.column("geom").to_numpy(zero_copy_only=False))
                    if not sh.is_valid(geoms).all() or sh.is_empty(geoms).any():
                        raise ValueError(f"Invalid stored geometry in {layer}")
                    rows += len(geoms)
                    vertices += int(sh.get_num_coordinates(geoms).sum())
            if vertices != expected["vertices"] or rows != count:
                raise ValueError(f"Read-back mismatch for {layer}")
        # DBSTAT is optional in SQLite. Report allocated pages, including overflow
        # pages and the three backing tables of each R-tree, when available.
        if ("dbstat",) in db.execute("PRAGMA module_list").fetchall():
            sizes = dict(db.execute("SELECT name, sum(pgsize) FROM dbstat GROUP BY name"))
            for layer, stats in layers.items():
                index = sum(size for name, size in sizes.items()
                            if name.startswith(f"rtree_{layer}_geom_"))
                stats.update(bytes=sizes[layer] + index, index_bytes=index)


def build_release(args, env, tmp):
    client, root = storage(args.source, env)
    if args.reuse_land:
        source = args.reuse_land.resolve()
        prior = package_metadata(source)
        for key in ("release", "crs", "min_lake_km2", "min_river_width_m"):
            if prior[key] != getattr(args, key):
                raise ValueError(f"Cannot reuse land with a different {key}")
        for level, (_, tolerance) in args.levels.items():
            if prior["layers"].get("land_" + level, {}).get("tolerance") != tolerance:
                raise ValueError(f"Cannot reuse missing or incompatible land_{level}")
    else:
        args.scratch = args.scratch.resolve()
        args.scratch.mkdir(parents=True, exist_ok=True)
        files = list(inputs(client, root))
    extra = list(inputs(client, root, "divisions")) if args.with_divisions else []

    def batches(kind, columns):
        for source, path, _, _ in extra:
            if source == kind:
                with client.open_input_file(path) as src:
                    data = parquet(src, path)
                    if kind == "division_area":
                        # Most polygons describe local administrative units.
                        # Avoid reading those geometry groups from object storage.
                        kinds = pa.array(sorted(divisions.CAPITAL_OF))
                        for group in range(data.num_row_groups):
                            subtypes = data.read_row_group(group, columns=["subtype"])["subtype"]
                            keep = pc.is_in(subtypes, value_set=kinds)
                            if pc.any(keep).as_py():
                                table = data.read_row_group(group, columns=columns, use_threads=False)
                                yield from table.filter(keep).to_batches()
                    else:
                        yield from data.iter_batches(batch_size=2048 if kind == "division_boundary" else 32768,
                                                     columns=columns, use_threads=False)

    attribution = "Overture Maps · © OpenStreetMap contributors (ODbL)"
    if extra:
        print("Building country borders, territorial limits, cities and country names", flush=True)
        overlay = divisions.build(tmp, batches, args)
        print("Divisions", overlay, flush=True)
        attribution += " · Divisions contributors include geoBoundaries, Esri Community Maps and LINZ (CC BY 4.0)"
    else:
        overlay = {}
    if args.reuse_land:
        layers = copy_land(source, tmp, args.levels, args.crs, prior)
    else:
        print(f"Reading {len(files)} partitions ({sum(i[2] for i in files)/2**30:.2f} GiB). "
              f"Scratch available {shutil.disk_usage(args.scratch).free/2**30:.2f} GiB")
        tiles = stage(args, client, files, args.scratch)
        print(f"Building {len(tiles)} tiles")
        layers = write_layers(tmp, args, tiles)
    return {"format_version": FORMAT_VERSION, "release": args.release,
            "layers": layers, "divisions": overlay,
            "perspective": args.perspective,
            "min_lake_km2": args.min_lake_km2, "min_river_width_m": args.min_river_width_m,
            "tile_degrees": TILE, "attribution": attribution}


def main():
    args, env = options()
    if sh.geos_version < (3, 12, 0):
        raise RuntimeError("GEOS 3.12 or later is required")
    start = time.monotonic()
    out = args.output.resolve()
    if out.suffix != ".gpkg" or out.exists() or out.with_suffix(".json").exists():
        raise ValueError("Choose a new .gpkg output path")
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_name(out.stem + ".partial.gpkg")
    if tmp.exists():
        raise FileExistsError(f"Previous staging file exists, move aside before retrying: {tmp}")
    # Readers only see the final package once the complete staging file passes validation.
    if args.package:
        report = copy_levels(Path(args.source).resolve(), tmp, args.levels, args.crs)
    else:
        report = build_release(args, env, tmp)
    report["crs"] = args.crs
    with sqlite3.connect(tmp) as db:
        db.execute("CREATE TABLE basemap_metadata (id INTEGER PRIMARY KEY, metadata TEXT)")
        db.execute("INSERT INTO basemap_metadata(metadata) VALUES (?)", (json.dumps(report),))
    db.close()
    print("Validating", report["layers"], flush=True)
    validate(tmp, {**report["layers"], **report["divisions"]}, args.crs)
    with tmp.open("rb") as handle:
        report["sha256"] = hashlib.file_digest(handle, "sha256").hexdigest()
    report.update(bytes=tmp.stat().st_size, seconds=round(time.monotonic() - start, 2))
    tmp.rename(out)
    out.with_suffix(".json").write_text(json.dumps(report, indent=2) + "\n")
    if tuple(args.levels) != DEFAULT_LEVELS:
        print("Server YAML when the file is placed directly under charts_root:")
        print(f"overview:\n  coastline: {json.dumps(out.name)}\n  levels:")
        for layer, info in report["layers"].items():
            print(f"    - {{layer: {layer}, min_scale: {info['min_scale']}}}")
    print(json.dumps(report))


if __name__ == "__main__":
    main()
