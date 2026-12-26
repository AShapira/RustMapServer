"""HTTP acceptance tests for file mode. Uses copies of the two NOAA test cells."""
import argparse
from concurrent.futures import ThreadPoolExecutor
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


def check_presentation(base, cache):
    spec = json.loads(fetch(base, "presentation"))
    assert spec["default_profile"] == "standard"
    assert spec["profiles"]["survey"]["show_groups"] == ["soundings"]
    assert spec["profiles"]["standard"]["safety_contour"] == 30
    assert spec["profiles"]["standard"]["water_coloring"] == "consistent"
    assert spec["classes"]["BOYLAT"]["group"] == "aids"
    t = dict(tile(-73.5947141, 40.5710035, 16), LAYER="updated")
    w = dict(SERVICE="WMS", REQUEST="GetMap", VERSION="1.1.1", LAYERS="updated",
             STYLES="day", SRS="EPSG:4326", BBOX="-73.596,40.57,-73.594,40.572",
             WIDTH=256, HEIGHT=256, FORMAT="image/png")
    for service, params, style in [("wmts", t, "STYLE"), ("wms", w, "STYLES")]:
        headers = {}
        default = fetch(base, service, params, headers_out=headers)
        report = json.loads(headers["x-enc-presentation"])
        assert report["update"] == 1
        survey = fetch(base, service, {**params, style: "survey"})
        assert default != survey
        assert survey == fetch(base, service, dict(params, ENC_PROFILE="survey"))
        assert survey == fetch(base, service, dict(params, ENC_SHOW_GROUPS="soundings"))
        assert default == fetch(base, service, dict(params, ENC_PROFILE="survey", ENC_SHOW_GROUPS=""))
        assert survey != fetch(base, service, dict(params, ENC_PROFILE="survey", ENC_DEPTH_UNITS="feet"))
        assert survey != fetch(base, service, dict(params, ENC_PROFILE="survey", ENC_SAFETY_DEPTH="2"))
        assert default == fetch(base, service, dict(params, ENC_WATER_COLORING="consistent"))
        fetch(base, service, dict(params, ENC_WATER_COLORING="per_cell"))
        for invalid in [{"ENC_WRONG": "1"}, {"ENC_PROFILE": "missing"}, {"ENC_WATER_COLORING": "unknown"},
                        {style: "survey", "ENC_PROFILE": "survey"},
                        {"ENC_DEPTH_SHADES": "4", "ENC_SAFETY_CONTOUR": "31"}, {"ENC_HIDE_GROUPS": "unknown"}]:
            fetch(base, service, {**params, **invalid}, status=400)

        def request(d):
            return fetch(base, service, dict(params, ENC_SHOW_CLASSES="SOUNDG", ENC_SAFETY_DEPTH=d))

        files = {p.name for p in cache.iterdir()}
        expected = {z: request(z) for z in (4, 9)}
        assert expected[4] != expected[9]
        depths = [4, 9] * 3
        with ThreadPoolExecutor(max_workers=2) as executor:
            assert list(executor.map(request, depths)) == [expected[d] for d in depths]
        assert files == {p.name for p in cache.iterdir()}, "ad hoc maps populated disk tiles"
    # Each combination below has visible source data in the recorded chart area.
    whole = dict(w, BBOX="-73.65,40.50,-73.575,40.575", WIDTH=1024, HEIGHT=768,
                 ENC_DISPLAY="all", ENC_TEXT="all", ENC_SCAMIN="false", ENC_SAFETY_CONTOUR=4)
    for view, settings in [
        (whole, dict(point_symbols="paper", boundaries="symbolized", quality="true", coverage="true",
                     highlight_info="true", highlight_documents="true", shallow_pattern="true",
                     shallow_dangers="true", contour_labels="all", update_review="true", text="none")),
        (dict(whole, LAYERS="listed", BBOX="-73.704,40.605,-73.68,40.62"),
         dict(low_accuracy="false", overscale="true")),
    ]:
        reference = fetch(base, "wms", view)
        for field, value in settings.items():
            changed = fetch(base, "wms", {**view, "ENC_" + field.upper(): value})
            assert reference != changed, field
    base_only = dict(whole, LAYERS="original")
    assert fetch(base, "wms", base_only) == fetch(base, "wms", dict(base_only, ENC_UPDATE_REVIEW="true"))
    q = dict(t, REQUEST="GetFeatureInfo", I=125, J=75, INFOFORMAT="application/json", FEATURE_COUNT=10,
             ENC_PROFILE="survey", ENC_SAFETY_CONTOUR=4, ENC_DEPTH_UNITS="feet")
    hit = json.loads(fetch(base, "wmts", q))["features"][0]["properties"]
    assert hit["depth_m"] == 5.6 and hit["safety_contour_m"] >= 4
    assert json.loads(fetch(base, "wmts", dict(q, ENC_WATER_COLORING="per_cell")))["features"][0]["properties"] == hit
    q["ENC_HIDE_CLASSES"] = "SOUNDG"
    assert all(f["properties"]["class"] != "SOUNDG" for f in json.loads(fetch(base, "wmts", q))["features"])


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
    assert {"listed.BOYLAT", "original.SOUNDG", "updated.SOUNDG"} <= by_id.keys()
    assert "updated.BOYLAT" not in by_id
    assert not any(c["layer"] in ("enc", "enc_s63_test") or c["class"] in ("Edge", "M_QUAL") for c in entries)
    c = by_id["listed.BOYLAT"]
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
    for layer, update in (("original", 0), ("updated", 1)):
        data = read(f"collections/{layer}.SOUNDG/items", {"limit": 10})["features"]
        assert len({f["id"] for f in data}) == 10
        for f in data:
            p = f["properties"]
            assert p["cell"] == "US5NY1AI" and p["update"] == update and "depth_m" in p
            assert len(f["geometry"]["coordinates"]) == 2
        assert read(link(data[-1], "self")) == data[-1]
    for args in (dict(bbox="0,0,nan,1"), dict(limit=0), dict(typo=1), dict(datetime="yesterday")):
        fetch(base, "features/" + path, args, status=400)
    for missing in ("enc_s63_test.LIGHTS/items", "unknown", "enc.BOYLAT", "enc.BOYLAT/items", "listed.BOYLAT/items/unknown"):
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


def check_operations(binary, config, root, asset):
    path = root / "ops.yaml"
    # Fit either US5NY1AI version in RAM, but force eviction when switching layers.
    config = config.replace("  disk_mib: 16", "  disk_mib: 16\n  memory_mib: 5")
    path.write_text(config.replace("  wmts: true", """  wmts: true
  delivery: regression
  metrics_listen: 127.0.0.1:0
warmup:
  enabled: true
  areas:
    - {longitude: -73.5947141, latitude: 40.5710035, zoom: 16, layer: updated}"""))
    for percent in ("0", "100"):
        env = dict(os.environ, RUSTMAP_TEST_ASSET=str(asset), RUSTMAP_LOG_FORMAT="json",
                   RUSTMAP_LOG_LEVEL="info", RUSTMAP_LOG_SUCCESS_PERCENT=percent)
        with subprocess.Popen([binary, "--config", path], env=env,
                              stderr=subprocess.PIPE, text=True) as server:
            records = []

            def wait(prefix):
                for line in server.stderr:
                    records.append(json.loads(line))
                    msg = records[-1]["message"]
                    if msg.startswith(prefix):
                        return msg[len(prefix):]
                raise RuntimeError(records)

            try:
                metrics = "http://" + wait("Metrics listening on ")
                base = "http://" + wait("Listening on ")
                warmed = next(r for r in records if r["message"] == "Cache warm-up complete")
                assert warmed["areas"] == 1 and warmed["tiles"] > 0
                assert warmed["warmup_seconds"] > 0
                assert fetch(base, "readyz") == b"ready\n"
                stats = fetch(metrics, "metrics").decode()

                def metric(text, name):
                    line = next(s for s in text.splitlines() if s.startswith("rustmap_" + name + " "))
                    return float(line.split()[-1])

                assert metric(stats, "warmup_areas") == 1
                assert metric(stats, "warmup_tiles") == warmed["tiles"]
                assert 0 < metric(stats, "warmup_seconds") <= metric(stats, "startup_seconds")
                assert metric(stats, "cache_ram_bytes") > 0
                assert 'operation="wmts_tile"' not in stats and 'operation="wms_map"' not in stats
                # The first client map and tiles should reuse the warmed cells and PNGs.
                view = dict(SERVICE="WMS", VERSION="1.1.1", REQUEST="GetMap", LAYERS="updated",
                            STYLES="day", SRS="EPSG:4326", BBOX="-73.596,40.57,-73.594,40.572",
                            WIDTH=256, HEIGHT=256, FORMAT="image/png")
                warmed_map = png(fetch(base, "wms", view), (256, 256))
                for zoom in (16, 17):
                    png(fetch(base, "wmts", dict(tile(-73.5947141, 40.5710035, zoom), LAYER="updated")), (256, 256))
                after = fetch(metrics, "metrics").decode()
                for event, delta in (("ram_misses", 0), ("tile_hits", 2)):
                    name = f'cache_events_total{{event="{event}"}}'
                    assert metric(after, name) == metric(stats, name) + delta
                name = 'cache_events_total{event="ram_hits"}'
                assert metric(after, name) > metric(stats, name)
                png(fetch(base, "wms", dict(view, LAYERS="original")), (256, 256))
                switched = fetch(metrics, "metrics").decode()
                assert png(fetch(base, "wms", view), (256, 256)) == warmed_map
                revisited = fetch(metrics, "metrics").decode()
                for event, delta in (("evict_ram", 1), ("cell_hits", 1), ("decodes", 0)):
                    name = f'cache_events_total{{event="{event}"}}'
                    assert metric(revisited, name) == metric(switched, name) + delta, event
                with urllib.request.urlopen(base + "/layers") as r:
                    assert r.headers["X-ENC-Revision"].startswith("regression-")
                    request_id = r.headers["X-Request-Id"]
                fetch(base, "wms", {"request": "private-text", "bbox": "private-location"},
                      token="private-secret", status=400)
                stats = fetch(metrics, "metrics").decode()
                assert "rustmap_catalogue_cells 3" in stats
                assert "rustmap_cache_disk_active 1" in stats
                assert 'operation="invalid",status="400"' in stats
                assert "private-" not in stats
                server.terminate()
                wait("Draining requests")
                fetch(base, "readyz", status=503)
                assert fetch(base, "livez") == b"alive\n"
                wait("Server stopped")
                assert server.wait(timeout=10) == 0
            finally:
                if server.poll() is None:
                    server.kill()
            assert "private-" not in json.dumps(records)
            assert any(r.get("status") == 400 and r["level"] == "ERROR" for r in records)
            matches = [r for r in records if r.get("request_id") == request_id]
            assert len(matches) == (1 if percent == "100" else 0)
            if matches:
                assert matches[0]["operation"] == "catalogue" and matches[0]["duration_ms"] >= 0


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
presentation:
  profiles:
    survey:
      show_groups: [soundings]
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
    check_operations(args.server.resolve(), config, root, args.asset)

    def start(text=config, asset=args.asset):
        return serve(args.server.resolve(), root, text, asset)

    def cells(base, layer):
        return {c["id"]: c for c in json.loads(fetch(base, "cells/" + layer))["cells"]}

    def check_ui(base, search=False):
        if args.browser:
            from manual import exercise_browser
            from viewer import exercise, exercise_presentation, exercise_search, exercise_stats, sync_playwright
            with sync_playwright() as runtime:
                browser = runtime.chromium.launch()
                page = browser.new_page()
                exercise(page, base + "/")
                if search:
                    if json.loads(fetch(base, "layers"))["wmts"]:
                        exercise_browser(browser, base, "listed")
                    exercise_stats(page, base + "/")
                    exercise_search(page, base + "/")
                    exercise_presentation(page, base + "/")

                    def change_revision(route):
                        r = route.fetch()
                        route.fulfill(response=r, headers={**r.headers, "x-enc-revision": "next"})

                    page.route("**/wm*s?*", change_revision)
                    page.goto(base + "/viewer?layer=listed&mode=wmts")
                    page.wait_for_function("document.querySelector('#msg').innerText.includes('delivery changed')")
                    assert not page.inner_text("#stats")
                browser.close()

    t = tile(-73.5947141, 40.5710035, 16)
    test = "enc_s63_test"
    original_entries = None
    for _ in range(2):
        with start() as base:
            directory = json.loads(fetch(base, "layers"))
            assert directory["features"]
            for layer in directory["layers"]:
                assert layer["features"] == (layer["id"] != test)
                assert layer["kind"] != "Combined"
            fetch(base, "cells/enc", status=404)
            assert fetch(base, "viewer") == fetch(base, "")
            ids = {layer["id"] for layer in directory["layers"]}
            assert ids == {"original", "listed", "updated", test}
            assert not directory["warnings"]
            assert set(cells(base, "listed")) == {b}
            assert set(cells(base, "original")) == {a}
            assert cells(base, "original")[a]["update"] == 0
            assert cells(base, "updated")[a]["update"] == 1
            assert set(cells(base, "updated")) == {a}
            for service, version in (("WMS", "1.1.1"), ("WMS", "1.3.0"), ("WMTS", "1.0.0")):
                body = fetch(base, service.lower(), dict(SERVICE=service, VERSION=version,
                                                       REQUEST="GetCapabilities"))
                assert b"https://charts.example/enc/" in body
                assert b"Coast &amp; estuaries" in body and b">survey<" in body and b">standard<" in body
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
            for layer, update in (("updated", 1), ("original", 0)):
                png(fetch(base, "wmts", dict(t, LAYER=layer)), (256, 256))
                query = dict(t, LAYER=layer, REQUEST="GetFeatureInfo", I=125, J=75,
                             INFOFORMAT="application/json", FEATURE_COUNT=10)
                result = json.loads(fetch(base, "wmts", query))["features"][0]["properties"]
                assert result["cell"] == a and result["update"] == update
            fetch(base, "wmts", dict(t, LAYER="unknown"), status=400)
            fetch(base, "wmts", dict(t, LAYER="enc"), status=400)
            fetch(base, "wmts", dict(query, LAYER="enc"), status=400)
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
            fetch(base, "wms", dict(mixed, LAYERS="enc"), status=400)
            fetch(base, "wms", dict(mixed, LAYERS="enc", REQUEST="GetFeatureInfo", QUERY_LAYERS="enc",
                                    X=400, Y=300, INFO_FORMAT="application/json"), status=400)
            assert {f.name: f.stat().st_mtime_ns for f in (root / "cache").iterdir()} == entries
    enabled = config.replace("wmts: true", "wmts: true\n  features: true")
    with start(config.replace("wmts: true", "wmts: true\n  features: false")) as base:
        directory = json.loads(fetch(base, "layers"))
        assert not directory["features"] and not any(l["features"] for l in directory["layers"])
        for path in ("features/", "features/collections", "search.js"):
            try:
                urllib.request.urlopen(base + "/" + path, timeout=5)
                raise AssertionError("Disabled route available: " + path)
            except urllib.error.HTTPError as exc:
                assert exc.code == 404
        check_ui(base)
    with start() as base:
        check_features(base)
        check_presentation(base, root / "cache")
        check_ui(base, search=True)
    with start(config.replace("disk_mib: 16", "disk_mib: 1")) as base:
        assert json.loads(fetch(base, "cache"))["mib"] <= 1
    wms_only = enabled.replace("wmts: true", "wmts: false").replace("enabled: true", "enabled: false")
    with start(wms_only + "warmup: {enabled: true}\n") as base:
        assert test.encode() not in fetch(base, "layers")
        fetch(base, "wms", mixed, status=400)
        assert not json.loads(fetch(base, "layers"))["wmts"]
        check_ui(base, search=True)
    with start(config.replace("cache:", "warmup: {enabled: true}\ncache:\n  enabled: false")
               .replace(f"{root}/cache", f"{root}/unused/cache")) as base:
        assert json.loads(fetch(base, "cache")) == {}
        png(fetch(base, "wmts", dict(t, LAYER="updated")), (256, 256))
        assert not (root / "unused").exists()
    area = "longitude: -73.5947141, latitude: 40.5710035, zoom: 16"
    single = config.split("sources:")[0] + "sources:\n  updated: {directory: " + a + "}\n"
    with start(single + "warmup: {enabled: true, areas: [{" + area + "}]}\n") as base:
        assert [l["id"] for l in json.loads(fetch(base, "layers"))["layers"]] == ["updated"]
    for area in (area, area + ", layer: enc", "longitude: 0, latitude: 0, zoom: 14, layer: updated",
                 "longitude: 0, latitude: 86, zoom: 14",
                 "longitude: 0, latitude: 0, zoom: 22",
                 "longitude: 0, latitude: 0, zoom: 14, layer: enc_s63_test"):
        try:
            with start(config + "warmup:\n  enabled: true\n  areas: [{" + area + "}]\n"):
                raise AssertionError("invalid warm-up accepted " + area)
        except RuntimeError as exc:
            assert "warmup.areas" in str(exc)
    for asset in (root / "missing.zip", data / "CATALOG.031"):
        with start(asset=asset) as base:
            directory = json.loads(fetch(base, "layers"))
            assert test not in {layer["id"] for layer in directory["layers"]}
            assert any("S-63 sample unavailable" in w for w in directory["warnings"])
            assert cells(base, "updated")[a]["update"] == 1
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
            fetch(base, "cells/updated", status=404)
            assert cells(base, "original")[a]["update"] == 0
            # Cancellation in one source leaves the other copy available.
            fetch(base, "features/collections/updated.ADMARE", status=404)
            fetch(base, "features/collections/original.ADMARE")
    update.write_bytes(content)
    # Simulate a reissued base at update 1 with different content.
    original = data / "base" / (a + ".000")
    previous = original.read_bytes()
    original.write_bytes(previous.replace(b"US5NY1AI.000\x1f5\x1f0", b"US5NY1AI.000\x1f5\x1f1"))
    with start(enabled) as base:
        assert not json.loads(fetch(base, "layers"))["warnings"]
        for layer in ("updated", "original"):
            assert cells(base, layer)[a]["update"] == 1
            fetch(base, f"features/collections/{layer}.ADMARE")
    original.write_bytes(previous)
    with start() as base:
        assert not json.loads(fetch(base, "layers"))["warnings"]
        assert cells(base, "updated")[a]["update"] == 1
    print("File configuration, layer selection, sample, cache and restart checks passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--browser", action="store_true", help="Exercise search, directory and WMS-only views in Chromium")
    parser.add_argument("--noaa", type=Path, required=True, help="Two-cell ENC_ROOT with only US5NY1BH listed in CATALOG.031")
    parser.add_argument("--asset", type=Path, required=True, help="Output of tools/sample.py")
    parser.add_argument("--server", type=Path, default=Path("target/release/enc-server"))
    with tempfile.TemporaryDirectory() as tmp:
        run(parser.parse_args(), Path(tmp))
