//! Warm the same per-process S-57 caches used by interactive requests.
//! Keep a single metatile in flight and bypass only the HTTP readiness gate.
use super::*;
use crate::config::Area;
use std::f64::consts::PI;
use tokio::task::JoinSet;

#[derive(Default)]
pub(super) struct Report {
    pub areas: usize,
    pub tiles: usize,
    pub seconds: f64,
}

fn sample(registry: &Registry) -> Vec<Area> {
    // Sample in rounds so small layers also get a turn. Source and cell IDs
    // are ordered consistently across replicas. Only visit covered centres.
    const LIMIT: usize = 12;
    let mut sources = registry
        .layers
        .iter()
        .map(|(name, named)| {
            let cells = named.catalog.cells();
            cells
                .chunks(cells.len().div_ceil(LIMIT).max(1))
                .filter_map(move |chunk| {
                    let [longitude, latitude] = chunk
                        .iter()
                        .filter_map(web::center)
                        .find(|p| p[1].abs() <= 85.)?;
                    Some(Area {
                        longitude,
                        latitude,
                        zoom: 14,
                        layer: Some(name.clone()),
                    })
                })
        })
        .collect::<Vec<_>>();
    let mut areas = Vec::new();
    loop {
        let before = areas.len();
        areas.extend(
            sources
                .iter_mut()
                .filter_map(Iterator::next)
                .take(LIMIT - before),
        );
        if areas.len() == before || areas.len() == LIMIT {
            return areas;
        }
    }
}

// Leave room to pan on either side of a 768 x 640 view. Clip at the
// WebMercatorQuad limits before computing inclusive tile indices.
fn window(area: &Area, zoom: u32) -> [u32; 4] {
    let size = 256 << zoom;
    let x = (area.longitude + 180.) / 360.;
    let y = (1. - area.latitude.to_radians().tan().asinh() / PI) / 2.;
    let extent = |center: f64, half: u32| {
        let pixel = (center * f64::from(size)).round() as u32;
        [pixel.saturating_sub(half), (pixel + half).min(size)]
    };
    let [left, right] = extent(x, 576);
    let [top, bottom] = extent(y, 384);
    [left, top, right, bottom]
}

async fn render(rt: Arc<Runtime>, mut query: String, tile: bool) -> Result<(), String> {
    if rt.current().holdings.basemap.is_some() {
        query.push_str("&ENC_OVERVIEW=true");
    }
    let status = serve(rt, Some(query), HeaderMap::new(), tile)
        .await
        .status();
    if !status.is_success() {
        let mode = if tile { "WMTS" } else { "WMS" };
        return Err(format!("{mode} returned {status}"));
    }
    Ok(())
}

async fn view(
    rt: &Arc<Runtime>,
    area: &Area,
    layer: &str,
    z: u32,
    tiles: bool,
) -> Result<usize, String> {
    let [left, top, right, bottom] = window(area, z);
    let coord = |p| f64::from(p) * (2. * ogc::WEB_EDGE / f64::from(256 << z)) - ogc::WEB_EDGE;
    let bbox = format!(
        "{},{},{},{}",
        coord(left),
        -coord(bottom),
        coord(right),
        -coord(top)
    );
    let (w, h) = (right - left, bottom - top);
    let query = format!("SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS={layer}&STYLES=day&SRS=EPSG:3857&BBOX={bbox}&WIDTH={w}&HEIGHT={h}&TRANSPARENT=TRUE&FORMAT=image/png");
    render(rt.clone(), query, false).await?;
    if !tiles {
        return Ok(0);
    }

    let mut count = 0;
    for y in top / 512..bottom.div_ceil(512) {
        for x in left / 512..right.div_ceil(512) {
            if rt.draining.load(Ordering::Acquire) {
                return Ok(count);
            }
            let mut jobs = JoinSet::new();
            for row in (2 * y).max(top / 256)..(2 * y + 2).min(bottom.div_ceil(256)) {
                for col in (2 * x).max(left / 256)..(2 * x + 2).min(right.div_ceil(256)) {
                    let query = format!("SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetTile&LAYER={layer}&STYLE=day&TILEMATRIXSET=WebMercatorQuad&TILEMATRIX={z}&TILEROW={row}&TILECOL={col}&FORMAT=image/png");
                    jobs.spawn(render(rt.clone(), query, true));
                }
            }
            while let Some(job) = jobs.join_next().await {
                job.map_err(|_| "Tile warm-up interrupted")??;
                count += 1;
            }
        }
    }
    Ok(count)
}

pub(super) async fn run(rt: &Arc<Runtime>, config: &Config) -> Result<Report, String> {
    let started = Instant::now();
    let snapshot = rt.current();
    let areas = if config.warmup.areas.is_empty() {
        sample(&snapshot.holdings.registry)
    } else {
        config.warmup.areas.clone()
    };
    if areas.is_empty() {
        return Err(
            "No S-57 warm-up areas available. Specify warmup.areas or disable warming.".into(),
        );
    }
    let tiles = config.server.wmts && rt.storage.store(cache::Part::Tiles).is_some();
    tracing::info!(areas = areas.len(), tiles, "Cache warm-up started");
    let mut report = Report::default();
    for (i, area) in areas.iter().enumerate() {
        let layer = area
            .layer
            .as_deref()
            .ok_or_else(|| format!("Missing warmup.areas[{i}].layer"))?;
        let (x, y) = (area.longitude, area.latitude);
        if snapshot
            .holdings
            .plain(layer)?
            .intersecting([x, y, x, y])
            .is_empty()
        {
            return Err(format!("No chart at warmup.areas[{i}]"));
        }
        for zoom in [area.zoom, area.zoom + 1] {
            if rt.draining.load(Ordering::Acquire) {
                return Ok(report);
            }
            report.tiles += view(rt, area, layer, zoom, tiles)
                .await
                .map_err(|e| format!("Cache warm-up failed at area {i}, zoom {zoom}: {e}"))?;
        }
        report.areas += 1;
    }
    report.seconds = started.elapsed().as_secs_f64();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_stay_inside_the_matrix() {
        for (longitude, latitude) in [(-180., 85.), (180., -85.), (0., 0.)] {
            let area = Area {
                longitude,
                latitude,
                zoom: 2,
                layer: None,
            };
            for z in [2, 14, 22] {
                let [left, top, right, bottom] = window(&area, z);
                assert!(left < right && right <= 256 << z);
                assert!(top < bottom && bottom <= 256 << z);
                assert!(right - left <= 1152 && bottom - top <= 768);
            }
        }
    }
}
