"""Probe a running image from outside it using the local NOAA US5NY1BH fixture."""
import argparse
import json
import time
from urllib.error import URLError

from live import fetch, png, tile


def probe(base, sample):
    for _ in range(60):
        try:
            if b"ready" in fetch(base, "healthz"):
                break
        except URLError:
            pass
        time.sleep(0.5)
    else:
        raise RuntimeError("readiness timeout")
    directory = json.loads(fetch(base, "layers"))
    layers = {layer["id"] for layer in directory["layers"]}
    assert "enc" in layers and ("enc_s63_test" in layers) == sample, directory
    if directory.get("features"):
        ids = {c["id"] for c in json.loads(fetch(base, "features/collections"))["collections"]}
        assert "enc.BOYLAT" in ids and not any(c.startswith("enc_s63_test.") for c in ids)
        assert b"setupSearch" in fetch(base, "search.js")
        search = dict(bbox="-73.710,40.600,-73.665,40.625", nameContains="a34")
        result = json.loads(fetch(base, "features/collections/enc.BOYLAT/items", search))
        assert any(f["properties"]["cell"] == "US5NY1BH" for f in result["features"])
        print("Features", len(ids), "collections, A34 found")
    if sample:
        assert len(json.loads(fetch(base, "cells/enc_s63_test"))["cells"]) == 2
    assert json.loads(fetch(base, "cache"))
    for service, version in (("wms", "1.1.1"), ("wms", "1.3.0"), ("wmts", "1.0.0")):
        assert b"Capabilities" in fetch(base, service, {
            "SERVICE": service.upper(), "VERSION": version, "REQUEST": "GetCapabilities"})
    params = dict(SERVICE="WMS", VERSION="1.1.1", REQUEST="GetMap", SRS="EPSG:4326",
                  LAYERS="enc", STYLES="day", BBOX="-73.710,40.600,-73.665,40.625",
                  WIDTH=768, HEIGHT=640, FORMAT="image/png")
    image = fetch(base, "wms", params)
    print("WMS", png(image, (768, 640)))
    assert len(image) > 4096, "unexpectedly small map"
    print("WMTS", png(fetch(base, "wmts", tile(-73.69, 40.61, 16)), (256, 256)))
    print("Layers", sorted(layers), directory["warnings"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("url", nargs="?", default="http://127.0.0.1:8080")
    parser.add_argument("--sample", action="store_true")
    args = parser.parse_args()
    probe(args.url.rstrip("/"), args.sample)
