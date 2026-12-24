//! One resolution path for chart drawing and GetFeatureInfo. The display
//! category belongs to a matched rule, not to the whole object class.
use super::{catalogue::Rule, codes, number, Catalogue, Cell, Feature, Geometry};
use crate::{chart::Polygon, presentation::DisplaySettings};
use rstar::{RTree, RTreeObject, AABB};

pub(super) fn group(class: &str, rule: &Rule) -> &'static str {
    // The pinned tables include older inland / aid numbers. In particular
    // BOYLAT is Standard despite having a 17xxx viewing set.
    match class {
        "LIGHTS" => "lights",
        "M_CSCL" => "scale",
        "CTNARE" => "cautions",
        "FERYRT" | "TSSBND" | "TSSCRS" | "TSSLPT" | "TSSRON" | "TSELNE" | "TSEZNE" | "DWRTCL"
        | "DWRTPT" | "ISTZNE" | "TWRTPT" | "RCRTCL" | "RCTLPT" => "routes",
        _ if class.starts_with("BOY") || class.starts_with("BCN") => "aids",
        _ => match rule.group {
            22010 => "drying",
            17010..=17030 | 22200..=22240 | 27000..=27230 | 28010 | 28020 => "aids",
            23030 | 26050 | 26210 | 26220 | 26230 | 26240 | 26250 => "boundaries",
            26000 | 26010 | 26040 => "restrictions",
            21030 => "scale",
            26150 => "cautions",
            25010..=25060 => "routes",
            26260 => "sea_lanes",
            33010 => "soundings",
            34030 | 34070 => "cables",
            34050 | 34051 => "dangers",
            31080 => "magnetic",
            33020 => "depth_contours",
            33040 | 34010 | 34020 => "seabed",
            33050 | 33060 => "tidal",
            _ if rule.standard => "standard_other",
            _ => "other",
        },
    }
}
pub(super) fn contour_value(f: &Feature) -> Option<f64> {
    if !matches!(f.geometry, Geometry::Line(_)) {
        return None;
    }
    match f.class.as_str() {
        "DEPCNT" => number(f, "VALDCO"),
        "DEPARE" => number(f, "DRVAL1"),
        _ => None,
    }
}
pub(super) fn safety_contour(f: &Feature, selected: Option<f64>) -> bool {
    selected
        .zip(contour_value(f))
        .is_some_and(|(a, b)| (a - b).abs() < 1e-6)
}
fn selected_contour(cell: &Cell, settings: &DisplaySettings) -> Option<f64> {
    cell.features
        .iter()
        .filter_map(|f| {
            contour_value(f).filter(|v| *v >= settings.safety_contour && active(f, settings))
        })
        .min_by(f64::total_cmp)
}

pub(super) fn temporal(f: &Feature) -> bool {
    ["DATSTA", "DATEND", "PERSTA", "PEREND"]
        .iter()
        .any(|k| f.attributes.contains_key(*k))
}
fn active(f: &Feature, settings: &DisplaySettings) -> bool {
    !temporal(f) || settings.dated(&f.attributes)
}

const BLOCK_SIZE: usize = 32;

struct Area<'a> {
    polygon: &'a Polygon,
    bounds: AABB<[f64; 2]>,
    depth: f64,
    // Consecutive edge blocks, including the closing edge of each ring.
    y_ranges: Vec<[f64; 2]>,
}
impl RTreeObject for Area<'_> {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.bounds
    }
}

fn lon(x: f64, center: f64) -> f64 {
    center + (x - center + 180.).rem_euclid(360.) - 180.
}
impl Area<'_> {
    fn contains(&self, [x, y]: [f64; 2]) -> bool {
        let mut inside = false;
        let mut ranges = self.y_ranges.iter();
        for ring in self.polygon {
            let Some(mut a) = ring.last() else { continue };
            for block in ring.chunks(BLOCK_SIZE) {
                let &[lo, hi] = ranges.next().unwrap();
                if y < lo || y >= hi {
                    a = block.last().unwrap();
                    continue;
                }
                for b in block {
                    if (a[1] > y) != (b[1] > y) {
                        let ax = lon(a[0], x);
                        if x < ax + (y - a[1]) * (lon(b[0], x) - ax) / (b[1] - a[1]) {
                            inside = !inside
                        }
                    }
                    a = b;
                }
            }
        }
        inside
    }
}
pub(super) struct Context<'a> {
    pub contour: Option<f64>,
    settings: &'a DisplaySettings,
    scale: f64,
    center: f64,
    areas: RTree<Area<'a>>,
}
pub(super) struct Selection<'a> {
    pub rule: &'a Rule,
    pub priority: usize,
    pub isolated: bool,
}
impl<'a> Context<'a> {
    pub fn new(cell: &'a Cell, settings: &'a DisplaySettings, scale: f64) -> Self {
        let contour = selected_contour(cell, settings);
        let center = cell.meta.bbox[0];
        // Only areas that could affect the deep or optional shallow result matter.
        let min_depth = if settings.shallow_dangers {
            0.
        } else {
            contour.unwrap_or(settings.safety_contour)
        };
        let areas = cell
            .features
            .iter()
            .filter_map(|f| {
                if !matches!(f.class.as_str(), "DEPARE" | "DRGARE") {
                    return None;
                }
                let Geometry::Polygon(polygon) = &f.geometry else {
                    return None;
                };
                let depth = number(f, "DRVAL1")?;
                if depth < min_depth || !active(f, settings) {
                    return None;
                }
                let points = polygon.first()?;
                if points.is_empty() {
                    return None;
                }
                let mut lo = [f64::INFINITY; 2];
                let mut hi = [f64::NEG_INFINITY; 2];
                for p in points {
                    let pt = [lon(p[0], center), p[1]];
                    for i in 0..2 {
                        lo[i] = lo[i].min(pt[i]);
                        hi[i] = hi[i].max(pt[i]);
                    }
                }
                let bounds = AABB::from_corners(lo, hi);
                let mut y_ranges = Vec::new();
                for ring in polygon {
                    let Some(mut prev) = ring.last() else {
                        continue;
                    };
                    for block in ring.chunks(BLOCK_SIZE) {
                        let mut min = prev[1];
                        let mut max = min;
                        for p in block {
                            min = min.min(p[1]);
                            max = max.max(p[1]);
                        }
                        y_ranges.push([min, max]);
                        prev = block.last().unwrap();
                    }
                }
                Some(Area {
                    y_ranges,
                    polygon,
                    bounds,
                    depth,
                })
            })
            .collect();
        Self {
            contour,
            settings,
            scale,
            center,
            areas: RTree::bulk_load(areas),
        }
    }
    fn danger(&self, f: &Feature) -> (bool, bool) {
        if !matches!(f.class.as_str(), "WRECKS" | "OBSTRN" | "UWTROC")
            || codes(f, "WATLEV", &[1, 2, 6, 7])
        {
            return (false, false);
        }
        let limit = self.contour.unwrap_or(self.settings.safety_contour);
        if number(f, "VALSOU").is_some_and(|z| z > limit) {
            return (false, false);
        }
        let points = match &f.geometry {
            Geometry::Point(p) => return self.at([p[0], p[1]], limit),
            Geometry::Line(line) => line.as_slice(),
            Geometry::Polygon(poly) => poly.first().map_or(&[][..], Vec::as_slice),
        };
        let mut shallow = false;
        for p in points {
            let (deep, optional) = self.at(*p, limit);
            if deep {
                return (true, false);
            }
            shallow |= optional;
        }
        (false, shallow)
    }
    fn at(&self, p: [f64; 2], limit: f64) -> (bool, bool) {
        let p = [lon(p[0], self.center), p[1]];
        let mut shallow = false;
        for a in self
            .areas
            .locate_in_envelope_intersecting(&AABB::from_point(p))
        {
            if a.contains(p) {
                if a.depth >= limit {
                    return (true, false);
                }
                shallow |= a.depth >= 0.;
            }
        }
        (false, shallow && self.settings.shallow_dangers)
    }
    pub fn select<'b>(&self, catalogue: &'b Catalogue, f: &Feature) -> Option<Selection<'b>> {
        let s = self.settings;
        let rule = catalogue.lookup(f, s)?;
        let quality = f.class == "M_QUAL";
        if (f.class.starts_with("M_") && !(quality || f.class == "M_CSCL" || f.class == "M_NPUB"))
            || (quality && !s.quality)
            || !active(f, s)
        {
            return None;
        }
        let safe = safety_contour(f, self.contour);
        let (danger, optional) = self.danger(f);
        let base = rule.base || safe || danger;
        if !base {
            if s.scamin && number(f, "SCAMIN").is_some_and(|v| v > 0. && self.scale > v) {
                return None;
            }
            // The zero-depth contour is the drying line in Standard Display.
            // Keep it independent of the optional remaining depth contours.
            let drying = contour_value(f) == Some(0.);
            let viewing_group = if drying {
                "drying"
            } else {
                group(&f.class, rule)
            };
            if !quality
                && !(optional && !s.hide_classes.contains(&f.class))
                && !s.shows(
                    viewing_group,
                    drying || rule.standard || f.class == "M_CSCL",
                    &f.class,
                )
            {
                return None;
            }
        }
        // Text-only rules do not yield a pick after their last label is disabled.
        if !rule
            .commands
            .iter()
            .any(|cmd| !matches!(cmd.op.as_str(), "TX" | "TE") || s.label(cmd.text_group()))
        {
            return None;
        }
        let priority = if safe || danger || optional {
            8
        } else if rule
            .commands
            .iter()
            .any(|c| c.op == "CS" && c.args[0].starts_with("RESARE"))
            && codes(f, "RESTRN", &[1, 2, 3, 4, 5, 6, 7, 8, 14])
        {
            6
        } else {
            rule.priority
        };
        Some(Selection {
            rule,
            priority,
            isolated: danger || optional,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::CellMeta;

    #[test]
    fn danger_depth_and_edge_blocks_preserve_holes_and_ring_closure() {
        // The only edge to the right of the test points starts in one block and
        // ends in the next. The left edge closes the ring implicitly.
        let mut outer: Vec<_> = (0..BLOCK_SIZE).map(|x| [x as f64, 0.]).collect();
        outer.extend([[31., 8.], [0., 8.]]);
        let hole = vec![[3., 3.], [3., 5.], [5., 5.], [5., 3.]];
        let mut cell = Cell {
            meta: CellMeta {
                has_increment: false,
                id: "TEST".into(),
                edition: 1,
                update: 0,
                scale: 10000,
                usage: 4,
                bbox: [0., 0., 31., 8.],
                coverage: vec![],
                exclusions: vec![],
                classes: vec![],
            },
            features: vec![Feature {
                class: "DEPARE".into(),
                geometry: Geometry::Polygon(vec![outer, hole]),
                attributes: [("DRVAL1".into(), "5".into())].into(),
            }],
            corrections: Default::default(),
        };
        for (limit, shallow, expected) in [
            (5., false, (true, false)),
            (6., false, (false, false)),
            (6., true, (false, true)),
        ] {
            let settings = DisplaySettings {
                safety_contour: limit,
                shallow_dangers: shallow,
                ..Default::default()
            };
            let ctx = Context::new(&cell, &settings, 10000.);
            assert_eq!(ctx.at([2., 4.], limit), expected);
            assert_eq!(ctx.at([2., 0.], limit), expected);
            assert_eq!(ctx.at([4., 4.], limit), (false, false));
            assert_eq!(ctx.at([2., 8.], limit), (false, false));
        }
        let settings = DisplaySettings {
            shallow_dangers: true,
            ..Default::default()
        };
        cell.features[0]
            .attributes
            .insert("DRVAL1".into(), "-1".into());
        let ctx = Context::new(&cell, &settings, 10000.);
        assert_eq!(ctx.at([2., 4.], settings.safety_contour), (false, false));
    }
}
