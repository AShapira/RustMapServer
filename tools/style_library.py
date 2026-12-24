"""Build the PNG archive embedded by the Rust chart renderer."""
# GPL-2.0-or-later. This is a portrayal approximation for onshore use.
import argparse
import tempfile
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
UPSTREAM = ROOT / 'portrayal/upstream'


class Compiler:
    def __init__(self, upstream, out, palette):
        from PIL import Image

        xml = ET.parse(upstream / 'chartsymbols.xml').getroot()
        table = {'day': 'DAY_BRIGHT', 'dusk': 'DUSK', 'night': 'NIGHT'}[palette]
        colors = xml.find(f"color-tables/color-table[@name='{table}']")
        self.colors = {
            color.get('name'): tuple(int(color.get(channel)) for channel in 'rgb')
            for color in colors.findall('color')
        }
        with Image.open(upstream / colors.find('graphics-file').get('name')) as atlas:
            self.atlas = atlas.convert('RGBA')

        self.lines = {s.findtext('name'): s for s in xml.find('line-styles')}
        self.patterns = {s.findtext('name'): s for s in xml.find('patterns')}
        self.symbols = {s.findtext('name'): s for s in xml.find('symbols')}
        self.palette = palette
        self.out = out / 'symbols'
        self.out.mkdir(parents=True, exist_ok=True)
        self.issues = set()

    def vector_graphic(self, name, kind):
        from PIL import Image
        from hpgl import render

        source = {'line': self.lines, 'pattern': self.patterns, 'symbol': self.symbols}[kind][name]
        pattern = kind == 'pattern'
        raster = source.find('bitmap')
        try:
            # Some vector patterns also have a bitmap in the atlas.
            if raster is not None and not (pattern and source.findtext('definition') == 'V'):
                location = raster.find('graphics-location')
                x, y = int(location.get('x')), int(location.get('y'))
                width, height = int(raster.get('width')), int(raster.get('height'))
                bitmap = self.atlas.crop((x, y, x + width, y + height))
            else:
                bitmap = render(source, self.colors, pattern=pattern, scale=1 / 28 if pattern else .032)
        except (ValueError, KeyError) as error:
            self.issues.add(f'Unsupported {kind} {name}: {error}')
            return

        if pattern and source.findtext('filltype') == 'S':
            # Stagger the second row by half a tile, wrapping at the edge.
            width, height = bitmap.size
            tile = Image.new('RGBA', (width, height * 2))
            tile.alpha_composite(bitmap, (0, 0))
            tile.alpha_composite(bitmap, (width // 2, height))
            tile.alpha_composite(bitmap, (width // 2 - width, height))
            bitmap = tile
        bitmap.save(self.out / f'{self.palette}_{kind}_{name}.png')


def render_palette(root, palette):
    compiler = Compiler(UPSTREAM, root, palette)
    for name in compiler.lines:
        compiler.vector_graphic(name, 'line')
    for name in compiler.patterns:
        compiler.vector_graphic(name, 'pattern')
    # Rust reads bitmap symbols directly from the upstream atlases.
    for name, symbol in compiler.symbols.items():
        if symbol.find('bitmap') is None:
            compiler.vector_graphic(name, 'symbol')
    if compiler.issues:
        raise RuntimeError('\n'.join(sorted(compiler.issues)))


def build(destination):
    destination.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination) as tmp:
        root = Path(tmp)
        for palette in ('day', 'dusk', 'night'):
            render_palette(root, palette)

        images = sorted((root / 'symbols').glob('*.png'))
        path = root / 'style-library.zip'
        with zipfile.ZipFile(path, 'w') as archive:
            for image in images:
                # ZipInfo uses a fixed timestamp for reproducible archives.
                info = zipfile.ZipInfo(f'enc-library-v1/symbols/{image.name}')
                archive.writestr(info, image.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
        path.replace(destination / path.name)
        print(f'{len(images)} PNG files')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, default=ROOT / 'target/portrayal')
    build(parser.parse_args().out)
