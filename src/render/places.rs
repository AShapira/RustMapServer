//! Lay out the small, ranked gazetteer in world pixels. Every WMTS tile at
//! one zoom uses exactly the same collision decisions, even across metatiles.
use super::{labels, Crs, Divisions, Map, Palette};
use crate::ogc::{LAST_ZOOM, WEB_EDGE};
use gdal::vector::{Layer, LayerAccess};
use rstar::{primitives::Rectangle, RTree, AABB};
use std::{cmp::Reverse, sync::OnceLock};
use tiny_skia::{Color, FillRule, Mask, MaskType, Paint, PathBuilder, Pixmap, Transform};

struct Place {
    text: String,
    point: [f64; 2],
    width: f64,
    size: f32,
    country: bool,
    capital: bool,
    zoom: i32,
    mask: OnceLock<Mask>,
}

struct Placed {
    index: usize,
    anchor: [f64; 2],
    text: [f64; 2],
}

pub(super) struct Places {
    list: Vec<Place>,
    // Countries only, cities only, or both. No allocation until a zoom is used.
    tiles: [[OnceLock<Vec<Placed>>; 3]; LAST_ZOOM as usize + 1],
}

impl Places {
    pub(super) fn load(cities: Layer<'_>, countries: Layer<'_>, crs: Crs) -> Result<Self, String> {
        let mut list = Vec::new();
        for (mut layer, country) in [(cities, false), (countries, true)] {
            let field = |name: &str| layer.defn().field_index(name).map_err(|e| e.to_string());
            let name = field("name")?;
            let cap = field("capital")?;
            let pop = field("population")?;
            let rank = field("prominence")?;
            let min_zoom = field("min_zoom")?;
            let id = field("source_id")?;
            let before = list.len();
            let count = layer.feature_count();
            for row in layer.features() {
                let string = |key| {
                    row.field_as_string(key)
                        .ok()
                        .flatten()
                        .filter(|s| {
                            !s.trim().is_empty()
                                && s.len() <= 512
                                && !s.chars().any(char::is_control)
                        })
                        .ok_or("Invalid basemap place string")
                };
                let integer = |key| {
                    row.field_as_integer(key)
                        .ok()
                        .flatten()
                        .ok_or("Invalid basemap place rank")
                };
                let text = string(name)?;
                let point = row
                    .geometry()
                    .filter(|g| !g.is_empty())
                    .ok_or("Missing basemap place")?
                    .get_point(0);
                let point = crs.convert([point.0, point.1], Crs::Geographic);
                if !(point[0].abs() <= 180.000001 && point[1].abs() <= 90.) {
                    return Err("Invalid basemap place location".into());
                }
                let capital = !country && integer(cap)? != 0;
                let population = integer(pop)?;
                let zoom = integer(min_zoom)?;
                let size = if country {
                    14.
                } else if capital {
                    13.5
                } else {
                    13.
                };
                let width = labels::width(&text, size, capital) as f64;
                let place = Place {
                    text,
                    mask: OnceLock::new(),
                    point,
                    width,
                    size,
                    country,
                    capital,
                    zoom,
                };
                let priority = (
                    zoom,
                    country,
                    Reverse(integer(rank)?),
                    Reverse(population),
                    string(id)?,
                );
                list.push((priority, place));
            }
            if (list.len() - before) as u64 != count {
                return Err("Incomplete basemap place layer".into());
            }
        }
        list.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Ok(Self {
            list: list.into_iter().map(|(_, p)| p).collect(),
            tiles: Default::default(),
        })
    }

    fn layout(
        &self,
        crs: Crs,
        world: [f64; 2],
        zoom: i32,
        options: Divisions,
        latitudes: std::ops::RangeInclusive<f64>,
    ) -> Vec<Placed> {
        let mut used = RTree::<Rectangle<[f64; 2]>>::new();
        let mut result = Vec::new();
        for (index, p) in self.list.iter().enumerate() {
            let enabled = if p.country {
                options.countries && zoom <= 6
            } else {
                options.cities
            };
            if !enabled || zoom < p.zoom || !latitudes.contains(&p.point[1]) {
                continue;
            }
            let [lon, lat] = p.point;
            let x = ((lon + 180.) / 360. * world[0]).round();
            let y = (match crs {
                Crs::Geographic => (90. - lat) / 180.,
                Crs::Mercator => 0.5 - Crs::Geographic.convert(p.point, crs)[1] / (2. * WEB_EDGE),
            } * world[1])
                .round();
            let (w, h) = (p.width.ceil(), f64::from(p.size).ceil());
            let anchors = if p.country {
                [[x - w / 2., y - h / 2.]; 4]
            } else {
                [
                    [x + 6., y - h / 2.],
                    [x - 6. - w, y - h / 2.],
                    [x - w / 2., y - 5. - h],
                    [x - w / 2., y + 5.],
                ]
            };
            for [left, top] in anchors.iter().take(if p.country { 1 } else { 4 }).copied() {
                let margin = if p.country { 6. } else { 3. };
                let x0 = left.min(x - 3.) - margin;
                let x1 = (left + w).max(x + 3.) + margin;
                let y0 = top.min(y - 3.) - margin;
                let y1 = (top + h).max(y + 3.) + margin;
                if x0 < 0. || x1 > world[0] || y0 < 0. || y1 > world[1] {
                    continue;
                }
                let rect = AABB::from_corners([x0, y0], [x1, y1]);
                if used.locate_in_envelope_intersecting(&rect).next().is_none() {
                    used.insert(Rectangle::from_aabb(rect));
                    result.push(Placed {
                        index,
                        anchor: [x, y],
                        text: [left.round(), top.round()],
                    });
                    break;
                }
            }
        }
        result
    }

    pub(super) fn draw(&self, image: &mut Pixmap, map: &Map, options: Divisions) {
        if !options.countries && !options.cities {
            return;
        }
        let [w, s, e, n] = map.bbox;
        let (edge, top) = match map.crs {
            Crs::Mercator => (WEB_EDGE, WEB_EDGE),
            Crs::Geographic => (180., 90.),
        };
        let world = [
            2. * edge / (e - w) * f64::from(map.width),
            2. * top / (n - s) * f64::from(map.height),
        ];
        let zoom = ((world[0] / 256.).log2() + 1e-7).floor() as i32;
        if zoom < 1 || (zoom > 6 && !options.cities) {
            return;
        }
        let scale = 256. * 2f64.powi(zoom);
        let local;
        let layout = if map.crs == Crs::Mercator
            && zoom <= LAST_ZOOM as i32
            && world.iter().all(|v| (v - scale).abs() < 0.01)
        {
            let slot = usize::from(options.countries) + 2 * usize::from(options.cities) - 1;
            self.tiles[zoom as usize][slot]
                .get_or_init(|| self.layout(map.crs, [scale; 2], zoom, options, -90.0..=90.0))
        } else {
            // Arbitrary WMS scales cannot share a zoom layout. Limit placement
            // to a padded latitude band, including both sides of the date line.
            let pad = 128. * (n - s) / f64::from(map.height);
            let [_, south, _, north] = map
                .crs
                .convert_bounds([w, s - pad, e, n + pad], Crs::Geographic);
            local = self.layout(map.crs, world, zoom, options, south..=north);
            &local
        };
        let (city, country, halo) = match map.palette {
            Palette::Day => ([34, 56, 65], [92, 77, 63], [255, 252, 239]),
            Palette::Dusk => ([253, 241, 219], [236, 215, 182], [46, 49, 55]),
            Palette::Night => ([176, 192, 201], [176, 153, 146], [23, 26, 36]),
        };
        let color = |[r, g, b]: [u8; 3]| Color::from_rgba8(r, g, b, 255);
        let [left, origin_y] = map.to_pixel([-edge, top]);
        let first = ((w + edge) / (2. * edge)).floor() as i32;
        let last = ((e + edge) / (2. * edge)).floor() as i32;
        for copy in first..=last {
            let origin_x = left + f64::from(copy) * world[0];
            for label in layout {
                let p = &self.list[label.index];
                let x = (label.text[0] + origin_x).round() as f32;
                let y = (label.text[1] + origin_y).round() as f32;
                if x + (p.width as f32) < -12.
                    || x > map.width as f32 + 12.
                    || y + p.size < -12.
                    || y > map.height as f32 + 12.
                {
                    continue;
                }
                if !p.country {
                    let px = (label.anchor[0] + origin_x).round() as f32;
                    let py = (label.anchor[1] + origin_y).round() as f32;
                    let mut paint = Paint::default();
                    for (radius, ink) in [(3.6, halo), (2.6, city), (1.25, halo)] {
                        if radius < 2. && !p.capital {
                            break;
                        }
                        paint.set_color(color(ink));
                        if let Some(path) = PathBuilder::from_circle(px, py, radius) {
                            image.fill_path(
                                &path,
                                &paint,
                                FillRule::Winding,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                }
                // Rasterize at a fixed local origin. Floating point glyph
                // advances otherwise differ across adjacent tile origins.
                let mask = p.mask.get_or_init(|| {
                    let mut text =
                        Pixmap::new(p.width.ceil() as u32 + 8, p.size.ceil() as u32 + 8).unwrap();
                    labels::draw(&mut text, &p.text, 4., 4., p.size, p.capital, Color::WHITE);
                    Mask::from_pixmap(text.as_ref(), MaskType::Alpha)
                });
                let x = x as i32 - 4;
                let y = y as i32 - 4;
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    labels::stamp(image, mask, x + dx, y + dy, halo);
                }
                labels::stamp(image, mask, x, y, if p.country { country } else { city });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn city(text: &str) -> Place {
        Place {
            text: text.into(),
            mask: OnceLock::new(),
            point: [-2., 0.],
            width: labels::width(text, 13., false) as f64,
            size: 13.,
            country: false,
            capital: false,
            zoom: 2,
        }
    }

    #[test]
    fn ranked_city_across_metatile_edge_has_a_single_layout() {
        let places = Places {
            list: vec![city("High priority"), city("Hidden")],
            tiles: Default::default(),
        };
        let options = Divisions::default();
        let labels = places.layout(Crs::Mercator, [2048.; 2], 3, options, -90.0..=90.0);
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].index, 0);
        assert!(places
            .layout(Crs::Mercator, [512.; 2], 1, options, -90.0..=90.0)
            .is_empty());
        let draw = |x: f64, width: u32| {
            let unit = WEB_EDGE / 1024.;
            let view = Map {
                bbox: [
                    x * unit,
                    -128. * unit,
                    (x + f64::from(width)) * unit,
                    128. * unit,
                ],
                width,
                height: 256,
                crs: Crs::Mercator,
                palette: Palette::Day,
                settings: Default::default(),
                background: None,
            };
            let mut pixmap = Pixmap::new(width, 256).unwrap();
            places.draw(&mut pixmap, &view, options);
            pixmap
        };
        let both = draw(-256., 512);
        for (i, part) in [draw(-256., 256), draw(0., 256)].iter().enumerate() {
            assert!(part.data().iter().any(|&b| b != 0));
            for (row, expected) in part
                .pixels()
                .as_chunks::<256>()
                .0
                .iter()
                .zip(both.pixels().as_chunks::<512>().0)
            {
                assert!(row == &expected[i * 256..(i + 1) * 256]);
            }
        }
    }
}
