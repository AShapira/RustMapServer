"""Smoke test a running YAML deployment with Playwright and Chromium."""
import argparse
import re
from urllib.parse import parse_qs, urlencode, urlsplit

from playwright.sync_api import sync_playwright


def exercise_presentation(page, base):
    def ready():
        # Status text can wrap and resize the map, triggering another render.
        page.wait_for_function("""() => {
            const c = document.querySelector('#chart');
            return c.height===c.parentElement.clientHeight && c.width===c.parentElement.clientWidth &&
                document.querySelector('#meter').style.width==='0px' && document.querySelector('#stats').innerText;
        }""")
        assert not page.inner_text("#msg")

    page.goto(base + "viewer?layer=updated&mode=wms")
    ready()
    page.click("#chartSettings")
    assert not page.is_checked("#enc-group-soundings")
    page.click("#enc-group-soundings")
    page.click("#cancelSettings")
    page.click("#chartSettings")
    assert not page.is_checked("#enc-group-soundings")
    page.select_option("#enc-profile", "survey")
    assert page.is_checked("#enc-group-soundings")
    page.click("#advancedSettings")
    page.select_option("#enc-depth_shades", "4")
    assert page.locator("#depthLegend .swatches span").count() == 4
    page.fill("#enc-safety_contour", "31")
    assert page.is_disabled("#applySettings") and page.inner_text("#settingsError")
    page.fill("#enc-safety_contour", "8")
    page.select_option("#enc-depth_units", "feet")
    assert abs(float(page.input_value("#enc-safety_contour")) * .3048 - 8) < .001
    page.fill("#settingsSearch", "boylat")
    assert page.is_checked("#enc-BOYLAT")
    page.click("#enc-BOYLAT")
    page.click("#tab-Dates")
    page.fill("#enc-date", "2025-01-01")
    page.fill("#enc-end_date", "2024-01-01")
    assert page.is_disabled("#applySettings")
    page.fill("#enc-end_date", "")
    with page.expect_request(lambda r: "REQUEST=GetMap" in r.url and "ENC_SAFETY_CONTOUR=8" in r.url) as render:
        page.click("#applySettings")
    ready()
    assert page.is_visible("#standardNow") and "feet" in page.inner_text("#chartStatus")

    def enc(request):
        return {k: v for k, v in parse_qs(urlsplit(request.url).query).items() if k.startswith("ENC_")}

    with page.expect_request(lambda r: "REQUEST=GetFeatureInfo" in r.url) as pick:
        page.click("#chart", position={"x": 205, "y": 221})
    assert enc(render.value) == enc(pick.value)
    assert enc(render.value)["ENC_HIDE_CLASSES"] == ["BOYLAT"]
    if page.is_visible("#wmts"):
        with page.expect_request(lambda r: "REQUEST=GetTile" in r.url) as tile:
            page.click("#wmts")
        assert enc(tile.value) == enc(render.value)
        ready()
    page.reload()
    ready()
    assert "feet" in page.inner_text("#chartStatus")
    page.set_viewport_size({"width": 390, "height": 744})
    page.click("#chartSettings")
    assert page.is_checked("#enc-group-soundings")
    page.click("#advancedSettings")
    for name in ["Depths", "Objects", "Text", "Symbols", "Accuracy", "Dates", "Updates"]:
        page.click("#tab-" + name)
        assert page.locator("#settingsBody").evaluate("el => el.scrollWidth <= el.clientWidth")
    page.click("#restoreSettings")
    ready()
    assert page.is_hidden("#standardNow") and "metres" in page.inner_text("#chartStatus")
    page.set_viewport_size({"width": 1280, "height": 720})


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
    assert "enc" not in ids and "All charts" not in page.inner_text("#list")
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
    link = page.locator("#list a").first
    assert link.get_attribute("rel") == "noopener"
    target = base + link.get_attribute("href")
    with page.expect_popup() as popup:
        link.click()
    tab = popup.value
    tab.wait_for_url(target)
    assert tab.evaluate("window.opener === null")
    tab.close()
    assert page.url == base and page.input_value("#filter") == ids[0]
    page.goto(base + "viewer?layer=enc")
    page.get_by_text("Layer unavailable.", exact=False).wait_for()
    assert page.is_visible("#home")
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
                count = "1 image" if mode == "wms" else r"[1-9]\d* tiles?"
                assert re.fullmatch(r"Response \d+ ms · " + count + r" · [\d.]+ (?:KiB|MiB|B)",
                                    page.inner_text("#stats"))
                if len(data["cells"]) == 1:
                    assert page.inner_text("#catalogue").endswith("1 cell")
                if sample:
                    assert page.is_hidden("#disk")
                elif (cache := page.request.get(base + "cache").json()):
                    page.wait_for_function("limit => document.querySelector('#disk').innerText.endsWith('/ '+limit+' MiB')",
                                           arg=cache["limit"])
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


def exercise_stats(page, base):
    """Only the successful view contributes images, including after retries."""
    attempts = 0

    def retry(route):
        nonlocal attempts
        attempts += 1
        if attempts == 1:
            route.fulfill(status=503, body="busy")
        else:
            route.continue_()

    page.set_viewport_size({"width": 390, "height": 844})
    page.route("**/wms?*", retry)
    page.goto(base + "viewer?layer=listed&mode=wms")
    page.wait_for_function("document.querySelector('#stats').textContent.includes('1 image')")
    assert attempts >= 2 and int(page.inner_text("#stats").split()[1]) >= 130
    page.wait_for_selector("#disk")
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    page.unroute("**/wms?*", retry)
    page.set_viewport_size({"width": 1142, "height": 974})
    page.wait_for_function("document.querySelector('#chart').width === 1142")
    assert page.evaluate("document.querySelector('footer').scrollWidth <= innerWidth")
    if page.is_visible("#wmts"):
        page.evaluate("""() => {
          for (const id of ['plus','minus','wms','wmts']) document.getElementById(id).click();
        }""")
        page.wait_for_function("document.querySelector('#stats').textContent.includes(' tiles')")
    last = page.inner_text("#stats")
    page.route("**/wms?*", lambda route: route.fulfill(status=500, body="error"))
    page.click("#wms")
    page.get_by_text("Map unavailable.", exact=False).wait_for()
    assert page.inner_text("#stats") == last
    page.unroute("**/wms?*")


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
