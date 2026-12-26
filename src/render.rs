//! Raster chart portrayal. All symbols and fonts are bundled; requests only allocate RAM.
mod basemap;
pub use basemap::{Basemap, Divisions};
mod catalogue;
mod conditional;
mod geometry;
pub mod identify;
mod labels;
mod places;
#[cfg(test)]
mod reference_tests;
mod topology;
mod visibility;
use crate::presentation::DisplaySettings;
pub(crate) use catalogue::{classes, depth_colors};
use topology::{Subset, Topology};
use visibility::{safety_contour, Context};

use crate::chart::{Cell, Feature, Geometry};
use catalogue::{Catalogue, Command, Symbols};
use geometry::{Pixel, Projection, Shape};
use labels::Label;
use std::collections::HashSet;
#[cfg(test)]
use std::sync::Arc;
use tiny_skia::*;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Crs {
    Geographic,
    Mercator,
}
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Palette {
    Day,
    Dusk,
    Night,
}
#[derive(Clone, Debug)]
pub struct Map {
    pub bbox: [f64; 4],
    pub width: u32,
    pub height: u32,
    pub crs: Crs,
    pub palette: Palette,
    pub settings: std::sync::Arc<crate::presentation::DisplaySettings>,
    pub background: Option<[u8; 3]>,
}

fn number(f: &Feature, key: &str) -> Option<f64> {
    f.attributes
        .get(key)?
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}
fn codes(f: &Feature, key: &str, choices: &[u8]) -> bool {
    f.attributes.get(key).is_some_and(|v| {
        v.split(',')
            .filter_map(|x| x.trim().parse::<u8>().ok())
            .any(|n| choices.contains(&n))
    })
}
fn position_key(p: [f64; 3]) -> (i64, i64) {
    ((p[0] * 1e7).round() as i64, (p[1] * 1e7).round() as i64)
}

struct Painter<'a> {
    canvas: Pixmap,
    settings: &'a DisplaySettings,
    metres_per_pixel: f64,
    symbols: &'a Symbols,
    labels: Vec<Label>,
    contour: Option<f64>,
    buoy_positions: HashSet<(i64, i64)>,
    pattern_origin: [f64; 2],
    strokes: Subset,
    quapos: u8,
}

impl Painter<'_> {
    fn fill(&mut self, shape: &Shape, token: &str) {
        if !shape.polygon {
            return;
        }
        if let Some(path) = &shape.path {
            let mut paint = Paint::default();
            paint.set_color(self.symbols.color(token));
            self.canvas
                .fill_path(path, &paint, FillRule::EvenOdd, Transform::identity(), None);
        }
    }
    fn stroke(&mut self, path: &Path, token: &str, width: f32, style: &str) {
        let dash = match style {
            "DASH" => StrokeDash::new(vec![6., 4.], 0.),
            "DOTT" => StrokeDash::new(vec![1., 3.], 0.),
            _ => None,
        };
        let stroke = Stroke {
            width,
            dash,
            ..Stroke::default()
        };
        let mut paint = Paint::default();
        paint.set_color(self.symbols.color(token));
        self.canvas
            .stroke_path(path, &paint, &stroke, Transform::identity(), None);
    }
    fn line(&mut self, shape: &Shape, token: &str, width: f32, style: &str) {
        if let (_, Some(path), _) = shape.strokes(self.strokes) {
            self.stroke(path, token, (width * 0.6).max(0.6), style)
        }
    }
    fn pattern(&mut self, shape: &Shape, name: &str) {
        if let (Some(path), Some(tile)) = (
            &shape.path,
            self.symbols.tiles.get(&format!("pattern_{name}")),
        ) {
            let tx = self.pattern_origin[0].rem_euclid(tile.width() as f64) as f32;
            let ty = self.pattern_origin[1].rem_euclid(tile.height() as f64) as f32;
            let paint = Paint {
                shader: Pattern::new(
                    tile.as_ref(),
                    SpreadMode::Repeat,
                    FilterQuality::Nearest,
                    1.,
                    Transform::from_translate(tx, ty),
                ),
                ..Paint::default()
            };
            self.canvas
                .fill_path(path, &paint, FillRule::EvenOdd, Transform::identity(), None);
        }
    }
    fn symbol(&mut self, name: &str, p: Pixel, rotation: f32) {
        let Some(sprite) = self
            .symbols
            .glyphs
            .get(name)
            .or_else(|| self.symbols.glyphs.get("QUESMRK1"))
        else {
            return;
        };
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        let transform = Transform::from_rotate_at(rotation, p[0], p[1]);
        self.canvas.draw_pixmap(
            p[0].round() as i32 - sprite.pivot.0,
            p[1].round() as i32 - sprite.pivot.1,
            sprite.image.as_ref(),
            &paint,
            transform,
            None,
        );
    }
    fn complex_line(&mut self, shape: &Shape, name: &str) {
        let Some(tile) = self.symbols.tiles.get(&format!("line_{name}")) else {
            return self.line(shape, "CHMGD", 1., "DASH");
        };
        let spacing = tile.width().max(1) as f32;
        let (parts, _, closed) = shape.strokes(self.strokes);
        for part in parts {
            let mut next = spacing * 0.5;
            for (a, b) in part
                .iter()
                .zip(part.iter().skip(1).chain(part.first().filter(|_| closed)))
            {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len = dx.hypot(dy);
                while next < len {
                    let x = a[0] + dx * (next / len);
                    let y = a[1] + dy * (next / len);
                    self.canvas.draw_pixmap(
                        (x - spacing * 0.5).round() as i32,
                        (y - tile.height() as f32 * 0.5).round() as i32,
                        tile.as_ref(),
                        &PixmapPaint {
                            quality: FilterQuality::Bilinear,
                            ..Default::default()
                        },
                        Transform::from_rotate_at(dy.atan2(dx).to_degrees(), x, y),
                        None,
                    );
                    next += spacing;
                }
                next -= len;
            }
        }
    }
    fn label(&mut self, text: String, p: Pixel, color: &str) {
        if !text.is_empty() {
            self.labels.push(Label {
                text,
                position: p,
                align: [0., 1.],
                color: self.symbols.color(color),
                size: 16.,
                bold: false,
            });
        }
    }
    fn lookup_text(&mut self, cmd: &Command, f: &Feature, p: Pixel) {
        let args = &cmd.args;
        let offset = if cmd.op == "TX" { 1 } else { 2 };
        if args.len() < offset + 7 {
            return;
        }
        if !self.settings.label(cmd.text_group()) {
            return;
        }
        let attr = |key: &str| {
            if key == "OBJNAM" && self.settings.national_names {
                if let Some(v) = f.attributes.get("NOBJNM").filter(|v| !v.is_empty()) {
                    return Some(v.clone());
                }
            }
            if matches!(key, "VALSOU" | "VALDCO" | "DRVAL1" | "DRVAL2") {
                return number(f, key).map(|v| self.settings.depth_units.convert(v).to_string());
            }
            f.attributes.get(key).cloned()
        };
        let text = if cmd.op == "TE" {
            attr(&args[1]).and_then(|value| labels::format_label(&args[0], &value))
        } else if cmd.literal {
            Some(args[0].clone())
        } else {
            attr(&args[0])
        };
        let Some(text) = text.filter(|s| !s.is_empty() && s.len() <= 512) else {
            return;
        };
        let style = &args[offset + 3];
        let body = style
            .get(3..)
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(10);
        let size = (10 + (body.min(20) / 5)) as f32 * 96. / 72.;
        let align = [
            match args[offset].rsplit('=').next() {
                Some("1") => 0.5,
                Some("2") => 1.,
                _ => 0.,
            },
            match args[offset + 1].rsplit('=').next() {
                Some("2") => 0.5,
                Some("3") => 0.,
                _ => 1.,
            },
        ];
        let dx = args[offset + 4].parse::<f32>().unwrap_or(0.) * size * 0.6;
        let dy = args[offset + 5].parse::<f32>().unwrap_or(0.) * size;
        self.labels.push(Label {
            text,
            position: [p[0] + dx, p[1] + dy],
            align,
            size,
            color: self.symbols.color(&args[offset + 6]),
            bold: style.as_bytes().get(1).is_some_and(|b| *b > b'5'),
        });
    }
    fn annotations(&mut self, f: &Feature, shape: &Shape) {
        let s = self.settings;
        let [x, y] = shape.anchor;
        let has = |keys: &[&str]| {
            keys.iter()
                .any(|k| f.attributes.get(*k).is_some_and(|v| !v.is_empty()))
        };
        if s.highlight_info && has(&["INFORM", "NINFOM"]) {
            self.symbol("INFORM01", [x + 14., y - 14.], 0.)
        }
        if s.highlight_documents && has(&["TXTDSC", "NTXTDS", "PICREP"]) {
            self.symbol("CHINFO07", [x - 14., y - 14.], 0.)
        }
        if s.highlight_dates && visibility::temporal(f) {
            self.label("◷".into(), [x - 17., y + 14.], "CHMGD")
        }
        if s.label(24) {
            if let Some(note) = f
                .attributes
                .get("INFORM")
                .filter(|v| v.chars().count() <= 80)
            {
                self.label(note.clone(), [x + 12., y + 18.], "CHBLK")
            }
        }
    }
    fn command(&mut self, cmd: &Command, f: &Feature, shape: &Shape) {
        let args = &cmd.args;
        let Some(first) = args.first() else { return };
        match cmd.op.as_str() {
            "AC" => self.fill(shape, first),
            "AP" => self.pattern(shape, first),
            "LC" => self.complex_line(shape, first),
            "LS" if args.len() >= 3 => {
                self.line(shape, &args[2], args[1].parse().unwrap_or(1.), first)
            }
            "SY" => {
                let rotation = args
                    .get(1)
                    .and_then(|r| number(f, r).or_else(|| r.parse().ok()))
                    .unwrap_or(0.) as f32;
                self.symbol(first, shape.anchor, rotation);
            }
            "CS" => self.conditional(first, f, shape),
            "TX" | "TE" => self.lookup_text(cmd, f, shape.anchor),
            _ => {}
        }
    }
}

/// For opaque pixels and binary coverage, masking followed by source-over
/// reduces to copying covered pixels. Keep the full blend for partial alpha.
fn composite_cell(output: &mut Pixmap, x: i32, y: i32, mut canvas: Pixmap, mask: &Mask) {
    if !canvas.pixels().iter().all(|p| p.is_opaque())
        || !mask.data().iter().all(|&a| a == 0 || a == 255)
    {
        canvas.apply_mask(mask);
        output.draw_pixmap(
            x,
            y,
            canvas.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        return;
    }

    // cell_window has already clipped this rectangle to the output.
    let width = canvas.width() as usize;
    let stride = output.width() as usize;
    let rows = output
        .pixels_mut()
        .chunks_exact_mut(stride)
        .skip(y as usize);
    let coverage = mask.data().chunks_exact(width);
    for ((src, alpha), row) in canvas.pixels().chunks_exact(width).zip(coverage).zip(rows) {
        let dst = &mut row[x as usize..][..width];
        for ((d, s), &a) in dst.iter_mut().zip(src).zip(alpha) {
            if a != 0 {
                *d = *s;
            }
        }
    }
}

fn render_cell(
    map: &Map,
    cell: &Cell,
    catalogue: &Catalogue,
    output: &mut Pixmap,
    report: &mut Report,
) -> Result<(), String> {
    let [west, south, east, north] = cell.meta.bbox;
    let east = if east < west { east + 360. } else { east };
    let meridian = (west + east) * 0.5;
    let [left, _, right, _] = map.geographic_bounds();
    let nearest = (((left + right) * 0.5 - meridian) / 360.).round() * 360.;
    let scale = map.scale();
    let symbols = catalogue.symbols(map.palette);
    for shift in [nearest - 360., nearest, nearest + 360.] {
        if west + shift > right || east + shift < left {
            continue;
        }
        let Some((output_x, output_y, view)) =
            map.cell_window([west + shift, south, east + shift, north])
        else {
            continue;
        };
        let map = &view;
        let projection = Projection {
            map,
            meridian,
            shift,
        };
        let mut mask = Mask::new(map.width, map.height).ok_or("Cannot allocate coverage mask")?;
        for area in &cell.meta.coverage {
            if let Some(path) = projection.coverage_path(area) {
                mask.fill_path(&path, FillRule::EvenOdd, false, Transform::identity());
            }
        }
        if !cell.meta.exclusions.is_empty() {
            mask.invert();
            for area in &cell.meta.exclusions {
                if let Some(path) = projection.coverage_path(area) {
                    mask.fill_path(&path, FillRule::EvenOdd, false, Transform::identity());
                }
            }
            mask.invert();
        }
        if !mask.data().iter().any(|a| *a != 0) {
            continue;
        }
        let mut canvas =
            Pixmap::new(map.width, map.height).ok_or("Cannot allocate chart raster")?;
        if cell.meta.usage != 99 {
            canvas.fill(symbols.color("NODTA"))
        }
        let context = Context::new(cell, &map.settings, scale);
        let contour = context.contour;
        if cell.meta.usage != 99 {
            report.add(contour, cell.meta.update);
        }
        let buoy_positions = cell
            .features
            .iter()
            .filter(|f| {
                f.class.starts_with("BOY") || matches!(f.class.as_str(), "LITFLT" | "LITVES")
            })
            .filter_map(|f| match f.geometry {
                Geometry::Point(p) => Some(position_key(p)),
                _ => None,
            })
            .collect();
        let [w, s, e, n] = map.bbox;
        let mut painter = Painter {
            canvas,
            settings: &map.settings,
            metres_per_pixel: scale * 0.00028,
            symbols,
            strokes: Subset::All,
            quapos: 0,
            labels: vec![],
            contour,
            buoy_positions,
            pattern_origin: [
                -w / (e - w) * map.width as f64,
                n / (n - s) * map.height as f64,
            ],
        };
        let mut topology = Topology::new(cell);
        let mut passes: [Vec<_>; 10] = Default::default();
        for f in &cell.features {
            // Points own no edges, so they can be clipped before rule selection.
            // Offscreen lights can still cast full sector lines into the view.
            if let Geometry::Point([x, y, _]) = f.geometry {
                if !(map.settings.full_sectors && f.class == "LIGHTS")
                    && projection.point([x, y]).is_none()
                {
                    continue;
                }
            }
            let Some(visibility::Selection {
                rule,
                priority,
                isolated,
            }) = context.select(catalogue, f)
            else {
                continue;
            };
            let links = topology::links(f, rule);
            topology.register(&links, priority);
            passes[priority].push((f, rule, links, isolated));
        }
        let mut drawn_edges = HashSet::new();
        for (priority, pass) in passes.into_iter().enumerate() {
            for (f, rule, links, isolated) in pass {
                if let Some(mut shape) = projection.shape(&f.geometry) {
                    painter.quapos = if painter.settings.low_accuracy {
                        topology.point_quality(f)
                    } else {
                        0
                    };
                    if !links.is_empty() {
                        // GDAL may split one multipart feature. Its native pointers cover all parts.
                        let id = f
                            .attributes
                            .get("RCID")
                            .map(|id| (f.class.as_str(), id.as_str()));
                        shape.native = if id.is_some_and(|id| !drawn_edges.insert(id)) {
                            Some(Default::default())
                        } else {
                            topology.strokes(&links, priority, &projection)
                        };
                    }
                    if isolated {
                        if shape.path.is_some() {
                            painter.line(&shape, "CHBLK", 2., "DOTT")
                        }
                        painter.symbol("ISODGR01", shape.anchor, 0.);
                    } else {
                        for command in &rule.commands {
                            painter.command(command, f, &shape);
                        }
                    }
                    painter.annotations(f, &shape);
                } else if map.settings.full_sectors && f.class == "LIGHTS" {
                    if let Geometry::Point([x, y, _]) = f.geometry {
                        painter.full_sector_lines(f, projection.pixel([x, y]));
                    }
                }
            }
        }
        let scale_lines = map.settings.group("scale", true);
        if map.settings.overscale && scale < cell.meta.scale as f64 {
            for area in &cell.meta.coverage {
                if let Some(shape) = Projection::shape_from_parts(projection.polygon(area), true) {
                    painter.pattern(&shape, "OVERSC01");
                }
            }
        }
        if map.settings.coverage || scale_lines {
            // Clip actual boundary lines independently to avoid drawing viewport edges.
            for ring in cell
                .meta
                .coverage
                .iter()
                .chain(&cell.meta.exclusions)
                .flatten()
            {
                if let Some(line) = Projection::shape_from_parts(projection.lines(ring), false) {
                    if scale_lines {
                        painter.complex_line(&line, "SCLBDY51");
                    }
                    if map.settings.coverage {
                        painter.line(&line, "CHMGD", 2., "DASH");
                    }
                }
            }
        }
        if map.settings.update_review && cell.meta.has_increment {
            for f in cell.corrections.get().ok_or("Missing correction overlay")? {
                if let Some(shape) = projection.shape(&f.geometry) {
                    let deleted = f.attributes.get("change").is_some_and(|v| v == "deleted");
                    if let Some(path) = &shape.path {
                        painter.stroke(path, "CHCOR", 3., if deleted { "DASH" } else { "SOLD" })
                    }
                    painter.symbol(
                        if deleted { "CHCRDEL1" } else { "CHCRID01" },
                        shape.anchor,
                        0.,
                    );
                }
            }
        }
        labels::place_labels(&mut painter.canvas, painter.labels);
        composite_cell(output, output_x, output_y, painter.canvas, &mask);
    }
    Ok(())
}

/// Bounded summary for the viewport (or shared metatile), including disk hits.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize, Debug)]
pub struct Report {
    pub min_m: Option<f64>,
    pub max_m: Option<f64>,
    pub missing: bool,
    pub update: Option<u32>,
}
impl Report {
    pub fn add(&mut self, contour: Option<f64>, update: u32) {
        self.update = Some(self.update.unwrap_or(0).max(update));
        if let Some(z) = contour {
            self.min_m = Some(self.min_m.map_or(z, |n| n.min(z)));
            self.max_m = Some(self.max_m.map_or(z, |n| n.max(z)));
        } else {
            self.missing = true
        }
    }
}
/// One output surface per request. Draw cells coarse to fine, with overlays last.
pub struct Canvas {
    pub report: Report,
    image: Pixmap,
    catalogue: &'static Catalogue,
}

impl Canvas {
    pub fn new(map: &Map) -> Result<Self, String> {
        if map.width == 0 || map.height == 0 || !map.bbox.iter().all(|x| x.is_finite()) {
            return Err("Invalid map extent or dimensions".into());
        }
        let [west, south, east, north] = map.bbox;
        // Reject an extent below floating-point resolution before projecting input.
        for scale in [
            map.width as f64 / (east - west),
            map.height as f64 / (north - south),
        ] {
            if !scale.is_finite() || scale <= 0. || scale > f64::MAX / 1e9 {
                return Err("Map extent is too small to project".into());
            }
        }
        let catalogue = Catalogue::get()?;
        let mut image = Pixmap::new(map.width, map.height).ok_or("Cannot allocate map raster")?;
        if let Some([r, g, b]) = map.background {
            image.fill(Color::from_rgba8(r, g, b, 255));
        }
        Ok(Self {
            image,
            catalogue,
            report: Report::default(),
        })
    }
    pub fn draw(&mut self, map: &Map, cell: &Cell) -> Result<(), String> {
        render_cell(map, cell, self.catalogue, &mut self.image, &mut self.report)
    }
    pub fn finish(mut self, warnings: &[String]) -> Result<Pixmap, String> {
        labels::warnings(&mut self.image, warnings)?;
        Ok(self.image)
    }
}

#[cfg(test)]
fn png(map: &Map, cells: &[Arc<Cell>], warnings: &[String]) -> Result<Vec<u8>, String> {
    let mut canvas = Canvas::new(map)?;
    for cell in cells {
        canvas.draw(map, cell)?;
    }
    canvas
        .finish(warnings)?
        .encode_png()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{CellMeta, Polygon};
    use std::collections::BTreeMap;

    fn rectangle(w: f64, s: f64, e: f64, n: f64) -> Polygon {
        vec![vec![[w, s], [e, s], [e, n], [w, n], [w, s]]]
    }
    fn cell(id: &str, bbox: [f64; 4], feature_class: &str) -> Cell {
        let boundary = rectangle(bbox[0], bbox[1], bbox[2], bbox[3]);
        Cell {
            corrections: Default::default(),
            meta: CellMeta {
                has_increment: false,
                classes: vec![],
                id: id.into(),
                edition: 1,
                update: 0,
                scale: 10000,
                usage: 4,
                bbox,
                coverage: vec![boundary.clone()],
                exclusions: vec![],
            },
            features: vec![Feature {
                class: feature_class.into(),
                geometry: Geometry::Polygon(boundary),
                attributes: BTreeMap::from([("DRVAL1".into(), "0".into())]),
            }],
        }
    }
    fn map(bbox: [f64; 4], palette: Palette) -> Map {
        Map {
            bbox,
            width: 200,
            height: 100,
            crs: Crs::Geographic,
            palette,
            settings: Default::default(),
            background: None,
        }
    }

    #[test]
    fn box_picks_use_scale_order_coverage_and_the_nearest_world() {
        let view = map([179., 0., 181., 1.], Palette::Day);
        let mut large = cell("COARSE", [179.5, 0.2, -179.5, 0.8], "LNDARE");
        large.meta.scale = 100_000;
        let mut a = cell("A", [-179.9, 0.4, -179.7, 0.6], "LNDARE").meta;
        let b = cell("B", a.bbox, "LNDARE").meta;
        a.usage = 1;
        // This box is within one pixel, but the click is inside three other boxes.
        let neighbor = cell("NEAR", [-179.84, 0.4, -179.7, 0.6], "LNDARE");
        let cells = [neighbor.meta, large.meta, b, a];
        let mut pick = identify::Pick::new(&view, 115, 50, 18, 1).unwrap();
        let ids = |p: &identify::Pick<'_>| {
            p.cell_boxes(&cells, 4.)
                .into_iter()
                .map(|b| b.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&pick), ["A", "B", "COARSE"]);
        assert_eq!(
            ids(&identify::Pick::new(&view, 49, 50, 18, 1).unwrap()),
            ["COARSE"]
        );
        assert!(ids(&identify::Pick::new(&view, 45, 50, 18, 1).unwrap()).is_empty());
        assert!(pick.cell_boxes(&cells, 500.).is_empty());

        // An empty part of a chart still covers boxes underneath. An exclusion does not.
        let mut chart = cell("CHART", [179., 0., -179., 1.], "LNDARE");
        chart.features.clear();
        chart
            .meta
            .exclusions
            .push(rectangle(-179.9, 0.4, -179.7, 0.6));
        pick.visit("enc", &chart);
        assert_eq!(ids(&pick), ["A", "B", "COARSE"]);
        chart.meta.exclusions.clear();
        pick.visit("enc", &chart);
        assert!(pick.hits.is_empty());
        assert!(ids(&pick).is_empty());
    }

    #[test]
    fn overview_limits_all_usages_and_boxes_only_show_in_gaps() {
        let view = map([0., 0., 2., 1.], Palette::Day);
        let mut small = cell("SMALL", [0.5, 0.2, 1.5, 0.8], "LNDARE").meta;
        for usage in [1, 2, 4, 6] {
            small.usage = usage;
            assert!(small.in_scale(40_000., Some(4.)));
            assert!(!small.in_scale(40_001., Some(4.)));
            assert_eq!(small.in_scale(40_001., None), usage == 1);
            assert!(small.in_scale(40_001., Some(5.)));
        }
        let mut large = cell("LARGE", [0., 0., 2., 1.], "LNDARE");
        large.meta.scale = 2_000_000;
        large.meta.exclusions = vec![rectangle(1., 0., 2., 1.)];
        let mut chart = Canvas::new(&view).unwrap();
        chart.draw(&view, &large).unwrap();
        let mut both = Canvas::new(&view).unwrap();
        both.cell_boxes(&view, &[small], 4.);
        both.draw(&view, &large).unwrap();
        let row = |pixmap: &Pixmap| pixmap.pixels()[10000..10200].to_vec();
        assert_eq!(row(&both.image)[..100], row(&chart.image)[..100]);
        assert_ne!(row(&both.image)[100..], row(&chart.image)[100..]);
    }

    #[test]
    fn cell_composite_matches_masked_source_over() {
        // Exercise a nonzero window offset, holes, and both reasons to blend.
        for (opacity, coverage) in [(255, 255), (137, 255), (255, 83), (137, 83)] {
            let mut src = Pixmap::new(17, 5).unwrap();
            src.fill(Color::from_rgba8(222, 81, 13, 255));
            src.pixels_mut()[19] = ColorU8::from_rgba(40, 93, 113, opacity).premultiply();
            let mut mask = Mask::new(src.width(), src.height()).unwrap();
            for (i, a) in mask.data_mut().iter_mut().enumerate() {
                *a = if i % 3 == 0 { 0 } else { 255 };
            }
            mask.data_mut()[19] = coverage;
            let mut actual = Pixmap::new(23, 11).unwrap();
            actual.fill(Color::from_rgba8(15, 39, 201, 167));
            let mut expected = actual.clone();
            composite_cell(&mut actual, 4, 3, src.clone(), &mask);
            src.apply_mask(&mask);
            expected.draw_pixmap(
                4,
                3,
                src.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            assert_eq!(actual.data(), expected.data());
        }
    }

    #[test]
    fn light_outside_the_symbol_gutter_still_draws_full_sectors() {
        let mut view = map([0., 0., 0.1, 0.05], Palette::Day);
        let mut chart = cell("LIGHT", [-0.1, 0., 0.1, 0.05], "LIGHTS");
        // The light is 180 pixels west of the viewport. Its eastward leg crosses it.
        chart.features[0] = Feature {
            class: "LIGHTS".into(),
            geometry: Geometry::Point([-0.09, 0.025, 0.]),
            attributes: BTreeMap::from([
                ("SECTR1".into(), "270".into()),
                ("SECTR2".into(), "300".into()),
                ("VALNMR".into(), "20".into()),
            ]),
        };
        let cells = [Arc::new(chart)];
        let ordinary = png(&view, &cells, &[]).unwrap();
        Arc::make_mut(&mut view.settings).full_sectors = true;
        assert_ne!(ordinary, png(&view, &cells, &[]).unwrap());
    }

    #[test]
    fn detailed_coverage_holes_show_the_coarse_cell_in_each_palette() {
        for palette in [Palette::Day, Palette::Dusk, Palette::Night] {
            let symbols = Catalogue::get().unwrap().symbols(palette);
            let coarse = cell("COARSE", [1., 0., 9., 10.], "DEPARE");
            let mut fine = cell("FINE", [4., 0., 9., 10.], "LNDARE");
            fine.meta.exclusions.push(rectangle(6., 3., 8., 7.));
            let image = Pixmap::decode_png(
                &png(
                    &map([0., 0., 10., 10.], palette),
                    &[Arc::new(coarse), Arc::new(fine)],
                    &[],
                )
                .unwrap(),
            )
            .unwrap();
            assert_eq!(image.pixel(4, 50).unwrap().alpha(), 0);
            let rgb = |token: &str| symbols.color(token).to_color_u8().premultiply();
            assert_eq!(image.pixel(50, 50), Some(rgb("DEPVS")));
            assert_eq!(image.pixel(100, 50), Some(rgb("LANDA")));
            assert_eq!(image.pixel(135, 50), Some(rgb("DEPVS")));
        }
    }

    #[test]
    fn dateline_cell_draws_on_both_edges_of_global_map() {
        let chart = cell("DATE", [175., -10., -175., 10.], "DEPARE");
        let image = Pixmap::decode_png(
            &png(
                &map([-180., -20., 180., 20.], Palette::Day),
                &[Arc::new(chart)],
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(image.pixel(0, 50).unwrap().alpha(), 255);
        assert_eq!(image.pixel(199, 50).unwrap().alpha(), 255);
        assert_eq!(image.pixel(100, 50).unwrap().alpha(), 0);
    }

    #[test]
    fn embedded_catalogue_preserves_attribute_specific_symbols_and_digit_pivots() {
        let c = Catalogue::get().unwrap();
        let f = Feature {
            class: "BOYLAT".into(),
            attributes: BTreeMap::from([
                ("BOYSHP".into(), "1".into()),
                ("COLOUR".into(), "3,4,3".into()),
            ]),
            geometry: Geometry::Point([0., 0., 0.]),
        };
        assert!(c
            .lookup(&f, &DisplaySettings::default())
            .unwrap()
            .commands
            .iter()
            .any(|i| i.op == "SY" && i.args[0] == "BOYLAT14"));
        let s = c.symbols(Palette::Day);
        assert_ne!(s.glyphs["SOUNDS12"].pivot, s.glyphs["SOUNDS52"].pivot);
        assert!(s.tiles.contains_key("pattern_MARSHES1"));
        assert!(s.tiles.contains_key("line_LOWACC21"));
    }
    #[test]
    fn selected_contour_and_deep_water_dangers_override_class_and_scale_filters() {
        let mut chart = cell("TEST", [0., 0., 10., 10.], "DEPARE");
        chart.features[0]
            .attributes
            .insert("DRVAL1".into(), "10".into());
        for z in [5, 10] {
            chart.features.push(Feature {
                class: "DEPCNT".into(),
                geometry: Geometry::Line(vec![[1., 2.], [9., 2.]]),
                attributes: BTreeMap::from([
                    ("VALDCO".into(), z.to_string()),
                    ("SCAMIN".into(), "500".into()),
                ]),
            });
        }
        let s = DisplaySettings {
            safety_contour: 8.,
            hide_classes: ["DEPARE", "DEPCNT", "WRECKS"].map(String::from).into(),
            ..Default::default()
        };
        let c = Catalogue::get().unwrap();
        let ctx = Context::new(&chart, &s, 10000.);
        assert_eq!(ctx.contour, Some(10.));
        assert!(ctx.select(c, &chart.features[0]).is_some());
        assert!(ctx.select(c, &chart.features[1]).is_none());
        assert_eq!(ctx.select(c, &chart.features[2]).unwrap().priority, 8);
        let mut zero = chart.features[1].clone();
        zero.attributes = BTreeMap::from([("VALDCO".into(), "0".into())]);
        let mut standard = DisplaySettings::default();
        assert!(Context::new(&chart, &standard, 10000.)
            .select(c, &zero)
            .is_some());
        standard.hide_groups.insert("drying".into());
        assert!(Context::new(&chart, &standard, 10000.)
            .select(c, &zero)
            .is_none());
        let mut wreck = Feature {
            class: "WRECKS".into(),
            geometry: Geometry::Point([5., 5., 0.]),
            attributes: BTreeMap::from([("VALSOU".into(), "8".into())]),
        };
        assert!(ctx.select(c, &wreck).unwrap().isolated);
        wreck.attributes.insert("VALSOU".into(), "11".into());
        assert!(ctx.select(c, &wreck).is_none());
        wreck.attributes.remove("VALSOU");
        assert!(ctx.select(c, &wreck).unwrap().isolated);
        let s = DisplaySettings {
            safety_contour: 5.,
            ..Default::default()
        };
        assert_eq!(Context::new(&chart, &s, 10000.).contour, Some(5.));
        let s = DisplaySettings::default();
        let ctx = Context::new(&chart, &s, 10000.);
        assert_eq!(ctx.contour, None);
        assert!(ctx.select(c, &wreck).is_none());
        let s = DisplaySettings {
            shallow_dangers: true,
            ..s
        };
        assert!(
            Context::new(&chart, &s, 10000.)
                .select(c, &wreck)
                .unwrap()
                .isolated
        );
        if let Geometry::Polygon(rings) = &mut chart.features[0].geometry {
            rings.extend(rectangle(4., 4., 6., 6.));
        }
        assert!(Context::new(&chart, &s, 10000.).select(c, &wreck).is_none());
    }

    #[test]
    fn explicit_classes_scale_and_dates_control_optional_objects() {
        let chart = cell("TEST", [0., 0., 10., 10.], "M_QUAL");
        let c = Catalogue::get().unwrap();
        let mut f = Feature {
            class: "SOUNDG".into(),
            attributes: BTreeMap::new(),
            geometry: Geometry::Point([5., 5., 4.5]),
        };
        let visible = |s: &DisplaySettings, f: &Feature| {
            Context::new(&chart, s, 10000.).select(c, f).is_some()
        };
        let mut s = DisplaySettings::default();
        assert!(!visible(&s, &f));
        assert!(!visible(&s, &chart.features[0]));
        s.quality = true;
        assert!(visible(&s, &chart.features[0]));
        s.show_groups.insert("soundings".into());
        assert!(visible(&s, &f));
        s.hide_classes.insert("SOUNDG".into());
        assert!(!visible(&s, &f));
        s.hide_classes.clear();
        s.show_groups.clear();
        s.show_classes.insert("SOUNDG".into());
        assert!(visible(&s, &f));
        f.attributes.insert("SCAMIN".into(), "8000".into());
        assert!(!visible(&s, &f));
        s.scamin = false;
        assert!(visible(&s, &f));
        s.date = Some("2026-02-02".parse().unwrap());
        f.attributes.insert("DATEND".into(), "20260201".into());
        assert!(!visible(&s, &f));
    }

    #[test]
    fn converted_sounding_glyphs_preserve_metre_safety_threshold_and_pick_values() {
        use crate::presentation::Units;
        let mut chart = cell("TEST", [0., 0., 10., 10.], "DEPARE");
        chart.features.push(Feature {
            class: "SOUNDG".into(),
            geometry: Geometry::Point([5., 5., 6.]),
            attributes: BTreeMap::new(),
        });
        let cells = [Arc::new(chart)];
        let raster = |units, limit| {
            let mut m = map([0., 0., 10., 10.], Palette::Day);
            m.settings = DisplaySettings {
                depth_units: units,
                safety_depth: limit,
                show_groups: ["soundings".into()].into(),
                ..Default::default()
            }
            .into();
            let mut pick = identify::Pick::new(&m, 100, 50, 3, 10).unwrap();
            pick.visit("test", &cells[0]);
            assert!(pick.hits.iter().any(|h| h.depth_m == Some(6.)));
            png(&m, &cells, &[]).unwrap()
        };
        for units in [Units::Metres, Units::Feet, Units::Fathoms] {
            let equal = raster(units, 6.);
            assert!(equal == raster(units, 7.));
            assert!(equal != raster(units, 5.99));
        }
        assert!(raster(Units::Metres, 6.) != raster(Units::Fathoms, 6.));
    }
}
