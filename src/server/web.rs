//! Offline UI. Routes are installed only for the startup-only file configuration.
use super::*;
use crate::chart::{CellMeta, Polygon};
use axum::body::Bytes;
use serde_json::{json, Value};

const HTML: &str = "text/html; charset=utf-8";
const JSON: &str = "application/json";

// Find a wide, covered scanline interval. A bounding box midpoint can lie
// between islands, in an exclusion, or on the wrong side of the date line.
fn spans(p: &Polygon, y: f64, mid: f64) -> Vec<[f64; 2]> {
    let x = |a: f64| mid + (a - mid + 180.).rem_euclid(360.) - 180.;
    let mut cuts = Vec::new();
    for ring in p {
        for edge in ring.windows(2) {
            let [[a, b], [c, d]] = [edge[0], edge[1]];
            if (b > y) != (d > y) {
                cuts.push(x(a) + (x(c) - x(a)) * (y - b) / (d - b));
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.as_chunks::<2>().0.to_vec()
}
pub(super) fn center(m: &CellMeta) -> Option<[f64; 2]> {
    let [w, s, e, n] = m.bbox;
    let mid = w + (e - w).rem_euclid(360.) * 0.5;
    let mut best = None;
    let mut width = 0.;
    let mut try_y = |y: f64| {
        let mut holes: Vec<_> = m.exclusions.iter().flat_map(|p| spans(p, y, mid)).collect();
        holes.sort_by(|a, b| a[0].total_cmp(&b[0]));
        for [left, right] in m.coverage.iter().flat_map(|p| spans(p, y, mid)) {
            let mut start = left;
            for &[a, b] in holes.iter().chain(std::iter::once(&[right, right])) {
                let stop = a.min(right);
                if stop - start > width {
                    width = stop - start;
                    best = Some([((start + stop) * 0.5 + 180.).rem_euclid(360.) - 180., y]);
                }
                start = start.max(b);
                if start >= right {
                    break;
                }
            }
        }
        width > 0.
    };
    let mut found = try_y((s + n) * 0.5);
    if !found {
        for i in 0..16 {
            if try_y(s + (n - s) * (i as f64 + 0.5) / 16.) {
                found = true;
                break;
            }
        }
    }
    if !found {
        // Very thin or disjoint areas can fall between the regular samples.
        let mut ys: Vec<_> = m
            .coverage
            .iter()
            .chain(&m.exclusions)
            .flatten()
            .flatten()
            .map(|p| p[1])
            .collect();
        ys.sort_by(f64::total_cmp);
        for pair in ys.windows(2) {
            if pair[0] != pair[1] && try_y((pair[0] + pair[1]) * 0.5) {
                break;
            }
        }
    }
    best
}

fn info(m: &CellMeta) -> Value {
    json!({"id":m.id,"edition":m.edition,"update":m.update,"scale":m.scale,
        "usage":m.usage,"bounds":m.bbox,"center":center(m)})
}

// The two mounted test cells are already decoded for the viewer. Prefer
// a chart object inside coverage over a land-only or open-water midpoint.
fn sample_info(cell: &crate::chart::Cell) -> Value {
    let mut value = info(&cell.meta);
    let Some([lon, lat]) = center(&cell.meta) else {
        return value;
    };
    let mut closest = f64::INFINITY;
    for f in &cell.features {
        let crate::chart::Geometry::Point([x, y, _]) = f.geometry else {
            continue;
        };
        if !matches!(
            f.class.as_str(),
            "LIGHTS" | "WRECKS" | "BOYLAT" | "BCNLAT" | "BOYCAR"
        ) {
            continue;
        }
        let dist = (x - lon).hypot(y - lat);
        if dist >= closest {
            continue;
        }
        let covers = |p: &Polygon| spans(p, y, lon).iter().any(|[a, b]| *a <= x && x <= *b);
        if cell.meta.coverage.iter().any(covers) && !cell.meta.exclusions.iter().any(covers) {
            closest = dist;
            value["center"] = json!([x, y]);
        }
    }
    value
}

fn asset(body: impl Into<Bytes>, kind: &'static str) -> axum::routing::MethodRouter<Arc<Runtime>> {
    let bytes = body.into();
    get(move || async move { response(StatusCode::OK, kind, bytes) })
}

async fn viewer(RawQuery(query): RawQuery) -> Response {
    let has_layer = form_urlencoded::parse(query.as_deref().unwrap_or_default().as_bytes())
        .any(|(key, value)| key == "layer" && !value.is_empty());
    if !has_layer {
        let mut reply = response(StatusCode::TEMPORARY_REDIRECT, HTML, "");
        reply
            .headers_mut()
            .insert(header::LOCATION, "./".parse().unwrap());
        return reply;
    }
    response(StatusCode::OK, HTML, include_str!("../../viewer/noaa.html"))
}

pub(super) fn routes(
    mut router: Router<Arc<Runtime>>,
    rt: &Runtime,
    opts: &Options,
) -> Result<Router<Arc<Runtime>>, String> {
    let snapshot = rt.current();
    let h = &snapshot.holdings;
    let features = opts.file.as_ref().unwrap().server.features
        && h.registry
            .layers
            .values()
            .any(|l| l.catalog.bounds.is_some());
    if features {
        router = features::routes(router, rt, h).route(
            "/search.js",
            asset(include_str!("../../viewer/search.js"), "text/javascript"),
        );
    }
    let mut list = Vec::new();
    let mut cells = std::collections::BTreeMap::new();
    for layer in h.layers(&h.public_grant(), false) {
        let mut entries: Vec<Value> = if layer.basemap {
            Vec::new()
        } else if layer.name == ogc::TEST {
            let test = h.test.as_ref().ok_or("Missing test data")?;
            test.ids()
                .map(|id| test.decode(id).map(|c| sample_info(&c)))
                .collect::<Result<_, _>>()?
        } else {
            h.plain(layer.name)?.cells().iter().map(info).collect()
        };
        entries.sort_by_key(|c| {
            (
                c["center"].is_null(),
                c["usage"] == 99,
                (layer.name == ogc::TEST).then(|| c["scale"].as_u64()),
                c["usage"] != 1,
                std::cmp::Reverse(c["scale"].as_u64()),
            )
        });
        let kind = if layer.basemap {
            "Basemap"
        } else if layer.name == ogc::TEST {
            "S-63 test"
        } else {
            let source = &opts.file.as_ref().unwrap().sources[layer.name];
            if source.catalog.is_some() {
                "Catalog"
            } else if source.cell.is_some() {
                "Cell"
            } else {
                "Directory"
            }
        };
        let mut summary = json!({"id":layer.name,"title":layer.title,"bounds":layer.bounds,"count":entries.len(),"kind":kind,
            "features":features && !layer.basemap && layer.name != ogc::TEST});
        if let Some(base) = h.basemap.as_ref().filter(|_| layer.name != ogc::TEST) {
            summary["overview"] = json!({"attribution":base.config.attribution, "scale_multiplier":base.config.scale_multiplier,
                                         "divisions":base.has_divisions()});
        }
        list.push(summary.clone());
        cells.insert(
            layer.name.to_owned(),
            Bytes::from(
                json!({"layer":summary,"cells":entries,"wmts":opts.wmts,"warnings":[]}).to_string(),
            ),
        );
    }
    let directory =
        json!({"layers":list,"wmts":opts.wmts,"features":features,"warnings":h.registry.warnings});
    let dictionary = std::fs::read("/opt/rustmapserver/dictionary.json").unwrap_or_else(|_| {
        // Native builds also have the pinned portrayal CSV. Its second field
        // is quoted (and may contain commas), followed by the class acronym.
        let classes: std::collections::BTreeMap<_, _> =
            include_str!("../../portrayal/upstream/s57objectclasses.csv")
                .lines()
                .filter_map(|line| {
                    let (code, rest) = line.split_once(",\"")?;
                    code.parse::<u32>().ok()?;
                    let (name, rest) = rest.split_once("\",")?;
                    Some((rest.split_once(',')?.0, name))
                })
                .collect();
        serde_json::to_vec(&json!({"classes":classes})).unwrap()
    });
    let cache = rt.storage.clone();
    let limit = opts.storage.disk_cache_mib;
    let cells = Arc::new(cells);
    router = router
        .route("/", asset(include_str!("../../viewer/index.html"), HTML))
        .route("/viewer", get(viewer))
        .route(
            "/manual",
            get(|| async { axum::response::Redirect::permanent("./manual/") }),
        )
        .route(
            "/manual/",
            asset(include_str!("../../viewer/manual/index.html"), HTML),
        )
        .route(
            "/manual/index.html",
            asset(include_str!("../../viewer/manual/index.html"), HTML),
        )
        .route(
            "/manual/manual.css",
            asset(include_str!("../../viewer/manual/manual.css"), "text/css"),
        )
        .route(
            "/manual/manual.js",
            asset(
                include_str!("../../viewer/manual/manual.js"),
                "text/javascript",
            ),
        )
        .route(
            "/manual/chart.jpg",
            asset(
                include_bytes!("../../viewer/manual/chart.jpg").as_slice(),
                "image/jpeg",
            ),
        )
        .route(
            "/manual/search.jpg",
            asset(
                include_bytes!("../../viewer/manual/search.jpg").as_slice(),
                "image/jpeg",
            ),
        )
        .route(
            "/manual/settings.jpg",
            asset(
                include_bytes!("../../viewer/manual/settings.jpg").as_slice(),
                "image/jpeg",
            ),
        )
        .route(
            "/manual/waters.jpg",
            asset(
                include_bytes!("../../viewer/manual/waters.jpg").as_slice(),
                "image/jpeg",
            ),
        )
        .route(
            "/objects.css",
            asset(include_str!("../../viewer/objects.css"), "text/css"),
        )
        .route(
            "/objects.js",
            asset(include_str!("../../viewer/objects.js"), "text/javascript"),
        )
        .route(
            "/presentation.js",
            asset(
                include_str!("../../viewer/presentation.js"),
                "text/javascript",
            ),
        )
        .route(
            "/presentation.css",
            asset(include_str!("../../viewer/presentation.css"), "text/css"),
        )
        .route("/metadata", asset(dictionary, JSON))
        .route("/layers", asset(directory.to_string(), JSON))
        .route(
            "/cells/{id}",
            get(
                move |axum::extract::Path(id): axum::extract::Path<String>| async move {
                    match cells.get(&id) {
                        Some(v) => response(StatusCode::OK, JSON, v.clone()),
                        None => response(StatusCode::NOT_FOUND, JSON, "{}"),
                    }
                },
            ),
        )
        .route(
            "/cache",
            get(move || async move {
                match tokio::task::spawn_blocking(move || {
                    cache
                        .store(cache::Part::Index)
                        .map(|store| json!({"mib":store.usage() as f64/1048576.,"limit":limit}))
                        .unwrap_or(json!({}))
                })
                .await
                {
                    Ok(data) => response(StatusCode::OK, JSON, data.to_string()),
                    Err(_) => unavailable(),
                }
            }),
        );
    Ok(router)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(w: f64, e: f64) -> Polygon {
        vec![vec![[w, 0.], [e, 0.], [e, 1.], [w, 1.], [w, 0.]]]
    }
    #[test]
    fn centers_avoid_gaps_and_outlying_exclusions() {
        let mut m = CellMeta {
            has_increment: false,
            classes: vec![],
            id: "TEST1234".into(),
            edition: 1,
            update: 0,
            usage: 5,
            scale: 10000,
            bbox: [6., 0., 7., 1.],
            coverage: vec![rect(6., 7.)],
            exclusions: vec![rect(5., 6.1), rect(6.4, 6.6)],
        };
        let p = center(&m).unwrap();
        assert!((6.1..6.4).contains(&p[0]) || (6.6..7.).contains(&p[0]));
        m.bbox = [179., 0., -179., 1.];
        m.coverage = vec![rect(179., -179.)];
        m.exclusions.clear();
        assert!(center(&m).unwrap()[0].abs() > 179.);
    }
}
