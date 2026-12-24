//! Read only the selected land level. Each concurrent draw owns its OGR cursor.
use super::{geometry::Projection, Canvas, Crs, Map, Palette};
use crate::{
    cache::Key,
    chart::{self, CellMeta, Geometry},
    config::Overview,
};
use gdal::{
    vector::{LayerAccess, LayerCaps, OGRwkbGeometryType},
    Dataset, DatasetOptions, GdalOpenFlags,
};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs::File, sync::Mutex};
use tiny_skia::{
    ColorU8, FillRule, Mask, Paint, PathBuilder, PremultipliedColorU8, Stroke, Transform,
};

pub struct Basemap {
    pub config: Overview,
    pub fingerprint: Key,
    layer_crs: HashMap<String, Crs>,
    readers: Mutex<Vec<Dataset>>,
}

fn open(cfg: &Overview) -> Result<Dataset, String> {
    Dataset::open_ex(
        &cfg.coastline,
        DatasetOptions {
            open_flags: GdalOpenFlags::GDAL_OF_VECTOR | GdalOpenFlags::GDAL_OF_READONLY,
            allowed_drivers: Some(&["GPKG"]),
            open_options: Some(&["IMMUTABLE=YES"]),
            ..Default::default()
        },
    )
    .map_err(|e| format!("Cannot open overview GeoPackage: {e}"))
}

impl Basemap {
    pub fn load(cfg: &Overview) -> Result<Self, String> {
        let ds = open(cfg)?;
        let mut layer_crs = HashMap::new();
        for level in &cfg.levels {
            let name = &level.layer;
            let layer = ds
                .layer_by_name(name)
                .map_err(|_| format!("Missing overview layer {name}"))?;
            if !matches!(
                layer.defn().geometry_type(),
                OGRwkbGeometryType::wkbMultiPolygon | OGRwkbGeometryType::wkbPolygon
            ) || !layer.has_capability(LayerCaps::OLCFastSpatialFilter)
            {
                return Err(format!(
                    "Overview layer {name} requires polygons and a spatial index"
                ));
            }
            let authority = layer.spatial_ref().and_then(|s| s.authority().ok());
            let crs = match authority.as_deref() {
                Some("EPSG:3857") => Crs::Mercator,
                Some("EPSG:4326") => Crs::Geographic,
                _ => {
                    return Err(format!(
                        "Overview layer {name} requires EPSG:3857 or EPSG:4326"
                    ))
                }
            };
            layer_crs.insert(name.clone(), crs);
        }
        let mut digest = Sha256::new();
        digest.update(serde_json::to_vec(cfg).map_err(|e| e.to_string())?);
        let mut file = File::open(&cfg.coastline).map_err(|e| e.to_string())?;
        std::io::copy(&mut file, &mut digest).map_err(|e| e.to_string())?;
        Ok(Self {
            config: cfg.clone(),
            fingerprint: digest.finalize().into(),
            layer_crs,
            readers: Mutex::new(vec![ds]),
        })
    }

    fn land(&self, map: &Map, mask: &mut Mask) -> Result<(), String> {
        // All metatiles at one Mercator zoom must select the same coastline,
        // including neighboring rows at different latitudes.
        let scale = match map.crs {
            Crs::Mercator => (map.bbox[2] - map.bbox[0]) / map.width as f64 / 0.00028,
            Crs::Geographic => map.scale(),
        };
        let name = self.config.layer(scale);
        let reader = self.readers.lock().unwrap().pop();
        let reader = match reader {
            Some(r) => r,
            None => open(&self.config)?,
        };
        let mut layer = reader.layer_by_name(name).map_err(|e| e.to_string())?;
        // Query the R-tree in its native units, including wrapped metatiles.
        let source = self.layer_crs[name];
        let edge = match source {
            Crs::Geographic => 180.,
            Crs::Mercator => crate::ogc::WEB_EDGE,
        };
        let [w, s, e, n] = map.crs.convert_bounds(map.bbox, source);
        for shift in worlds(w, e, edge) {
            let west = (w - shift).max(-edge);
            let east = (e - shift).min(edge);
            if west >= east {
                continue;
            }
            // GDAL's iterator signals end of stream for both errors and EOF.
            // SAFETY: the error state belongs to the current thread.
            unsafe { gdal_sys::CPLErrorReset() };
            layer.set_spatial_filter_rect(west, s, east, n);
            for feature in layer.features() {
                let geom = feature.geometry().ok_or("Missing overview geometry")?;
                chart::flatten(geom, &mut |g| {
                    if let Geometry::Polygon(poly) = g {
                        if let Some(path) = map.land_path(&poly, source, shift) {
                            // Shared edges must be opaque on both sides. Supersample the union
                            // once, rather than blending each tile against the ocean.
                            mask.fill_path(
                                &path,
                                FillRule::EvenOdd,
                                false,
                                Transform::from_scale(2., 2.),
                            );
                        }
                    }
                })?;
            }
            // SAFETY: no borrowed data crosses the thread-local error query.
            if unsafe { gdal_sys::CPLGetLastErrorType() } >= gdal_sys::CPLErr::CE_Failure {
                return Err("GeoPackage read failed".into());
            }
        }
        // Only admitted render workers can check out a reader.
        self.readers.lock().unwrap().push(reader);
        Ok(())
    }
}

fn worlds(w: f64, e: f64, edge: f64) -> impl Iterator<Item = f64> {
    let span = 2. * edge;
    (((w + edge) / span).floor() as i32..=((e + edge) / span).floor() as i32)
        .map(move |i| i as f64 * span)
}

fn colors(palette: Palette) -> ([u8; 3], [u8; 3], [u8; 3]) {
    match palette {
        Palette::Day => ([193, 220, 230], [232, 228, 207], [37, 95, 120]),
        Palette::Dusk => ([46, 65, 83], [99, 91, 77], [147, 193, 208]),
        Palette::Night => ([15, 30, 45], [52, 48, 53], [108, 158, 172]),
    }
}

impl Canvas {
    pub fn basemap(&mut self, map: &Map, base: &Basemap) -> Result<(), String> {
        let mut mask =
            Mask::new(map.width * 2, map.height * 2).ok_or("Cannot allocate overview mask")?;
        base.land(map, &mut mask)?;
        let (sea, land, _) = colors(map.palette);
        let shades: [PremultipliedColorU8; 5] = std::array::from_fn(|i| {
            let mix = |j: usize| ((sea[j] as usize * (4 - i) + land[j] as usize * i) / 4) as u8;
            ColorU8::from_rgba(mix(0), mix(1), mix(2), 255).premultiply()
        });
        let width = map.width as usize;
        for (row, samples) in self
            .image
            .pixels_mut()
            .chunks_exact_mut(width)
            .zip(mask.data().chunks_exact(4 * width))
        {
            let (top, bottom) = samples.split_at(2 * width);
            for (x, pixel) in row.iter_mut().enumerate() {
                let i = x * 2;
                let sum = top[i] as usize
                    + top[i + 1] as usize
                    + bottom[i] as usize
                    + bottom[i + 1] as usize;
                *pixel = shades[sum / 255];
            }
        }
        Ok(())
    }

    pub fn cell_boxes(&mut self, map: &Map, cells: &[CellMeta], multiplier: f64) {
        let [left, bottom, right, top] = map.geographic_bounds();
        let scale = map.scale();
        let [r, g, b] = colors(map.palette).2;
        let mut paint = Paint::default();
        paint.set_color_rgba8(r, g, b, 190);
        let stroke = Stroke {
            width: 1.,
            ..Default::default()
        };
        // Disjoint coverage polygons can leave an entire side of their combined
        // bounding box outside the coverage index. Use catalogue metadata alone.
        for cell in cells {
            let [w, s, e, n] = cell.bbox;
            if cell.in_scale(scale, Some(multiplier)) || n < bottom || s > top {
                continue;
            }
            let e = if e < w { e + 360. } else { e };
            let meridian = (w + e) * 0.5;
            let ring = [[w, s], [e, s], [e, n], [w, n], [w, s]];
            for shift in worlds(left - 180., right + 180., 180.) {
                if w + shift > right || e + shift < left {
                    continue;
                }
                let projection = Projection {
                    map,
                    meridian,
                    shift,
                };
                let mut builder = PathBuilder::new();
                for part in projection.lines(&ring) {
                    builder.move_to(part[0][0], part[0][1]);
                    for p in &part[1..] {
                        builder.line_to(p[0], p[1]);
                    }
                }
                if let Some(path) = builder.finish() {
                    self.image
                        .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
    }
}
