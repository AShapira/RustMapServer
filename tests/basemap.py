"""Small, offline Overture fixture and optional service checks. See docs/basemap.md."""
import argparse
import json
import math
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq
import pyogrio
import shapely as sh
from configured import serve
from live import fetch, png, tile
from pyproj import Transformer

BUILDER = Path(__file__).resolve().parents[1] / "tools/build_basemap.py"


def fixture(root):
    def write(kind, records):
        folder = root / "theme=base" / ("type=" + kind)
        folder.mkdir(parents=True)
        table = pa.Table.from_pylist([
            {"subtype": subtype, "class": subtype, "geometry": shape.wkb,
             "bbox": dict(zip(("xmin", "ymin", "xmax", "ymax"), shape.bounds))}
            for subtype, shape in records
        ])
        geo = {"version": "1.1.0", "primary_column": "geometry",
               "columns": {"geometry": {"encoding": "WKB", "geometry_types": []}}}
        pq.write_table(table.replace_schema_metadata({"geo": json.dumps(geo)}), folder / "a.parquet")

    write("land", [("land", sh.box(-1, -1, 2, 1)), ("land", sh.box(3, .2, 3.5, .8)),
                   ("land", sh.box(-180, 40, -179, 41)), ("land", sh.box(179.5, 40, 180, 41)),
                   ("land", sh.box(30, 84, 32, 89)), ("land", sh.box(30, -90, 32, -84)),
                   ("desert", sh.box(4, 0, 5, 1))])
    write("water", [("lake", sh.box(-.4, -.4, .4, .4)),
                    ("river", sh.box(1, -.8, 1.02, .8)),
                    ("lake", sh.box(.60, .60, .601, .601)),
                    ("river", sh.LineString([(1.5, 0), (1.5, 1)]))])


def check_package(package, *, full=False, epsg=3857, clipped=True):
    stats = json.loads(package.with_suffix(".json").read_text())
    assert stats["crs"] == f"EPSG:{epsg}"
    expected = ["land_world", "land_coarse", "land_medium", "land_fine", "land_detailed"]
    if full:
        expected.append("land_full")
        assert stats["layers"]["land_full"]["tolerance"] == 0
    assert list(stats["layers"]) == expected
    assert stats["layers"]["land_detailed"]["min_scale"] == (100000 if full else 0)
    assert stats["layers"]["land_detailed"]["tolerance"] == .0002
    with sqlite3.connect(package) as db:
        assert set(db.execute("SELECT table_name, srs_id FROM gpkg_geometry_columns")) == {
            (n, epsg) for n in expected}
        assert json.loads(db.execute("SELECT metadata FROM basemap_metadata").fetchone()[0])["crs"] == stats["crs"]
        for name, info in stats["layers"].items():
            assert db.execute(f"SELECT count(*) FROM rtree_{name}_geom").fetchone()[0] == info["rows"]
            if ("dbstat",) in db.execute("PRAGMA module_list").fetchall():
                assert 0 < info["index_bytes"] < info["bytes"] <= stats["bytes"]
            land = sh.union_all(sh.from_wkb(pyogrio.raw.read(package, layer=name)[2]))
            if epsg == 3857:
                assert math.isclose(land.bounds[3], math.pi * 6378137)
                assert math.isclose(land.bounds[1], -math.pi * 6378137)
                land = sh.transform(land, Transformer.from_crs(3857, 4326, always_xy=True).transform,
                                    interleaved=False)
            assert land.contains(sh.Point(31, 85)) and land.contains(sh.Point(31, -85))
            assert land.contains(sh.Point(31, 88)) != clipped
            assert land.contains(sh.Point(31, -88)) != clipped
            assert land.is_valid and not land.contains(sh.Point(0, 0))
            assert land.contains(sh.Point(3.25, .5)) and not land.contains(sh.Point(4.5, .5))
            if name == "land_full":
                assert not land.contains(sh.Point(1.01, 0))
                assert land.contains(sh.Point(.6005, .6005))
                local = land.intersection(sh.box(-2, -2, 6, 2))
                assert local.equals(sh.union_all([sh.box(-1, -1, 2, 1), sh.box(3, .2, 3.5, .8)])
                                    .difference(sh.box(-.4, -.4, .4, .4))
                                    .difference(sh.box(1, -.8, 1.02, .8)))


def check_levels(root):
    original = root / "all.gpkg"
    subprocess.run([sys.executable, BUILDER, "--source", root / "release", "--output", original,
                    "--crs", "EPSG:4326", "--levels", "world,coarse,medium,fine,detailed,full"],
                   check=True, stdout=subprocess.DEVNULL)
    check_package(original, full=True, epsg=4326, clipped=False)
    # Simulate a legacy package, which only identifies the CRS in GeoPackage tables.
    with sqlite3.connect(original) as db:
        metadata = json.loads(db.execute("SELECT metadata FROM basemap_metadata").fetchone()[0])
        del metadata["crs"]
        db.execute("UPDATE basemap_metadata SET metadata=?", (json.dumps(metadata),))
    compact = root / "compact.gpkg"
    subprocess.run([sys.executable, BUILDER, "--source", original, "--output", compact],
                   check=True, stdout=subprocess.DEVNULL)
    check_package(compact)
    restored = root / "restored.gpkg"
    subprocess.run([sys.executable, BUILDER, "--source", compact, "--output", restored,
                    "--crs", "EPSG:4326"], check=True, stdout=subprocess.DEVNULL)
    check_package(restored, epsg=4326)
    for source, output, levels, crs in [
        (compact, "repacked", "world,detailed", "EPSG:3857"),
        (original, "retained", "world,full", "EPSG:4326"),
    ]:
        package = root / (output + ".gpkg")
        subprocess.run([sys.executable, BUILDER, "--source", source, "--output", package,
                        "--crs", crs, "--levels", levels], check=True, stdout=subprocess.DEVNULL)
        names = ["land_" + level for level in levels.split(",")]
        stats = json.loads(package.with_suffix(".json").read_text())
        assert list(stats["layers"]) == names
        assert stats["layers"][names[-1]]["min_scale"] == 0
        assert stats["layers"][names[-1]]["tolerance"] == (0 if "land_full" in names else .0002)
        with sqlite3.connect(package) as db:
            assert set(db.execute("SELECT table_name FROM gpkg_geometry_columns")) == {(n,) for n in names}
            metadata = json.loads(db.execute("SELECT metadata FROM basemap_metadata").fetchone()[0])
            assert metadata["layers"][names[-1]]["min_scale"] == 0
            db.execute("ATTACH DATABASE ? AS original", (str(source),))
            for name in names:
                # Compare every stored geometry byte, including GeoPackage headers.
                same = db.execute(f"SELECT count(*) FROM main.{name} AS a JOIN original.{name} AS b "
                                  "ON a.fid=b.fid AND a.tile_id=b.tile_id AND a.geom=b.geom").fetchone()[0]
                assert same == stats["layers"][name]["rows"]


def check_server(root, server, cell):
    shutil.copy2(cell, root / cell.name)
    config = f"""server:
  listen: 127.0.0.1:0
  public_url: http://localhost
  wmts: true
charts_root: {root}
cache:
  directory: {root.parent}/cache
  min_free_mib: 0
sources:
  chart:
    cell: {cell.name}
"""
    overview = "overview: {coastline: world.gpkg, scale_multiplier: 3.5}\n"
    params = {"SERVICE": "WMS", "REQUEST": "GetMap", "VERSION": "1.1.1", "LAYERS": "chart",
              "STYLES": "day", "SRS": "EPSG:4326", "BBOX": "-2,-2,6,2",
              "WIDTH": 512, "HEIGHT": 256, "FORMAT": "image/png", "TRANSPARENT": "true"}
    t = dict(tile(.1, .1, 8), LAYER="chart")
    with serve(server, root, config, "") as base:
        plain = fetch(base, "wmts", t)
        fetch(base, "wms", dict(params, ENC_OVERVIEW="true"), status=400)
    with serve(server, root, config + overview, "") as base:
        catalog = json.loads(fetch(base, "cells/chart"))
        assert catalog["layer"]["overview"]["scale_multiplier"] == 3.5
        assert fetch(base, "wmts", t) == plain
        background = fetch(base, "wmts", dict(t, ENC_OVERVIEW="true"))
        assert background != plain and background == fetch(base, "wmts", dict(t, ENC_OVERVIEW="1"))
        assert fetch(base, "wmts", dict(t, ENC_OVERVIEW="false")) == plain
        fetch(base, "wms", dict(params, ENC_OVERVIEW="invalid"), status=400)
        request = dict(params, ENC_OVERVIEW="true")
        images = [fetch(base, "wms", dict(request, STYLES=p)) for p in ["day", "dusk", "night"]]
        assert len({png(image, (512, 256)) for image in images}) == 3
        info = dict(request, REQUEST="GetFeatureInfo", QUERY_LAYERS="chart", X=130, Y=130,
                    INFO_FORMAT="application/json")
        assert json.loads(fetch(base, "wms", info))["features"] == []
        # The same chart box can be picked in a global WMS image or WMTS tile.
        meta = catalog["cells"][0]
        lon, lat = meta["center"]
        expected = [{"id": meta["id"], "scale": meta["scale"]}]
        world = dict(info, BBOX="-180,-90,180,90", X=int((lon+180)*512/360),
                     Y=int((90-lat)*256/180))
        mercator_y = (1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2
        tile_info = dict(tile(lon, lat, 0), LAYER="chart", REQUEST="GetFeatureInfo",
                         INFOFORMAT="application/json", ENC_OVERVIEW="true",
                         I=int((lon+180)*256/360), J=int(mercator_y*256))
        for service, query in [("wms", world), ("wmts", tile_info)]:
            result = json.loads(fetch(base, service, query))
            assert not result["features"] and result["cell_boxes"] == expected
            plain_query = dict(query, ENC_OVERVIEW="false")
            assert "cell_boxes" not in json.loads(fetch(base, service, plain_query))

        # Exercise both native and reprojected spatial filters across a world seam.
        edge = math.pi * 6378137
        requests = [
            ("wms", request),
            ("wms", dict(request, BBOX="178,39,182,42")),
            ("wms", dict(request, SRS="EPSG:3857", BBOX=f"{edge-220000},4700000,{edge+220000},5150000")),
            ("wmts", dict(tile(-179.5, 40.5, 8), LAYER="chart", ENC_OVERVIEW="true")),
            ("wmts", dict(tile(179.7, 40.5, 8), LAYER="chart", ENC_OVERVIEW="true")),
        ]
        projected = [fetch(base, *r) for r in requests]
        ocean = fetch(base, "wms", dict(request, BBOX="150,39,154,42"))
        assert all(image != ocean for image in projected[:3])
        polar = dict(request, BBOX="29,86,33,89")
        assert fetch(base, "wms", polar) == ocean
    for package in ["all.gpkg", "compact.gpkg", "restored.gpkg"]:
        with serve(server, root, config + overview.replace("world.gpkg", package), "") as base:
            assert [fetch(base, *r) for r in requests] == projected, package
            assert (fetch(base, "wms", polar) != ocean) == (package == "all.gpkg")
    reduced = """overview:
  coastline: repacked.gpkg
  levels:
    - {layer: land_world, min_scale: 100000000}
    - {layer: land_detailed, min_scale: 0}
"""
    with serve(server, root, config + reduced, "") as base:
        close = dict(tile(.4, .1, 17), LAYER="chart")
        assert fetch(base, "wmts", dict(close, ENC_OVERVIEW="true")) != fetch(base, "wmts", close)
    # Missing layers, unsupported coordinate systems and unindexed polygons must fail startup.
    pyogrio.write_arrow(pa.table({"geom": [sh.box(0, 0, 1, 1).wkb]}), root / "unindexed.gpkg",
                        layer="land", driver="GPKG", geometry_name="geom", geometry_type="Polygon",
                        crs="EPSG:4326", layer_options={"SPATIAL_INDEX": "NO"})
    pyogrio.write_arrow(pa.table({"geom": [sh.box(0, 0, 1, 1).wkb]}), root / "utm.gpkg",
                        layer="land", driver="GPKG", geometry_name="geom", geometry_type="Polygon",
                        crs="EPSG:32631", layer_options={"SPATIAL_INDEX": "YES"})
    for name, layer, error in [("world", "absent", "Missing overview layer"),
                               ("utm", "land", "EPSG:3857 or EPSG:4326"),
                               ("unindexed", "land", "spatial index")]:
        bad = f"overview:\n  coastline: {name}.gpkg\n  levels: [{{layer: {layer}, min_scale: 0}}]\n"
        try:
            with serve(server, root, config + bad, ""):
                raise AssertionError("accepted invalid overview")
        except RuntimeError as exc:
            assert error in str(exc), str(exc)
    # The cached tile must also change after an offline package replacement.
    replacement = root / "other.gpkg"
    subprocess.run([sys.executable, BUILDER, "--source", root / "release", "--output", replacement,
                    "--min-lake-km2", "1000000"], check=True, stdout=subprocess.DEVNULL)
    replacement.replace(root / "world.gpkg")
    with serve(server, root, config + overview, "") as base:
        assert background != fetch(base, "wmts", dict(t, ENC_OVERVIEW="true"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", type=Path, default=Path("target/release/enc-server"))
    parser.add_argument("--cell", type=Path, help="Also test the server with a local .000 chart")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "data"
        fixture(root / "release")
        package = root / "world.gpkg"
        subprocess.run([sys.executable, BUILDER, "--source", root / "release", "--output", package],
                       check=True, stdout=subprocess.DEVNULL)
        check_package(package)
        check_levels(root)
        if args.cell:
            check_server(root, args.server.resolve(), args.cell)
        print("Basemap checks passed")
