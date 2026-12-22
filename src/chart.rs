//! An immutable snapshot of read-only exchange files and its process-local cell cache.
mod decoder;
mod records;
pub mod registry;
mod source;
use crate::cache::{self as disk, Part};
pub use decoder::decode_exchange;
use sha2::{Digest, Sha256};
use source::{cell_id, collect, read_parts, Source};

use rstar::{RTree, RTreeObject, AABB};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub type Polygon = Vec<Vec<[f64; 2]>>;

/// Inline the fixed-width S-57 acronyms. A large catalogue has hundreds of
/// thousands of class entries, shared by the named and combined layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ObjectClass([u8; 6]);

impl ObjectClass {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let code: [u8; 6] = bytes.try_into().ok()?;
        code.iter()
            .all(u8::is_ascii_alphanumeric)
            .then_some(Self(code))
    }

    pub fn name(&self) -> &str {
        std::str::from_utf8(&self.0).expect("ASCII class acronym")
    }
}

#[derive(Clone, Debug)]
pub struct CellMeta {
    pub id: String,
    pub edition: u32,
    pub update: u32,
    pub scale: u32,
    pub usage: u32,
    /// West, south, east, north in degrees. West > east denotes crossing 180°.
    pub bbox: [f64; 4],
    pub coverage: Vec<Polygon>,
    pub exclusions: Vec<Polygon>,
    /// Sorted S-57 object layer acronyms, discovered without decoding the records.
    pub classes: Vec<ObjectClass>,
}

#[derive(Clone, Debug)]
pub enum Geometry {
    Point([f64; 3]),
    Line(Vec<[f64; 2]>),
    Polygon(Polygon),
}

#[derive(Clone, Debug)]
pub struct Feature {
    pub class: String,
    pub attributes: BTreeMap<String, String>,
    pub geometry: Geometry,
}

impl Feature {
    /// Omit the primitive linkages used only for reconstructing chart edges.
    pub fn public_fields(&self) -> BTreeMap<String, String> {
        self.attributes
            .iter()
            .filter(|(k, _)| {
                !matches!(
                    k.as_str(),
                    "NAME_RCNM"
                        | "NAME_RCID"
                        | "ORNT"
                        | "USAG"
                        | "MASK"
                        | "FFPT_RIND"
                        | "LNAM_REFS"
                )
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub meta: CellMeta,
    pub features: Vec<Feature>,
}

impl Cell {
    /// Conservative charge for owned heap data, including room for B-tree nodes.
    /// Does not include GDAL scratch space while importing or the renderer.
    pub fn retained_bytes(&self) -> usize {
        fn ring_bytes(polygon: &Polygon) -> usize {
            polygon.capacity() * size_of::<Vec<[f64; 2]>>()
                + polygon
                    .iter()
                    .map(|ring| ring.capacity() * 16)
                    .sum::<usize>()
        }
        let masks = [&self.meta.coverage, &self.meta.exclusions]
            .into_iter()
            .map(|polygons| {
                polygons.capacity() * size_of::<Polygon>()
                    + polygons.iter().map(ring_bytes).sum::<usize>()
            })
            .sum::<usize>();
        size_of::<Self>()
            + self.meta.id.capacity()
            + self.meta.classes.capacity() * size_of::<ObjectClass>()
            + masks
            + self.features.capacity() * size_of::<Feature>()
            + self
                .features
                .iter()
                .map(|feature| {
                    let geometry = match &feature.geometry {
                        Geometry::Point(_) => 0,
                        Geometry::Line(line) => line.capacity() * 16,
                        Geometry::Polygon(polygon) => ring_bytes(polygon),
                    };
                    geometry
                        + feature.class.capacity()
                        + feature
                            .attributes
                            .iter()
                            .map(|(k, v)| 128 + k.capacity() + v.capacity())
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
}

#[derive(Clone)]
struct CoverageEntry {
    cell: usize,
    envelope: AABB<[f64; 2]>,
}
impl RTreeObject for CoverageEntry {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.envelope
    }
}

/// Return one or two index rectangles, also accepting unwrapped request longitudes.
fn envelopes(bbox: [f64; 4]) -> Vec<AABB<[f64; 2]>> {
    let [west, south, east, north] = bbox;
    let rect = |w, e| AABB::from_corners([w, south], [e, north]);
    if (east - west).abs() >= 360.0 {
        return vec![rect(-180.0, 180.0)];
    }
    let w = (west + 180.0).rem_euclid(360.0) - 180.0;
    let width = (east - west).rem_euclid(360.0);
    if w + width <= 180.0 {
        vec![rect(w, w + width)]
    } else {
        vec![rect(w, 180.0), rect(-180.0, w + width - 360.0)]
    }
}

fn polygon_bounds(polygon: &Polygon) -> Option<[f64; 4]> {
    let ring = polygon.first()?;
    let [first_x, first_y] = *ring.first()?;
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (first_x, first_x, first_y, first_y);
    let (mut last, mut raw_last) = (first_x, first_x);
    for &[x, y] in &ring[1..] {
        // Preserve full-width boundary edges. All other edges follow the nearer meridian.
        let dx = x - raw_last;
        raw_last = x;
        let x = last
            + if dx.abs() == 360.0 {
                dx
            } else {
                (dx + 180.0).rem_euclid(360.0) - 180.0
            };
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
        last = x;
    }
    Some([min_x, min_y, max_x, max_y])
}

pub(crate) fn extent([w, s, e, n]: [f64; 4]) -> [f64; 4] {
    if w > e {
        [-180., s, 180., n]
    } else {
        [w, s, e, n]
    }
}

pub(crate) fn union(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// Smallest enclosing longitude arc for the union of coverage components.
fn coverage_bounds(coverage: &[Polygon]) -> Option<[f64; 4]> {
    let mut rects: Vec<_> = coverage
        .iter()
        .filter_map(polygon_bounds)
        .flat_map(envelopes)
        .collect();
    if rects.is_empty() {
        return None;
    }
    rects.sort_by(|a, b| a.lower()[0].total_cmp(&b.lower()[0]));
    let south = rects.iter().map(|r| r.lower()[1]).fold(90.0_f64, f64::min);
    let north = rects.iter().map(|r| r.upper()[1]).fold(-90.0_f64, f64::max);
    let first = rects[0].lower()[0];
    let mut end = rects[0].upper()[0];
    let (mut gap, mut west, mut east) = (0.0, -180.0, 180.0);
    for rect in &rects[1..] {
        let start = rect.lower()[0];
        if start - end > gap {
            gap = start - end;
            west = start;
            east = end;
        }
        end = end.max(rect.upper()[0]);
    }
    if first + 360.0 - end > gap {
        west = first;
        east = end;
    }
    Some([west, south, east, north])
}

#[derive(Default)]
struct Cache {
    entries: VecDeque<(disk::Key, Arc<Cell>, usize)>,
    used: usize,
}

// Catalogs and the combined layer share one LRU and striped import locks.
#[derive(Default)]
struct Shared {
    cache: Mutex<Cache>,
    loading: [Mutex<()>; 32],
}

pub struct Catalog {
    metadata: Vec<CellMeta>,
    sources: Vec<Source>,
    index: RTree<CoverageEntry>,
    shared: Arc<Shared>,
    cancelled: BTreeMap<String, Option<(u32, u32)>>,
    budget: usize,
    storage: Arc<disk::Cache>,
    keys: Vec<disk::Key>,

    pub generation: disk::Key,
    pub bounds: Option<[f64; 4]>,
}

impl Catalog {
    #[cfg(test)]
    pub fn open(root: &Path, cache_bytes: usize) -> Result<Self, String> {
        Self::load(root, cache_bytes, Arc::default())
    }
    pub fn load(
        root: &Path,
        cache_bytes: usize,
        storage: Arc<disk::Cache>,
    ) -> Result<Self, String> {
        Self::from_groups(collect(root)?, cache_bytes, storage, Arc::default())
    }

    fn empty(budget: usize, storage: Arc<disk::Cache>, shared: Arc<Shared>) -> Self {
        Self {
            metadata: vec![],
            sources: vec![],
            keys: vec![],
            generation: [0; 32],
            bounds: None,
            index: RTree::new(),
            cancelled: BTreeMap::new(),
            shared,
            storage,
            budget,
        }
    }
    fn add(&mut self, meta: CellMeta, source: Source, key: disk::Key) {
        let cell = self.metadata.len();
        for envelope in meta
            .coverage
            .iter()
            .filter_map(polygon_bounds)
            .flat_map(envelopes)
        {
            self.index.insert(CoverageEntry { cell, envelope });
        }
        let rect = extent(meta.bbox);
        self.bounds = Some(self.bounds.map_or(rect, |b| union(b, rect)));
        self.keys.push(key);
        self.metadata.push(meta);
        self.sources.push(source);
    }

    fn from_groups(
        groups: source::Groups,
        budget: usize,
        storage: Arc<disk::Cache>,
        shared: Arc<Shared>,
    ) -> Result<Self, String> {
        if groups.is_empty() {
            return Err("No S-57 cell exchanges in the input".into());
        }
        let mut catalog = Self::empty(budget, storage.clone(), shared);
        let mut generation = Sha256::new();
        let importer = disk::importer();
        let index = storage.store(Part::Index);
        for (id, paths) in groups {
            let parts: Vec<_> = paths.into_iter().collect();
            let (mut buffers, digest) = read_parts(&parts)?;
            let key = disk::key(&[&importer, id.as_bytes(), &digest]);
            generation.update(key);
            let mut cancelled = None;
            let cached = index
                .and_then(|s| s.get(Part::Index, &key))
                .and_then(|bytes| {
                    if bytes.len() == 9 && bytes[0] == 0 {
                        cancelled = Some((
                            u32::from_le_bytes(bytes[1..5].try_into().ok()?),
                            u32::from_le_bytes(bytes[5..9].try_into().ok()?),
                        ));
                        Some(None)
                    } else {
                        records::metadata(&id, &bytes)
                    }
                });
            let meta = if let Some(hit) = cached {
                disk::count(&disk::INDEX_HITS);
                hit
            } else {
                disk::count(&disk::IMPORTS);
                let meta = decoder::read_version(&id, &mut buffers, false, &mut cancelled)
                    .map_err(|e| format!("{id}: {e}"))?
                    .map(|c| c.meta);
                if let Some(s) = index {
                    let mut bytes = records::pack_meta(meta.as_ref());
                    if let Some((edition, update)) = cancelled {
                        bytes.extend(edition.to_le_bytes());
                        bytes.extend(update.to_le_bytes());
                    }
                    s.put(Part::Index, &key, &bytes);
                }
                meta
            };
            if let Some(meta) = meta {
                catalog.add(meta, Source { parts, digest }, key);
            } else {
                catalog.cancelled.insert(id, cancelled);
            }
        }
        tracing::info!("S-57 catalogue: {} active cells", catalog.metadata.len());
        catalog.generation = generation.finalize().into();
        Ok(catalog)
    }

    pub fn cache_usage(&self) -> (usize, usize) {
        (
            self.shared
                .cache
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .used,
            self.budget,
        )
    }
    pub fn cells(&self) -> &[CellMeta] {
        &self.metadata
    }

    /// Each cell occurs once, even if the request or coverage crosses 180°.
    /// Catalogues are populated from a BTreeMap in ascending cell ID order.
    pub(crate) fn intersecting(&self, bbox: [f64; 4]) -> BTreeSet<usize> {
        envelopes(bbox)
            .into_iter()
            .flat_map(|rect| {
                self.index
                    .locate_in_envelope_intersecting(&rect)
                    .map(|hit| hit.cell)
            })
            .collect()
    }

    /// Coarse-to-fine for raster compositing. Overlay cells are always last.
    fn select_indices(&self, bbox: [f64; 4], scale: f64) -> Result<Vec<usize>, String> {
        if !bbox.iter().all(|v| v.is_finite())
            || bbox[1] > bbox[3]
            || !scale.is_finite()
            || scale < 0.0
        {
            return Err("Invalid chart selection extent or scale".into());
        }
        let mut indices: Vec<_> = self
            .intersecting(bbox)
            .into_iter()
            .filter(|&i| {
                let meta = &self.metadata[i];
                meta.usage == 1 || scale <= f64::from(meta.scale) * 4.0
            })
            .collect();
        indices.sort_by(|a, b| {
            let (a, b) = (&self.metadata[*a], &self.metadata[*b]);
            (a.usage == 99)
                .cmp(&(b.usage == 99))
                .then(b.scale.cmp(&a.scale))
                .then(a.usage.cmp(&b.usage))
                .then(b.id.cmp(&a.id))
        });
        Ok(indices)
    }

    /// Acquire only one decoded cell for the duration of each draw. The callback
    /// runs outside the cache mutex, so independent viewers can render in parallel.
    #[cfg(test)]
    pub fn visit(
        &self,
        bbox: [f64; 4],
        scale: f64,
        draw: impl FnMut(&Cell) -> Result<(), String>,
    ) -> Result<(), String> {
        self.visit_with_cache(true, bbox, scale, draw)
    }

    pub fn visit_with_cache(
        &self,
        allow_disk: bool,
        bbox: [f64; 4],
        scale: f64,
        mut draw: impl FnMut(&Cell) -> Result<(), String>,
    ) -> Result<(), String> {
        for i in self.select_indices(bbox, scale)? {
            let cell = self.acquire(i, allow_disk)?;
            draw(&cell)?;
        }
        Ok(())
    }

    pub(crate) fn acquire(&self, i: usize, allow_disk: bool) -> Result<Arc<Cell>, String> {
        let _loading = self.shared.loading[self.keys[i][0] as usize % 32]
            .lock()
            .map_err(|_| "Cell load interrupted")?;
        let mut cache = self
            .shared
            .cache
            .lock()
            .map_err(|_| "Chart cache lock failed")?;
        if let Some(hit) = cache
            .entries
            .iter()
            .position(|(key, _, _)| *key == self.keys[i])
        {
            let entry = cache.entries.remove(hit).unwrap();
            let cell = entry.1.clone();
            cache.entries.push_back(entry);
            disk::count(&disk::RAM_HITS);
            return Ok(cell);
        }
        drop(cache);
        disk::count(&disk::RAM_MISSES);
        let source = &self.sources[i];
        let (mut buffers, digest) = read_parts(&source.parts)?;
        if digest != source.digest {
            return Err(format!(
                "Source changed for {}; reload the catalogue",
                self.metadata[i].id
            ));
        }
        let store = if allow_disk {
            self.storage.store(Part::Cells)
        } else {
            None
        };
        let k = &self.keys[i];
        let cached = store
            .and_then(|s| s.get(Part::Cells, k))
            .and_then(|b| records::features(&b));
        let hit = cached.is_some();
        let cell = Arc::new(if let Some(features) = cached {
            disk::count(&disk::CELL_HITS);
            Cell {
                meta: self.metadata[i].clone(),
                features,
            }
        } else {
            disk::count(&disk::DECODES);
            decode_exchange(&self.metadata[i].id, &mut buffers)?
        });
        let size = cell.retained_bytes();
        if size > self.budget {
            return Err(format!(
                "Chart {} exceeds the decoded-cell memory budget",
                cell.meta.id
            ));
        }
        if let Some(s) = store.filter(|_| !hit && size <= 128 << 20) {
            s.put(Part::Cells, k, &records::pack_features(&cell.features));
        }
        let mut cache = self
            .shared
            .cache
            .lock()
            .map_err(|_| "Chart cache lock failed")?;
        while self.budget - cache.used < size {
            let free = cache
                .entries
                .iter()
                .position(|(_, cell, _)| Arc::strong_count(cell) == 1)
                .ok_or("Decoded-cell memory budget exhausted by active requests")?;
            disk::count(&disk::EVICT_RAM);
            cache.used -= cache.entries.remove(free).unwrap().2;
        }
        cache.used += size;
        cache.entries.push_back((self.keys[i], cell.clone(), size));
        Ok(cell)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn strip(w: f64, e: f64) -> Polygon {
        vec![vec![[w, 50.0], [e, 50.0], [e, 51.0], [w, 51.0], [w, 50.0]]]
    }

    #[test]
    fn dateline_and_multipart_coverage_remain_local() {
        let a = strip(179.0, -178.0);
        assert_eq!(coverage_bounds(&[a]).unwrap(), [179., 50., -178., 51.]);
        assert_eq!(
            coverage_bounds(&[strip(-180., -178.), strip(179., 180.)]).unwrap(),
            [179., 50., -178., 51.]
        );
        assert_eq!(
            coverage_bounds(&[strip(-180., 180.)]).unwrap(),
            [-180., 50., 180., 51.]
        );
        assert_eq!(envelopes([179., 50., 182., 51.]).len(), 2);
    }

    #[test]
    fn invalid_inputs_fail_before_native_decode() {
        for id in ["bad", "../CELL1", "CELL123."] {
            assert!(decode_exchange(id, &mut [(0, vec![])]).is_err());
        }
        assert!(decode_exchange("US5NY1AI", &mut [(1, vec![])]).is_err());
        assert!(decode_exchange("US5NY1AI", &mut [(0, vec![]), (1, vec![]), (1, vec![])]).is_err());
        assert!(decode_exchange("US5NY1AI", &mut [(0, vec![]), (1000, vec![])]).is_err());
    }

    fn fixture() -> Vec<(u32, Vec<u8>)> {
        let dir = std::env::var("ENC_S57_TEST_ROOT").expect(
            "point ENC_S57_TEST_ROOT to the directory containing NOAA US5NY1AI.000 and .001",
        );
        (0..=1)
            .map(|n| {
                (
                    n,
                    fs::read(Path::new(&dir).join(format!("US5NY1AI.{n:03}"))).unwrap(),
                )
            })
            .collect()
    }

    #[ignore = "requires the public US5NY1AI edition 5 NOAA exchange; see ENC_S57_TEST_ROOT"]
    #[test]
    fn updated_cell_is_identified_and_cache_pins_active_readers() {
        let mut parts = fixture();
        let base = decode_exchange("US5NY1AI", &mut parts[..1]).unwrap();
        assert_eq!((base.meta.edition, base.meta.update), (5, 0));
        let full = decode_exchange("US5NY1AI", &mut parts).unwrap();
        assert_eq!((full.meta.edition, full.meta.update), (5, 1));
        assert_ne!(base.features.len(), full.features.len());
        assert!(full.features.iter().any(
            |f| f.class == "SOUNDG" && matches!(f.geometry, Geometry::Point([_,_,z]) if z>0.0)
        ));
        let dir = std::env::var("ENC_S57_TEST_ROOT").unwrap();
        let cat = Catalog::open(Path::new(&dir), full.retained_bytes()).unwrap();
        cat.visit(full.meta.bbox, 1.0, |first| {
            cat.visit(full.meta.bbox, 1.0, |second| {
                assert!(std::ptr::eq(first, second));
                Ok(())
            })
        })
        .unwrap();
        assert_eq!(
            full.features.iter().filter(|f| f.class == "Edge").count(),
            138
        );
        assert!(full
            .features
            .iter()
            .filter(|f| f.class == "Edge")
            .all(|f| matches!(&f.geometry,Geometry::Line(coords) if coords.len()>=2)));
        // A lazy read must never mix a changed original into an older indexed generation.
        let mut stale = Catalog::open(Path::new(&dir), full.retained_bytes()).unwrap();
        stale.sources[0].digest[0] ^= 1;
        assert!(stale
            .visit(full.meta.bbox, 1.0, |_| Ok(()))
            .unwrap_err()
            .contains("Source changed"));
        let too_small = Catalog::open(Path::new(&dir), 1).unwrap();
        assert!(too_small.visit(full.meta.bbox, 1.0, |_| Ok(())).is_err());
    }

    /// Alter fixed-width DSID test fields in a private RAM copy only.
    fn replace(bytes: &mut [u8], old: &[u8], new: &[u8]) {
        assert_eq!(old.len(), new.len());
        let index = bytes
            .windows(old.len())
            .position(|part| part == old)
            .unwrap();
        bytes[index..index + old.len()].copy_from_slice(new);
    }

    #[ignore = "requires the public US5NY1AI edition 5 NOAA exchange; see ENC_S57_TEST_ROOT"]
    #[test]
    fn reissue_update_gap_and_misnamed_sidecar() {
        let mut parts = fixture();
        parts[1].0 = 2;
        assert!(decode_exchange("US5NY1AI", &mut parts).is_err());
        // A valid second update after a reissue uses DSID UPDN=2 in original
        // .002. GDAL's filename scanner still begins at the virtual slot .001.
        replace(
            &mut parts[1].1,
            b"US5NY1AI.001\x1f5\x1f1",
            b"US5NY1AI.002\x1f5\x1f2",
        );
        assert!(decode_exchange("US5NY1AI", &mut parts).is_err());
        replace(
            &mut parts[0].1,
            b"US5NY1AI.000\x1f5\x1f0",
            b"US5NY1AI.000\x1f5\x1f1",
        );
        let reissue = decode_exchange("US5NY1AI", &mut parts).unwrap();
        assert_eq!(reissue.meta.update, 2);
        // Validly identified cancellation supersedes this cell.
        replace(&mut parts[1].1, b"US5NY1AI.002\x1f5", b"US5NY1AI.002\x1f0");
        assert!(decoder::read_exchange("US5NY1AI", &mut parts, false)
            .unwrap()
            .is_none());
    }
}
