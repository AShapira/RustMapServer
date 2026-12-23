"""Local NOAA viewer or, separately, the authenticated IHO test viewer."""

import argparse
import csv
import json
import math
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener


def dictionaries(root):
    def rows(file, encoding="utf-8"):
        with (root / file).open(encoding=encoding, newline="") as f:
            yield from csv.DictReader(f)

    classes = {r["Acronym"]: r["ObjectClass"] for r in rows("s57objectclasses.csv")}
    names, codes, labels = {}, {}, {}
    for r in rows("s57attributes.csv"):
        names[r["Acronym"]] = r["Attribute"]
        codes[r["Code"]] = r["Acronym"]
    for r in rows("s57expectedinput.csv", "latin1"):
        if r["Code"] in codes:
            labels.setdefault(codes[r["Code"]], {})[r["ID"]] = r["Meaning"]
    return {"classes": classes, "names": names, "labels": labels}


parser = argparse.ArgumentParser(
    description="Local NOAA S-57 viewer for the Rust server on 127.0.0.1:8790"
)
parser.add_argument("--gdal-data", type=Path, default=os.getenv("GDAL_DATA"))
parser.add_argument("--cache-dir", type=Path)
parser.add_argument(
    "--iho-token-file",
    type=Path,
    help="Serve the local IHO test viewer on 8787 using a private bearer file for 8788",
)
parser.add_argument("--catalogue-report", type=Path)
args = parser.parse_args()
iho = args.iho_token_file is not None
port = 8787 if iho else 8789
if iho and (args.cache_dir or args.catalogue_report):
    parser.error("The IHO viewer does not use the NOAA disk store or catalogue.")
auth = {}
if iho:
    auth["Authorization"] = "Bearer " + args.iho_token_file.read_text().strip()


class LocalOnly(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


# The viewer credential is only sent to the fixed local server.
http = build_opener(ProxyHandler({}), LocalOnly())
metadata = {}
if args.gdal_data:
    metadata = dictionaries(args.gdal_data)
if args.catalogue_report:
    report = json.loads(args.catalogue_report.read_text())
    metadata.update(cells=report["active_cells"], date=report["catalogue_valid"][:10])


class Viewer(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if (
            self.headers.get("Host") not in (f"127.0.0.1:{port}", f"localhost:{port}")
            or self.headers.get("Sec-Fetch-Site") == "cross-site"
        ):
            return self.send_error(403)
        u = urlsplit(self.path)
        if u.path in ("/presentation.js", "/presentation.css"):
            return self.reply(Path(__file__).with_name(u.path[1:]).read_bytes(),
                              "text/css" if u.path.endswith(".css") else "text/javascript")
        if u.path == "/objects.js":
            return self.reply(
                Path(__file__).with_name("objects.js").read_bytes(),
                "text/javascript; charset=utf-8",
            )
        if u.path == "/objects.css":
            return self.reply(
                Path(__file__).with_name("objects.css").read_bytes(),
                "text/css; charset=utf-8",
            )
        if u.path == "/" or (iho and u.path == "/iho"):
            page = "compare.html" if iho and u.path == "/" else "noaa.html"
            return self.reply(
                Path(__file__).with_name(page).read_bytes(),
                "text/html; charset=utf-8",
            )
        if u.path == "/metadata":
            return self.reply(json.dumps(metadata).encode(), "application/json")
        if u.path == "/cache" and not args.cache_dir:
            return self.reply(b"{}", "application/json")
        if u.path == "/cache":
            size = os.stat(args.cache_dir).st_blocks
            with os.scandir(args.cache_dir) as entries:
                for entry in entries:
                    try:
                        size += entry.stat(follow_symlinks=False).st_blocks
                    except FileNotFoundError:
                        pass
            return self.reply(
                json.dumps({"mib": round(size / 2048, 1)}).encode(), "application/json"
            )
        if iho and self.headers.get("Sec-Fetch-Site") not in (
            None,
            "same-origin",
            "none",
        ):
            return self.send_error(403)
        if u.path == "/presentation":
            try:
                request = Request(f"http://127.0.0.1:{port + 1}/presentation", headers=auth)
                with http.open(request, timeout=30) as r:
                    return self.reply(r.read(), "application/json")
            except OSError:
                return self.send_error(502)
        service = "/wms" if iho and u.path in ("/s57", "/s63") else u.path
        layer = "enc_s63_test" if iho and u.path != "/s57" else "enc"
        if service not in ("/wms", "/wmts"):
            return self.send_error(404)
        try:
            q = {k: v[0] for k, v in parse_qs(u.query, max_num_fields=64, keep_blank_values=True).items()}
            style = q["style"]
            if style not in ("day", "night", "dusk"):
                raise ValueError
            if service == "/wmts":
                z, x, y = (int(q[k]) for k in ("z", "x", "y"))
                if not (0 <= z <= 22 and 0 <= x < 2**z and 0 <= y < 2**z):
                    raise ValueError
                params = {
                    "SERVICE": "WMTS",
                    "REQUEST": "GetTile",
                    "VERSION": "1.0.0",
                    "LAYER": layer,
                    "STYLE": style,
                    "TILEMATRIXSET": "WebMercatorQuad",
                    "TILEMATRIX": z,
                    "TILEROW": y,
                    "TILECOL": x,
                    "FORMAT": "image/png",
                }
            else:
                w, h = int(q["w"]), int(q["h"])
                bbox = list(map(float, q["bbox"].split(",")))
                if (
                    len(bbox) != 4
                    or not all(math.isfinite(v) and abs(v) <= 20100000 for v in bbox)
                    or not (1 <= w <= 3200 and 1 <= h <= 2200)
                ):
                    raise ValueError
                params = {
                    "SERVICE": "WMS",
                    "REQUEST": "GetMap",
                    "VERSION": "1.1.1",
                    "SRS": "EPSG:3857",
                    "LAYERS": layer,
                    "STYLES": style,
                    "WIDTH": w,
                    "HEIGHT": h,
                    "BBOX": ",".join(map(str, bbox)),
                    "FORMAT": "image/png",
                    "TRANSPARENT": "TRUE",
                }
            params.update({k: v for k, v in q.items() if k.startswith("ENC_")})
            kind = "image/png"
            if "i" in q or "j" in q:
                i, j = int(q["i"]), int(q["j"])
                kind = "application/json"
                params.update(REQUEST="GetFeatureInfo", FEATURE_COUNT=16, BUFFER=18)
                if service == "/wmts":
                    params.update(I=i, J=j, INFOFORMAT=kind)
                else:
                    params.update(X=i, Y=j, QUERY_LAYERS=layer, INFO_FORMAT=kind)
            url = f"http://127.0.0.1:{port + 1}" + service + "?" + urlencode(params)
            viewport = (
                iho
                and service == "/wmts"
                and kind == "image/png"
                and self.headers.get("X-ENC-Warnings") == "viewport"
            )
            request = Request(url, headers=auth)
            if viewport:
                request.add_header("X-ENC-Warnings", "viewport")
            with http.open(request, timeout=30) as r:
                if r.headers.get_content_type() != kind:
                    raise ValueError
                warnings = r.headers.get("X-ENC-Warnings") if viewport else None
                if viewport and not warnings:
                    return self.send_error(502)
                presentation = r.headers.get("X-ENC-Presentation")
                content = r.read()
        except (KeyError, ValueError):
            return self.send_error(400)
        except HTTPError as e:
            return self.send_error(e.code)
        except OSError:
            return self.send_error(502)
        self.reply(content, kind, warnings, presentation)

    def reply(self, data, mime, warnings=None, presentation=None):
        self.send_response(200)
        if presentation:
            self.send_header("X-ENC-Presentation", presentation)
        if warnings is not None:
            self.send_header("X-ENC-Warnings", warnings)
            self.send_header("Vary", "X-ENC-Warnings")
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Cache-Control", "private, no-store")
        self.send_header("Cross-Origin-Resource-Policy", "same-origin")
        self.send_header(
            "Content-Security-Policy",
            "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; frame-ancestors 'none'",
        )
        self.end_headers()
        try:
            self.wfile.write(data)
        except (BrokenPipeError, ConnectionResetError):
            pass


ThreadingHTTPServer(("127.0.0.1", port), Viewer).serve_forever()
