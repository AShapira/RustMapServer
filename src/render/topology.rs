//! Resolve the S-57 spatial pointers after scale/priority selection. Polygon
//! interiors still use the original geometry; only the boundary strokes change.
use super::catalogue::Rule;
use super::geometry::{path_from_parts, Pixel, Projection, Shape};
use super::{number, position_key};
use crate::chart::{Cell, Feature, Geometry};
use std::collections::HashMap;
use tiny_skia::Path;

#[derive(Clone, Copy)]
pub enum Subset {
    All,
    Normal,
    Low,
}

#[derive(Default)]
pub struct Strokes {
    parts: Vec<Vec<Pixel>>,
    path: Option<Path>,
}

impl Strokes {
    fn extend(&mut self, parts: &[Vec<Pixel>]) {
        for part in parts {
            if let Some(previous) = self.parts.last_mut().filter(|p| p.last() == part.first()) {
                previous.extend_from_slice(&part[1..]);
            } else {
                self.parts.push(part.clone());
            }
        }
    }

    fn finish(&mut self) {
        self.path = path_from_parts(&self.parts, false);
    }
}

#[derive(Default)]
pub struct Native {
    all: Strokes,
    normal: Strokes,
    low: Strokes,
}

impl Shape {
    pub fn strokes(&self, subset: Subset) -> (&[Vec<Pixel>], Option<&Path>, bool) {
        if let Some(native) = &self.native {
            let strokes = match subset {
                Subset::All => &native.all,
                Subset::Normal => &native.normal,
                Subset::Low => &native.low,
            };
            (&strokes.parts, strokes.path.as_ref(), false)
        } else if matches!(subset, Subset::Low) {
            (&[], None, false)
        } else {
            (&self.parts, self.path.as_ref(), self.polygon)
        }
    }
}

pub struct Link {
    id: u32,
    flipped: bool,
    masked: bool,
}

fn values<'a>(f: &'a Feature, k: &str) -> impl Iterator<Item = u32> + 'a {
    f.attributes
        .get(k)
        .into_iter()
        .flat_map(|s| s.split(','))
        .map(|s| s.trim().parse().unwrap_or(0))
}

pub fn links(f: &Feature, rule: &Rule) -> Vec<Link> {
    if matches!(f.geometry, Geometry::Point(_)) {
        return Vec::new();
    }
    // Only features whose selected rule strokes boundaries own an edge.
    let draws = rule
        .commands
        .iter()
        .any(|command| match command.op.as_str() {
            "LS" | "LC" => true,
            "CS" => match command.args[0].as_str() {
                "DEPARE01" | "DEPARE02" => {
                    !matches!(f.geometry, Geometry::Polygon(_)) || f.class == "DRGARE"
                }
                op if ["RESTRN", "SOUNDG", "LIGHTS", "TOPMAR"]
                    .iter()
                    .any(|p| op.starts_with(p)) =>
                {
                    false
                }
                _ => true,
            },
            _ => false,
        });
    if !draws {
        return vec![];
    }
    let mut masks = values(f, "MASK");
    let mut orientations = values(f, "ORNT");
    values(f, "NAME_RCNM")
        .zip(values(f, "NAME_RCID"))
        .filter_map(|(type_id, id)| {
            let masked = masks.next() == Some(1);
            let flipped = orientations.next() == Some(2);
            (type_id == 130).then_some(Link {
                id,
                flipped,
                masked,
            })
        })
        .collect()
}

pub struct Topology<'a> {
    edges: HashMap<u32, (&'a [[f64; 2]], bool)>,
    quality_nodes: HashMap<(u32, u32, (i64, i64)), u8>,
    owners: HashMap<u32, usize>,
}

impl<'a> Topology<'a> {
    pub fn new(cell: &'a Cell) -> Self {
        let mut edges = HashMap::new();
        let mut quality_nodes = HashMap::new();
        for f in &cell.features {
            if !matches!(f.class.as_str(), "Edge" | "IsolatedNode" | "ConnectedNode") {
                continue;
            }
            let Some(id) = f.attributes.get("RCID").and_then(|n| n.parse().ok()) else {
                continue;
            };
            let quality = number(f, "QUAPOS").unwrap_or(0.) as u8;
            match (f.class.as_str(), &f.geometry) {
                ("Edge", Geometry::Line(line)) => {
                    edges.insert(id, (line.as_slice(), (2..=9).contains(&quality)));
                }
                (kind @ ("IsolatedNode" | "ConnectedNode"), Geometry::Point(p)) if quality > 0 => {
                    quality_nodes.insert(
                        (
                            if kind == "IsolatedNode" { 110 } else { 120 },
                            id,
                            position_key(*p),
                        ),
                        quality,
                    );
                }
                _ => {}
            }
        }
        Self {
            edges,
            quality_nodes,
            owners: HashMap::new(),
        }
    }
    pub fn point_quality(&self, f: &Feature) -> u8 {
        if let Geometry::Point(p) = f.geometry {
            let coord = position_key(p);
            for (rcnm, rcid) in values(f, "NAME_RCNM").zip(values(f, "NAME_RCID")) {
                if let Some(q) = self.quality_nodes.get(&(rcnm, rcid, coord)) {
                    return *q;
                }
            }
        }
        number(f, "QUAPOS").unwrap_or(0.) as u8
    }
    pub fn register(&mut self, links: &[Link], priority: usize) {
        for link in links.iter().filter(|l| !l.masked) {
            let highest = self.owners.entry(link.id).or_default();
            *highest = (*highest).max(priority);
        }
    }
    pub fn strokes(
        &self,
        links: &[Link],
        priority: usize,
        projection: &Projection,
    ) -> Option<Native> {
        if links.is_empty() {
            return None;
        }
        let mut native = Native::default();
        for link in links {
            if link.masked
                || self
                    .owners
                    .get(&link.id)
                    .is_some_and(|owner| *owner > priority)
            {
                continue;
            }
            let Some(&(coords, low)) = self.edges.get(&link.id) else {
                continue;
            };
            let mut parts = projection.lines(coords);
            if link.flipped {
                parts.reverse();
                for part in &mut parts {
                    part.reverse();
                }
            }
            native.all.extend(&parts);
            if low {
                native.low.extend(&parts)
            } else {
                native.normal.extend(&parts)
            }
        }
        native.all.finish();
        native.low.finish();
        native.normal.finish();
        Some(native)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Crs, Map, Palette};
    #[test]
    fn orientation_native_quality_and_effective_ownership() {
        let points = [[2., 0.], [3., 0.]];
        let mut t = Topology {
            edges: HashMap::from([(1, (&points[..], true))]),
            quality_nodes: HashMap::new(),
            owners: HashMap::new(),
        };
        let links = vec![Link {
            id: 1,
            flipped: true,
            masked: false,
        }];
        t.register(&links, 4);
        t.register(
            &[Link {
                id: 1,
                flipped: false,
                masked: true,
            }],
            8,
        );
        let map = Map {
            bbox: [0., -1., 10., 1.],
            width: 100,
            height: 20,
            crs: Crs::Geographic,
            palette: Palette::Day,
            settings: Default::default(),
            background: None,
        };
        let proj = Projection {
            map: &map,
            meridian: 5.,
            shift: 0.,
        };
        let stroke = t.strokes(&links, 4, &proj).unwrap();
        assert!(stroke.normal.path.is_none());
        assert_eq!(stroke.low.parts, vec![vec![[30., 10.], [20., 10.]]]);
        t.register(&links, 5);
        assert!(t.strokes(&links, 4, &proj).unwrap().all.path.is_none());
        assert!(t.strokes(&links, 5, &proj).unwrap().all.path.is_some());
    }
}
