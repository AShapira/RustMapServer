//! Pixel hit testing against the same source geometry and portrayal rules as the map.
//! A pick inspects the chart object, not glyphs in the final bitmap.
use super::{Catalogue, Cell, Context, Geometry, Map, Projection};
use crate::chart::{CellMeta, Polygon};
use serde::Serialize;
use std::collections::BTreeMap;

type XY = [f64; 2];

#[derive(Serialize, Debug)]
pub struct Hit {
    pub layer: String,
    pub cell: String,
    pub edition: u32,
    pub update: u32,
    pub scale: u32,
    pub class: String,
    pub geometry_type: &'static str,
    pub distance_px: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth_m: Option<f64>,
    pub safety_contour_m: Option<f64>,
    #[serde(flatten)]
    pub fields: BTreeMap<String, String>,
    #[serde(skip)]
    pub point: Option<XY>,
    #[serde(skip)]
    rank: (u8, u64, bool, std::cmp::Reverse<usize>),
}

fn distance(a: XY, b: XY) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn segment(p: XY, a: XY, b: XY) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx * dx + dy * dy;
    if len == 0. {
        return distance(p, a);
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len).clamp(0., 1.);
    distance(p, [a[0] + t * dx, a[1] + t * dy])
}

// Even-odd fill includes interior holes and rings in either orientation.
fn contains(proj: &Projection<'_>, rings: &Polygon, p: XY) -> bool {
    let mut inside = false;
    for ring in rings {
        let Some(last) = ring.last() else { continue };
        let mut a = proj.pixel(*last);
        for point in ring {
            let b = proj.pixel(*point);
            if (a[1] > p[1]) != (b[1] > p[1])
                && p[0] < a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1])
            {
                inside = !inside;
            }
            a = b;
        }
    }
    inside
}

fn line_distance(proj: &Projection<'_>, line: &[XY], p: XY) -> f64 {
    let mut points = line.iter().map(|pt| proj.pixel(*pt));
    let Some(mut a) = points.next() else {
        return f64::INFINITY;
    };
    let mut min = f64::INFINITY;
    for b in points {
        min = min.min(segment(p, a, b));
        a = b;
    }
    min
}

#[derive(Serialize)]
pub struct CellBox<'a> {
    pub id: &'a str,
    pub scale: u32,
}

pub struct Pick<'a> {
    map: &'a Map,
    pixel: XY,
    pub location: XY,
    tolerance: f64,
    limit: usize,
    catalogue: &'static Catalogue,
    covered: bool,
    pub hits: Vec<Hit>,
}

impl<'a> Pick<'a> {
    pub fn new(map: &'a Map, i: u32, j: u32, tolerance: u32, limit: usize) -> Result<Self, String> {
        let [w, s, e, n] = map.bbox;
        let pixel = [i as f64 + 0.5, j as f64 + 0.5];
        let x = w + (e - w) * (pixel[0] / map.width as f64);
        let y = n - (n - s) * (pixel[1] / map.height as f64);
        let [lon, lat, _, _] = Map {
            bbox: [x, y, x, y],
            ..map.clone()
        }
        .geographic_bounds();
        Ok(Self {
            map,
            pixel,
            location: [(lon + 180.).rem_euclid(360.) - 180., lat],
            tolerance: tolerance as f64,
            limit,
            catalogue: Catalogue::get()?,
            covered: false,
            hits: Vec::new(),
        })
    }

    fn projection(&self, cell: &CellMeta) -> Projection<'a> {
        let [west, _, east, _] = cell.bbox;
        let meridian = (west + if east < west { east + 360. } else { east }) * 0.5;
        let [left, _, right, _] = self.map.geographic_bounds();
        let center = left + (right - left) * self.pixel[0] / self.map.width as f64;
        Projection {
            map: self.map,
            meridian,
            shift: ((center - meridian) / 360.).round() * 360.,
        }
    }

    /// Boxes sit behind chart coverage, including chart pixels with no object hit.
    /// Use the same metatile scale as drawing and include the one-pixel outline.
    pub fn cell_boxes<'b>(&self, cells: &'b [CellMeta], multiplier: f64) -> Vec<CellBox<'b>> {
        if self.covered || !self.hits.is_empty() {
            return Vec::new();
        }
        let scale = self.map.scale();
        let [x, y] = self.pixel;
        let mut boxes = Vec::new();
        // An overview pixel can span dozens of neighboring harbor charts.
        // Prefer containment. Only snap to an edge if nothing contains the click.
        let mut nearest = 1.;
        for cell in cells {
            if cell.in_scale(scale, Some(multiplier)) {
                continue;
            }
            let [w, s, e, n] = cell.bbox;
            let projection = self.projection(cell);
            let [left, top] = projection.pixel([w, n]);
            let [right, bottom] = projection.pixel([e, s]);
            let distance = (left - x)
                .max(x - right)
                .max(top - y)
                .max(y - bottom)
                .max(0.);
            if distance > nearest {
                continue;
            }
            if distance < nearest {
                boxes.clear();
                nearest = distance;
            }
            boxes.push(CellBox {
                id: &cell.id,
                scale: cell.scale,
            });
        }
        boxes.sort_unstable_by_key(|b| (b.scale, b.id));
        boxes
    }

    pub fn visit(&mut self, layer: &str, cell: &Cell) {
        let projection = self.projection(&cell.meta);
        let p = self.pixel;
        let covered = |area: &Polygon| contains(&projection, area, p);
        if !cell.meta.coverage.iter().any(covered) || cell.meta.exclusions.iter().any(covered) {
            return;
        }
        // A finer opaque chart replaces coarser charts at this pixel. Overlays
        // are transparent and can contribute additional features.
        if cell.meta.usage != 99 {
            self.covered = true;
            self.hits.clear();
        }
        let scale = self.map.scale();
        let context = Context::new(cell, &self.map.settings, scale);
        for f in &cell.features {
            // Reject distant points before matching portrayal rules. Keep the
            // exact radial distance check below for points inside this square.
            if let Geometry::Point([x, y, _]) = f.geometry {
                let [px, py] = projection.pixel([x, y]);
                if (p[0] - px).abs() > self.tolerance || (p[1] - py).abs() > self.tolerance {
                    continue;
                }
            }
            let Some(super::visibility::Selection { priority, .. }) =
                context.select(self.catalogue, f)
            else {
                continue;
            };
            let (kind, dist, point, depth, group) = match &f.geometry {
                Geometry::Point([x, y, z]) => {
                    let pos = [*x, *y];
                    (
                        "Point",
                        distance(p, projection.pixel(pos)),
                        Some(pos),
                        (f.class == "SOUNDG").then_some(*z),
                        0,
                    )
                }
                Geometry::Line(line) => (
                    "LineString",
                    line_distance(&projection, line, p),
                    None,
                    None,
                    1,
                ),
                Geometry::Polygon(poly) if contains(&projection, poly, p) => {
                    ("Polygon", 0., None, None, 2)
                }
                _ => continue,
            };
            if !dist.is_finite() || dist > self.tolerance {
                continue;
            }
            // Nonnegative finite distance bits sort in numeric order.
            let rank = (
                group,
                dist.to_bits(),
                !f.attributes.contains_key("OBJNAM"),
                std::cmp::Reverse(priority),
            );
            if self.hits.len() == self.limit && self.hits.last().is_some_and(|h| h.rank < rank) {
                continue;
            }
            if let Some(id) = f.attributes.get("RCID") {
                // GDAL can split multipart records. Keep individual soundings.
                if let Some(index) = self.hits.iter().position(|h| {
                    h.cell == cell.meta.id
                        && h.class == f.class
                        && h.fields.get("RCID") == Some(id)
                        && h.point == point
                        && h.depth_m == depth
                }) {
                    if self.hits[index].rank <= rank {
                        continue;
                    }
                    self.hits.remove(index);
                }
            }
            let fields = f.public_fields();
            let index = self.hits.partition_point(|h| h.rank < rank);
            self.hits.insert(
                index,
                Hit {
                    layer: layer.to_owned(),
                    cell: cell.meta.id.clone(),
                    edition: cell.meta.edition,
                    update: cell.meta.update,
                    scale: cell.meta.scale,
                    class: f.class.clone(),
                    geometry_type: kind,
                    point,
                    depth_m: depth,
                    safety_contour_m: context.contour,
                    fields,
                    rank,
                    distance_px: (dist * 100.).round() / 100.,
                },
            );
            self.hits.truncate(self.limit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{CellMeta, Feature};
    use crate::render::{Crs, Palette};

    fn map() -> Map {
        Map {
            bbox: [179., 0., 181., 2.],
            crs: Crs::Geographic,
            width: 200,
            height: 200,
            settings: Default::default(),
            background: None,
            palette: Palette::Day,
        }
    }

    fn rectangle(w: f64, s: f64, e: f64, n: f64) -> Vec<XY> {
        vec![[w, s], [w, n], [e, n], [e, s], [w, s]]
    }

    #[test]
    fn segments_clamp_to_ends_and_holes_stay_empty() {
        assert_eq!(segment([4., 0.], [1., 2.], [1., 4.]), 13f64.sqrt());
        assert_eq!(segment([4., 0.], [1., -2.], [1., 4.]), 3.);
        assert_eq!(segment([1., 2.], [1., 1.], [1., 1.]), 1.);
        let map = map();
        let proj = Projection {
            map: &map,
            meridian: 180.,
            shift: 0.,
        };
        let area = vec![
            rectangle(179., 0., -179., 2.),
            rectangle(179.5, 0.5, -179.5, 1.5),
        ];
        assert!(contains(&proj, &area, [170., 100.]));
        assert!(!contains(&proj, &area, [100., 100.]));
        assert!(!contains(&proj, &area, [220., 100.]));
        assert!((line_distance(&proj, &[[179., 1.], [-179., 1.]], [130., 106.]) - 6.).abs() < 1e-8);
    }

    #[test]
    fn identify_respects_scale_coverage_and_cell_order_across_dateline() {
        let mut map = map();
        std::sync::Arc::make_mut(&mut map.settings)
            .show_groups
            .insert("soundings".into());
        let point = Feature {
            class: "SOUNDG".to_string(),
            geometry: Geometry::Point([-179.895, 0.995, 4.2]),
            attributes: BTreeMap::new(),
        };
        let mut cell = Cell {
            corrections: Default::default(),
            meta: CellMeta {
                has_increment: false,
                classes: vec![],
                id: "AA123456".into(),
                edition: 1,
                update: 2,
                scale: 10000,
                usage: 5,
                bbox: [179., 0., -179., 2.],
                coverage: vec![vec![rectangle(179., 0., -179., 2.)]],
                exclusions: vec![],
            },
            features: vec![point],
        };
        let mut pick = Pick::new(&map, 110, 100, 1, 5).unwrap();
        assert!((pick.location[0] + 179.895).abs() < 1e-8);
        pick.visit("enc", &cell);
        assert_eq!(pick.hits[0].depth_m, Some(4.2));
        cell.meta.id = "AA123457".into();
        cell.meta
            .exclusions
            .push(vec![rectangle(-179.95, 0.8, -179.8, 1.2)]);
        pick.visit("enc", &cell);
        assert_eq!(pick.hits[0].cell, "AA123456");
        cell.meta.exclusions.clear();
        cell.meta.usage = 99;
        pick.visit("enc", &cell);
        assert_eq!(pick.hits.len(), 2);
        cell.meta.usage = 5;
        cell.features[0]
            .attributes
            .insert("SCAMIN".into(), "10".into());
        pick.visit("enc", &cell);
        assert!(pick.hits.is_empty());
        cell.features[0].attributes.clear();
        let mut miss = Pick::new(&map, 114, 100, 2, 1).unwrap();
        miss.visit("enc", &cell);
        assert!(miss.hits.is_empty());
        // Inside the square prefilter but outside the circular pick radius.
        let mut diagonal = Pick::new(&map, 113, 103, 4, 1).unwrap();
        diagonal.visit("enc", &cell);
        assert!(diagonal.hits.is_empty());
    }
}
