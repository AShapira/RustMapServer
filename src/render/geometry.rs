use super::{Crs, Map};
use crate::chart::{Geometry, Polygon};
use tiny_skia::{Path, PathBuilder};

pub type Pixel = [f32; 2];
const RADIUS: f64 = 6_378_137.;
const PAD: f64 = 160.0;

impl Crs {
    pub(super) fn convert(self, [x, y]: [f64; 2], target: Self) -> [f64; 2] {
        match (self, target) {
            (Self::Geographic, Self::Mercator) => [
                RADIUS * x.to_radians(),
                RADIUS * y.clamp(-89.999999, 89.999999).to_radians().tan().asinh(),
            ],
            (Self::Mercator, Self::Geographic) => [
                (x / RADIUS).to_degrees(),
                (y / RADIUS).sinh().atan().to_degrees(),
            ],
            _ => [x, y],
        }
    }

    pub(super) fn convert_bounds(self, [w, s, e, n]: [f64; 4], target: Self) -> [f64; 4] {
        let [west, south] = self.convert([w, s], target);
        let [east, north] = self.convert([e, n], target);
        [west, south, east, north]
    }
}

impl Map {
    pub fn geographic_bounds(&self) -> [f64; 4] {
        self.crs.convert_bounds(self.bbox, Crs::Geographic)
    }

    /// Allocate scratch pixels only for the part of a chart that intersects the request.
    pub fn cell_window(&self, bounds: [f64; 4]) -> Option<(i32, i32, Map)> {
        let [west, south, east, north] = Crs::Geographic.convert_bounds(bounds, self.crs);
        let [w, s, e, n] = self.bbox;
        let dx = (e - w) / self.width as f64;
        let dy = (n - s) / self.height as f64;
        let x0 = (((west - w) / dx).floor() as i64).clamp(0, self.width as i64);
        let x1 = (((east - w) / dx).ceil() as i64).clamp(0, self.width as i64);
        let y0 = (((n - north) / dy).floor() as i64).clamp(0, self.height as i64);
        let y1 = (((n - south) / dy).ceil() as i64).clamp(0, self.height as i64);
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        let mut view = self.clone();
        view.bbox = [
            w + x0 as f64 * dx,
            n - y1 as f64 * dy,
            w + x1 as f64 * dx,
            n - y0 as f64 * dy,
        ];
        view.width = (x1 - x0) as u32;
        view.height = (y1 - y0) as u32;
        Some((x0 as i32, y0 as i32, view))
    }

    pub fn scale(&self) -> f64 {
        let [w, s, e, n] = self.geographic_bounds();
        let metres_per_pixel =
            (e - w).to_radians() * RADIUS * ((s + n) * 0.5).to_radians().cos() / self.width as f64;
        metres_per_pixel.abs() / 0.00028
    }

    pub(super) fn to_pixel(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [w, s, e, n] = self.bbox;
        [
            ((x - w) / (e - w) * self.width as f64).clamp(-1e15, 1e15),
            ((n - y) / (n - s) * self.height as f64).clamp(-1e15, 1e15),
        ]
    }

    pub(super) fn clip_rect(&self) -> [f64; 4] {
        [
            -PAD,
            -PAD,
            self.width as f64 + PAD,
            self.height as f64 + PAD,
        ]
    }

    fn clip_polygon(
        &self,
        polygon: &Polygon,
        pixel: impl Fn([f64; 2]) -> [f64; 2],
    ) -> Vec<Vec<Pixel>> {
        let bounds = self.clip_rect();
        polygon
            .iter()
            .filter_map(|ring| {
                let mut points: Vec<_> = ring.iter().map(|p| pixel(*p)).collect();
                for (axis, bound, sign) in [
                    (0, bounds[0], 1.),
                    (0, bounds[2], -1.),
                    (1, bounds[1], 1.),
                    (1, bounds[3], -1.),
                ] {
                    let previous = std::mem::take(&mut points);
                    let mut a = *previous.last()?;
                    for b in previous {
                        let inside_a = (a[axis] - bound) * sign >= 0.;
                        let inside_b = (b[axis] - bound) * sign >= 0.;
                        if inside_a != inside_b {
                            let t = (bound - a[axis]) / (b[axis] - a[axis]);
                            points.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
                        }
                        if inside_b {
                            points.push(b);
                        }
                        a = b;
                    }
                }
                (points.len() >= 3).then(|| {
                    points
                        .into_iter()
                        .map(|[x, y]| [x as f32, y as f32])
                        .collect()
                })
            })
            .collect()
    }

    /// Indexed land is split at the antimeridian. Shift one complete world copy
    /// in source units and skip per-vertex projection for matching CRSs.
    pub(super) fn land_path(&self, polygon: &Polygon, source: Crs, shift: f64) -> Option<Path> {
        let parts = if source == self.crs {
            self.clip_polygon(polygon, |[x, y]| self.to_pixel([x + shift, y]))
        } else {
            self.clip_polygon(polygon, |[x, y]| {
                self.to_pixel(source.convert([x + shift, y], self.crs))
            })
        };
        path_from_parts(&parts, true)
    }
}

/// Place every component of a cell in the same continuous longitude interval.
/// The caller also draws the neighbouring world copy if the cell spans the date line.
pub struct Projection<'a> {
    pub map: &'a Map,
    pub meridian: f64,
    pub shift: f64,
}

impl Projection<'_> {
    pub(super) fn pixel(&self, p: [f64; 2]) -> [f64; 2] {
        let delta = p[0] - self.meridian;
        let local = if (-180.0..=180.0).contains(&delta) {
            delta
        } else {
            (delta + 180.).rem_euclid(360.) - 180.
        };
        let lon = self.meridian + local + self.shift;
        self.map
            .to_pixel(Crs::Geographic.convert([lon, p[1]], self.map.crs))
    }

    pub(super) fn polygon(&self, polygon: &Polygon) -> Vec<Vec<Pixel>> {
        self.map.clip_polygon(polygon, |p| self.pixel(p))
    }

    pub fn coverage_path(&self, polygon: &Polygon) -> Option<Path> {
        path_from_parts(&self.polygon(polygon), true)
    }

    pub fn lines(&self, vertices: &[[f64; 2]]) -> Vec<Vec<Pixel>> {
        let bounds = self.map.clip_rect();
        let mut parts: Vec<Vec<Pixel>> = Vec::new();
        let Some(first) = vertices.first() else {
            return parts;
        };
        let mut a = self.pixel(*first);
        for point in &vertices[1..] {
            let b = self.pixel(*point);
            if let Some([start, end]) = clip_segment(a, b, bounds) {
                if parts.last().and_then(|p| p.last()) != Some(&start) {
                    parts.push(vec![start])
                }
                parts.last_mut().unwrap().push(end);
            }
            a = b;
        }
        parts
    }

    pub(super) fn point(&self, p: [f64; 2]) -> Option<Pixel> {
        let [x, y] = self.pixel(p);
        let [w, s, e, n] = self.map.clip_rect();
        if x < w || y < s || x > e || y > n {
            return None;
        }
        Some([x as f32, y as f32])
    }

    pub fn shape(&self, geometry: &Geometry) -> Option<Shape> {
        let polygon = matches!(geometry, Geometry::Polygon(_));
        let parts = match geometry {
            Geometry::Point([x, y, _]) => {
                return Some(Shape {
                    anchor: self.point([*x, *y])?,
                    path: None,
                    parts: vec![],
                    polygon: false,
                    native: None,
                });
            }
            Geometry::Line(path) => self.lines(path),
            Geometry::Polygon(rings) => self.polygon(rings),
        };
        Self::shape_from_parts(parts, polygon)
    }
    pub(super) fn shape_from_parts(parts: Vec<Vec<Pixel>>, polygon: bool) -> Option<Shape> {
        let first = parts.first()?;
        let path = path_from_parts(&parts, polygon)?;
        let anchor = if polygon {
            area_anchor(&parts)
        } else {
            first[first.len() / 2]
        };
        Some(Shape {
            parts,
            path: Some(path),
            anchor,
            polygon,
            native: None,
        })
    }
}

pub(super) fn clip_segment(a: [f64; 2], b: [f64; 2], bounds: [f64; 4]) -> Option<[Pixel; 2]> {
    let delta = [b[0] - a[0], b[1] - a[1]];
    let mut lo = 0f64;
    let mut hi = 1f64;
    for axis in 0..2 {
        if delta[axis] == 0. {
            if a[axis] < bounds[axis] || a[axis] > bounds[axis + 2] {
                hi = -1.;
                break;
            }
        } else {
            let t1 = (bounds[axis] - a[axis]) / delta[axis];
            let t2 = (bounds[axis + 2] - a[axis]) / delta[axis];
            lo = lo.max(t1.min(t2));
            hi = hi.min(t1.max(t2));
        }
    }
    (hi > lo).then(|| {
        let point_at = |t: f64| [(a[0] + t * delta[0]) as f32, (a[1] + t * delta[1]) as f32];
        [point_at(lo), point_at(hi)]
    })
}

pub struct Shape {
    pub native: Option<super::topology::Native>,
    pub anchor: Pixel,
    pub path: Option<Path>,
    pub parts: Vec<Vec<Pixel>>,
    pub polygon: bool,
}

pub fn path_from_parts(parts: &[Vec<Pixel>], close: bool) -> Option<Path> {
    let mut builder = PathBuilder::new();
    for part in parts {
        if let Some((p, rest)) = part.split_first() {
            builder.move_to(p[0], p[1]);
            for q in rest {
                builder.line_to(q[0], q[1]);
            }
            if close {
                builder.close();
            }
        }
    }
    builder.finish()
}

// Pick an interior span in the visible polygon, respecting holes. A bounding-box
// centre can land outside a harbour or on the far side of a narrow peninsula.
fn area_anchor(rings: &[Vec<Pixel>]) -> Pixel {
    let outer = &rings[0];
    let (top, bottom) = outer.iter().fold((f32::MAX, f32::MIN), |(min, max), p| {
        (min.min(p[1]), max.max(p[1]))
    });
    let y = (top + bottom) * 0.5;
    let mut xs = Vec::new();
    for ring in rings {
        let mut a = ring[ring.len() - 1];
        for &b in ring {
            if (a[1] > y) != (b[1] > y) {
                xs.push(a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]));
            }
            a = b;
        }
    }
    xs.sort_by(f32::total_cmp);
    xs.as_chunks::<2>()
        .0
        .iter()
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
        .map_or(outer[0], |span| [(span[0] + span[1]) * 0.5, y])
}
