//! Read-only OGC API Features for the startup-only, ordinary S-57 registry.
//! Never dispatch through the protected exchange or the WMS pixel picker.
mod geometry;
mod query;
mod schema;

use super::{extent, response, unavailable, union, Holdings, Runtime};
use crate::chart::{Catalog, CellMeta, Feature, Geometry};
use axum::{
    body::Bytes,
    extract::{Path, RawQuery, State},
    http::{header, HeaderMap, StatusCode},
    response::Response,
    routing::get,
    Extension, Router,
};
use query::Query;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

const JSON: &str = "application/json";
const GEO: &str = "application/geo+json";
const API: &str = "application/vnd.oai.openapi+json;version=3.0";
type Directory = BTreeMap<String, Bytes>;

#[derive(Clone, Copy, Debug)]
enum Failure {
    Invalid(&'static str),
    Missing,
    Unavailable,
}

impl Failure {
    fn reply(self) -> Response {
        let (status, message) = match self {
            Self::Invalid(parameter) => (StatusCode::BAD_REQUEST, format!("Invalid {parameter}")),
            Self::Missing => (
                StatusCode::NOT_FOUND,
                "Unknown collection or feature".to_owned(),
            ),
            Self::Unavailable => return unavailable(),
        };
        response(
            status,
            JSON,
            json!({"code":status.as_str(),"description":message}).to_string(),
        )
    }
}

fn link(rel: &str, href: &str, kind: &str) -> Value {
    json!({"rel":rel,"href":href,"type":kind})
}

fn document(body: Bytes, kind: &'static str, raw: Option<String>, headers: HeaderMap) -> Response {
    if let Err(error) = Query::parse(raw.as_deref(), false) {
        return error.reply();
    }
    if !accepts(&headers, kind) {
        return response(StatusCode::NOT_ACCEPTABLE, JSON, "{}");
    }
    response(StatusCode::OK, kind, body)
}

fn accepts(headers: &HeaderMap, kind: &str) -> bool {
    let Some(accept) = headers.get(header::ACCEPT) else {
        return true;
    };
    accept.to_str().unwrap_or_default().split(',').any(|item| {
        let mut fields = item.split(';');
        let mime = fields.next().unwrap_or_default().trim();
        if fields.any(|f| {
            f.trim()
                .strip_prefix("q=")
                .is_some_and(|q| q.parse::<f32>() == Ok(0.))
        }) {
            return false;
        }
        matches!(mime, "*/*" | "application/*" | "application/json")
            || mime.eq_ignore_ascii_case(kind.split(';').next().unwrap())
    })
}

fn metadata(value: Value, kind: &'static str) -> axum::routing::MethodRouter<Arc<Runtime>> {
    let bytes = Bytes::from(value.to_string());
    get(
        move |RawQuery(raw): RawQuery, headers: HeaderMap| async move {
            document(bytes, kind, raw, headers)
        },
    )
}

pub(super) fn routes(
    router: Router<Arc<Runtime>>,
    rt: &Runtime,
    h: &Holdings,
) -> Router<Arc<Runtime>> {
    let root = format!("{}features", rt.base);
    let mut directory = Directory::new();
    let mut collections = vec![];
    for (layer, named) in &h.registry.layers {
        let mut extents: BTreeMap<&str, [f64; 4]> = BTreeMap::new();
        for m in named.catalog.cells() {
            let bounds = extent(m.bbox);
            for class in &m.classes {
                extents
                    .entry(class.name())
                    .and_modify(|b| *b = union(*b, bounds))
                    .or_insert(bounds);
            }
        }
        for (class, bounds) in extents {
            let id = format!("{layer}.{class}");
            let href = format!("{root}/collections/{id}");
            let collection = json!({
                "id":id, "title":format!("{} — {class}",named.title),
                "itemType":"feature","layer":layer,"class":class,
                "extent":{"spatial":{"bbox":[bounds]}},
                "links":[link("self",&href,JSON),link("items",&format!("{href}/items"),GEO)]
            });
            directory.insert(id, Bytes::from(collection.to_string()));
            collections.push(collection);
        }
    }
    let landing = metadata(
        json!({"title":"RustMapServer S-57 features","links":[
            link("self",&format!("{root}/"),JSON),link("service-desc",&format!("{root}/api"),API),
            link("data",&format!("{root}/collections"),JSON),link("conformance",&format!("{root}/conformance"),JSON)
        ]}),
        JSON,
    );
    let routes=Router::new()
        .route("/features",landing.clone())
        .route("/features/",landing)
        .route("/features/api",metadata(schema::openapi(&root),API))
        .route("/features/conformance",metadata(json!({"conformsTo":[
            "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/core",
            "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/geojson"
        ]}),JSON))
        .route("/features/collections",metadata(json!({
            "collections":collections,"links":[link("self",&format!("{root}/collections"),JSON)]
        }),JSON))
        .route("/features/collections/{collection}",get(collection))
        .route("/features/collections/{collection}/items",get(items))
        .route("/features/collections/{collection}/items/{id}",get(items))
        .layer(Extension(Arc::new(directory)));
    router.merge(routes)
}

async fn collection(
    Extension(directory): Extension<Arc<Directory>>,
    Path(id): Path<String>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
) -> Response {
    match directory.get(&id) {
        Some(doc) => document(doc.clone(), JSON, raw, headers),
        None => Failure::Missing.reply(),
    }
}

async fn items(
    State(rt): State<Arc<Runtime>>,
    Extension(directory): Extension<Arc<Directory>>,
    Path(path): Path<HashMap<String, String>>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
) -> Response {
    let collection = &path["collection"];
    if !directory.contains_key(collection) {
        return Failure::Missing.reply();
    }
    let id = path.get("id").cloned();
    let query = match Query::parse(raw.as_deref(), id.is_none()) {
        Ok(q) => q,
        Err(e) => return e.reply(),
    };
    if !accepts(&headers, GEO) {
        return response(StatusCode::NOT_ACCEPTABLE, JSON, "{}");
    }
    let Ok(worker) = rt.workers.clone().try_acquire_owned() else {
        return unavailable();
    };
    let snapshot = rt.current();
    let href = format!("{}features/collections/{collection}", rt.base);
    let (layer, class) = collection.rsplit_once('.').unwrap();
    let (layer, class) = (layer.to_owned(), class.to_owned());
    // Abandoned requests stop between cells even though GDAL reads are blocking.
    let (sender, receiver) = tokio::sync::oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let _permit = worker;
        let catalog = &snapshot.holdings.registry.layers[&layer].catalog;
        let search = Search {
            catalog,
            layer: &layer,
            class: &class,
            href: &href,
        };
        let result = match id {
            Some(id) => search.item(&id),
            None => search.page(&query, || sender.is_closed()),
        };
        let _ = sender.send(result);
    });
    match receiver.await {
        Ok(Ok(bytes)) => response(StatusCode::OK, GEO, bytes),
        Ok(Err(e)) => e.reply(),
        Err(_) => unavailable(),
    }
}

struct Search<'a> {
    catalog: &'a Catalog,
    layer: &'a str,
    class: &'a str,
    href: &'a str,
}

impl Search<'_> {
    fn cell_index(&self, id: &str) -> Option<usize> {
        self.catalog
            .cells()
            .binary_search_by(|m| m.id.as_str().cmp(id))
            .ok()
    }
    fn cell(&self, i: usize) -> Result<Arc<crate::chart::Cell>, Failure> {
        self.catalog.acquire(i, true).map_err(|reason| {
            eprintln!("Chart features unavailable: {reason}");
            Failure::Unavailable
        })
    }

    fn feature(&self, m: &CellMeta, f: &Feature, id: &str) -> Value {
        let mut p = json!(f.public_fields());
        p["layer"] = json!(self.layer);
        p["cell"] = json!(m.id);
        p["edition"] = json!(m.edition);
        p["update"] = json!(m.update);
        p["scale"] = json!(m.scale);
        p["class"] = json!(f.class);
        if let Geometry::Point([_, _, z]) = f.geometry {
            if f.class == "SOUNDG" {
                p["depth_m"] = json!(z);
            }
        }
        json!({"type":"Feature","id":id,"properties":p,"geometry":geometry::geojson(&f.geometry),
            "links":[link("self",&format!("{}/items/{id}",self.href),GEO),link("collection",self.href,JSON)]})
    }

    // The decoder splits multipart records, including individual soundings.
    // Number parts before filtering to keep identity stable across requests.
    fn records<'a>(
        &'a self,
        cell: &'a crate::chart::Cell,
    ) -> impl Iterator<Item = (usize, &'a Feature, String)> + 'a {
        let m = &cell.meta;
        let mut parts = HashMap::new();
        cell.features
            .iter()
            .enumerate()
            .filter(move |(_, f)| f.class == self.class)
            .map(move |(pos, f)| {
                let record = f
                    .attributes
                    .get("RCID")
                    .map(String::as_str)
                    .unwrap_or("unknown");
                let part = parts.entry(record).or_insert(0usize);
                let id = format!("{}.{}.{}.{record}.{part}", m.id, m.edition, m.update);
                *part += 1;
                (pos, f, id)
            })
    }

    fn item(&self, id: &str) -> Result<Vec<u8>, Failure> {
        let (cell, _) = id.split_once('.').ok_or(Failure::Missing)?;
        let i = self.cell_index(cell).ok_or(Failure::Missing)?;
        let cell = self.cell(i)?;
        for (_, f, key) in self.records(&cell) {
            if key == id {
                return Ok(serde_json::to_vec(&self.feature(&cell.meta, f, id)).unwrap());
            }
        }
        Err(Failure::Missing)
    }

    fn page(&self, q: &Query, cancelled: impl Fn() -> bool) -> Result<Vec<u8>, Failure> {
        let cells = self.catalog.cells();
        let (first, offset) = match &q.cursor {
            Some((id, pos)) => (self.cell_index(id).ok_or(Failure::Invalid("cursor"))?, *pos),
            None => (0, 0),
        };
        let candidates: Box<dyn Iterator<Item = usize>> = match q.bbox {
            Some(bounds) => Box::new(
                self.catalog
                    .intersecting(bounds)
                    .into_iter()
                    .filter(move |i| *i >= first),
            ),
            None => Box::new(first..cells.len()),
        };
        let url = format!("{}/items", self.href);
        let mut links = vec![link("self", &q.href(&url, None), GEO)];
        let mut count = 0;
        // Write each geometry only once. Allow a large first feature through,
        // but stop assembling a page at 8 MiB even for a very high limit.
        let mut out = br#"{"type":"FeatureCollection","features":["#.to_vec();
        'cells: for i in candidates {
            let m = &cells[i];
            if cancelled() {
                return Err(Failure::Unavailable);
            }
            if m.classes
                .binary_search_by(|c| c.name().cmp(self.class))
                .is_err()
            {
                continue;
            }
            let cell = self.cell(i)?;
            for (pos, f, id) in self.records(&cell) {
                if (i == first && pos < offset) || !q.matches(f) {
                    continue;
                }
                if count >= q.limit || (count > 0 && out.len() >= 8 * 1024 * 1024) {
                    let next = q.href(&url, Some(format!("{}.{pos}", m.id)));
                    links.push(link("next", &next, GEO));
                    break 'cells;
                }
                if count > 0 {
                    out.push(b',');
                }
                serde_json::to_writer(&mut out, &self.feature(m, f, &id)).unwrap();
                count += 1;
            }
        }
        out.extend_from_slice(format!("],\"numberReturned\":{count},\"links\":").as_bytes());
        serde_json::to_writer(&mut out, &links).unwrap();
        out.push(b'}');
        Ok(out)
    }
}
