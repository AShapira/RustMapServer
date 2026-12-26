"""Check the shipped manual with the standard library, plus optional browser coverage."""
from html.parser import HTMLParser
from pathlib import Path
import re
from tempfile import TemporaryDirectory
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
MANUAL = ROOT / "viewer/manual"


class Manual(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids = set()
        self.sections = set()
        self.anchors = set()
        self.assets = set()
        self.examples = set()

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if "id" in attrs:
            assert attrs["id"] not in self.ids, attrs["id"]
            self.ids.add(attrs["id"])
        if tag == "section":
            self.sections.add(attrs["id"])
        if "data-example" in attrs:
            self.examples.add(attrs["data-example"])
        if tag == "img":
            assert attrs["alt"] and attrs["width"] and attrs["height"]
        if tag == "a":
            if attrs.get("id") == "directory":
                assert attrs["href"] == "../" and "hidden" in attrs
            else:
                assert attrs["href"].startswith("#"), attrs["href"]
                self.anchors.add(attrs["href"][1:])
        for key in ("src", "href"):
            if key in attrs and tag != "a":
                path = attrs[key]
                assert path == Path(path).name and (MANUAL / path).is_file(), path
                self.assets.add(path)
        assert "srcset" not in attrs and tag not in {"base", "iframe", "object", "embed"}


def check():
    doc = Manual()
    doc.feed((MANUAL / "index.html").read_text())
    doc.close()
    assert not doc.anchors - doc.ids, doc.anchors - doc.ids
    assert not doc.sections - doc.anchors, doc.sections - doc.anchors
    assert {"viewer", "review", "basemap", "build", "deploy", "configure", "services"} <= doc.sections
    assert doc.examples == {"wms", "wmts", "features", "basemap"}
    assert not re.search(r"@import|url\s*\(", (MANUAL / "manual.css").read_text(), re.I)
    routes = (ROOT / "src/server/web.rs").read_text()
    for name in doc.assets | {"index.html"}:
        assert f'"/manual/{name}"' in routes and f'viewer/manual/{name}"' in routes, name
    for page in ("index.html", "noaa.html"):
        assert 'href="manual/' in (ROOT / "viewer" / page).read_text()
    print(f"Manual checked: {len(doc.sections)} chapters and {len(doc.assets)} local assets")


def exercise_browser(browser, base, layer):
    """Run with US5NY1BH, WMTS and Features enabled in the configured suite."""
    errors = []
    page = browser.new_page()
    page.on("pageerror", lambda err: errors.append(str(err)))
    page.on("console", lambda msg: errors.append(msg.text) if msg.type == "error" else None)
    page.on("request", lambda req: errors.append(req.url) if urlsplit(req.url).scheme in ("http", "https")
            and urlsplit(req.url)[:2] != urlsplit(base)[:2] else None)
    response = page.goto(base + "/manual")
    assert response.ok and page.url == base + "/manual/"
    assert page.evaluate("Array.from(document.images).every(img => img.naturalWidth > 0)")
    page.fill("#query", "territorial limits")
    page.click("#results a[href='#basemap']")
    assert page.url.endswith("#basemap")
    scripts = {el.get_attribute("data-example"): el.text_content()
               for el in page.locator("[data-example]").all()}
    with TemporaryDirectory() as temp:
        with page.expect_download() as download:
            page.click("#save")
        path = Path(temp) / "manual.html"
        download.value.save_as(path)
        page.context.set_offline(True)
        page.set_viewport_size({"width": 390, "height": 844})
        page.goto(path.as_uri())
        assert page.is_hidden("#save") and page.is_hidden("#directory")
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
        assert page.evaluate("""Array.from(document.images).every(img =>
            img.src.startsWith('data:image/') && img.naturalWidth > 0)""")
        page.click("#menu")
        page.fill("#query", "TILEMATRIXSET")
        page.click("#results a[href='#wmts']")
        assert page.url.endswith("#wmts") and page.is_hidden("#sidebar")
        page.context.set_offline(False)

    page.goto(base + "/")
    for example, script in scripts.items():
        script = script.replace('const layer = "local"', f'const layer = "{layer}"')
        if example == "basemap":
            site = page.request.get(base + "/layers").json()
            if any(layer["kind"] == "Basemap" for layer in site["layers"]):
                page.goto(base + "/")
                page.evaluate(script)
                widths = page.locator("body > img").evaluate_all("imgs => imgs.map(i => i.naturalWidth)")
                assert widths == ([256, 720] if site["wmts"] else [720])
        elif example == "features":
            with page.expect_response("**/items?*") as items:
                page.evaluate(script)
            assert "Woodsburgh Channel Buoy A34" in items.value.text()
        else:
            with page.expect_response("**/*GetFeatureInfo*") as info:
                page.evaluate(script)
                image = page.locator("body > img").first
                assert image.evaluate("img => img.naturalWidth") == (768 if example == "wms" else 256)
                if example == "wms":
                    image.click()
            assert info.value.ok and "features" in info.value.json()
    page.close()
    assert not errors, errors


if __name__ == "__main__":
    check()
