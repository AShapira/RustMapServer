//! Read only the selected land and boundary levels. Each concurrent draw owns its OGR cursor.
use super::{
    geometry::{clip_segment, Projection},
    places::Places,
    Canvas, Crs, Map, Palette,
};
use crate::{
    cache::Key,
    chart::{self, CellMeta, Geometry},
    config::Overview,
};
use gdal::{
    vector::{Feature, Layer, LayerAccess, LayerCaps, OGRwkbGeometryType as Wkb},
    Dataset, DatasetOptions, GdalOpenFlags,
};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs::File, sync::Mutex};
use tiny_skia::{
    ColorU8, FillRule, Mask, Paint, PathBuilder, PremultipliedColorU8, Stroke, StrokeDash,
    Transform,
};

pub struct Basemap {
    pub config: Overview,
    pub fingerprint: Key,
    crs: Crs,
    places: Option<Places>,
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

#[derive(Copy, Clone)]
pub struct Divisions {
    pub land: bool,
    pub maritime: bool,
    pub countries: bool,
    pub cities: bool,
}

impl Default for Divisions {
    fn default() -> Self {
        Self {
            land: true,
            maritime: true,
            countries: true,
            cities: true,
        }
    }
}

impl Divisions {
    pub fn key(self) -> [u8; 4] {
        [self.land, self.maritime, self.countries, self.cities].map(u8::from)
    }
}

#[derive(serde::Deserialize)]
struct Metadata {
    format_version: u32,
    crs: String,
    layers: HashMap<String, LayerStats>,
    divisions: HashMap<String, LayerStats>,
}

#[derive(serde::Deserialize)]
struct LayerStats {
    rows: u64,
}

fn metadata(ds: &Dataset) -> Option<Metadata> {
    let mut layer = ds.layer_by_name("basemap_metadata").ok()?;
    let row = layer.features().next()?;
    let data = row
        .field_as_string(row.field_index("metadata").ok()?)
        .ok()??;
    serde_json::from_str(&data).ok()
}

fn border_name(land: &str) -> String {
    land.replacen("land_", "borders_", 1)
}

impl Basemap {
    pub fn bounds(&self, tile: bool) -> [f64; 4] {
        let latitude = if tile || self.crs == Crs::Mercator {
            85.05112878
        } else {
            90.
        };
        [-180., -latitude, 180., latitude]
    }

    pub fn has_divisions(&self) -> bool {
        self.places.is_some()
    }

    pub fn load(cfg: &Overview) -> Result<Self, String> {
        let ds = open(cfg)?;
        let meta = metadata(&ds)
            .filter(|m| m.format_version == 1)
            .ok_or("Unsupported basemap format. Rebuild with tools/build_basemap.py")?;
        let crs = match meta.crs.as_str() {
            "EPSG:3857" => Crs::Mercator,
            "EPSG:4326" => Crs::Geographic,
            _ => return Err("Basemap requires EPSG:3857 or EPSG:4326".into()),
        };
        let check = |name: &str, kind, fields: &[&str]| -> Result<Layer<'_>, String> {
            let layer = ds
                .layer_by_name(name)
                .map_err(|_| format!("Missing overview layer {name}"))?;
            if layer.defn().geometry_type() != kind
                || !layer.has_capability(LayerCaps::OLCFastSpatialFilter)
            {
                return Err(format!(
                    "Overview layer {name} requires the correct geometry type and spatial index"
                ));
            }
            if layer
                .spatial_ref()
                .and_then(|s| s.authority().ok())
                .as_ref()
                != Some(&meta.crs)
            {
                return Err(format!(
                    "Overview layer {name} must match the package CRS (EPSG:3857 or EPSG:4326)"
                ));
            }
            let stats = if kind == Wkb::wkbMultiPolygon {
                &meta.layers
            } else {
                &meta.divisions
            };
            if stats
                .get(name)
                .is_none_or(|s| s.rows == 0 || s.rows != layer.feature_count())
            {
                return Err(format!("Missing or inconsistent metadata for {name}"));
            }
            for field in fields {
                layer
                    .defn()
                    .field_index(field)
                    .map_err(|_| format!("Missing {name}.{field}"))?;
            }
            Ok(layer)
        };
        for level in &cfg.levels {
            check(&level.layer, Wkb::wkbMultiPolygon, &[])?;
            if !meta.divisions.is_empty() {
                check(
                    &border_name(&level.layer),
                    Wkb::wkbMultiLineString,
                    &["maritime", "disputed"],
                )?;
            }
        }
        let places = if meta.divisions.is_empty() {
            None
        } else {
            let cities = check("cities", Wkb::wkbPoint, &[])?;
            let countries = check("countries", Wkb::wkbPoint, &[])?;
            Some(Places::load(cities, countries, crs)?)
        };
        let mut digest = Sha256::new();
        digest.update(serde_json::to_vec(cfg).map_err(|e| e.to_string())?);
        let mut file = File::open(&cfg.coastline).map_err(|e| e.to_string())?;
        std::io::copy(&mut file, &mut digest).map_err(|e| e.to_string())?;
        Ok(Self {
            config: cfg.clone(),
            fingerprint: digest.finalize().into(),
            crs,
            places,
            readers: Mutex::new(vec![ds]),
        })
    }

    fn visit(
        &self,
        map: &Map,
        name: &str,
        mut draw: impl FnMut(&Feature<'_>, f64) -> Result<(), String>,
    ) -> Result<(), String> {
        let reader = self.readers.lock().unwrap().pop();
        let reader = match reader {
            Some(r) => r,
            None => open(&self.config)?,
        };
        let mut layer = reader.layer_by_name(name).map_err(|e| e.to_string())?;
        // Query the R-tree in its native units, including wrapped metatiles.
        let source = self.crs;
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
                draw(&feature, shift)?;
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

impl Map {
    /// Equivalent WebMercatorQuad zoom, also for arbitrary WMS extents.
    pub(super) fn overview_zoom(&self) -> i32 {
        let span = match self.crs {
            Crs::Geographic => 360.,
            Crs::Mercator => 2. * crate::ogc::WEB_EDGE,
        };
        let world = span / (self.bbox[2] - self.bbox[0]) * f64::from(self.width);
        ((world / 256.).log2() + 1e-7).floor() as i32
    }
}

impl Canvas {
    pub fn basemap(&mut self, map: &Map, base: &Basemap, options: Divisions) -> Result<(), String> {
        // Use one generalization level across all rows at a Mercator zoom.
        let scale = match map.crs {
            Crs::Mercator => (map.bbox[2] - map.bbox[0]) / map.width as f64 / 0.00028,
            Crs::Geographic => map.scale(),
        };
        let name = base.config.layer(scale);
        let mut mask =
            Mask::new(map.width * 2, map.height * 2).ok_or("Cannot allocate overview mask")?;
        base.visit(map, name, |feature, shift| {
            let geom = feature.geometry().ok_or("Missing overview geometry")?;
            chart::flatten(geom, &mut |g| {
                if let Geometry::Polygon(poly) = g {
                    if let Some(path) = map.land_path(&poly, base.crs, shift) {
                        // Supersample the union once to keep shared tile edges opaque.
                        mask.fill_path(
                            &path,
                            FillRule::EvenOdd,
                            false,
                            Transform::from_scale(2., 2.),
                        );
                    }
                }
            })
        })?;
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
        drop(mask);
        if let Some(places) = &base.places {
            if options.land || options.maritime {
                let mut borders = Vec::new();
                let show_limits = map.overview_zoom() >= 5;
                base.visit(map, &border_name(name), |feature, shift| {
                    let flag = |field: &str| {
                        feature
                            .field_index(field)
                            .and_then(|i| feature.field_as_integer(i))
                            .map_err(|e| e.to_string())?
                            .map(|v| v != 0)
                            .ok_or_else(|| format!("Missing border {field}"))
                    };
                    let maritime = flag("maritime")?;
                    if (maritime && !options.maritime) || (!maritime && !options.land) {
                        return Ok(());
                    }
                    // Packages with only shared borders have no outer_limit column.
                    if maritime
                        && !show_limits
                        && feature.field_index("outer_limit").is_ok()
                        && flag("outer_limit")?
                    {
                        return Ok(());
                    }
                    let id = feature.fid().ok_or("Missing border feature ID")?;
                    let disputed = flag("disputed")?;
                    let geom = feature.geometry().ok_or("Missing border geometry")?;
                    chart::flatten(geom, &mut |g| {
                        if let Geometry::Line(line) = g {
                            borders.push((id, shift, line, maritime, disputed));
                        }
                    })
                })?;
                // The R-tree visitation order changes with the query window
                // and index contents. Keep alpha blending stable at junctions.
                borders.sort_by_key(|b| b.0);
                for (_, shift, line, maritime, disputed) in borders {
                    let pixels = line
                        .into_iter()
                        .map(|[x, y]| map.to_pixel(base.crs.convert([x + shift, y], map.crs)));
                    self.border(map, pixels, maritime, disputed);
                }
            }
            places.draw(&mut self.image, map, options);
        }
        Ok(())
    }

    fn border(
        &mut self,
        map: &Map,
        mut points: impl Iterator<Item = [f64; 2]>,
        maritime: bool,
        disputed: bool,
    ) {
        let Some(mut a) = points.next() else { return };
        let (land, water) = match map.palette {
            Palette::Day => ([121, 105, 98], [62, 113, 149]),
            Palette::Dusk => ([186, 159, 139], [108, 153, 185]),
            Palette::Night => ([144, 115, 116], [85, 127, 155]),
        };
        let [r, g, b] = if maritime { water } else { land };
        let mut paint = Paint::default();
        paint.set_color_rgba8(r, g, b, 205);
        let pattern = if disputed {
            Some([1.4, 3.])
        } else if maritime {
            Some([5., 3.5])
        } else {
            None
        };
        let mut stroke = Stroke {
            width: if maritime { 1. } else { 1.15 },
            ..Default::default()
        };
        let bounds = map.clip_rect();
        let mut distance = 0.;
        let mut builder = PathBuilder::new();
        let mut last = None;
        // Clip before dashing long lines at high zoom. Carry the original dash
        // phase through the clipped portions so adjacent metatiles agree.
        for b in points {
            if let Some([start, end]) = clip_segment(a, b, bounds) {
                if last != Some(start) {
                    if let Some(path) = std::mem::take(&mut builder).finish() {
                        self.image
                            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                    }
                    if let Some([on, off]) = pattern {
                        let offset = distance
                            + (f64::from(start[0]) - a[0]).hypot(f64::from(start[1]) - a[1]);
                        stroke.dash =
                            StrokeDash::new(vec![on, off], (offset % f64::from(on + off)) as f32);
                    }
                    builder.move_to(start[0], start[1]);
                }
                builder.line_to(end[0], end[1]);
                last = Some(end);
            }
            distance += (a[0] - b[0]).hypot(a[1] - b[1]);
            a = b;
        }
        if let Some(path) = builder.finish() {
            self.image
                .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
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
