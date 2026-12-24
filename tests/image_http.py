"""Probe a running image from outside it using the local NOAA US5NY1BH fixture."""
import argparse
import json
import math
import time
from urllib.error import HTTPError, URLError
from urllib.request import urlopen

from live import expect, fetch, png, tile


def wait_ready(base, timeout):
    if not math.isfinite(timeout) or timeout <= 0:
        raise ValueError("Readiness timeout must be a positive number of seconds")
    deadline = time.monotonic() + timeout
    last_error = None
    while (remaining := deadline - time.monotonic()) > 0:
        try:
            with urlopen(base + "/readyz", timeout=min(5, remaining)) as response:
                expect(response.status == 200 and response.read().strip() == b"ready",
                       "Unexpected /readyz response")
                expect("no-store" in response.headers.get("Cache-Control", ""), "missing no-store")
                return
        except HTTPError as error:
            error.close()
            if error.code != 503:
                raise
            last_error = error
        except (URLError, TimeoutError, ConnectionError) as error:
            last_error = error
        time.sleep(max(0, min(0.5, deadline - time.monotonic())))
    raise RuntimeError(f"Readiness timed out after {timeout:g}s: {last_error}")


def probe(base, sample, layer="local", ready_timeout=120):
    wait_ready(base, ready_timeout)
    directory = json.loads(fetch(base, "layers"))
    layers = {layer["id"] for layer in directory["layers"]}
    assert "enc" not in layers and layer in layers and ("enc_s63_test" in layers) == sample, directory
    assert directory["features"]
    ids = {c["id"] for c in json.loads(fetch(base, "features/collections"))["collections"]}
    assert layer + ".BOYLAT" in ids and not any(c.startswith(("enc.", "enc_s63_test.")) for c in ids)
    assert b"setupSearch" in fetch(base, "search.js")
    search = dict(bbox="-73.710,40.600,-73.665,40.625", nameContains="a34")
    result = json.loads(fetch(base, f"features/collections/{layer}.BOYLAT/items", search))
    assert any(f["properties"]["cell"] == "US5NY1BH" for f in result["features"])
    print("Features", len(ids), "collections, A34 found")
    if sample:
        assert len(json.loads(fetch(base, "cells/enc_s63_test"))["cells"]) == 2
    assert json.loads(fetch(base, "cache"))
    for service, version in (("wms", "1.1.1"), ("wms", "1.3.0"), ("wmts", "1.0.0")):
        assert b"Capabilities" in fetch(base, service, {
            "SERVICE": service.upper(), "VERSION": version, "REQUEST": "GetCapabilities"})
    params = dict(SERVICE="WMS", VERSION="1.1.1", REQUEST="GetMap", SRS="EPSG:4326",
                  LAYERS=layer, STYLES="day", BBOX="-73.710,40.600,-73.665,40.625",
                  WIDTH=768, HEIGHT=640, FORMAT="image/png")
    image = fetch(base, "wms", params)
    print("WMS", png(image, (768, 640)))
    assert len(image) > 4096, "unexpectedly small map"
    print("WMTS", png(fetch(base, "wmts", dict(tile(-73.69, 40.61, 16), LAYER=layer)), (256, 256)))
    print("Layers", sorted(layers), directory["warnings"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("url", nargs="?", default="http://127.0.0.1:8080")
    parser.add_argument("--sample", action="store_true")
    parser.add_argument("--layer", default="local")
    parser.add_argument("--ready-timeout", type=float, default=120,
                        help="Seconds to wait for startup and cache warming (default: 120)")
    args = parser.parse_args()
    probe(args.url.rstrip("/"), args.sample, args.layer, args.ready_timeout)
