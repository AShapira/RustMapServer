//! Lossless disk records. Do not persist GDAL handles or spatial tree indices.
//! The outer cache envelope verifies version, length, key and checksum.
use super::{coverage_bounds, CellMeta, Feature, Geometry, Polygon};
use std::collections::BTreeMap;

struct Writer(Vec<u8>);
impl Writer {
    fn u32(&mut self, n: u32) {
        self.0.extend(n.to_le_bytes())
    }
    fn text(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes())
    }
    fn list<T>(&mut self, values: &[T], f: impl Fn(&mut Self, &T)) {
        self.u32(values.len() as u32);
        for value in values {
            f(self, value)
        }
    }
    fn coord<const N: usize>(&mut self, p: &[f64; N]) {
        for v in p {
            self.0.extend(v.to_le_bytes());
        }
    }
    fn line(&mut self, v: &[[f64; 2]]) {
        self.list(v, Self::coord)
    }
    fn polygon(&mut self, p: &Polygon) {
        self.list(p, |w, l| w.line(l))
    }
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn text(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        Some(std::str::from_utf8(self.take(n)?).ok()?.to_owned())
    }
    fn list<T>(&mut self, min_bytes: usize, f: impl Fn(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let n = self.u32()? as usize;
        if n > self.0.len() / min_bytes {
            return None;
        }
        let mut values = Vec::with_capacity(n.min(65536));
        for _ in 0..n {
            values.push(f(self)?);
        }
        Some(values)
    }
    fn coord<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut p = [0.0; N];
        for v in &mut p {
            *v = f64::from_le_bytes(self.take(8)?.try_into().ok()?);
            if !v.is_finite() {
                return None;
            }
        }
        Some(p)
    }
    fn line(&mut self) -> Option<Vec<[f64; 2]>> {
        self.list(16, Self::coord)
    }
    fn polygon(&mut self) -> Option<Polygon> {
        let p = self.list(68, Self::line)?;
        (!p.is_empty() && p.iter().all(|l| l.len() >= 4)).then_some(p)
    }
}

pub(super) fn pack_meta(meta: Option<&CellMeta>) -> Vec<u8> {
    let Some(m) = meta else { return vec![0] };
    let mut w = Writer(vec![1]);
    for n in [m.edition, m.update, m.scale, m.usage] {
        w.u32(n)
    }
    w.list(&m.coverage, Writer::polygon);
    w.list(&m.exclusions, Writer::polygon);
    w.list(&m.classes, |w, class| w.0.extend(class.0));
    w.0
}
pub(super) fn metadata(id: &str, bytes: &[u8]) -> Option<Option<CellMeta>> {
    if bytes == [0] {
        return Some(None);
    }
    let mut r = Reader(bytes.strip_prefix(&[1])?);
    let (edition, update, scale, usage) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
    let coverage = r.list(72, Reader::polygon)?;
    let exclusions = r.list(72, Reader::polygon)?;
    let classes = r.list(6, |r| super::ObjectClass::parse(r.take(6)?))?;
    if !classes.is_sorted() {
        return None;
    }
    let bbox = coverage_bounds(&coverage)?;
    if !r.0.is_empty() || edition == 0 || update > 999 || scale == 0 {
        return None;
    }
    Some(Some(CellMeta {
        id: id.to_owned(),
        edition,
        update,
        scale,
        usage,
        coverage,
        exclusions,
        classes,
        bbox,
    }))
}
pub(super) fn pack_features(features: &[Feature], corrections: &[Feature]) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    for list in [features, corrections] {
        w.list(list, |w, f| {
            w.text(&f.class);
            w.u32(f.attributes.len() as u32);
            for (key, v) in &f.attributes {
                w.text(key);
                w.text(v);
            }
            match &f.geometry {
                Geometry::Point(p) => {
                    w.0.push(1);
                    w.coord(p)
                }
                Geometry::Line(l) => {
                    w.0.push(2);
                    w.line(l)
                }
                Geometry::Polygon(p) => {
                    w.0.push(3);
                    w.polygon(p)
                }
            }
        });
    }
    w.0
}
pub(super) fn features(bytes: &[u8]) -> Option<(Vec<Feature>, Vec<Feature>)> {
    let mut r = Reader(bytes);
    let mut list = || {
        r.list(13, |r| {
            let class = r.text()?;
            let n = r.u32()? as usize;
            if n > r.0.len() / 8 {
                return None;
            }
            let mut attributes = BTreeMap::new();
            for _ in 0..n {
                attributes.insert(r.text()?, r.text()?);
            }
            let geometry = match r.take(1)?[0] {
                1 => Geometry::Point(r.coord()?),
                2 => Geometry::Line(r.line()?),
                3 => Geometry::Polygon(r.polygon()?),
                _ => return None,
            };
            Some(Feature {
                class,
                attributes,
                geometry,
            })
        })
    };
    let values = (list()?, list()?);
    r.0.is_empty().then_some(values)
}
