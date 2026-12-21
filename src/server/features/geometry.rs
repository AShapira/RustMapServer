//! Spatial predicates operate on the original geometry, independently of map scale.
use crate::chart::Geometry;
use serde_json::{json, Value};

type Point = [f64; 2];

fn longitude(x: f64, near: f64) -> f64 {
    x + 360. * ((near - x) / 360.).round()
}

// Parametric segment/rectangle intersection, including endpoints and tangencies.
fn crosses(a: Point, b: Point, bounds: [f64; 4]) -> bool {
    let (mut start, mut end) = (0_f64, 1_f64);
    for i in 0..2 {
        let delta = b[i] - a[i];
        if delta == 0. {
            if a[i] < bounds[i] || a[i] > bounds[i + 2] {
                return false;
            }
        } else {
            let p = (bounds[i] - a[i]) / delta;
            let q = (bounds[i + 2] - a[i]) / delta;
            start = start.max(p.min(q));
            end = end.min(p.max(q));
        }
    }
    start <= end
}

pub(super) fn intersects(g: &Geometry, [w, s, mut e, n]: [f64; 4]) -> bool {
    if w > e {
        e += 360.;
    }
    let mid = (w + e) * 0.5;
    let mut inside = false;
    let mut path = |points: &[Point]| {
        let Some(&[x, y]) = points.first() else {
            return false;
        };
        let mut a = [longitude(x, mid), y];
        for &[x, y] in &points[1..] {
            // Keep adjacent vertices together. A wide request can intersect
            // either copy of a segment at the opposite meridian.
            let b = [longitude(x, a[0]), y];
            let center = (a[0] + b[0]) * 0.5;
            let shift = longitude(center, mid) - center;
            let hits = |dx| crosses([a[0] + dx, a[1]], [b[0] + dx, b[1]], [w, s, e, n]);
            if hits(shift) || (e - w > 180. && (hits(shift + 360.) || hits(shift - 360.))) {
                return true;
            }
            // A box wholly inside an area has no boundary intersections.
            // Use even-odd containment so a box inside a hole stays empty.
            if (a[1] > s) != (b[1] > s) && w < a[0] + (b[0] - a[0]) * (s - a[1]) / (b[1] - a[1]) {
                inside = !inside;
            }
            a = b;
        }
        false
    };
    match g {
        Geometry::Point([x, y, _]) => (w..=e).contains(&longitude(*x, mid)) && (s..=n).contains(y),
        Geometry::Line(line) => path(line),
        Geometry::Polygon(area) => area.iter().any(|ring| path(ring)) || inside,
    }
}

fn seam(a: Point, b: Point, x: f64) -> Point {
    [x, a[1] + (b[1] - a[1]) * (x - a[0]) / (b[0] - a[0])]
}

fn line_json(line: &[Point]) -> Value {
    if !line.windows(2).any(|p| (p[0][0] - p[1][0]).abs() > 180.) {
        return json!({"type":"LineString","coordinates":line});
    }
    let mut parts = vec![];
    let mut part = vec![line[0]];
    for &p in &line[1..] {
        let a = *part.last().unwrap();
        if (p[0] - a[0]).abs() <= 180. {
            part.push(p);
            continue;
        }
        let edge = 180. * a[0].signum();
        if p[0] == -edge {
            // A vertex exactly on the seam belongs to the current part.
            part.push([edge, p[1]]);
            continue;
        }
        let [_, y] = seam(a, [p[0] + 2. * edge, p[1]], edge);
        if a[0] != edge {
            part.push([edge, y]);
        }
        if part.len() > 1 {
            parts.push(part);
        }
        part = vec![[-edge, y], p];
    }
    if parts.is_empty() {
        return json!({"type":"LineString","coordinates":part});
    }
    parts.push(part);
    json!({"type":"MultiLineString","coordinates":parts})
}

fn orient(mut ring: Vec<Point>, outer: bool) -> Vec<Point> {
    let twice_area: f64 = ring
        .windows(2)
        .map(|p| p[0][0] * p[1][1] - p[1][0] * p[0][1])
        .sum();
    if (twice_area > 0.) != outer {
        ring.reverse();
    }
    ring
}

fn polygon_json(rings: &[Vec<Point>]) -> Value {
    if !rings
        .iter()
        .any(|r| r.windows(2).any(|p| (p[0][0] - p[1][0]).abs() > 180.))
    {
        let poly: Vec<_> = rings
            .iter()
            .enumerate()
            .map(|(i, r)| orient(r.clone(), i == 0))
            .collect();
        return json!({"type":"Polygon","coordinates":poly});
    }
    // Cut date-line rings in continuous east longitudes before wrapping back.
    let mut polygons = Vec::new();
    for west in [false, true] {
        let mut poly = vec![];
        for (i, ring) in rings.iter().enumerate() {
            let mut out = vec![];
            for edge in ring.windows(2) {
                let [a, b] = [edge[0], edge[1]].map(|[x, y]| [x.rem_euclid(360.), y]);
                let keep = |p: Point| if west { p[0] >= 180. } else { p[0] <= 180. };
                if keep(a) {
                    out.push(a);
                }
                if keep(a) != keep(b) {
                    out.push(seam(a, b, 180.));
                }
            }
            if west {
                for p in &mut out {
                    p[0] -= 360.;
                }
            }
            out.dedup();
            if out.len() >= 3 {
                if out.first() != out.last() {
                    out.push(out[0]);
                }
                poly.push(orient(out, i == 0));
            } else if i == 0 {
                break;
            }
        }
        if !poly.is_empty() {
            polygons.push(poly);
        }
    }
    json!({"type":"MultiPolygon","coordinates":polygons})
}

pub(super) fn geojson(g: &Geometry) -> Value {
    match g {
        Geometry::Point([x, y, _]) => json!({"type":"Point","coordinates":[x,y]}),
        Geometry::Line(points) => line_json(points),
        Geometry::Polygon(rings) => polygon_json(rings),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_intersection_includes_touching_and_excludes_holes() {
        let line = Geometry::Line(vec![[0., 0.], [4., 4.]]);
        assert!(!intersects(&line, [0., 2., 1., 3.]));
        assert!(intersects(&line, [2., 2., 2., 2.]));
        let rect = |a, b| vec![[a, a], [b, a], [b, b], [a, b], [a, a]];
        let poly = Geometry::Polygon(vec![rect(0., 10.), rect(2., 6.)]);
        assert!(intersects(&poly, [1., 1., 1.5, 1.5]));
        assert!(!intersects(&poly, [3., 3., 4., 4.]));
        assert!(intersects(&poly, [3., 3., 6., 4.]));
        assert!(!intersects(&poly, [11., 11., 12., 12.]));
    }

    #[test]
    fn crossing_the_date_line() {
        let seam_line = Geometry::Line(vec![[180., 0.], [-180., 1.], [-179., 2.]]);
        let coordinates = geojson(&seam_line)["coordinates"].clone();
        assert_eq!(
            coordinates,
            json!([[[180., 0.], [180., 1.]], [[-180., 1.], [-179., 2.]]])
        );
        assert!(intersects(
            &Geometry::Line(vec![[178., 0.], [-178., 4.]]),
            [-179., 3., 179., 4.]
        ));
        let line = Geometry::Line(vec![[179., 0.], [-179., 2.]]);
        let poly = Geometry::Polygon(vec![vec![
            [179., 0.],
            [-179., 0.],
            [-179., 2.],
            [179., 2.],
            [179., 0.],
        ]]);
        for shape in [&line, &poly] {
            assert!(intersects(shape, [179.8, 0.5, -179.8, 1.5]));
            assert!(!intersects(shape, [-1., 0., 1., 2.]));
            assert_eq!(geojson(shape)["coordinates"].as_array().unwrap().len(), 2);
        }
        assert!(intersects(
            &Geometry::Point([-179.9, 0., 0.]),
            [179., -1., -179., 1.]
        ));
    }
}
