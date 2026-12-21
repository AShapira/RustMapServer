"""Smoke test a running YAML deployment with Playwright and Chromium."""
import argparse
from urllib.parse import urlencode, urlsplit

from playwright.sync_api import sync_playwright


def exercise(page, base):
    problems = []
    page.on("pageerror", lambda err: problems.append(str(err)))
    origin = urlsplit(base)[:2]

    def restrict(route):
        if urlsplit(route.request.url)[:2] != origin:
            problems.append("Unexpected external request " + route.request.url)
            route.abort()
        else:
            route.continue_()

    page.route("**/*", restrict)
    page.goto(base)
    page.wait_for_selector("#list a")
    site = page.request.get(base + "layers").json()
    ids = [layer["id"] for layer in site["layers"]]
    assert page.locator("#list a").count() == len(ids)
    assert page.locator("#services a").count() == 2 + site["wmts"]
    for link in page.locator("#services a").all():
        result = page.request.get(base + link.get_attribute("href"))
        assert result.ok and b"GetCapabilities" in result.body()
    for warning in site["warnings"]:
        assert warning in page.inner_text("#notice")
    page.fill("#filter", ids[0])
    assert page.locator("#list a").count()
    for layer in ids:
        data = page.request.get(base + "cells/" + layer).json()
        cells = [c["id"] for c in data["cells"] if c["center"]]
        sample = layer == "enc_s63_test"
        if sample:
            assert set(cells) == {"NO4D0512", "NO5F1615"}
        assert cells, layer
        page.goto(base + "viewer?" + urlencode({"layer": layer}))
        page.wait_for_selector("#region option", state="attached")
        assert page.input_value("#region") == cells[0]
        assert page.locator("#wmts").is_visible() == site["wmts"]
        for warning in data["warnings"]:
            assert warning in page.inner_text("#conflicts")
        page.wait_for_function("document.querySelector('#meter').style.width==='0px'")
        assert not page.inner_text("#msg")
        for cell in cells[:2]:
            page.select_option("#region", cell)
            page.click("#reset")
            for mode in (["wms", "wmts"] if site["wmts"] else ["wms"]):
                page.click("#" + mode)
                page.wait_for_function("""document.querySelector('#meter').style.width==='0px'
                                          && document.querySelector('#chart').width>300""")
                assert not page.inner_text("#msg"), (layer, cell, mode)
                assert page.get_attribute("#" + mode, "aria-pressed") == "true"
                if sample and mode == "wmts":
                    assert "SSE 25" in page.inner_text("#warnings")
                with page.expect_response(lambda r: "GetFeatureInfo" in r.url) as result:
                    page.locator("#chart").click()
                assert result.value.ok
                page.wait_for_function("""!document.querySelector('#results').innerText
                                          .startsWith('Reading chart objects')""")
                assert "Could not read" not in page.inner_text("#results")
                if sample:
                    assert "Object 1" in page.inner_text("#results")
                page.keyboard.press("Escape")
                print(layer, cell, mode, "OK")
    assert not problems, problems


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("base")
    parser.add_argument("--self-signed", action="store_true", help="Allow local test TLS certificates")
    args = parser.parse_args()
    with sync_playwright() as runtime:
        browser = runtime.chromium.launch()
        page = browser.new_page(ignore_https_errors=args.self_signed)
        exercise(page, args.base.rstrip("/") + "/")
        browser.close()
