"""Smoke test a running YAML deployment with Playwright and Chromium."""
import argparse
import math
import re
from urllib.parse import parse_qs, urlencode, urlsplit

from playwright.sync_api import sync_playwright


def exercise_presentation(page, base):
    def ready():
        # Footer changes can resize the map and trigger another render.
        page.wait_for_function("""() => {
            const c = document.querySelector('#chart');
            return c.height===c.parentElement.clientHeight && c.width===c.parentElement.clientWidth &&
                document.querySelector('#meter').style.width==='0px' && document.querySelector('#stats').innerText;
        }""")
        assert not page.inner_text("#msg")

    page.goto(base + "viewer?layer=updated&mode=wms")
    ready()
    page.click("#chartSettings")
    assert page.input_value("#enc-water_coloring") == "consistent"
    page.select_option("#enc-water_coloring", "per_cell")
    assert not page.is_checked("#enc-group-soundings")
    page.click("#enc-group-soundings")
    page.click("#cancelSettings")
    page.click("#chartSettings")
    assert not page.is_checked("#enc-group-soundings")
    assert page.input_value("#enc-water_coloring") == "consistent"
    page.select_option("#enc-profile", "survey")
    assert page.is_checked("#enc-group-soundings")
    page.select_option("#enc-water_coloring", "per_cell")
    page.click("#advancedSettings")
    assert page.input_value("#enc-water_coloring") == "per_cell"
    page.select_option("#enc-depth_shades", "4")
    assert page.locator("#depthLegend .swatches span").count() == 4
    assert "Cell contour" in page.inner_text("#depthLegend")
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
    assert page.is_visible("#standardNow") and page.inner_text("#reviewStatus") == "2025-01-01"
    assert "Safety contour" not in page.inner_text("footer") and "Depths in" not in page.inner_text("footer")

    def enc(request):
        return {k: v for k, v in parse_qs(urlsplit(request.url).query).items() if k.startswith("ENC_")}

    with page.expect_request(lambda r: "REQUEST=GetFeatureInfo" in r.url) as pick:
        page.click("#chart", position={"x": 205, "y": 221})
    assert enc(render.value) == enc(pick.value)
    assert enc(render.value)["ENC_HIDE_CLASSES"] == ["BOYLAT"]
    assert enc(render.value)["ENC_DEPTH_UNITS"] == ["feet"]
    assert enc(render.value)["ENC_WATER_COLORING"] == ["per_cell"]
    if page.is_visible("#wmts"):
        with page.expect_request(lambda r: "REQUEST=GetTile" in r.url) as tile:
            page.click("#wmts")
        assert enc(tile.value) == enc(render.value)
        ready()
    page.reload()
    ready()
    page.set_viewport_size({"width": 390, "height": 744})
    page.click("#chartSettings")
    assert page.input_value("#enc-depth_units") == "feet"
    assert page.input_value("#enc-water_coloring") == "per_cell"
    assert page.is_checked("#enc-group-soundings")
    page.click("#advancedSettings")
    for name in ["Depths", "Objects", "Text", "Symbols", "Accuracy", "Dates", "Updates"]:
        page.click("#tab-" + name)
        assert page.locator("#settingsBody").evaluate("el => el.scrollWidth <= el.clientWidth")
    page.click("#restoreSettings")
    ready()
    assert page.is_hidden("#standardNow") and page.is_hidden("#reviewStatus")
    page.click("#chartSettings")
    assert page.input_value("#enc-depth_units") == "metres"
    assert page.input_value("#enc-water_coloring") == "consistent"
    page.click("#cancelSettings")
    page.set_viewport_size({"width": 1280, "height": 720})


def exercise_divisions(page, wmts):
    ready = "document.querySelector('#meter').style.width==='0px' && document.querySelector('#stats').innerText"
    page.click("#chartSettings")
    for name in ("land_borders", "maritime_borders", "country_names", "cities"):
        assert page.is_checked("#enc-overview_" + name)
    page.click("#enc-overview_cities")
    page.click("#cancelSettings")
    page.click("#chartSettings")
    assert page.is_checked("#enc-overview_cities")
    page.click("#enc-overview_maritime_borders")
    page.click("#advancedSettings")
    page.click("#tab-Basemap")
    assert not page.is_checked("#enc-overview_maritime_borders")
    page.fill("#settingsSearch", "country names")
    assert page.is_checked("#enc-overview_country_names")
    assert not page.is_visible("#enc-overview_cities")

    def selected(request):
        query = parse_qs(urlsplit(request.url).query)
        return {k: v for k, v in query.items() if k.startswith("ENC_OVERVIEW")}

    expected = {"ENC_OVERVIEW": ["true"], "ENC_OVERVIEW_MARITIME_BORDERS": ["false"]}
    with page.expect_request(lambda r: selected(r) == expected):
        page.click("#applySettings")
    page.wait_for_function(ready)
    if wmts:
        with page.expect_request(lambda r: "GetMap" in r.url and selected(r) == expected):
            page.click("#wms")
        page.wait_for_function(ready)
    with page.expect_request(lambda r: "GetFeatureInfo" in r.url) as request:
        page.click("#chart")
    assert selected(request.value) == expected
    page.reload()
    page.wait_for_function(ready)
    page.click("#chartSettings")
    assert not page.is_checked("#enc-overview_maritime_borders")
    assert page.is_checked("#enc-overview_cities")
    with page.expect_request(lambda r: selected(r) == {"ENC_OVERVIEW": ["true"]}):
        page.click("#restoreSettings")
    page.wait_for_function(ready)
    assert not page.inner_text("#msg")


def exercise_boxes(page, data):
    page.click("#world")
    ready = "document.querySelector('#meter').style.width==='0px'"
    page.wait_for_function(ready)
    assert page.input_value("#region") == "world"
    assert "Click a chart" not in page.inner_text("#map")
    ruler = page.locator("#scale").bounding_box()
    zoom = page.locator("#z").bounding_box()
    assert 0 <= zoom["x"] - ruler["x"] - ruler["width"] <= 12
    assert abs((ruler["y"] + ruler["height"]/2) - (zoom["y"] + zoom["height"]/2)) < 1
    # Pick a chart away from the world edges and the map controls.
    target = next((c for c in data["cells"] if c["center"] and abs(c["center"][1]) < 60
                   and abs(c["center"][0]) < 130), None)
    if target is None:
        return
    lon, lat = target["center"]
    canvas = page.locator("#chart")
    assert canvas.evaluate("el => getComputedStyle(el).cursor") == "default"
    bounds = canvas.bounding_box()
    # Project the viewer's rounded latitude limit before rounding the fitted world to pixels.
    span = math.asinh(math.tan(math.radians(85.05112878))) / math.pi
    side = math.floor(min(bounds["width"] - 32, (bounds["height"] - 32) / span))
    circumference = 2 * math.pi * 6378137
    assert page.inner_text("#mapRatio") == f"1:{round(circumference / side / .00028):,}"
    position = {"x": bounds["width"]/2 + side*lon/360,
                "y": bounds["height"]/2 - side*math.asinh(math.tan(math.radians(lat)))/(2*math.pi)}
    with page.expect_response(lambda r: "GetFeatureInfo" in r.url) as result:
        canvas.click(position=position)
    choices = result.value.json().get("cell_boxes", [])
    assert choices and choices == sorted(choices, key=lambda c: (c["scale"], c["id"]))
    if len(choices) > 1:
        page.wait_for_selector(".cellChoices")
        assert page.locator(".cellChoices strong").all_text_contents() == [c["id"] for c in choices]
        buttons = page.locator(".cellChoices button")
        preview = page.locator("#cellPreview div")
        assert not preview.count()
        cells = {c["id"]: c for c in data["cells"]}
        for i, choice in enumerate(choices[:2]):
            buttons.nth(i).hover()
            assert page.locator(".cellChoices .previewing strong").all_text_contents() == [choice["id"]]
            west, _, east, _ = cells[choice["id"]]["bounds"]
            assert preview.count() == (2 if west > east else 1)
            assert page.is_hidden("#pin")
            width = sum(preview.evaluate_all("boxes => boxes.map(b => parseFloat(b.style.width))"))
            assert abs(width - (east-west if west <= east else 360+east-west)*side/360) < 1
        page.locator("#pickTitle").hover()
        assert not preview.count() and page.is_visible("#pin")
        page.keyboard.press("Tab")
        assert preview.count() and buttons.first.evaluate("el => el === document.activeElement")
        page.keyboard.press("Enter")
    page.wait_for_function("id => document.querySelector('#region').value === id", arg=choices[0]["id"])
    page.wait_for_function(ready)
    level = int(page.inner_text("#zoomLevel")[1:])
    center = next(c["center"] for c in data["cells"] if c["id"] == choices[0]["id"])
    resolution = circumference * math.cos(math.radians(center[1])) / (256 * 2**level)
    assert page.inner_text("#mapRatio") == f"1:{round(resolution / .00028):,}"
    assert page.is_hidden("#pick") and not page.locator("#cellPreview div").count()
    assert not page.inner_text("#msg")


def exercise_basemap(page, base, data):
    layer = data["layer"]
    assert not data["cells"] and not layer["features"]
    url = base + "viewer?" + urlencode({"layer": layer["id"]})
    requests = []

    def observe(req):
        requests.append(req.url)

    def ready():
        page.wait_for_function("""document.querySelector('#meter').style.width==='0px'
            && document.querySelector('#stats').innerText""")
        assert not page.inner_text("#msg")

    page.on("request", observe)
    page.goto(url)
    ready()
    assert page.inner_text("h1") == layer["title"]
    assert page.input_value("#region") == "world"
    assert page.is_visible("#world") and page.is_visible("#manual")
    assert page.get_attribute("#manual", "href") == "manual/#basemap"
    assert page.is_hidden("#place") and page.is_hidden("#searchToggle")
    assert page.inner_text("#catalogue") == "Basemap"
    assert page.inner_text("#credit") == layer["overview"]["attribution"]
    page.click("#chart")
    page.keyboard.press("Enter")
    assert page.is_hidden("#pick")
    assert page.is_visible("#wmts") == data["wmts"]
    if data["wmts"]:
        assert "tiles" in page.inner_text("#stats")
        page.click("#wms")
        ready()
    assert "1 image" in page.inner_text("#stats")
    with page.expect_request(lambda r: "STYLES=night" in r.url):
        page.select_option("#palette", "night")
    ready()
    if layer["overview"]["divisions"]:
        page.get_by_role("button", name="Basemap settings").click()
        assert page.is_hidden("#advancedSettings") and not page.locator("#enc-safety_contour").count()
        assert page.locator("#settingsBody input").count() == 4
        page.click("#enc-overview_cities")
        with page.expect_request(lambda r: "ENC_OVERVIEW_CITIES=false" in r.url):
            page.click("#applySettings")
        ready()
        page.reload()
        ready()
        page.click("#chartSettings")
        assert not page.is_checked("#enc-overview_cities")
        page.click("#restoreSettings")
        ready()
    else:
        assert page.is_hidden("#chartSettings")
    size = page.viewport_size
    page.set_viewport_size({"width": 390, "height": 844})
    page.goto(url + "&mode=wms&area=-2.38,49.42,9")
    ready()
    assert page.inner_text("#zoomLevel") == "Z9"
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    page.click("#world")
    ready()
    assert page.input_value("#region") == "world"
    page.remove_listener("request", observe)
    page.set_viewport_size(size)
    assert not any("GetFeatureInfo" in req or "ENC_OVERVIEW=" in req or "ENC_DATE=" in req
                   or "/features/" in req for req in requests)
    print(layer["id"], "standalone basemap OK")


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
    assert page.locator("#manual").get_attribute("href") == "manual/"
    assert page.request.get(base + "manual/").ok
    site = page.request.get(base + "layers").json()
    ids = [layer["id"] for layer in site["layers"]]
    assert "enc" not in ids and "All charts" not in page.inner_text("#list")
    assert page.locator("#list a").count() == len(ids)
    for layer in site["layers"]:
        if layer["kind"] == "Basemap":
            row = page.locator("#list .entry").filter(has=page.get_by_text(layer["id"], exact=True))
            assert row.locator(".count").inner_text() == "—"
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
        if data["layer"]["kind"] == "Basemap":
            exercise_basemap(page, base, data)
            continue
        cells = [c["id"] for c in data["cells"] if c["center"]]
        sample = layer == "enc_s63_test"
        if sample:
            assert set(cells) == {"NO4D0512", "NO5F1615"}
        assert cells, layer
        page.goto(base + "viewer?" + urlencode({"layer": layer}))
        page.wait_for_selector("#region option", state="attached")
        assert page.is_visible("#manual") and page.locator("#manual").get_attribute("href") == "manual/#viewer"
        overview = data["layer"].get("overview")
        assert page.input_value("#region") == ("catalog" if overview else cells[0])
        assert page.locator("#wmts").is_visible() == site["wmts"]
        for warning in data["warnings"]:
            assert warning in page.inner_text("#conflicts")
        page.wait_for_function("document.querySelector('#meter').style.width==='0px'")
        assert page.locator("#searchToggle").is_visible() == (site["features"] and not sample)
        assert not page.inner_text("#msg")
        if overview and overview["divisions"]:
            exercise_divisions(page, site["wmts"])
            area = "-2.38,49.42,9"
            page.goto(base + "viewer?" + urlencode({"layer": layer, "area": area}))
            page.wait_for_function("document.querySelector('#stats').innerText")
            assert page.input_value("#region") == area and page.inner_text("#zoomLevel") == "Z9"
            assert "49.4200° N" in page.inner_text("#coord") and "2.3800° W" in page.inner_text("#coord")
            assert not page.inner_text("#msg")
            # Existing chart box checks use the WMS view after exercising settings.
            if site["wmts"]:
                page.click("#wms")
        if overview:
            exercise_boxes(page, data)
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
    # Inspecting a matching object keeps the search, selection and overlay available.
    page.click("#chart", position={"x": 780, "y": 350})
    page.wait_for_selector("#pick h2")
    assert page.input_value("#objectName") == "a34" and page.evaluate(amber)
    assert result.get_attribute("aria-pressed") == "true"
    assert page.is_visible("#searchPanel") and page.is_visible("#searchToggle")
    assert page.locator("#searchPanel").evaluate("""panel =>
      panel.getBoundingClientRect().bottom < document.querySelector('#pick').getBoundingClientRect().top""")
    page.keyboard.press("Escape")
    assert page.is_hidden("#pick") and page.is_visible("#searchPanel")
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
    for width, height in [(1200, 820), (390, 844)]:
        page.set_viewport_size({"width": width, "height": height})
        page.wait_for_function("width => document.querySelector('#chart').width === width", arg=width)
        page.wait_for_function(ready)
        bounds = page.locator("#chart").bounding_box()
        page.click("#chart", position={"x": bounds["width"]*.7, "y": bounds["height"]*.65})
        page.wait_for_selector("#pick h2")
        page.click("#searchToggle", timeout=3000)
        assert page.is_visible("#pick")
        assert page.locator("#pick").evaluate("""el => {
            const d = el.getBoundingClientRect();
            return ['searchToggle', 'searchPanel'].every(id => {
              const r = document.getElementById(id).getBoundingClientRect();
              return r.bottom <= d.top || r.top >= d.bottom || r.right <= d.left || r.left >= d.right;
            });
        }""")
        page.click("#dismiss")
        assert page.is_visible("#searchPanel")
        page.click("#searchToggle")
    page.set_viewport_size({"width": 1200, "height": 820})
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
