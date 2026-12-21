"""Local static client plus a two-route proxy for servers without CORS."""
import argparse
from http.client import HTTPConnection, HTTPSConnection, HTTPException
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parent
STATIC = {
    "/": ("index.html", "text/html"),
    "/map.js": ("map.js", "text/javascript"),
    "/style.css": ("style.css", "text/css"),
}
parser = argparse.ArgumentParser(
    description=__doc__, formatter_class=argparse.ArgumentDefaultsHelpFormatter
)
parser.add_argument("--upstream", default="http://127.0.0.1:8080", help="RustMapServer base URL")
parser.add_argument("--port", type=int, default=8792, help="Local client port")
args = parser.parse_args()
origin = urlsplit(args.upstream)
if (
    origin.scheme not in ("http", "https")
    or not origin.hostname
    or origin.username is not None
    or origin.query
    or origin.fragment
):
    parser.error("Use the server base URL, e.g. http://127.0.0.1:8080")
Connection = HTTPSConnection if origin.scheme == "https" else HTTPConnection
prefix = origin.path.rstrip("/")


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        route = urlsplit(self.path)
        if route.path in STATIC:
            name, mime = STATIC[route.path]
            self.reply(200, mime + "; charset=utf-8", (ROOT / name).read_bytes())
            return
        # Only the configured service is reachable. Never follow arbitrary XML URLs.
        if route.path not in ("/wms", "/wmts") or not route.query:
            self.send_error(404)
            return
        conn = Connection(origin.hostname, origin.port, timeout=55)
        headers = {}
        if self.headers.get("X-ENC-Warnings") == "viewport":
            headers["X-ENC-Warnings"] = "viewport"
        try:
            conn.request("GET", prefix + route.path + "?" + route.query, headers=headers)
            res = conn.getresponse()
            result = (
                res.status,
                res.getheader("Content-Type", "text/plain"),
                res.read(),
                res.getheader("X-ENC-Warnings"),
            )
        except (OSError, HTTPException):
            self.send_error(502, "RustMapServer unavailable")
            return
        finally:
            conn.close()
        self.reply(*result)

    def reply(self, status, mime, data, warnings=None):
        try:
            self.send_response(status)
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("X-Content-Type-Options", "nosniff")
            self.send_header(
                "Content-Security-Policy",
                "default-src 'self'; img-src 'self' data:; object-src 'none'; frame-ancestors 'none'",
            )
            if warnings is not None:
                self.send_header("X-ENC-Warnings", warnings)
            self.end_headers()
            self.wfile.write(data)
        except (ConnectionResetError, BrokenPipeError):
            pass


if __name__ == "__main__":
    with ThreadingHTTPServer(("127.0.0.1", args.port), Handler) as app:
        print(f"Open http://127.0.0.1:{app.server_port}/  ->  {args.upstream}", flush=True)
        try:
            app.serve_forever()
        except KeyboardInterrupt:
            pass
