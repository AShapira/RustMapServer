use super::*;
use std::{
    fs,
    os::unix::fs::{symlink, DirBuilderExt},
    sync::atomic::AtomicUsize,
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "enc-test-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        Self(root)
    }
    fn open(&self, cap: u64) -> Store {
        Store::open(&self.0, &[], cap, 0).unwrap().unwrap()
    }
    fn records(&self) -> Vec<PathBuf> {
        fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .filter(|p| !p.file_name().to_string_lossy().starts_with('.'))
            .map(|p| p.path())
            .collect()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn private_directory_exclusive_and_disjoint() {
    let tmp = Scratch::new();
    assert!(Store::open(&tmp.0, &[&tmp.0], 1 << 20, 0).is_err());
    assert!(Store::open(&tmp.0, &[tmp.0.parent().unwrap()], 1 << 20, 0).is_err());
    let file = tmp.0.join("original");
    fs::write(&file, b"chart").unwrap();
    assert!(Store::open(&tmp.0, &[&file], 1 << 20, 0).is_err());
    assert!(Store::open(&tmp.0, &[], 1 << 20, 0).unwrap().is_none());
    assert_eq!(fs::read(&file).unwrap(), b"chart");
    let other = Scratch::new();
    let alias = tmp.0.join("alias");
    symlink(&other.0, &alias).unwrap();
    assert!(Store::open(&alias, &[], 1 << 20, 0).is_err());
    let _owner = other.open(1 << 20);
    assert!(Store::open(&other.0, &[], 1 << 20, 0).unwrap().is_none());
}

#[test]
fn lru_and_floor_preserve_space() {
    let root = Scratch::new();
    let cache = root.open(1 << 20);
    let data = vec![42; 300000];
    for n in 0..3 {
        cache.put(Part::Cells, &[n; 32], &data);
    }
    assert_eq!(cache.get(Part::Cells, &[0; 32]).unwrap(), data);
    cache.put(Part::Tiles, &[3; 32], &data);
    assert!(cache.get(Part::Cells, &[1; 32]).is_none());
    assert!(cache.get(Part::Cells, &[0; 32]).is_some());
    cache.put(Part::Cells, &[4; 32], &vec![0; 1 << 20]);
    assert!(cache.get(Part::Cells, &[4; 32]).is_none());
    assert!(cache.usage() <= 1 << 20);
    drop(cache);
    let cache = Store::open(&root.0, &[], 1 << 20, u64::MAX)
        .unwrap()
        .unwrap();
    cache.put(Part::Tiles, &[4; 32], &data);
    assert!(cache.get(Part::Tiles, &[4; 32]).is_none());
    assert!(cache.get(Part::Tiles, &[3; 32]).is_some());
}

#[test]
fn interrupted_corrupt_swapped_and_unwritable() {
    let root = Scratch::new();
    let a = [3; 32];
    let b = [4; 32];
    let s = root.open(1 << 20);
    s.put(Part::Cells, &a, b"abc");
    let path = root.records().pop().unwrap();
    let record = fs::read(&path).unwrap();
    s.put(Part::Cells, &b, b"other");
    let other = root.records().into_iter().find(|p| *p != path).unwrap();
    fs::write(other, record).unwrap();
    assert!(s.get(Part::Cells, &b).is_none());
    fs::write(&path, b"truncated").unwrap();
    assert!(s.get(Part::Cells, &a).is_none());
    s.put(Part::Cells, &a, b"restored");
    fs::write(root.0.join(".enc-part"), b"incomplete").unwrap();
    s.put(Part::Index, &a, b"cannot publish");
    assert!(s.get(Part::Index, &a).is_none());
    drop(s);
    let restored = root.open(1 << 20);
    assert!(!root.0.join(".enc-part").exists());
    assert_eq!(restored.get(Part::Cells, &a).unwrap(), b"restored");
    let external = Scratch::new();
    let elsewhere = external.0.join("original");
    fs::rename(&path, &elsewhere).unwrap();
    symlink(&elsewhere, &path).unwrap();
    assert!(restored.get(Part::Cells, &a).is_none());
    drop(restored);
    assert!(Store::open(&root.0, &[], 1 << 20, 0).unwrap().is_none());
    assert!(elsewhere.exists());
}

#[test]
fn concurrent_writes_stay_bounded() {
    let root = Scratch::new();
    let s = root.open(1 << 20);
    std::thread::scope(|scope| {
        for n in 0..8 {
            let cache = &s;
            scope.spawn(move || {
                for i in 0..10 {
                    let k = key(&[&[n, i]]);
                    cache.put(Part::Tiles, &k, &vec![i; 100000]);
                    assert!(cache.usage() <= 1 << 20);
                    if let Some(body) = cache.get(Part::Tiles, &k) {
                        assert!(body.iter().all(|&b| b == i));
                    }
                }
            });
        }
    });
}

#[test]
#[ignore = "requires NOAA US5NY1AI base and update"]
fn independent_fresh_and_reopened_public_cells() {
    use crate::chart::Catalog;
    let delivery = PathBuf::from(std::env::var_os("ENC_S57_TEST_ROOT").unwrap());
    let root = Scratch::new();
    let load = || {
        let cfg = Config {
            cache_dir: Some(root.0.clone()),
            disk_cache_mib: 32,
            ..Default::default()
        };
        let disk = Cache::open(&cfg, &[&delivery]).unwrap();
        let cat = Catalog::load(&delivery, 256 << 20, disk).unwrap();
        let mut values = Vec::new();
        cat.visit(cat.cells()[0].bbox, 1., |cell| {
            assert_eq!(cell.meta.update, 1);
            assert_eq!(
                cell.features.iter().filter(|f| f.class == "Edge").count(),
                138
            );
            // Includes all depths, attributes, features, ring order and masks.
            values.push(format!("{cell:?}"));
            Ok(())
        })
        .unwrap();
        assert_eq!(values.len(), 1);
        values
    };
    let reference = load();
    let snapshots = || {
        let mut files: Vec<_> = root
            .records()
            .iter()
            .map(|p| {
                let info = p.metadata().unwrap();
                (p.clone(), info.modified().unwrap())
            })
            .collect();
        files.sort();
        files
    };
    let saved = snapshots();
    assert_eq!(saved.len(), 2);
    assert_eq!(reference, load());
    assert_eq!(saved, snapshots());
    for (p, _) in &saved {
        fs::write(p, b"broken").unwrap();
    }
    assert_eq!(reference, load());
    assert!(saved.iter().all(|(p, _)| p.metadata().unwrap().len() > 48));
}

#[test]
#[ignore = "requires NOAA US5NY1AI base and update"]
fn review_record_is_independent_and_rebuilt_only_on_demand() {
    use crate::chart::{Catalog, View};
    let delivery = PathBuf::from(std::env::var_os("ENC_S57_TEST_ROOT").unwrap());
    let root = Scratch::new();
    let load = |allow_disk, update_review| {
        let cfg = Config {
            cache_dir: Some(root.0.clone()),
            disk_cache_mib: 32,
            ..Default::default()
        };
        let disk = Cache::open(&cfg, &[&delivery]).unwrap();
        let cat = Catalog::load(&delivery, 256 << 20, disk).unwrap();
        let view = View {
            bbox: cat.cells()[0].bbox,
            scale: 1.,
            allow_disk,
            overview: None,
            update_review,
        };
        let mut changes = None;
        cat.visit_with_cache(view, |cell| {
            changes = cell.corrections.get().cloned();
            Ok(())
        })
        .unwrap();
        changes
    };
    assert!(load(true, false).is_none());
    let ordinary = root.records();
    let expected = load(false, true);
    assert!(!expected.as_ref().unwrap().is_empty());
    assert_eq!(root.records().len(), ordinary.len());
    assert_eq!(load(true, true), expected);
    let overlay = root
        .records()
        .into_iter()
        .find(|p| !ordinary.contains(p))
        .unwrap();
    fs::write(&overlay, b"broken").unwrap();
    assert!(load(true, false).is_none());
    assert_eq!(fs::read(&overlay).unwrap(), b"broken");
    assert_eq!(load(true, true), expected);
    assert!(overlay.metadata().unwrap().len() > 48);
}

fn tile_map() -> crate::render::Map {
    use crate::render::{Crs, Map, Palette};
    Map {
        bbox: [-180., -85., 180., 85.],
        crs: Crs::Mercator,
        palette: Palette::Day,
        width: 256,
        height: 256,
        settings: Default::default(),
        background: None,
    }
}

#[test]
fn concurrent_quadrants_share_one_draw() {
    use crate::{ogc::Tile, render::Report, tiles};
    use std::time::{Duration, Instant};

    let map = tile_map();
    let groups = tiles::Groups::default();
    let draws = AtomicUsize::new(0);
    let joined = JOINED.load(Relaxed);
    let render = |tile: Tile| {
        let result = tiles::render(&[1; 32], &tile, &map, Some(&groups), None, |m| {
            assert_eq!(draws.fetch_add(1, Relaxed), 0, "duplicate draw");
            // Hold the draw until the three other requests have joined.
            let deadline = Instant::now() + Duration::from_secs(5);
            while JOINED.load(Relaxed) < joined + 3 {
                assert!(Instant::now() < deadline, "quadrants did not join");
                std::thread::yield_now();
            }
            Ok((
                tiny_skia::Pixmap::new(m.width, m.height).unwrap(),
                Report::default(),
            ))
        });
        assert!(result.is_ok());
    };
    std::thread::scope(|scope| {
        for row in 2..4 {
            for col in 2..4 {
                scope.spawn(move || render(Tile { row, col, zoom: 3 }));
            }
        }
    });
    assert_eq!(draws.into_inner(), 1);
}

#[test]
fn tile_quadrants_generations_and_errors_are_independent() {
    use crate::{
        ogc::Tile,
        render::{Map, Palette},
        server::PictureError,
        tiles,
    };
    let root = Scratch::new();
    let store = root.open(1 << 20);
    let groups = tiles::Groups::default();
    let map = tile_map();
    let tile = Tile {
        row: 2,
        col: 2,
        zoom: 3,
    };
    let generation = [1; 32];
    let bad = |_: &Map| Err(PictureError::Busy);
    let good = |m: &Map| {
        Ok((
            tiny_skia::Pixmap::new(m.width, m.height).unwrap(),
            crate::render::Report::default(),
        ))
    };
    type Draw = fn(&Map) -> Result<(tiny_skia::Pixmap, crate::render::Report), PictureError>;
    let render = |k: &Key, t: &Tile, m: &Map, draw: Draw| {
        tiles::render(k, t, m, Some(&groups), Some(&store), draw).is_ok()
    };
    assert!(!render(&generation, &tile, &map, bad));
    assert!(render(&generation, &tile, &map, good));
    assert!(render(&generation, &tile, &map, bad));
    let mut changed = map.clone();
    std::sync::Arc::make_mut(&mut changed.settings).safety_depth = 3.;
    assert!(!render(&generation, &tile, &changed, bad));
    assert!(!render(&[2; 32], &tile, &map, bad));
    assert!(!render(&generation, &Tile { col: 3, ..tile }, &map, bad));
    assert!(!render(
        &generation,
        &tile,
        &Map {
            palette: Palette::Night,
            ..map.clone()
        },
        bad
    ));
}
