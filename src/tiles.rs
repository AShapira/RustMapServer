//! Coalesce only in-flight S-57 draws. Every caller still authorizes
//! independently and gets its own quadrant, including after a disk hit.
use crate::server::PictureError;
use crate::{
    cache::{self, Key, Part},
    ogc::Tile,
    render::{Map, Palette},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, Weak},
};
use tiny_skia::{IntRect, Pixmap};

type Draw = OnceLock<Result<Pixmap, PictureError>>;
#[derive(Default)]
pub struct Groups(Mutex<HashMap<Key, Weak<Draw>>>);

impl Groups {
    fn join(&self, k: Key) -> Arc<Draw> {
        let mut active = self.0.lock().unwrap();
        if let Some(draw) = active.get(&k).and_then(Weak::upgrade) {
            cache::count(&cache::JOINED);
            return draw;
        }
        active.retain(|_, v| v.strong_count() != 0);
        let draw = Arc::new(Draw::new());
        active.insert(k, Arc::downgrade(&draw));
        draw
    }
}

fn revision() -> &'static Key {
    static REV: OnceLock<Key> = OnceLock::new();
    REV.get_or_init(|| {
        cache::key(&[
            b"WebMercatorQuad PNG 256 transparent v1",
            include_bytes!("tiles.rs"),
            include_bytes!("ogc.rs"),
            include_bytes!("chart.rs"),
            include_bytes!("render.rs"),
            include_bytes!("render/catalogue.rs"),
            include_bytes!("render/conditional.rs"),
            include_bytes!("render/geometry.rs"),
            include_bytes!("render/labels.rs"),
            include_bytes!("render/topology.rs"),
            include_bytes!("../Cargo.lock"),
            include_bytes!("../portrayal/upstream/chartsymbols.xml"),
            include_bytes!("../portrayal/upstream/rastersymbols-day.png"),
            include_bytes!("../portrayal/upstream/rastersymbols-dark.png"),
            include_bytes!("../portrayal/upstream/rastersymbols-dusk.png"),
            include_bytes!("../portrayal/style-library.zip"),
        ])
    })
}

pub fn render(
    generation: &Key,
    tile: &Tile,
    map: &Map,
    groups: Option<&Groups>,
    store: Option<&cache::Store>,
    draw: impl FnOnce(&Map) -> Result<Pixmap, PictureError>,
) -> Result<Vec<u8>, PictureError> {
    let style = match map.palette {
        Palette::Day => 0,
        Palette::Dusk => 1,
        Palette::Night => 2,
    };
    let group = cache::key(&[
        generation,
        revision(),
        &[style],
        &tile.zoom.to_le_bytes(),
        &(tile.col / 2).to_le_bytes(),
        &(tile.row / 2).to_le_bytes(),
    ]);
    let key = cache::key(&[&group, &tile.col.to_le_bytes(), &tile.row.to_le_bytes()]);
    if let Some(bytes) = store.and_then(|s| s.get(Part::Tiles, &key)) {
        cache::count(&cache::TILE_HITS);
        return Ok(bytes);
    }
    cache::count(&cache::TILE_MISSES);
    let (expanded, x, y) = tile.metatile(map);
    let slot = groups.map_or_else(|| Arc::new(Draw::new()), |g| g.join(group));
    let image = slot
        .get_or_init(|| draw(&expanded))
        .as_ref()
        .map_err(Clone::clone)?;
    let bytes = image
        .clone_rect(IntRect::from_xywh(x as i32, y as i32, 256, 256).unwrap())
        .ok_or("invalid metatile crop")?
        .encode_png()
        .map_err(|_| "could not encode tile")?;
    if let Some(s) = store {
        s.put(Part::Tiles, &key, &bytes);
    }
    Ok(bytes)
}
