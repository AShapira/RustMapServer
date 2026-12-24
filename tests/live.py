"""Exercise the installed HTTP service with NOAA US5NY1AI and optional IHO originals."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import contextlib
import hashlib
import io
import json
import math
import os
from pathlib import Path
import queue
import secrets
import shutil
import signal
import struct
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET

PNG = b"\x89PNG\r\n\x1a\n"


def expect(value, message):
    if not value:
        raise AssertionError(message)


def check_host():
    # Run the harness in a cgroup with swapping disabled. Each server inherits it.
    group = Path("/sys/fs/cgroup") / Path("/proc/self/cgroup").read_text().split("0::")[1].strip().lstrip("/")
    expect(any((p / "memory.swap.max").is_file() and (p / "memory.swap.max").read_text().strip() == "0"
               for p in (group, *group.parents)), "use a cgroup with MemorySwapMax=0")


@contextlib.contextmanager
def launch(binary, args, hardened):
    prefix = []
    if hardened:
        prefix = ["prlimit", "--core=0:0", "--", "setpriv", "--no-new-privs", "--landlock-access", "fs",
                  "--landlock-rule", "path-beneath:execute,read-file,read-dir:/"]
        if "--cache-dir" in args:
            root = args[args.index("--cache-dir")+1]
            prefix += ["--landlock-rule", f"path-beneath:write-file,make-reg,remove-file,truncate:{root}"]
        prefix.append("--")
    process = subprocess.Popen([*prefix, str(binary), "--listen", "127.0.0.1:0", "--wmts", *args],
                               stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    lines = queue.Queue()
    def collect():
        for line in process.stderr:
            lines.put(line.strip())
        lines.put(None)
    reader = threading.Thread(target=collect, daemon=True)
    reader.start()
    def wait_line(prefix):
        deadline = time.monotonic() + 180
        while time.monotonic() < deadline:
            line = lines.get(timeout=max(0.1, deadline-time.monotonic()))
            if line is None:
                raise RuntimeError("server exited during " + prefix)
            if line.startswith(prefix):
                return line
            print(line, flush=True)
        raise RuntimeError("timeout during " + prefix)
    try:
        line = wait_line("Listening on ")
        yield "http://" + line.removeprefix("Listening on "), process, wait_line
    finally:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
        reader.join(timeout=3)
        process.stderr.close()


def fetch(base, path, params=None, token=None, status=200, *, viewport=False, headers_out=None):
    req = urllib.request.Request(base + "/" + path + ("?" + urllib.parse.urlencode(params) if params else ""))
    if viewport:
        req.add_header("X-ENC-Warnings", "viewport")
    if token:
        req.add_header("Authorization", "Bearer " + token)
    try:
        response = urllib.request.urlopen(req, timeout=30)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        body = response.read()
        expect(response.status == status, f"{path} expected {status}, got {response.status}: {body[:190]!r}")
        expect("no-store" in response.headers.get("Cache-Control", ""), "missing no-store")
        if headers_out is not None:
            headers_out.update(response.headers)
        return body


def tile(x, y, zoom):
    n = 1 << zoom
    row = int((1 - math.asinh(math.tan(math.radians(y))) / math.pi) * n / 2)
    return dict(SERVICE="WMTS", REQUEST="GetTile", VERSION="1.0.0", LAYER="enc", FORMAT="image/png",
                STYLE="day", TILEMATRIXSET="WebMercatorQuad", TILEMATRIX=zoom,
                TILECOL=int((x + 180) / 360 * n), TILEROW=row)


def png(body, dimensions):
    expect(body.startswith(PNG) and struct.unpack(">II", body[16:24]) == dimensions, "invalid PNG size")
    return hashlib.sha256(body).hexdigest()


def public_views(base, token, chart):
    """Compare a WMS view and the four quadrants of one public metatile."""
    def view(service, params, dimensions):
        headers = {}
        body = fetch(base, service, params, token, headers_out=headers)
        report = json.loads(headers["x-enc-presentation"])
        expect(report["update"] == 1, f"stale {service} report: {report}")
        return png(body, dimensions), report

    wms = view("wms", chart, (768, 640))
    t = tile(-73.5947141, 40.5710035, 16)
    col, row = t["TILECOL"] // 2 * 2, t["TILEROW"] // 2 * 2
    tiles = [dict(t, TILECOL=col + x, TILEROW=row + y) for y in range(2) for x in range(2)]
    with ThreadPoolExecutor(4) as pool:
        images = list(pool.map(lambda q: view("wmts", q, (256, 256)), tiles))
    return wms, images


def check_tile_join(base, t, token, chart):
    from PIL import Image
    world = 20037508.342789244
    resolution = 2 * world / (256 * (1 << t["TILEMATRIX"]))
    col, row = t["TILECOL"] // 2 * 2, t["TILEROW"] // 2 * 2
    left = -world + (col * 256 - 64) * resolution
    top = world - (row * 256 - 64) * resolution
    bounds = (left, top - 640 * resolution, left + 640 * resolution, top)
    reference = fetch(base, "wms", {**chart, "SRS":"EPSG:3857", "WIDTH":640, "HEIGHT":640,
                                    "BBOX":",".join(map(str, bounds))}, token)
    with Image.open(io.BytesIO(reference)) as image:
        for dx in range(2):
            for dy in range(2):
                tile_bytes = fetch(base, "wmts", {**t,"TILECOL":col+dx,"TILEROW":row+dy}, token)
                with Image.open(io.BytesIO(tile_bytes)) as single:
                    x, y = 64 + dx*256, 64 + dy*256
                    expect(single.convert("RGBA").tobytes() == image.crop((x,y,x+256,y+256)).convert("RGBA").tobytes(),
                           "neighboring tiles do not reproduce their shared WMS label layout")


def check_warning(body):
    from PIL import Image
    with Image.open(io.BytesIO(body)) as image:
        image = image.convert("RGB")
        expect(image.getpixel((0,image.height-1)) == (255,225,100), "protected warning banner is missing")
        bottom = image.crop((0, image.height-35, image.width, image.height))
        expect(bottom.convert("L").getextrema()[0] < 60, "protected warning text is missing")


def check_feature_info(base, token, chart, axis, update):
    def get(q, status=200):
        return fetch(base, q["SERVICE"].lower(), q, token, status)

    caps = ET.fromstring(get(dict(SERVICE="WMS", VERSION="1.3.0", REQUEST="GetCapabilities")))
    expect(caps.find(".//{*}Request/{*}GetFeatureInfo") is not None, "missing WMS identify operation")
    expect(any(n.get("queryable") == "1" and n.findtext("{*}Name") == "enc"
               for n in caps.findall(".//{*}Layer")), "missing WMS queryable layer")
    caps = ET.fromstring(get(dict(SERVICE="WMTS", VERSION="1.0.0", REQUEST="GetCapabilities")))
    expect(caps.find(".//{*}Operation[@name='GetFeatureInfo']") is not None, "missing WMTS identify operation")
    formats = {e.text for e in caps.findall(".//{*}InfoFormat")}
    expect(formats == {"application/json","text/html","text/plain","application/vnd.ogc.gml"}, "WMTS formats")

    # NOAA US5NY1AI, sounding record 954, with a depth of 5.6 metres.
    lon, lat = -73.5947141, 40.5710035
    t = dict(tile(lon,lat,16), REQUEST="GetFeatureInfo", I=125,J=75,
             INFOFORMAT="application/json",FEATURE_COUNT=10)
    expect(all(f["properties"]["class"] != "SOUNDG" for f in json.loads(get(t))["features"]),
           "unexpected default spot sounding")
    t["ENC_SHOW_GROUPS"] = "soundings"
    r = json.loads(get(t))
    h = r["features"][0]
    expect(h["properties"]["depth_m"] == 5.6 and h["properties"]["class"] == "SOUNDG"
           and h["properties"]["update"] == update, "incorrect sounding or chart version")
    expect(h["geometry"]["coordinates"] == [lon, lat], "wrong geographic point")
    edge = 20037508.342789244
    span = edge*2/65536
    left, top = t["TILECOL"]*span-edge, edge-t["TILEROW"]*span
    q = dict(chart, REQUEST="GetFeatureInfo", QUERY_LAYERS="enc", INFO_FORMAT="application/json",
             SRS="EPSG:3857", BBOX=f"{left},{top-span},{left+span},{top}",WIDTH=256,HEIGHT=256,X=125,Y=75)
    q["ENC_SHOW_GROUPS"] = "soundings"
    w = json.loads(get(q))
    expect(w["features"] == [h], "WMS and WMTS did not agree at identical pixels")
    for query, expected in ((q, w), (t, r)):
        expect(json.loads(get(dict(query, ENC_UPDATE_REVIEW="true")))["features"] == expected["features"],
               "review overlay changed the pick results")
    a = dict(chart, REQUEST="GetFeatureInfo", QUERY_LAYERS="enc", INFO_FORMAT="application/json",
             X=384,Y=320,FEATURE_COUNT=10)
    b = dict(axis, REQUEST="GetFeatureInfo", QUERY_LAYERS="enc", INFO_FORMAT="application/json",
             I=384,J=320,FEATURE_COUNT=10)
    a["ENC_DISPLAY"] = b["ENC_DISPLAY"] = "all"
    expect(json.loads(get(a)) == json.loads(get(b)), "identify axis order mismatch")
    expect(len(json.loads(get(a))["features"])>1, "missing overlapping objects")
    expect(not json.loads(get(dict(a,BBOX="0,0,0.075,0.075")))["features"], "outside coverage")
    for endpoint, field in ((t,"INFOFORMAT"),(q,"INFO_FORMAT")):
        expect(b"SOUNDG" in get({**endpoint,field:"text/plain"}), "plain text response")
        expect(b"<table>" in get({**endpoint,field:"text/html"}), "HTML response")
        gml = ET.fromstring(get({**endpoint,field:"application/vnd.ogc.gml"}))
        expect(gml.findtext(".//{*}class") == "SOUNDG", "invalid GML")
    for bad, code in [(dict(t,J=256),"PointIJOutOfRange"), (dict(a,X=-1),"InvalidPoint"),
                      (dict(b,I=768),"InvalidPoint"),(dict(a,QUERY_LAYERS="other"),"LayerNotDefined"),
                      (dict(t,BUFFER=33),"InvalidParameterValue"),(dict(a,FEATURE_COUNT=0),"InvalidParameterValue"),
                      (dict(a,INFO_FORMAT="bogus"),"InvalidFormat"),(dict(t,TILEROW=65536),"TileOutOfRange")]:
        expect(code.encode() in get(bad,400), "incorrect feature info error " + code)
    fetch(base, "wmts", t, status=401)
    fetch(base, "wms", a, status=401)


def run(options):
    if options.hardened:
        check_host()
    fixture = options.noaa
    with tempfile.TemporaryDirectory(prefix="enc-live-") as path:
        root = Path(path)
        inputs = root / "originals"
        inputs.mkdir()
        shutil.copyfile(fixture / "US5NY1AI.000", inputs / "US5NY1AI.000")
        args = ["--charts", inputs]
        cache = root / "cache"
        disk_mib = 16

        def saved():
            return {f.name: (f.stat().st_mtime_ns, f.stat().st_size) for f in cache.glob("*")}

        def stats():
            process.send_signal(signal.SIGUSR1)
            result = json.loads(wait_line("Cache stats ").split(" ", 2)[2])
            expect(result["PEAK_DISK"] <= disk_mib * 2**20, "disk quota exceeded")
            return result

        def check_warm_views():
            before = stats()
            expect(public_views(base, token, chart) == reference, "warm images or reports differ")
            after = stats()
            expect(after["TILE_HITS"] == before["TILE_HITS"] + 4, "missing disk tile hits")
            expect(after["RAM_HITS"] > before["RAM_HITS"], "WMS missed the resident cell")
            for key in ("DRAWS", "CELL_HITS", "DECODES", "WRITES"):
                expect(before[key] == after[key], f"unexpected warm work: {key}")

        tokens = [secrets.token_urlsafe(32) for _ in range(3)]
        acl = root / "access.json"
        def write_policy():
            grants = []
            for i, token in enumerate(tokens):
                cells = [["NO4D0512"], ["NO5F1615"], []][i] if options.iho else []
                grants.append(dict(token_sha256=hashlib.sha256(token.encode()).hexdigest(),
                                   s63_cells=cells, s63_tiles=i == 1, s63_feature_info=i == 1))
            acl.write_text(json.dumps(dict(protected_seats=1, clients=grants)))
        write_policy()
        args += ["--access", acl]
        if options.iho:
            args += ["--s63-test", options.iho]
        if options.cached:
            cache.mkdir(mode=0o700)
            args += ["--workers", "4"]
            control = [*args, "--no-tile-sharing"]
            args += ["--cache-dir", cache, "--cache-stats", "--cache-min-free-mib", "0",
                     "--disk-cache-mib", str(disk_mib)]

        caps = dict(SERVICE="WMS", REQUEST="GetCapabilities", VERSION="1.3.0")
        chart = dict(SERVICE="WMS", REQUEST="GetMap", VERSION="1.1.1", LAYERS="enc",
                     STYLES="day", SRS="EPSG:4326", BBOX="-73.650,40.500,-73.575,40.575",
                     WIDTH=768, HEIGHT=640, FORMAT="image/png", TRANSPARENT="TRUE")
        axis = {**chart, "VERSION":"1.3.0", "CRS":"EPSG:4326", "BBOX":"40.500,-73.650,40.575,-73.575"}
        del axis["SRS"]
        tcaps = dict(SERVICE="WMTS", REQUEST="GetCapabilities", VERSION="1.0.0")

        with launch(options.server, args, options.hardened) as (base, process, wait_line):
            fetch(base,"healthz")
            fetch(base,"wms",caps,status=401)
            token = tokens[0]
            fetch(base, "presentation", status=401)
            assert json.loads(fetch(base, "presentation", token=token))["default_profile"] == "standard"
            def wms(params, status=200):
                return fetch(base,"wms",params,token,status)
            expect(ET.fromstring(wms(caps)).tag.endswith("WMS_Capabilities"), "invalid capabilities")
            expect(ET.fromstring(wms({**caps,"VERSION":"1.1.1"})).tag == "WMT_MS_Capabilities", "wrong 1.1.1 document")
            expect(len(ET.fromstring(fetch(base,"wmts",tcaps,token)).findall(".//{*}TileMatrix")) == 23, "matrix levels")
            start = time.monotonic()
            if options.cached:
                expect(stats()["IMPORTS"] == 1, "unexpected fresh import count")
                if options.iho:
                    files = saved()
                    # Force a cold public cell load from inside a protected request.
                    for layers in ("enc,enc_s63_test","enc_s63_test,enc"):
                        wms({**chart,"LAYERS":layers,"STYLES":"day,day"})
                    expect(saved() == files, "mixed map wrote a public entry")
                    process.send_signal(signal.SIGHUP)
                    wait_line("Chart catalogue reloaded")
            check_feature_info(base, token, chart, axis, 0)
            base_pixels = png(wms(chart), (768,640))
            expect(png(wms(axis), (768,640)) == base_pixels, "axis-order mismatch")
            expect(png(wms({**chart,"STYLES":"night"}),(768,640)) != base_pixels,"palette unchanged")
            expect(png(wms({**chart,"BBOX":"0,0,0.075,0.075"}),(768,640)) != base_pixels,"fixture has no visible features")
            for field, bad in [("WIDTH",0), ("FORMAT","image/svg+xml"), ("STYLES","unknown"), ("BBOX","nan,0,1,1")]:
                ET.fromstring(wms({**chart,field:bad},400))
            wms({**caps, "REQUEST":"GetFeatureInfo"},400)
            t = tile(-73.61,40.54,14)
            pixels = png(fetch(base,"wmts",t,token),(256,256))
            expect(pixels == png(fetch(base,"wmts",t,token),(256,256)), "tile repeat differs")
            fetch(base,"wmts",{**t,"TILECOL":1<<14},token,400)
            if options.cached:
                fetch(base,"wmts",t,status=401)
                expect(stats()["TILE_HITS"] >= 1, "tile was not cached")
                expect(any(cache.glob("c-*")), "missing public decoded cell")
                expect(any(cache.glob("i-*")), "missing index entry")
                for z in (0,14):
                    for style in ("day","dusk","night"):
                        q = {**tile(-73.61,40.54,z),"STYLE":style}
                        raw = fetch(base,"wmts",q,token)
                        expect(fetch(base,"wmts",q,token) == raw, "tile key mismatch")
            if options.check_pixels:
                check_tile_join(base,t,token,chart)
            if options.iho:
                expect(b"enc_s63_test" in wms(caps), "missing protected layer")
                expect(b"enc_s63_test" not in fetch(base,"wms",caps,tokens[2]), "unauthorized layer disclosure")
                expect(b"enc_s63_test" not in fetch(base,"wmts",tcaps,token), "tile permission disclosure")
                a = {**chart,"LAYERS":"enc_s63_test","BBOX":"6.16,57.65,6.22,57.71"}
                b = {**a,"BBOX":"7.8,63.08,7.86,63.14"}
                files = saved()
                private_q = dict(a, REQUEST="GetFeatureInfo", QUERY_LAYERS="enc_s63_test",
                                 INFO_FORMAT="application/json", X=384,Y=320)
                expect(b"LayerNotQueryable" in wms(private_q,400), "image-only grant disclosed attributes")
                protected_image = wms(a)
                view_a = png(protected_image,(768,640))
                png(wms(dict(a, ENC_UPDATE_REVIEW="true")), (768,640))
                if options.check_pixels:
                    check_warning(protected_image)
                    check_warning(wms({**a,"LAYERS":"enc_s63_test,enc","STYLES":"day,night"}))
                expect(view_a != png(wms(b),(768,640)), "unauthorized cell rendered")
                expect(b"required chart warnings" in wms({**a,"WIDTH":12,"HEIGHT":12},400), "missing warning diagnostic")
                fetch(base,"wms",b,tokens[1],429)
                fetch(base,"wms",private_q,tokens[1],429)
                fetch(base,"wms",a,tokens[2],400)
                fetch(base,"wmts",{**t,"LAYER":"enc_s63_test"},token,400)
                expect(saved()==files, "protected request wrote cache files")
            # Simulate the operator replacing the source delivery outside the service.
            shutil.copyfile(fixture / "US5NY1AI.001", inputs / "US5NY1AI.002")
            process.send_signal(signal.SIGHUP)
            wait_line("Reload failed")
            expect(base_pixels == png(wms(chart),(768,640)), "failed update changed live chart")
            expect(pixels == png(fetch(base, "wmts", t, token), (256, 256)), "failed update changed tile")
            if options.cached:
                draws = stats()["DRAWS"]
            (inputs / "US5NY1AI.002").rename(inputs / "US5NY1AI.001")
            process.send_signal(signal.SIGHUP)
            # A small delivery may finish loading before the request reaches the server.
            with ThreadPoolExecutor(2) as pool:
                pending_tile = pool.submit(fetch, base, "wmts", t, token)
                during = png(wms(chart), (768, 640))
                during_tile = png(pending_tile.result(), (256, 256))
            wait_line("Chart catalogue reloaded")
            check_feature_info(base, token, chart, axis, 1)
            updated = png(wms(chart),(768,640))
            expect(during in (base_pixels, updated), "inconsistent map during reload")
            expect(updated != base_pixels, "the applied NOAA update had no visible effect in the reference viewport")
            new_tile = fetch(base, "wmts", t, token)
            expect(during_tile in (pixels, png(new_tile, (256, 256))), "inconsistent tile during reload")
            if options.cached:
                expect(stats()["DRAWS"] == draws+1,"old generation used after update")
                expect(fetch(base,"wmts",t,token)==new_tile,"replacement tile changed")
                # Use this same executable and updated delivery as the uncached control.
                with launch(options.server, control, options.hardened) as (other, _, _):
                    reference = public_views(other, token, chart)
                expect(public_views(base, token, chart) == reference, "cold images or reports differ")
                check_warm_views()
                expect(stats()["REVIEW_BUILDS"] == 0, "ordinary maps or picks compared update history")
            detail = dict(chart, ENC_DISPLAY="all", ENC_TEXT="all", ENC_SCAMIN="false", ENC_SAFETY_CONTOUR=4)
            ordinary = wms(detail)
            review = dict(detail, ENC_UPDATE_REVIEW="true")
            with ThreadPoolExecutor(2) as pool:
                images = list(pool.map(wms, [review] * 4))
            expect(len(set(images)) == 1 and images[0] != ordinary, "missing or inconsistent correction overlay")
            expect(wms(detail) == ordinary, "review marks leaked into an ordinary map")
            if options.cached:
                expect(stats()["REVIEW_BUILDS"] == 1, "concurrent review repeated the comparison")
            # A broken ACL must never make the open layer anonymous or retain a protected grant.
            acl.write_text("{")
            process.send_signal(signal.SIGHUP)
            wait_line("Reload failed")
            fetch(base,"wms",caps,token,503)
            fetch(base,"wmts",t,token,503)
            write_policy()
            process.send_signal(signal.SIGHUP)
            wait_line("Chart catalogue reloaded")
            expect(updated == png(wms(chart),(768,640)), "wrong generation after policy recovery")
            print("WMS, WMTS, access and reload checks passed in %.2fs" % (time.monotonic()-start))

        with launch(options.server, args, options.hardened) as (base, process, wait_line):
            expect(updated == png(fetch(base,"wms",chart,tokens[2]),(768,640)), "restart changed updated image")
            if options.cached:
                expect(fetch(base,"wmts",t,token)==new_tile, "restart tile differs")
                st=stats()
                expect((st["INDEX_HITS"],st["CELL_HITS"],st["TILE_HITS"])==(1,1,1), "restart missed cache")
                check_warm_views()
                expect(stats()["REVIEW_HITS"] == 0, "ordinary requests loaded correction geometry")
            expect(fetch(base, "wms", review, token) == images[0], "restart changed correction overlay")
            if options.cached:
                st = stats()
                expect((st["REVIEW_HITS"], st["REVIEW_BUILDS"]) == (1, 0), "restart missed cached corrections")
            if options.iho:
                files = saved()
                expect(b"enc_s63_test" in fetch(base,"wmts",tcaps,tokens[1]), "licensed tiles missing")
                t = {**tile(7.82,63.11,13),"LAYER":"enc_s63_test"}
                info = dict(t, REQUEST="GetFeatureInfo", INFOFORMAT="application/json", I=128, J=128)
                pick = json.loads(fetch(base,"wmts",info,tokens[1]))
                expect(pick["warnings"] and pick["features"],"protected features or warnings missing")
                expect(all(f["properties"]["cell"] == "NO5F1615" for f in pick["features"]), "foreign cell")
                expect(not json.loads(fetch(base,"wms",private_q,tokens[1]))["features"], "cross-user attributes")
                fetch(base,"wmts",info,tokens[0],400)
                protected_tile = fetch(base,"wmts",t,tokens[1])
                png(protected_tile,(256,256))
                review_tile = fetch(base, "wmts", dict(t, ENC_UPDATE_REVIEW="true"), tokens[1])
                png(review_tile, (256, 256))
                headers = {}
                mosaic = fetch(base, "wmts", t, tokens[1], viewport=True, headers_out=headers)
                png(mosaic, (256, 256))
                expect(json.loads(headers["x-enc-warnings"]) == pick["warnings"], "lost viewport warnings")
                expect(mosaic != protected_tile, "warning still embedded in viewport tile")
                fetch(base, "wmts", t, tokens[0], 400, viewport=True)
                fetch(base, "wmts", t, None, 401, viewport=True)
                empty_headers = {}
                fetch(base, "wmts", {**tile(-73.61,40.54,14),"LAYER":"enc_s63_test"},
                      tokens[1], viewport=True, headers_out=empty_headers)
                expect(json.loads(empty_headers["x-enc-warnings"]) == [], "warnings outside coverage")
                expect(fetch(base,"wmts",t,tokens[1]) == protected_tile, "standalone warning changed")
                if options.check_pixels:
                    from PIL import Image
                    check_warning(protected_tile)
                    check_warning(review_tile)
                    with Image.open(io.BytesIO(mosaic)) as image:
                        expect(image.convert("RGB").getpixel((0,255)) != (255,225,100),
                               "warning still covers the bottom of the viewport tile")
                # The second user has no grant over the first user's coverage.
                expect(png(fetch(base,"wms",a,tokens[1]),(768,640)) != view_a, "cross-user access")
                expect(saved()==files, "protected tile persisted")
        print("Restart checks passed")

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", type=Path, required=True)
    parser.add_argument("--noaa", type=Path, required=True, help="Directory with US5NY1AI.000 and .001")
    parser.add_argument("--iho", type=Path, help="Original S-63 Appendix 1 v1.5 ZIP")
    parser.add_argument("--cached", action="store_true", help="Compare RAM-only rendering with cold, warm and reopened disk caches")
    parser.add_argument("--hardened", action="store_true", help="Require a zero-swap cgroup and restrict writes to the optional cache")
    parser.add_argument("--check-pixels", action="store_true", help="Use Pillow to check tile joins and warning pixels")
    run(parser.parse_args())
