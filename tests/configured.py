"""HTTP acceptance tests for file mode. Uses copies of the two NOAA test cells."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET

from live import fetch, png, tile


def check_features(base):
    def read(path, params=None):
        headers = {}
        body = fetch(base, "features/" + path, params, headers_out=headers)
        kind = {k.lower(): v for k, v in headers.items()}["content-type"]
        if "/items" in path:
            assert kind == "application/geo+json"
        return json.loads(body)

    def link(doc, rel):
        href = next(item["href"] for item in doc["links"] if item["rel"] == rel)
        assert href.startswith("https://charts.example/enc/features/"), href
        return href.split("/features/", 1)[1]

    landing = read("")
    assert read(link(landing, "service-desc"))["openapi"] == "3.0.3"
    assert len(read(link(landing, "conformance"))["conformsTo"]) == 2
    entries = read(link(landing, "data"))["collections"]
    by_id = {c["id"]: c for c in entries}
    assert {"enc.BOYLAT", "listed.BOYLAT", "original.SOUNDG", "updated.SOUNDG"} <= by_id.keys()
    assert "updated.BOYLAT" not in by_id
    assert not any(c["layer"] == "enc_s63_test" or c["class"] in ("Edge", "M_QUAL") for c in entries)
    c = by_id["enc.BOYLAT"]
    assert read(link(c, "self")) == c
    path = link(c, "items")
    bbox = "-73.710,40.600,-73.665,40.625"
    params = dict(bbox=bbox, nameContains=" a34 ")
    page = read(path, params)
    assert page["numberReturned"] == 1
    buoy = page["features"][0]
    assert buoy["properties"]["OBJNAM"] == "Woodsburgh Channel Buoy A34"
    assert buoy["geometry"]["type"] == "Point"
    assert read(link(buoy, "self")) == buoy
    assert not read(path, dict(params, bbox="0,0,1,1"))["features"]
    all_matches = read(path, dict(bbox=bbox, limit=10000))["features"]
    assert len(all_matches) > 25 and buoy in all_matches
    paged = []
    page = read(path, dict(bbox=bbox, limit=11, datetime="../2025-01-01T00:00:00Z"))
    while True:
        assert len(page["features"]) == page["numberReturned"] <= 11
        paged.extend(page["features"])
        if not any(item["rel"] == "next" for item in page["links"]):
            break
        assert len(paged) < len(all_matches)
        page = read(link(page, "next"))
    assert paged == all_matches
    for code, kind in (("COALNE", "LineString"), ("SEAARE", "Polygon")):
        result = read(f"collections/listed.{code}/items", {"limit": 1})["features"][0]
        assert result["geometry"]["type"] == kind
        assert result["geometry"]["coordinates"]
    for layer, update in (("original", 0), ("updated", 1), ("enc", 1)):
        data = read(f"collections/{layer}.SOUNDG/items", {"limit": 10})["features"]
        assert len({f["id"] for f in data}) == 10
        for f in data:
            p = f["properties"]
            assert p["cell"] == "US5NY1AI" and p["update"] == update and "depth_m" in p
            assert len(f["geometry"]["coordinates"]) == 2
        assert read(link(data[-1], "self")) == data[-1]
    for args in (dict(bbox="0,0,nan,1"), dict(limit=0), dict(typo=1), dict(datetime="yesterday")):
        fetch(base, "features/" + path, args, status=400)
    for missing in ("enc_s63_test.LIGHTS/items", "unknown", "enc.BOYLAT/items/unknown"):
        fetch(base, "features/collections/" + missing, status=404)


@contextlib.contextmanager
def serve(binary, root, text, asset):
    config = root / "config.yaml"
    config.write_text(text)
    env = dict(os.environ, RUSTMAP_TEST_ASSET=str(asset))
    with subprocess.Popen([binary, "--config", config], env=env,
                          stderr=subprocess.PIPE, text=True) as server:
        try:
            lines = []
            for line in server.stderr:
                lines.append(line)
                if line.startswith("Listening on "):
                    yield "http://" + line.strip().split()[-1]
                    return
            raise RuntimeError("startup failed: " + "".join(lines))
        finally:
            server.terminate()
            server.wait(timeout=10)


def run(args, root):
    data = root / "data"
    data.mkdir()
    a, b = "US5NY1AI", "US5NY1BH"
    for cell in (a, b):
        shutil.copytree(args.noaa / cell, data / cell)
    shutil.copyfile(args.noaa / "CATALOG.031", data / "CATALOG.031")
    (data / "base").mkdir()
    shutil.copyfile(data / a / (a + ".000"), data / "base" / (a + ".000"))
    # A .000 selection must not publish the unrelated cell in its folder.
    shutil.copyfile(data / b / (b + ".000"), data / "base" / (b + ".000"))
    config = f"""server:
  listen: 127.0.0.1:0
  public_url: https://charts.example/enc
  wmts: true
charts_root: {data}
cache:
  directory: {root}/cache
  disk_mib: 16
  min_free_mib: 0
sources:
  listed:
    title: "Coast & estuaries"
    catalog: CATALOG.031
  updated:
    directory: {a}
  original:
    cell: base/{a}.000
s63_sample:
  enabled: true
"""
    def start(text=config, asset=args.asset):
        return serve(args.server.resolve(), root, text, asset)

    def cells(base, layer):
        return {c["id"]: c for c in json.loads(fetch(base, "cells/" + layer))["cells"]}

    def check_ui(base, search=False):
        if args.browser:
            from viewer import exercise, exercise_search, sync_playwright
            with sync_playwright() as runtime:
                browser = runtime.chromium.launch()
                page = browser.new_page()
                exercise(page, base + "/")
                if search:
                    exercise_search(page, base + "/")
                browser.close()

    t = tile(-73.5947141, 40.5710035, 16)
    test = "enc_s63_test"
    original_entries = None
    for _ in range(2):
        with start() as base:
            directory = json.loads(fetch(base, "layers"))
            assert not directory["features"]
            # Disabled routes use the router's default 404, without application headers.
            try:
                with urllib.request.urlopen(base + "/features/collections", timeout=5):
                    raise AssertionError("Features enabled without opt-in")
            except urllib.error.HTTPError as exc:
                assert exc.code == 404
            ids = {layer["id"] for layer in directory["layers"]}
            assert ids == {"enc", "original", "listed", "updated", test}
            assert not directory["warnings"]
            assert set(cells(base, "listed")) == {b}
            assert set(cells(base, "original")) == {a}
            assert cells(base, "original")[a]["update"] == 0
            assert cells(base, "enc")[a]["update"] == 1
            assert set(cells(base, "enc")) == {a, b}
            for service, version in (("WMS", "1.1.1"), ("WMS", "1.3.0"), ("WMTS", "1.0.0")):
                body = fetch(base, service.lower(), dict(SERVICE=service, VERSION=version,
                                                       REQUEST="GetCapabilities"))
                assert b"https://charts.example/enc/" in body
                assert b"Coast &amp; estuaries" in body
                field = "Name" if service == "WMS" else "Identifier"
                actual = {n.findtext("{*}" + field): n for n in ET.fromstring(body).findall(".//{*}Layer")}
                assert set(actual) - {None} == ids
                for layer in directory["layers"]:
                    node = actual[layer["id"]]
                    if service == "WMS":
                        box = next(b for b in node.findall("{*}BoundingBox")
                                   if "CRS:84" in b.attrib.values())
                        bounds = [float(box.get(k)) for k in ("minx", "miny", "maxx", "maxy")]
                    else:
                        box = node.find("{*}WGS84BoundingBox")
                        bounds = [float(v) for coord in box for v in coord.text.split()]
                    assert bounds == layer["bounds"]
            for layer, update in (("updated", 1), ("original", 0), ("enc", 1)):
                png(fetch(base, "wmts", dict(t, LAYER=layer)), (256, 256))
                query = dict(t, LAYER=layer, REQUEST="GetFeatureInfo", I=125, J=75,
                             INFOFORMAT="application/json", FEATURE_COUNT=10)
                result = json.loads(fetch(base, "wmts", query))["features"][0]["properties"]
                assert result["cell"] == a and result["update"] == update
            fetch(base, "wmts", dict(t, LAYER="unknown"), status=400)
            assert json.loads(fetch(base, "cache"))["limit"] == 16
            entries = {f.name: f.stat().st_mtime_ns for f in (root / "cache").iterdir()}
            if original_entries:
                assert entries == original_entries, "warm restart rewrote cached records"
            original_entries = entries
            sample = cells(base, test)
            assert set(sample) == {"NO4D0512", "NO5F1615"}
            for cell in sample.values():
                headers = {}
                params = dict(tile(*cell["center"], 16), LAYER=test)
                png(fetch(base, "wmts", params, viewport=True, headers_out=headers), (256, 256))
                assert "SSE 25" in {k.lower(): v for k, v in headers.items()}["x-enc-warnings"]
            mixed = dict(SERVICE="WMS", VERSION="1.1.1", REQUEST="GetMap",
                         LAYERS="listed,"+test, STYLES="", SRS="EPSG:4326",
                         BBOX="7.76,63.09,7.79,63.11", WIDTH=800, HEIGHT=600, FORMAT="image/png")
            png(fetch(base, "wms", mixed), (800, 600))
            assert {f.name: f.stat().st_mtime_ns for f in (root / "cache").iterdir()} == entries
    enabled = config.replace("wmts: true", "wmts: true\n  features: true")
    with start(enabled) as base:
        check_features(base)
        check_ui(base, search=True)
    with start(config.replace("disk_mib: 16", "disk_mib: 1")) as base:
        assert json.loads(fetch(base, "cache"))["mib"] <= 1
    with start(enabled.replace("wmts: true", "wmts: false").replace("enabled: true", "enabled: false")) as base:
        assert test.encode() not in fetch(base, "layers")
        fetch(base, "wms", mixed, status=400)
        assert not json.loads(fetch(base, "layers"))["wmts"]
        check_ui(base, search=True)
    with start(config.replace("cache:", "cache:\n  enabled: false")
               .replace(f"{root}/cache", f"{root}/unused/cache")) as base:
        assert json.loads(fetch(base, "cache")) == {}
        png(fetch(base, "wmts", dict(t, LAYER="enc")), (256, 256))
        assert not (root / "unused").exists()
    for asset in (root / "missing.zip", data / "CATALOG.031"):
        with start(asset=asset) as base:
            directory = json.loads(fetch(base, "layers"))
            assert test not in {layer["id"] for layer in directory["layers"]}
            assert any("S-63 sample unavailable" in w for w in directory["warnings"])
            assert cells(base, "enc")[a]["update"] == 1
    for bad in ("  enc: {directory: base}", "  missing: {cell: absent.000}",
                "  out: {directory: ..}", "  listed: {directory: base}"):
        try:
            with start(config.replace("sources:", "sources:\n" + bad)):
                raise AssertionError("invalid input accepted " + bad)
        except RuntimeError as exc:
            assert "enc-server:" in str(exc)
    # An additional update without the earlier update cannot join the base.
    update = data / a / (a + ".001")
    cancel = data / a / (a + ".002")
    content = update.read_bytes()
    cancelled = content.replace(b"US5NY1AI.001\x1f5\x1f1", b"US5NY1AI.002\x1f0\x1f2")
    assert content != cancelled
    update.unlink()
    cancel.write_bytes(cancelled)
    try:
        with start():
            raise AssertionError("update gap accepted")
    except RuntimeError as exc:
        assert "update chain" in str(exc)
    cancel.unlink()
    update.write_bytes(content.replace(b"US5NY1AI.001\x1f5\x1f1", b"US5NY1AI.001\x1f0\x1f1"))
    for _ in range(2):
        with start(enabled) as base:
            assert set(cells(base, "enc")) == {b}
            assert cells(base, "original")[a]["update"] == 0
            # Only US5NY1AI has ADMARE. Its cancellation affects the combined layer.
            fetch(base, "features/collections/enc.ADMARE", status=404)
            fetch(base, "features/collections/original.ADMARE")
    update.write_bytes(content)
    # Simulate a reissued base at update 1 with different content.
    original = data / "base" / (a + ".000")
    previous = original.read_bytes()
    original.write_bytes(previous.replace(b"US5NY1AI.000\x1f5\x1f0", b"US5NY1AI.000\x1f5\x1f1"))
    with start(enabled) as base:
        assert set(cells(base, "enc")) == {b}
        fetch(base, "features/collections/enc.ADMARE", status=404)
        assert a in json.loads(fetch(base, "layers"))["warnings"][0]
        assert a in json.loads(fetch(base, "cells/enc"))["warnings"][0]
        check_ui(base)
    original.write_bytes(previous)
    with start() as base:
        assert not json.loads(fetch(base, "layers"))["warnings"]
        assert cells(base, "enc")[a]["update"] == 1
    print("File configuration, layer selection, sample, cache and restart checks passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--browser", action="store_true", help="Exercise conflict and WMS-only views in Chromium")
    parser.add_argument("--noaa", type=Path, required=True, help="Two-cell ENC_ROOT with only US5NY1BH listed in CATALOG.031")
    parser.add_argument("--asset", type=Path, required=True, help="Output of tools/sample.py")
    parser.add_argument("--server", type=Path, default=Path("target/release/enc-server"))
    with tempfile.TemporaryDirectory() as tmp:
        run(parser.parse_args(), Path(tmp))
