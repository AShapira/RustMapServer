"""Offline, viewer-shaped WMS/WMTS workload. Use a dedicated load generator."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import http.client
import json
import math
import ssl
import struct
import sys
import threading
import time
from urllib.parse import urlencode, urlsplit

EDGE = 20037508.342789244
WIDTH, HEIGHT = 768, 640


def viewport(mode, area, step, layer):
    lon, lat, zoom = area
    # Revisit a popular viewport, then pan and zoom around the same cell.
    zoom += (step // 4) % 2
    size = 256 << zoom
    left = round((lon + 180) / 360 * size) - WIDTH // 2 + (step % 4) * 64
    top = round((1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2 * size) - HEIGHT // 2
    left = max(0, min(left, size - WIDTH))
    top = max(0, min(top, size - HEIGHT))
    if mode == "wms":
        scale = 2 * EDGE / size
        bounds = (left * scale - EDGE, EDGE - (top + HEIGHT) * scale,
                  (left + WIDTH) * scale - EDGE, EDGE - top * scale)
        params = dict(SERVICE="WMS", VERSION="1.1.1", REQUEST="GetMap", LAYERS=layer,
                      STYLES="day", SRS="EPSG:3857", BBOX=",".join(map(str, bounds)),
                      WIDTH=WIDTH, HEIGHT=HEIGHT, TRANSPARENT="TRUE", FORMAT="image/png")
        yield "wms?" + urlencode(params), (WIDTH, HEIGHT)
        return
    # Use the same metatile order and four parallel fetches as viewer/noaa.html.
    for y in range(top // 512 * 2, (top + HEIGHT + 255) // 256, 2):
        for x in range(left // 512 * 2, (left + WIDTH + 255) // 256, 2):
            for row in (y, y + 1):
                for col in (x, x + 1):
                    if (left - 256 < col * 256 < left + WIDTH and
                            top - 256 < row * 256 < top + HEIGHT):
                        params = dict(SERVICE="WMTS", VERSION="1.0.0", REQUEST="GetTile",
                                      LAYER=layer, STYLE="day", TILEMATRIXSET="WebMercatorQuad",
                                      TILEMATRIX=zoom, TILEROW=row, TILECOL=col, FORMAT="image/png")
                        yield "wmts?" + urlencode(params), (256, 256)


class Client:
    def __init__(self, url):
        self.base = urlsplit(url.rstrip("/"))
        self.context = ssl.create_default_context()
        self.local = threading.local()

    def get(self, path):
        if not hasattr(self.local, "conn"):
            kwargs = dict(host=self.base.hostname, port=self.base.port, timeout=10)
            if self.base.scheme == "https":
                self.local.conn = http.client.HTTPSConnection(context=self.context, **kwargs)
            else:
                self.local.conn = http.client.HTTPConnection(**kwargs)
        conn = self.local.conn
        try:
            conn.request("GET", self.base.path + "/" + path)
            with conn.getresponse() as r:
                return r.status, r.getheader("X-ENC-Revision"), r.read()
        except (OSError, http.client.HTTPException):
            conn.close()
            return 0, None, b""

    def image(self, job, revision):
        path, dimensions = job
        codes = []
        for attempt in range(5):
            code, current, data = self.get(path)
            codes.append(code)
            if code != 503 or attempt == 4:
                break
            time.sleep(0.130 * 2**attempt)
        valid = (code == 200 and current == revision and len(data) >= 32
                 and data.startswith(b"\x89PNG\r\n\x1a\n") and data[-8:-4] == b"IEND"
                 and struct.unpack(">II", data[16:24]) == dimensions)
        return valid, codes


def summary(rows):
    times = sorted(ms for ms, ok, _ in rows if ok)
    codes = [codes for _, _, results in rows for valid, codes in results]
    p95 = times[math.ceil(len(times) * 0.95) - 1] if times else None
    ratio = len(times) / len(rows) if rows else 0
    return dict(views=len(rows), completed=len(times), success=ratio,
                p95_ms=round(p95, 2) if times else None,
                missed_deadlines=sum(not results for _, _, results in rows),
                first_attempt_errors=sum(c[0] != 200 for c in codes),
                retries=sum(len(c) - 1 for c in codes),
                status_counts=dict(Counter(code for c in codes for code in c)),
                passed=ratio >= 0.99 and p95 is not None and p95 <= 2000)


def run(args):
    client = Client(args.url)
    layer = args.layer
    def initialize(_):
        status, revision, _ = client.get("viewer?" + urlencode({"layer": layer}))
        code, current, body = client.get("cells/" + layer)
        if status != 200 or code != 200 or not revision or current != revision:
            raise RuntimeError(f"Session initialization failed (viewer {status}, cells {code}, check revision)")
        return revision

    with ThreadPoolExecutor(min(args.sessions, 12)) as pool:
        revisions = set(pool.map(initialize, range(args.sessions)))
    if len(revisions) != 1:
        raise RuntimeError("Multiple deliveries served during initialization")
    revision = revisions.pop()
    areas = []
    for lon, lat, zoom in args.area:
        if not (-180 <= lon <= 180 and -85 <= lat <= 85 and zoom.is_integer() and 2 <= zoom <= 21):
            raise ValueError("Use longitude -180..180, latitude -85..85 and integer zoom 2..21")
        areas.append((lon, lat, int(zoom)))
    if not areas:
        _, current, body = client.get("cells/" + layer)
        if current != revision:
            raise RuntimeError("Delivery changed")
        centers = [c["center"] for c in json.loads(body)["cells"] if c["center"] and abs(c["center"][1]) <= 85]
        if not centers:
            raise RuntimeError("Specify at least one --area")
        areas = [(*c, 14) for c in centers[::max(1, len(centers)//12)][:12]]

    def session(index):
        mode = "wmts" if index % 2 else "wms"
        results = {"warmup": [], "measured": []}
        with ThreadPoolExecutor(4 if mode == "wmts" else 1) as requests:
            tick = 0
            while True:
                offset = (tick + index / args.active) * args.interval
                if offset >= args.warmup + args.seconds:
                    break
                bucket = results["warmup" if offset < args.warmup else "measured"]
                due = start + offset
                time.sleep(max(0, due - time.monotonic()))
                if time.monotonic() >= due + args.interval:
                    bucket.append((0, False, []))
                else:
                    area = areas[(index // 2 + tick // 8) % len(areas)]
                    jobs = viewport(mode, area, tick, layer)
                    images = list(requests.map(lambda job: client.image(job, revision), jobs))
                    bucket.append(((time.monotonic() - due)*1000,
                                   bool(images) and all(ok for ok, _ in images), images))
                tick += 1
        return mode, results

    print(f"Initialized {args.sessions} sessions, starting {args.active} active users", file=sys.stderr, flush=True)
    start = time.monotonic() + 0.25
    with ThreadPoolExecutor(args.active) as pool:
        runs = list(pool.map(session, range(args.active)))
    report = dict(revision=revision, sessions=args.sessions, active=args.active, locations=len(areas),
                  warmup_seconds=args.warmup, measured_seconds=args.seconds, interval_seconds=args.interval)
    for phase in ("warmup", "measured"):
        report[phase] = {mode: summary([r for kind, data in runs if kind == mode for r in data[phase]])
                         for mode in ("wms", "wmts")}
    print(json.dumps(report, indent=2))
    return all(r["passed"] for r in report["measured"].values())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("url", help="Application base URL, preferably through the site ingress")
    parser.add_argument("--layer", default="local", help="Configured S-57 source ID (default: local)")
    parser.add_argument("--area", nargs=3, type=float, action="append", default=[],
                        metavar=("LON", "LAT", "ZOOM"), help="Repeat for representative locations")
    parser.add_argument("--sessions", type=int, default=300)
    parser.add_argument("--active", type=int, default=50)
    parser.add_argument("--interval", type=float, default=5)
    parser.add_argument("--warmup", type=int, default=300)
    parser.add_argument("--seconds", type=int, default=1800)
    args = parser.parse_args()
    if not (2 <= args.active <= args.sessions and args.active % 2 == 0 and args.warmup >= 0
            and 0 < args.interval <= args.seconds and urlsplit(args.url).scheme in ("http", "https")):
        parser.error("Use an HTTP(S) URL, an even active count within sessions and valid durations")
    raise SystemExit(0 if run(args) else 1)
