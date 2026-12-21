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
    assert page.locator("#services a").count() == 2 + site["wmts"] + site["features"]
    for link in page.locator("#services a").all():
        result = page.request.get(base + link.get_attribute("href"))
        assert result.ok
        if link.get_attribute("href") == "features/":
            assert any(l["rel"] == "data" for l in result.json()["links"])
        else:
            assert b"GetCapabilities" in result.body()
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
        assert page.locator("#searchToggle").is_visible() == (site["features"] and not sample)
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


def exercise_search(page, base):
    """The configured suite publishes the known US5NY1BH cell as listed."""
    errors = []
    page.on("pageerror", lambda err: errors.append(str(err)))
    page.on("request", lambda r: errors.append(r.url) if urlsplit(r.url)[:2] != urlsplit(base)[:2] else None)
    page.set_viewport_size({"width": 1200, "height": 820})
    page.goto(base + "viewer?layer=listed&mode=wms")
    ready = "document.querySelector('#meter').style.width==='0px'"
    page.wait_for_function(ready)
    page.click("#searchToggle")
    page.select_option("#objectType", "listed.BOYLAT")
    assert "Buoy, lateral" in page.locator("#objectType option:checked").inner_text()
    page.fill("#objectName", "a34")
    page.click("#findObjects")
    result = page.locator("#matchesList button").first
    assert "Woodsburgh Channel Buoy A34" in result.inner_text()
    assert page.locator("#matches").is_visible()
    assert page.inner_text("#searchStatus") == "1 match."
    result.click()
    page.wait_for_function(ready)
    assert result.get_attribute("aria-pressed") == "true"
    amber = """() => {
      const c = document.querySelector('#matches');
      const p = c.getContext('2d').getImageData(0,0,c.width,c.height).data;
      return p.some((v,i) => i%4===0 && v===255 && p[i+1]===190 && p[i+2]===64);
    }"""
    assert page.evaluate(amber)
    if page.locator("#wmts").is_visible():
        page.click("#wmts")
        page.wait_for_function(ready)
        assert page.evaluate(amber)
    page.click("#clearSearch")
    assert page.locator("#matches").is_hidden()
    assert not page.input_value("#objectName")
    page.click("#reset")
    page.wait_for_function(ready)
    page.select_option("#objectType", "listed.SOUNDG")
    page.click("#findObjects")
    result.wait_for()
    assert page.locator("#matchesList button").count() == 25
    assert "first 25" in page.inner_text("#searchStatus")
    page.click("#reset")
    assert page.locator("#matches").is_hidden()
    page.wait_for_function(ready)
    page.fill("#objectName", "No matching object")
    page.click("#findObjects")
    page.get_by_text("No matches in this map area.").wait_for()
    # Below the demo's threshold the browser should not query the server.
    requests = []
    page.on("request", lambda r: requests.append(r.url) if "/items?" in r.url else None)
    for _ in range(6):
        page.click("#minus")
    page.wait_for_function(ready)
    page.click("#findObjects")
    page.get_by_text("Zoom in to level 10 or closer to search.").wait_for()
    assert not requests, requests
    page.keyboard.press("Escape")
    assert page.locator("#searchPanel").is_hidden()
    assert not errors, errors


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
