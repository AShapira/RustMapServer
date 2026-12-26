"""Small, offline Overture fixture and optional service checks. See docs/basemap.md."""
import argparse
import json
import math
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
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
    assert stats["format_version"] == 1 and not stats["divisions"]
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


def division_fixture(root):
    folder = root / "release/theme=divisions"

    def write(kind, table):
        output = folder / f"type={kind}/fixture.parquet"
        output.parent.mkdir(parents=True)
        geo = {"columns": {"geometry": {"encoding": "WKB"}}}
        pq.write_table(table.replace_schema_metadata({"geo": json.dumps(geo)}), output)

    def place(id, x, y, pop, rank, capital=None, kind="locality", english=None, wikidata=None, category="city"):
        return dict(id=id, geometry=sh.Point(x, y).wkb, subtype=kind, country="CA",
                    names=dict(primary=id, common={"en": english} if english else {}),
                    population=pop, cartography={"prominence": rank}, wikidata=wikidata,
                    capital_of_divisions=[{"subtype": capital}] if capital else None,
                    **{"class": category})

    records = [place("country", 1, 1, 50000000, None, kind="country", english="Nation"),
               place("islands", 6, 1, None, None, kind="dependency"),
               place("polar-region", 0, -70, None, None, kind="dependency"),
               place("Capital", 2, 3, None, None, capital="country", category="town"),
               place("Territory", 7, 4, 3000, 60, capital="dependency", category="village"),
               place("District", 8, 4, 1500000, 90, category="borough"),
               place("Unclassified", 9, 4, 1500000, 70, category=None),
               place("Regional", 10, 4, 200000, 93),
               place("Metropolis", 3, 1, 9000000, 91, english="Metro", wikidata="Q1"),
               place("Duplicate", 3, 1, 9000000, 54, wikidata="Q1"),
               place("Small", 4, 3, 500, 20), place("Remote", 5, 4, None, 80),
               place("Polar", 30, 89, 450000, 79)]
    table = pa.Table.from_pylist(records)
    names = pa.struct([("primary", pa.string()), ("common", pa.map_(pa.string(), pa.string()))])
    table = table.set_column(table.schema.get_field_index("names"), "names",
                             pa.array([r["names"] for r in records], type=names))
    write("division", table)

    def area(parent, land, geometry):
        return dict(id=parent + ("-land" if land else "-sea"), division_id=parent,
                    subtype="country" if parent == "country" else "dependency",
                    is_land=land, is_territorial=not land, geometry=geometry.wkb)

    write("division_area", pa.Table.from_pylist([
        area("country", True, sh.box(3, 3, 4, 4)),
        area("country", False, sh.box(3, 0, 5, 4)),
        area("islands", False, sh.MultiPolygon([sh.box(5, 0, 7, 4), sh.box(179, 43, 180, 44),
               sh.Polygon([(-180, 43), (-179, 43), (-179, 44), (-180, 44), (-179.9999999, 43.5)]),
               sh.Polygon([(180, 46), (179.95, 46.5), (180, 47)])])),
        area("islands", True, sh.box(5.5, 1, 6.5, 2)),
        area("polar-region", True, sh.box(-20, -80, 20, -70)),
        area("polar-region", False, sh.box(-180, -85, 180, -60))]))

    def border(id, points, rule=None, maritime=False, kind="country", disputed=False):
        return dict(id=id, geometry=sh.LineString(points).wkb, subtype=kind,
                    division_ids=["country", "other"],
                    is_disputed=disputed, perspectives=dict(mode=rule, countries=["CA"]) if rule else None,
                    **{"class": "maritime" if maritime else "land"})

    write("division_boundary", pa.Table.from_pylist([
        border("land", [(.5, 0), (.6, 1), (.5, 5)]),
        border("maritime", [(1, 2), (5, 2)], maritime=True),
        border("unknown", [(3, 0), (3, 4)], disputed=True),
        border("shared", [(3, 0), (5, 0)], "disputed_by", maritime=True, disputed=True),
        border("excluded", [(4, 0), (4, 4)], "disputed_by", disputed=True),
        border("included", [(4.5, 0), (4.5, 4)], "accepted_by", disputed=True),
        border("regional", [(1, 1), (2, 1)], kind="region"),
        border("seam", [(179, 40), (-179, 41)], maritime=True),
        border("enclave", [(6, 5), (6.01, 5), (6, 5.01), (6, 5)]),
        border("polar", [(31, 84), (31, 88)])]))


def check_divisions(root):
    division_fixture(root)
    for name, source, flags in [
            ("political", "release", ["--with-divisions", "--crs", "EPSG:4326"]),
            ("reused", "release", ["--with-divisions", "--reuse-land", root / "world.gpkg"]),
            ("projected", "political.gpkg", []),
            ("back", "projected.gpkg", ["--crs", "EPSG:4326", "--levels", "world,detailed"]),
            ("national", "release", ["--with-divisions", "--perspective", "ca"])]:
        package = root / f"{name}.gpkg"
        subprocess.run([sys.executable, BUILDER, "--source", root/source, "--output", package,
                        *flags], check=True, stdout=subprocess.DEVNULL)
        report = json.loads(package.with_suffix(".json").read_text())
        assert report["perspective"] == ("CA" if name == "national" else None)
        assert set(report["divisions"]) == {"cities", "countries"} | {
            field.replace("land_", "borders_") for field in report["layers"]}
        with sqlite3.connect(package) as db:
            cities = set(db.execute("SELECT name,min_zoom,capital FROM cities"))
            expected = {("Capital", 5, 1), ("Metro", 2, 0), ("Remote", 6, 0),
                        ("Territory", 5, 1), ("Unclassified", 4, 0), ("Regional", 3, 0)}
            if name == "political":
                expected.add(("Polar", 6, 0))
            assert cities == expected, cities
            assert db.execute("SELECT name FROM countries").fetchall() == [("Nation",)]
            flags = set(db.execute("SELECT source_id,maritime,disputed FROM borders_detailed WHERE outer_limit=0"))
            if name != "national":
                assert ("shared", 1, 1) in flags
                flags.remove(("shared", 1, 1))
            assert flags == {("unknown", 0, 1), ("land", 0, 0), ("maritime", 1, 0), ("seam", 1, 0),
                             ("polar", 0, 0), ("enclave", 0, 0),
                             ("included", 0, 0) if name == "national" else ("excluded", 0, 1)}
            assert not db.execute("SELECT 1 FROM borders_world WHERE source_id='enclave'").fetchall()
            for layer, stats in report["divisions"].items():
                assert db.execute(f"SELECT count(*) FROM rtree_{layer}_geom").fetchone()[0] == stats["rows"]
                if layer.startswith("borders_"):
                    assert 0 < stats["outer_limit_rows"] < stats["maritime_rows"]
                    assert not db.execute(f"SELECT 1 FROM {layer} WHERE outer_limit AND "
                                          "(NOT maritime OR disputed)").fetchall()
        # Disputed and hidden edges cannot reappear as ordinary maritime limits.
        # The two areas share x=5 without a source boundary. Draw it only once.
        extra = sh.from_wkb(pyogrio.raw.read(package, layer="borders_detailed", where="outer_limit = 1")[2])
        if report["crs"] == "EPSG:3857":
            inverse = Transformer.from_crs(3857, 4326, always_xy=True)
            extra = sh.transform(extra, inverse.transform, interleaved=False)
        extra = sh.set_precision(extra, 1e-7)
        expected = sh.MultiLineString([[(4, 4), (7, 4), (7, 0), (5, 0), (5, 4)],
                                       [(180, 43), (179, 43), (179, 44), (180, 44)],
                                       [(-180, 43), (-179, 43), (-179, 44), (-180, 44)],
                                       [(180, 46), (179.95, 46.5), (180, 47)]])
        assert sh.union_all(extra).equals(expected), extra
        assert math.isclose(sum(sh.length(extra)), expected.length)
        coarse = sh.from_wkb(pyogrio.raw.read(package, layer="borders_world", where="outer_limit = 1")[2])
        if report["crs"] == "EPSG:3857":
            coarse = sh.transform(coarse, inverse.transform, interleaved=False)
        assert sh.union_all(sh.set_precision(coarse, 1e-7)).equals(expected)
        geoms = sh.from_wkb(pyogrio.raw.read(package, layer="borders_detailed")[2])
        assert all(g.bounds[2] - g.bounds[0] < (10 if report["crs"] == "EPSG:4326" else 1_200_000)
                   for g in geoms)

    legacy = root / "legacy.gpkg"
    shutil.copy2(root / "world.gpkg", legacy)
    with sqlite3.connect(legacy) as db:
        metadata = json.loads(db.execute("SELECT metadata FROM basemap_metadata").fetchone()[0])
        del metadata["format_version"]
        db.execute("UPDATE basemap_metadata SET metadata=?", (json.dumps(metadata),))
    for source, flags, message in [
            (legacy, [], "Unsupported basemap format"),
            (root / "release", ["--with-divisions", "--reuse-land", root / "world.gpkg",
                                "--min-lake-km2", "50"], "different min_lake_km2"),
            (root / "release", ["--perspective", "CA"], "requires --with-divisions"),
            (root / "release", ["--with-divisions", "--perspective", "ZZ"], "Unknown perspective"),
            (root / "political.gpkg", ["--with-divisions"], "Build divisions from an Overture release")]:
        output = root / "invalid.gpkg"
        result = subprocess.run([sys.executable, BUILDER, "--source", source, "--output", output, *flags],
                                capture_output=True, text=True)
        assert result.returncode and message in result.stderr and not output.exists(), result.stderr


def check_publication(server, root, config, params, tile_query):
    bare = config.split("sources:")[0]
    source = """overview:
  coastline: political.gpkg
  standalone: {id: earth, title: "Land & sea"}
"""
    # An installation with no S-57 sources still has the map services and tile cache.
    for restart in range(2):
        with serve(server, root, bare + source, "") as base:
            directory = json.loads(fetch(base, "layers"))
            layer, = directory["layers"]
            assert layer["id"] == "earth" and layer["title"] == "Land & sea"
            assert layer["kind"] == "Basemap" and layer["count"] == 0
            assert layer["overview"]["divisions"] and not directory["features"] and not layer["features"]
            assert json.loads(fetch(base, "cells/earth"))["cells"] == []
            fetch(base, "cells/basemap", status=404)
            try:
                urllib.request.urlopen(base + "/features/collections", timeout=5)
                raise AssertionError("Basemap-only installation exposed feature collections")
            except urllib.error.HTTPError as exc:
                assert exc.code == 404
            for service, version in [("wms", "1.1.1"), ("wms", "1.3.0"), ("wmts", "1.0.0")]:
                xml = fetch(base, service, dict(SERVICE=service.upper(), VERSION=version, REQUEST="GetCapabilities"))
                assert b"GetFeatureInfo" not in xml
                field = "{*}Identifier" if service == "wmts" else "{*}Name"
                node, = [n for n in ET.fromstring(xml).findall(".//{*}Layer") if n.findtext(field) == "earth"]
                assert node.findtext("{*}Title") == "Land & sea"
                assert [s.findtext(field) for s in node.findall("{*}Style")] == ["day", "dusk", "night"]
                if service == "wms":
                    assert node.get("queryable") == "0"
                else:
                    assert node.find("{*}InfoFormat") is None
            wms = dict(params, LAYERS="earth")
            wmts = dict(tile_query, LAYER="earth")
            image = fetch(base, "wms", wms)
            modern = dict(wms, VERSION="1.3.0", CRS="EPSG:4326", BBOX="-2,-2,2,6")
            del modern["SRS"]
            assert image == fetch(base, "wms", modern)
            assert b"LayerNotQueryable" in fetch(base, "wms", dict(wms, REQUEST="GetFeatureInfo",
                QUERY_LAYERS="earth", X=5, Y=5, INFO_FORMAT="application/json"), status=400)
            assert b"OperationNotSupported" in fetch(base, "wmts", dict(wmts, REQUEST="GetFeatureInfo",
                I=5, J=5, INFOFORMAT="application/json"), status=400)
            fetch(base, "wms", dict(wms, STYLES="standard"), status=400)
            fetch(base, "wmts", dict(wmts, STYLE="standard"), status=400)
            assert len({png(fetch(base, "wmts", dict(wmts, STYLE=p)), (256, 256))
                        for p in ("day", "dusk", "night")}) == 3
            assert json.loads(fetch(base, "cache"))["limit"] > 0
            cache = {f.name: f.stat().st_mtime_ns for f in (root.parent / "cache").iterdir()}
            if restart:
                assert cache == first_cache
            first_cache = cache

    hidden = source.replace("id: earth", "enabled: false, id: chart")
    with serve(server, root, config + hidden, "") as base:
        assert [l["id"] for l in json.loads(fetch(base, "layers"))["layers"]] == ["chart"]
        assert fetch(base, "wms", dict(params, ENC_OVERVIEW="true")) == image
        fetch(base, "wms", dict(params, LAYERS="basemap"), status=400)
    for text, reason in [(bare + hidden, "hidden basemap"),
                         (config + source.replace("earth", "CHART"), "conflicts"),
                         (config + source.replace("earth", "enc"), "reserved layer ID"),
                         (config + source.replace("Land & sea", " "), "Invalid title")]:
        try:
            with serve(server, root, text, ""):
                raise AssertionError("invalid standalone layer accepted")
        except RuntimeError as exc:
            assert reason in str(exc), exc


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
    check_publication(server, root, config, params, t)
    with serve(server, root, config, "") as base:
        plain = fetch(base, "wmts", t)
        fetch(base, "wmts", dict(t, LAYER="basemap"), status=400)
        fetch(base, "wms", dict(params, ENC_OVERVIEW="true"), status=400)
    with serve(server, root, config + overview, "") as base:
        directory = json.loads(fetch(base, "layers"))
        assert [l["id"] for l in directory["layers"]] == ["chart", "basemap"]
        assert directory["layers"][1]["title"] == "World basemap"
        assert not any(c["id"].startswith("basemap.") for c in json.loads(fetch(base, "features/collections"))["collections"])
        catalog = json.loads(fetch(base, "cells/chart"))
        assert catalog["layer"]["overview"]["scale_multiplier"] == 3.5
        assert fetch(base, "wmts", t) == plain
        background = fetch(base, "wmts", dict(t, ENC_OVERVIEW="true"))
        assert background != plain and background == fetch(base, "wmts", dict(t, ENC_OVERVIEW="1"))
        assert fetch(base, "wmts", dict(t, ENC_OVERVIEW="false")) == plain
        assert fetch(base, "wmts", dict(t, LAYER="basemap")) == background
        fetch(base, "wmts", dict(t, LAYER="basemap", ENC_OVERVIEW_CITIES="false"), status=400)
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
        # An opaque basemap covers layers below it. Explicit layering on its own
        # never opts the chart into overview scale filtering or cell outlines.
        near = dict(params, BBOX=f"{lon-.006},{lat-.003},{lon+.006},{lat+.003}")
        only = dict(near, LAYERS="basemap", STYLES="dusk")
        under = dict(near, LAYERS="basemap,chart", STYLES="dusk,day")
        over = dict(near, LAYERS="chart,basemap", STYLES="day,dusk")
        assert fetch(base, "wms", only) == fetch(base, "wms", over) != fetch(base, "wms", under)
        far = dict(params, BBOX="-180,-90,180,90", LAYERS="basemap,chart", STYLES="")
        assert fetch(base, "wms", far) == fetch(base, "wms", dict(far, LAYERS="basemap"))
        boxes = fetch(base, "wms", dict(far, ENC_OVERVIEW="true"))
        assert boxes != fetch(base, "wms", far)
        assert boxes == fetch(base, "wms", dict(far, LAYERS="chart", ENC_OVERVIEW="true"))
        fetch(base, "wms", dict(info, LAYERS="basemap,chart", STYLES=""))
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
        assert not catalog["layer"]["overview"]["divisions"]
        fetch(base, "wms", dict(request, ENC_OVERVIEW_CITIES="true"), status=400)
    for package in ["political.gpkg", "projected.gpkg"]:
        with serve(server, root, config + overview.replace("world.gpkg", package), "") as base:
            assert json.loads(fetch(base, "cells/chart"))["layer"]["overview"]["divisions"]
            limits = dict(request, BBOX="6.8,1,7.2,3")
            assert fetch(base, "wms", limits) != ocean
            assert fetch(base, "wms", dict(limits, ENC_OVERVIEW_MARITIME_BORDERS="false")) == ocean
            # The test island at the date line has no shared border in this tile.
            # The east edge of the mainland test area at 7E is also an outer limit.
            for zoom in (4, 5):
                span = 360 / 2**zoom
                for service, query in [
                        ("wmts", dict(tile(179.5, 43.5, zoom), LAYER="chart", ENC_OVERVIEW="true")),
                        ("wms", dict(request, WIDTH=256, BBOX=f"6,1,{6+span},3"))]:
                    hidden = fetch(base, service, dict(query, ENC_OVERVIEW_MARITIME_BORDERS="false"))
                    assert (fetch(base, service, query) != hidden) == (zoom >= 5), (service, package, zoom)
            shared = dict(request, WIDTH=256, BBOX="-18,1,4.5,3")
            assert fetch(base, "wms", shared) != fetch(base, "wms", dict(shared, ENC_OVERVIEW_MARITIME_BORDERS="0"))
            for service, q in [("wms", dict(request, BBOX="0,0,6,5", WIDTH=256)),
                               ("wmts", dict(tile(1, 1, 6), LAYER="chart", ENC_OVERVIEW="true"))]:
                keys = ["ENC_OVERVIEW_" + name for name in
                        ("LAND_BORDERS", "MARITIME_BORDERS", "COUNTRY_NAMES", "CITIES")]
                original = fetch(base, service, q)
                assert original == fetch(base, service, dict(q, **dict.fromkeys(keys, "1")))
                variants = [fetch(base, service, {**q, key: "false"}) for key in keys]
                assert len(set(variants + [original])) == 5, (service, package)
                alone = dict(q)
                del alone["ENC_OVERVIEW"]
                alone["LAYER" if service == "wmts" else "LAYERS"] = "basemap"
                assert fetch(base, service, alone) == original
                assert [fetch(base, service, {**alone, key: "false"}) for key in keys] == variants
                assert original == fetch(base, service, q)
                fetch(base, service, dict(q, ENC_OVERVIEW_CITIES="wrong"), status=400)
                fetch(base, service, dict(q, ENC_OVERVIEW="0", ENC_OVERVIEW_CITIES="1"), status=400)
                fetch(base, service, dict(q, ENC_OVERVIEW_BAD="1"), status=400)
            assert not json.loads(fetch(base, "wms", dict(info, ENC_OVERVIEW_CITIES="0")))["features"]
            assert fetch(base, "wmts", t) == plain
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
    pyogrio.write_arrow(pa.table({"geom": [sh.MultiPolygon([sh.box(0, 0, 1, 1)]).wkb]}), root / "unindexed.gpkg",
                        layer="land", driver="GPKG", geometry_name="geom", geometry_type="MultiPolygon",
                        crs="EPSG:4326", layer_options={"SPATIAL_INDEX": "NO"})
    pyogrio.write_arrow(pa.table({"geom": [sh.MultiPolygon([sh.box(0, 0, 1, 1)]).wkb]}), root / "utm.gpkg",
                        layer="land", driver="GPKG", geometry_name="geom", geometry_type="MultiPolygon",
                        crs="EPSG:32631", layer_options={"SPATIAL_INDEX": "YES"})
    for name in ("utm", "unindexed"):
        with sqlite3.connect(root/(name + ".gpkg")) as db:
            db.execute("CREATE TABLE basemap_metadata (id INTEGER PRIMARY KEY, metadata TEXT)")
            db.execute("INSERT INTO basemap_metadata(metadata) VALUES (?)", (json.dumps(
                dict(format_version=1, crs="EPSG:4326", layers={"land": {"rows": 1}}, divisions={})),))
    for name, layer, error in [("legacy", "land_world", "Unsupported basemap format"),
                               ("world", "absent", "Missing overview layer"),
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
        assert background != fetch(base, "wmts", dict(t, LAYER="basemap"))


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
        check_divisions(root)
        if args.cell:
            check_server(root, args.server.resolve(), args.cell)
        print("Basemap checks passed")
