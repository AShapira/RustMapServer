use crate::access::{Grant, Policy, Seats};
use crate::cache;
use crate::chart::{
    extent,
    registry::{Named, Registry},
    union, Catalog,
};
use crate::config::Config;
mod admission;
mod features;
mod operations;
mod warmup;
mod web;
use crate::ogc::{self, Error, Layer, Operation, Query, Version};
use crate::protected::IhoTestExchange;
use crate::render::{self, Map};
use axum::{
    body::Body,
    extract::{RawQuery, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use clap::Parser;
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock, RwLock,
    },
    time::Instant,
};
use tiny_skia::Pixmap;
use tokio::sync::Semaphore;
use url::Url;

#[derive(Parser)]
#[command(
    version,
    about = "Serve electronic navigational charts from read-only originals and process memory"
)]
struct Options {
    /// Read the complete deployment configuration at startup.
    #[arg(long, exclusive = true)]
    config: Option<PathBuf>,
    #[arg(skip)]
    file: Option<Config>,
    #[command(flatten)]
    storage: cache::Config,
    /// Original unencrypted S-57 exchange directory or ZIP containing base cells and updates.
    #[arg(long)]
    charts: Option<PathBuf>,
    /// Original IHO S-63 Appendix 1 v1.5 test ZIP or supported test exchange directory.
    #[arg(long, requires = "access")]
    s63_test: Option<PathBuf>,
    /// JSON access policy containing individual bearer-token hashes and grants.
    #[arg(long)]
    access: Option<PathBuf>,
    #[arg(long, default_value = "127.0.0.1:8080")]
    listen: SocketAddr,
    /// Externally reachable base URL including any reverse-proxy path prefix.
    #[arg(long)]
    public_url: Option<Url>,
    /// Budget for decoded S-57 cells in MiB. Raster buffers and catalogue memory are additional.
    #[arg(long, default_value_t=256, value_parser=clap::value_parser!(u32).range(1..=16384))]
    cache_mib: u32,
    /// Maximum parallel rendering requests. Additional requests receive 503.
    #[arg(long, default_value_t=2, value_parser=clap::value_parser!(u32).range(1..=64))]
    workers: u32,
    /// Render overlapping public tile requests independently (comparison control).
    #[arg(long)]
    no_tile_sharing: bool,
    /// Also serve WMTS 1.0.0 at /wmts.
    #[arg(long)]
    wmts: bool,
}

impl Options {
    fn inputs(&self) -> Vec<&std::path::Path> {
        if let Some(config) = &self.file {
            return self
                .config
                .as_deref()
                .into_iter()
                .chain(
                    (!config.sources.is_empty() || config.overview.is_some())
                        .then_some(config.charts_root.as_path()),
                )
                .collect();
        }
        [&self.charts, &self.s63_test, &self.access]
            .into_iter()
            .filter_map(|p| p.as_deref())
            .collect()
    }
}
struct Holdings {
    basemap: Option<render::Basemap>,
    registry: Registry,
    sample: bool,
    test: Option<IhoTestExchange>,
}
fn envelope(bounds: impl Iterator<Item = [f64; 4]>) -> Option<[f64; 4]> {
    bounds.map(extent).reduce(union)
}
impl Holdings {
    fn load(options: &Options, storage: Arc<cache::Cache>) -> Result<Self, String> {
        storage.check_paths(&options.inputs())?;
        let bytes = usize::try_from(u64::from(options.cache_mib) * 1024 * 1024)
            .map_err(|_| "cache size exceeds address space")?;
        if let Some(cfg) = &options.file {
            let basemap = cfg
                .overview
                .as_ref()
                .map(render::Basemap::load)
                .transpose()?;
            let mut registry = Registry::load(cfg, bytes, storage)?;
            let test = if cfg.s63_sample.enabled {
                match IhoTestExchange::mounted_sample() {
                    Ok(test) => Some(test),
                    Err(e) => {
                        tracing::warn!("S-63 sample unavailable: {e}");
                        registry
                            .warnings
                            .push("S-63 sample unavailable. Check the server log.".into());
                        None
                    }
                }
            } else {
                None
            };
            if registry.layers.is_empty() && test.is_none() && basemap.is_none() {
                return Err("No chart sources available".into());
            }
            return Ok(Self {
                basemap,
                registry,
                sample: test.is_some(),
                test,
            });
        }
        let mut registry = Registry::default();
        if let Some(path) = &options.charts {
            registry.layers.insert(
                ogc::OPEN.into(),
                Named {
                    title: "Electronic navigational charts".into(),
                    catalog: Catalog::load(path, bytes, storage)?,
                },
            );
        }
        let test = options
            .s63_test
            .as_deref()
            .map(IhoTestExchange::open)
            .transpose()?;
        Ok(Self {
            basemap: None,
            registry,
            sample: false,
            test,
        })
    }
    fn plain(&self, name: &str) -> Result<&Catalog, String> {
        self.registry
            .layers
            .get(name)
            .map(|l| &l.catalog)
            .ok_or_else(|| "Unavailable chart collection".into())
    }
    fn public_grant(&self) -> Grant {
        let mut g = Grant::default();
        if let Some(test) = self.test.as_ref().filter(|_| self.sample) {
            g.cells = test.ids().map(str::to_owned).collect();
            g.tiles = true;
            g.feature_info = true;
        }
        g
    }
    fn validate_policy(&self, policy: Option<&Policy>) -> Result<(), String> {
        if let Some(policy) = policy {
            let ids = self
                .test
                .as_ref()
                .map(|t| t.ids().collect::<Vec<_>>())
                .unwrap_or_default();
            policy.validate_cells(&ids)?;
        }
        Ok(())
    }
    fn layers(&self, grant: &Grant, tile: bool) -> Vec<Layer<'_>> {
        let mut layers = Vec::new();
        for (id, layer) in &self.registry.layers {
            if let Some(bounds) = layer.catalog.bounds {
                layers.push(Layer {
                    name: id,
                    title: &layer.title,
                    basemap: false,
                    queryable: true,
                    bounds,
                });
            }
        }
        if let Some(test) = &self.test {
            if !tile || grant.tiles {
                if let Some(bounds) = envelope(grant.cells.iter().filter_map(|id| test.bounds(id)))
                {
                    layers.push(Layer {
                        name: ogc::TEST,
                        basemap: false,
                        queryable: grant.feature_info,
                        title: "IHO S-63 test charts",
                        bounds,
                    });
                }
            }
        }
        if let Some(base) = self
            .basemap
            .as_ref()
            .filter(|b| b.config.standalone.enabled)
        {
            let layer = &base.config.standalone;
            layers.push(Layer {
                name: &layer.id,
                title: &layer.title,
                queryable: false,
                basemap: true,
                bounds: base.bounds(tile),
            });
        }
        layers
    }
}

struct Snapshot {
    holdings: Arc<Holdings>,
    policy: Option<Arc<Policy>>,
    locked: bool,
    protected_ready: bool,
}
struct Runtime {
    presentation: crate::presentation::Presentation,
    tile_slots: Arc<Semaphore>,
    groups: Option<crate::tiles::Groups>,
    storage: Arc<cache::Cache>,
    live: RwLock<Arc<Snapshot>>,
    workers: admission::RenderPool,
    ops: operations::Operations,
    startup_seconds: OnceLock<f64>,
    warmup: OnceLock<warmup::Report>,
    draining: AtomicBool,
    seats: Mutex<Seats>,
    base: String,
}
impl Runtime {
    fn accepting_requests(&self) -> bool {
        self.startup_seconds.get().is_some() && !self.draining.load(Ordering::Acquire)
    }
    fn current(&self) -> Arc<Snapshot> {
        Arc::clone(&self.live.read().unwrap_or_else(|p| p.into_inner()))
    }
    fn install(&self, snapshot: Snapshot) {
        *self.live.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(snapshot);
    }
}
struct Lease {
    runtime: Arc<Runtime>,
    user: [u8; 32],
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.runtime
            .seats
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .release(self.user);
    }
}
fn response(status: StatusCode, kind: &'static str, body: impl Into<Body>) -> Response {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind)
        .header(header::CACHE_CONTROL, "private, no-store")
        .header(header::VARY, "Authorization")
        .header("x-content-type-options", "nosniff")
        .body(body.into())
        .unwrap()
}
// The IHO viewer can display the warnings for a whole tile mosaic together.
// A normal GetTile response must remain self-contained.
const WARNINGS: &str = "x-enc-warnings";

fn unavailable() -> Response {
    let mut r = response(
        StatusCode::SERVICE_UNAVAILABLE,
        "text/plain",
        "Service temporarily unavailable. Retry this request.\n",
    );
    r.headers_mut()
        .insert(header::RETRY_AFTER, "2".parse().unwrap());
    r
}
fn ogc_error(v: Version, error: Error) -> Response {
    let kind = if v == Version::Wms111 {
        "application/vnd.ogc.se_xml"
    } else {
        "text/xml"
    };
    response(StatusCode::BAD_REQUEST, kind, error.xml(v))
}

async fn health(State(rt): State<Arc<Runtime>>) -> impl IntoResponse {
    if !rt.accepting_requests() || rt.current().locked {
        unavailable()
    } else {
        response(StatusCode::OK, "text/plain", "ready\n")
    }
}
async fn wms(
    State(rt): State<Arc<Runtime>>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
) -> Response {
    serve(rt, raw, headers, false).await
}
async fn wmts(
    State(rt): State<Arc<Runtime>>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
) -> Response {
    serve(rt, raw, headers, true).await
}
async fn serve(rt: Arc<Runtime>, raw: Option<String>, headers: HeaderMap, tile: bool) -> Response {
    let snapshot = rt.current();
    if snapshot.locked {
        return unavailable();
    }
    let mut grant = match &snapshot.policy {
        Some(policy) => match policy.authenticate(
            headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok()),
        ) {
            Some(grant) => grant,
            None => {
                let mut r = response(
                    StatusCode::UNAUTHORIZED,
                    "text/plain",
                    "A valid bearer credential is required.\n",
                );
                r.headers_mut().insert(
                    header::WWW_AUTHENTICATE,
                    "Bearer realm=\"ENC\"".parse().unwrap(),
                );
                return r;
            }
        },
        None => snapshot.holdings.public_grant(),
    };
    let query = match Query::parse(raw.as_deref().unwrap_or("")) {
        Ok(q) => q,
        Err(e) => return ogc_error(if tile { Version::Wmts } else { Version::Wms130 }, e),
    };
    let version = query.version(tile);
    if !snapshot.protected_ready {
        grant.cells.clear();
    }
    let layers = snapshot.holdings.layers(&grant, tile);
    let basemap = layers.iter().find(|l| l.basemap).map(|l| l.name);
    match ogc::operation(&query, version, &rt.presentation, basemap) {
        Err(e) => ogc_error(version, e),
        Ok(Operation::Capabilities) => {
            let content_type = if version == Version::Wms111 {
                "application/vnd.ogc.wms_xml"
            } else {
                "text/xml"
            };
            response(
                StatusCode::OK,
                content_type,
                ogc::document(version, &layers, &rt.base, &rt.presentation),
            )
        }
        Ok(Operation::Picture {
            map,
            layers: requested,
            tile: tile_index,
            info,
        }) => {
            if requested
                .iter()
                .any(|(name, _)| !layers.iter().any(|layer| layer.name == name))
            {
                return ogc_error(
                    version,
                    Error::new(
                        if tile {
                            "InvalidParameterValue"
                        } else {
                            "LayerNotDefined"
                        },
                        if tile { "LAYER" } else { "LAYERS" },
                        "Unknown or unavailable layer",
                    ),
                );
            }
            if let Some(q) = &info {
                if q.layers.iter().any(|name| {
                    !layers
                        .iter()
                        .any(|layer| layer.name == name && layer.queryable)
                }) {
                    return ogc_error(
                        version,
                        if tile {
                            Error::new(
                                "OperationNotSupported",
                                "GetFeatureInfo",
                                "Layer is not queryable",
                            )
                        } else {
                            Error::new(
                                "LayerNotQueryable",
                                "QUERY_LAYERS",
                                "Layer is not queryable",
                            )
                        },
                    );
                }
            }
            let content_type = info.as_ref().map_or("image/png", |q| q.format);
            let protected = requested.iter().any(|(name, _)| name == ogc::TEST);
            let style = &requested[0].1;
            let background = style.overview || requested.iter().any(|(_, s)| s.basemap);
            let base = snapshot
                .holdings
                .basemap
                .as_ref()
                .filter(|_| background && !protected);
            if (background && base.is_none())
                || (style.divisions.is_some() && base.is_none_or(|b| !b.has_divisions()))
            {
                return ogc_error(
                    version,
                    Error::new(
                        "InvalidParameterValue",
                        "ENC_OVERVIEW",
                        "Overview unavailable for requested layer",
                    ),
                );
            }
            let viewport = protected
                && tile
                && info.is_none()
                && headers.get(WARNINGS).is_some_and(|v| v == "viewport");
            let holdings = snapshot.holdings.clone();
            let result = if let Some(tile) =
                tile_index.filter(|_| info.is_none() && !protected && requested.len() == 1)
            {
                let Ok(slot) = rt.tile_slots.clone().try_acquire_owned() else {
                    rt.ops.tile_rejected.inc();
                    return unavailable();
                };
                let rt = rt.clone();
                tokio::task::spawn_blocking(move || {
                    let _slot = slot;
                    let (name, style) = &requested[0];
                    let generation = if style.basemap {
                        cache::key(&[
                            b"standalone basemap",
                            &holdings.basemap.as_ref().unwrap().fingerprint,
                            &style.divisions.unwrap_or_default().key(),
                        ])
                    } else if style.overview {
                        cache::key(&[
                            &holdings.plain(name)?.generation,
                            &holdings.basemap.as_ref().unwrap().fingerprint,
                            &style.divisions.unwrap_or_default().key(),
                        ])
                    } else {
                        holdings.plain(name)?.generation
                    };
                    crate::tiles::render(
                        &generation,
                        &tile,
                        &map,
                        rt.groups.as_ref(),
                        rt.storage.store(cache::Part::Tiles).filter(|_| {
                            style.basemap
                                || rt
                                    .presentation
                                    .cacheable(&map.settings, chrono::Utc::now().date_naive())
                        }),
                        |expanded| {
                            // This closure runs on the blocking pool, once per metatile miss.
                            let _worker = tokio::runtime::Handle::current()
                                .block_on(rt.workers.acquire())
                                .ok_or(PictureError::Busy)?;
                            cache::count(&cache::DRAWS);
                            picture(&holdings, &grant, expanded, &requested, None)
                        },
                    )
                    .map(|(bytes, report)| (bytes, None, Some(report)))
                })
                .await
            } else {
                let Some(worker) = rt.workers.acquire().await else {
                    return unavailable();
                };
                let lease = if protected && !holdings.sample {
                    let Some(policy) = &snapshot.policy else {
                        return unavailable();
                    };
                    if !rt.seats.lock().unwrap_or_else(|p| p.into_inner()).acquire(
                        grant.principal,
                        policy.seats,
                        Instant::now(),
                    ) {
                        return response(
                            StatusCode::TOO_MANY_REQUESTS,
                            "text/plain",
                            "All protected chart seats are in use.\n",
                        );
                    }
                    Some(Lease {
                        runtime: rt.clone(),
                        user: grant.principal,
                    })
                } else {
                    None
                };
                tokio::task::spawn_blocking(move || {
                    let (_worker, _seat) = (worker, lease);
                    if let Some(info) = info {
                        return identify(&holdings, &grant, &map, tile_index, &info, &requested)
                            .map(|bytes| (bytes, None, None));
                    }
                    let mut messages = viewport.then(Vec::new);
                    let (image, report) =
                        picture(&holdings, &grant, &map, &requested, messages.as_mut())?;
                    let bytes = image.encode_png().map_err(|_| "could not encode map")?;
                    Ok((bytes, messages, Some(report)))
                })
                .await
            };
            let current = rt.current();
            if !Arc::ptr_eq(&snapshot, &current) {
                if current.locked || protected {
                    return unavailable();
                }
                if let Some(policy) = &current.policy {
                    let token = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|h| h.to_str().ok());
                    if policy.authenticate(token).is_none() {
                        return unavailable();
                    }
                }
            }
            match result {
                Ok(Ok((bytes, messages, report))) => {
                    let mut reply = response(StatusCode::OK, content_type, bytes);
                    if let Some(r) = report {
                        if let Ok(header) = serde_json::to_string(&r).unwrap().parse() {
                            reply.headers_mut().insert("x-enc-presentation", header);
                        }
                    }
                    if protected && tile {
                        reply
                            .headers_mut()
                            .append(header::VARY, WARNINGS.parse().unwrap());
                    }
                    if let Some(messages) = messages {
                        let Some(value) = serde_json::to_string(&messages)
                            .ok()
                            .and_then(|s| s.parse().ok())
                        else {
                            return unavailable();
                        };
                        reply.headers_mut().insert(WARNINGS, value);
                    }
                    reply
                }
                Ok(Err(PictureError::WarningSize)) => ogc_error(
                    version,
                    Error::new(
                        "InvalidParameterValue",
                        "WIDTH",
                        "Image dimensions are too small to show all required chart warnings",
                    ),
                ),
                Ok(Err(PictureError::Data(reason))) => {
                    if protected {
                        tracing::error!("Protected rendering unavailable");
                    } else {
                        tracing::error!("Map unavailable: {reason}");
                    }
                    response(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "text/xml",
                        Error::new("NoApplicableCode", "", "Chart rendering is unavailable")
                            .xml(version),
                    )
                }
                Ok(Err(PictureError::Busy)) | Err(_) => unavailable(),
            }
        }
    }
}

fn intersects(view: [f64; 4], cell: [f64; 4]) -> bool {
    let [w, s, mut e, n] = view;
    if e < w {
        e += 360.0;
    }
    n >= cell[1]
        && s <= cell[3]
        && [-360.0, 0.0, 360.0]
            .iter()
            .any(|d| cell[0] + d <= e && cell[2] + d >= w)
}
#[derive(Clone)]
pub(crate) enum PictureError {
    Busy,
    Data(String),
    WarningSize,
}
impl From<String> for PictureError {
    fn from(error: String) -> Self {
        Self::Data(error)
    }
}
impl From<&str> for PictureError {
    fn from(error: &str) -> Self {
        Self::Data(error.to_owned())
    }
}

// Images and feature queries share the same cell order, access scope,
// protected warnings and policy for disk-backed S-57 reads.
fn visit_layer(
    holdings: &Holdings,
    grant: &Grant,
    name: &str,
    view: crate::chart::View,
    warnings: &mut Vec<String>,
    mut visit: impl FnMut(&crate::chart::Cell) -> Result<(), String>,
) -> Result<(), String> {
    if name != ogc::TEST {
        return holdings.plain(name)?.visit_with_cache(view, visit);
    }
    let test = holdings.test.as_ref().ok_or("unavailable test exchange")?;
    let mut cells = Vec::new();
    for id in &grant.cells {
        if test.bounds(id).is_some_and(|b| intersects(view.bbox, b)) {
            cells.push(test.decode_for_render(id, view.update_review)?);
            for text in test.warnings(id) {
                if !warnings.contains(&text) {
                    warnings.push(text);
                }
            }
        }
    }
    cells.sort_by(|a, b| {
        b.meta
            .scale
            .cmp(&a.meta.scale)
            .then_with(|| a.meta.id.cmp(&b.meta.id))
    });
    for cell in &cells {
        visit(cell)?;
    }
    Ok(())
}

fn identify(
    holdings: &Holdings,
    grant: &Grant,
    map: &Map,
    tile: Option<ogc::Tile>,
    query: &ogc::info::Request,
    requested: &[(String, ogc::Style)],
) -> Result<Vec<u8>, PictureError> {
    let allow_disk = requested.iter().all(|(name, _)| name != ogc::TEST);
    // Public tiles are crops of a larger image. Use that image for scale
    // selection, including at tile boundaries and at high latitudes.
    let (mut view, dx, dy) = match tile.filter(|_| allow_disk) {
        Some(t) => t.metatile(map),
        None => (map.clone(), 0, 0),
    };
    let mut warnings = Vec::new();
    let mut hits = Vec::new();
    let mut boxes = Vec::new();
    let mut location = [0.; 2];
    for name in &query.layers {
        let style = &requested
            .iter()
            .rev()
            .find(|(id, _)| id == name)
            .ok_or("Missing layer style")?
            .1;
        view.settings = style.settings.clone();
        view.palette = style.palette;
        let mut pick = render::identify::Pick::new(
            &view,
            query.i + dx,
            query.j + dy,
            query.buffer,
            query.count,
        )?;
        location = pick.location;
        let [x, y] = location;
        let overview = holdings
            .basemap
            .as_ref()
            .filter(|_| style.overview)
            .map(|b| b.config.scale_multiplier);
        // Query the catalogue at the pixel instead of loading every cell
        // in a potentially large WMS viewport.
        visit_layer(
            holdings,
            grant,
            name,
            crate::chart::View {
                bbox: [x, y, x, y],
                scale: view.scale(),
                overview,
                allow_disk,
                update_review: false,
            },
            &mut warnings,
            |cell| {
                pick.visit(name, cell);
                Ok(())
            },
        )?;
        // Only the single-layer viewer can navigate directly by cell identifier.
        if let Some(multiplier) =
            overview.filter(|_| requested.len() == 1 && query.format == "application/json")
        {
            boxes = pick.cell_boxes(holdings.plain(name)?.cells(), multiplier);
        }
        hits.extend(pick.hits);
    }
    Ok(ogc::info::encode(
        query.format,
        location,
        &hits,
        &warnings,
        &boxes,
    ))
}

fn picture(
    holdings: &Holdings,
    grant: &Grant,
    map: &Map,
    layers: &[(String, ogc::Style)],
    viewport_warnings: Option<&mut Vec<String>>,
) -> Result<(Pixmap, render::Report), PictureError> {
    let allow_disk = layers.iter().all(|(name, _)| name != ogc::TEST);
    let bbox = map.geographic_bounds();
    // Send each warning either to the viewport or to the raster.
    let mut embedded = Vec::new();
    let warnings = viewport_warnings.unwrap_or(&mut embedded);
    let mut canvas = render::Canvas::new(map)?;
    // The basemap is opaque. Only charts above its last explicit occurrence
    // can contribute pixels. An implicit overview sits behind all charts.
    let explicit = layers.iter().rposition(|(_, style)| style.basemap);
    let style = &layers[explicit.unwrap_or(0)].1;
    let layers = explicit.map_or(layers, |i| &layers[i + 1..]);
    let overview = holdings.basemap.as_ref().filter(|_| style.overview);
    if explicit.is_some() || style.overview {
        let base = holdings.basemap.as_ref().ok_or("Missing basemap")?;
        let mut view = map.clone();
        view.palette = style.palette;
        canvas.basemap(&view, base, style.divisions.unwrap_or_default())?;
    }
    if let Some(base) = overview {
        // Paint under every eligible chart, including charts of other requested layers.
        for (name, _) in layers {
            canvas.cell_boxes(
                map,
                holdings.plain(name)?.cells(),
                base.config.scale_multiplier,
            );
        }
    }
    for (name, style) in layers {
        let mut view = map.clone();
        view.palette = style.palette;
        view.settings = style.settings.clone();
        visit_layer(
            holdings,
            grant,
            name,
            crate::chart::View {
                bbox,
                scale: map.scale(),
                overview: overview.map(|b| b.config.scale_multiplier),
                allow_disk,
                update_review: view.settings.update_review,
            },
            warnings,
            |cell| canvas.draw(&view, cell),
        )?;
    }
    let report = canvas.report;
    canvas
        .finish(&embedded)
        .map(|image| (image, report))
        .map_err(|_| PictureError::WarningSize)
}

fn read_policy(options: &Options) -> Result<Option<Arc<Policy>>, String> {
    options
        .access
        .as_deref()
        .map(|p| Policy::read(p).map(Arc::new))
        .transpose()
}

fn reload(rt: &Runtime, options: &Options) -> Result<(), String> {
    let previous = rt.current();
    let policy = match read_policy(options) {
        Ok(p) => p,
        Err(e) => {
            rt.install(Snapshot {
                holdings: previous.holdings.clone(),
                policy: None,
                locked: true,
                protected_ready: false,
            });
            return Err(e);
        }
    };
    rt.install(Snapshot {
        holdings: previous.holdings.clone(),
        policy: policy.clone(),
        locked: false,
        protected_ready: false,
    });
    let holdings = Arc::new(Holdings::load(options, rt.storage.clone())?);
    holdings.validate_policy(policy.as_deref())?;
    rt.install(Snapshot {
        holdings,
        policy,
        locked: false,
        protected_ready: true,
    });
    Ok(())
}

fn delivery(holdings: &Holdings, config: Option<&Config>) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for layer in holdings.registry.layers.values() {
        digest.update(layer.catalog.generation);
    }
    if let Some(b) = &holdings.basemap {
        digest.update(b.fingerprint);
    }
    digest.update([u8::from(holdings.sample)]);
    digest.update(crate::tiles::revision());
    if let Some(c) = config {
        digest.update(serde_json::to_vec(&c.presentation).unwrap());
    }
    let name = config
        .and_then(|c| c.server.delivery.as_deref())
        .unwrap_or("auto");
    format!("{}-{}", name, &format!("{:x}", digest.finalize())[..16])
}

fn build_runtime(
    options: &Options,
    holdings: Arc<Holdings>,
    storage: Arc<cache::Cache>,
    policy: Option<Arc<Policy>>,
    base: String,
) -> Result<Arc<Runtime>, String> {
    let cfg = options.file.as_ref();
    let revision = delivery(&holdings, cfg);
    let disk_limit = if options.storage.cache_dir.is_some() {
        u64::from(options.storage.disk_cache_mib) << 20
    } else {
        0
    };
    Ok(Arc::new(Runtime {
        presentation: cfg.map(|c| c.presentation.clone()).unwrap_or_default(),
        ops: operations::Operations::new(revision, disk_limit)?,
        startup_seconds: OnceLock::new(),
        warmup: OnceLock::new(),
        draining: AtomicBool::new(false),
        tile_slots: Arc::new(Semaphore::new(options.workers as usize * 8)),
        groups: (!options.no_tile_sharing).then(crate::tiles::Groups::default),
        storage,
        live: RwLock::new(Arc::new(Snapshot {
            holdings,
            policy,
            locked: false,
            protected_ready: true,
        })),
        workers: admission::RenderPool::new(
            options.workers as usize,
            cfg.map_or(0, |c| c.server.queue_size as usize),
            cfg.map_or(0, |c| c.server.queue_timeout_ms),
        ),
        seats: Mutex::default(),
        base,
    }))
}

fn routes(runtime: &Arc<Runtime>, options: &Options) -> Result<Router, String> {
    let presentation =
        serde_json::to_vec(&runtime.presentation.metadata()?).map_err(|e| e.to_string())?;
    let discovery = axum::body::Bytes::from(presentation);
    let mut router = Router::new()
        .route(
            "/presentation",
            get(move |State(rt): State<Arc<Runtime>>, headers: HeaderMap| {
                let body = discovery.clone();
                async move {
                    let snapshot = rt.current();
                    if snapshot.locked {
                        return unavailable();
                    }
                    if snapshot.policy.as_ref().is_some_and(|p| {
                        p.authenticate(
                            headers
                                .get(header::AUTHORIZATION)
                                .and_then(|v| v.to_str().ok()),
                        )
                        .is_none()
                    }) {
                        return response(
                            StatusCode::UNAUTHORIZED,
                            "text/plain",
                            "A valid bearer credential is required.",
                        );
                    }
                    response(StatusCode::OK, "application/json", body)
                }
            }),
        )
        .route("/wms", get(wms))
        .route("/healthz", get(health))
        .route("/readyz", get(health))
        .route(
            "/livez",
            get(|| async { response(StatusCode::OK, "text/plain", "alive\n") }),
        );
    if options.wmts {
        router = router.route("/wmts", get(wmts));
    }
    if options.file.is_some() {
        router = web::routes(router, runtime, options)?.layer(
            axum::middleware::from_fn_with_state(runtime.clone(), operations::observe),
        );
    }
    Ok(router.with_state(runtime.clone()))
}

pub async fn run() -> Result<(), String> {
    let started = Instant::now();
    let mut opts = Options::parse();
    if let Some(path) = &opts.config {
        let cfg = Config::read(path)?;
        opts.listen = cfg.server.listen;
        opts.public_url =
            Some(Url::parse(&cfg.server.public_url).map_err(|e| format!("public_url: {e}"))?);
        opts.cache_mib = cfg.cache.memory_mib;
        opts.workers = cfg.server.workers;
        opts.wmts = cfg.server.wmts;
        opts.file = Some(cfg);
        opts.storage = opts.file.as_ref().unwrap().cache.prepare(&opts.inputs())?;
    }
    let options = Arc::new(opts);
    if options.file.is_none() && options.charts.is_none() && options.s63_test.is_none() {
        return Err("supply --charts or --s63-test".into());
    }
    let storage = cache::Cache::open(&options.storage, &options.inputs())?;
    let holdings = Arc::new(Holdings::load(&options, storage.clone())?);
    if let Some(disk) = storage
        .store(cache::Part::Index)
        .or_else(|| storage.store(cache::Part::Tiles))
        .or_else(|| storage.store(cache::Part::Cells))
    {
        tracing::info!(
            "S-57 disk cache: {} bytes used, limit {} MiB",
            disk.usage(),
            options.storage.disk_cache_mib
        );
    } else {
        tracing::info!("S-57 cache: RAM only");
    }
    let policy = read_policy(&options)?;
    holdings.validate_policy(policy.as_deref())?;
    let listener = tokio::net::TcpListener::bind(options.listen)
        .await
        .map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let mut base = options
        .public_url
        .clone()
        .unwrap_or(Url::parse(&format!("http://{addr}/")).map_err(|e| e.to_string())?);
    if !matches!(base.scheme(), "http" | "https")
        || base.query().is_some()
        || base.fragment().is_some()
        || !base.username().is_empty()
        || base.password().is_some()
    {
        return Err(
            "--public-url must be an http(s) base URL without credentials, query or fragment"
                .into(),
        );
    }
    if !base.path().ends_with('/') {
        let path = format!("{}/", base.path());
        base.set_path(&path);
    }
    let cfg = options.file.as_ref();
    let metrics_listener = if let Some(address) = cfg.and_then(|c| c.server.metrics_listen) {
        let socket = tokio::net::TcpListener::bind(address)
            .await
            .map_err(|e| format!("metrics listener: {e}"))?;
        tracing::info!(
            "Metrics listening on {}",
            socket.local_addr().map_err(|e| e.to_string())?
        );
        Some(socket)
    } else {
        None
    };
    let runtime = build_runtime(&options, holdings, storage, policy, base.into())?;
    let router = routes(&runtime, &options)?;
    #[cfg(unix)]
    {
        if options.storage.cache_stats {
            let mut sig =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1())
                    .map_err(|e| e.to_string())?;
            let rt = runtime.clone();
            tokio::spawn(async move {
                while sig.recv().await.is_some() {
                    cache::report(&rt.storage)
                }
            });
        }
        let mut hup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())
            .map_err(|e| e.to_string())?;
        let (rt, opts) = (runtime.clone(), options.clone());
        tokio::spawn(async move {
            while hup.recv().await.is_some() {
                if opts.file.is_some() {
                    tracing::info!("Restart to apply file configuration changes");
                    continue;
                }
                let (rt, opts) = (rt.clone(), opts.clone());
                match tokio::task::spawn_blocking(move || reload(&rt, &opts)).await {
                    Ok(Ok(())) => tracing::info!("Chart catalogue reloaded"),
                    Ok(Err(e)) => tracing::error!("Reload failed: {e}"),
                    Err(_) => tracing::error!("Reload interrupted"),
                }
            }
        });
    }
    // Linux ignores the default SIGTERM action for PID 1 in a container.
    // Register before announcing readiness and let active requests finish.
    #[cfg(unix)]
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    let shutdown = async move {
        tokio::select! {
            _ = term.recv() => (),
            _ = tokio::signal::ctrl_c() => (),
        }
    };
    #[cfg(not(unix))]
    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let drain = runtime.clone();
    let file_mode = cfg.is_some();
    let stop = async move {
        shutdown.await;
        drain.draining.store(true, Ordering::Release);
        tracing::info!("Draining requests");
        if file_mode {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    };
    let server = async {
        let app = axum::serve(listener, router).with_graceful_shutdown(stop);
        if let Some(socket) = metrics_listener {
            let metrics = Router::new()
                .route("/metrics", get(operations::scrape))
                .with_state(runtime.clone());
            tokio::select! {
                result = app => result,
                result = axum::serve(socket, metrics) => result,
            }
        } else {
            app.await
        }
    };
    tokio::pin!(server);
    if let Some(config) = cfg.filter(|c| c.warmup.enabled && !c.sources.is_empty()) {
        // Serve probes and metrics while the application is still gated.
        tokio::select! {
            result = &mut server => return result.map_err(|e| e.to_string()),
            result = warmup::run(&runtime, config) => {
                let report = result?;
                if !runtime.draining.load(Ordering::Acquire) {
                    tracing::info!(areas=report.areas, tiles=report.tiles, warmup_seconds=report.seconds, "Cache warm-up complete");
                    let _ = runtime.warmup.set(report);
                }
            }
        }
    }
    if !runtime.draining.load(Ordering::Acquire) {
        let elapsed = *runtime
            .startup_seconds
            .get_or_init(|| started.elapsed().as_secs_f64());
        tracing::info!(startup_seconds=elapsed, revision=%runtime.ops.revision, workers=runtime.workers.capacity, "Catalogue ready");
        tracing::info!("Listening on {addr}");
    }
    let result = server.await;
    tracing::info!("Server stopped");
    result.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    #[ignore = "requires NOAA US5NY1AI via ENC_S57_TEST_ROOT"]
    async fn busy_renderer_rejects_then_recovers() {
        let mut opts = Options::parse_from(["enc-server", "--workers", "1", "--wmts"]);
        opts.charts = Some(std::env::var_os("ENC_S57_TEST_ROOT").unwrap().into());
        let storage = Arc::default();
        let holdings = Holdings::load(&opts, Arc::clone(&storage)).unwrap();
        let rt = build_runtime(
            &opts,
            Arc::new(holdings),
            storage,
            None,
            "http://localhost/".into(),
        )
        .unwrap();
        let views = [
            (false, "service=WMS&version=1.1.1&request=GetMap&layers=enc&styles=day&srs=EPSG:4326&bbox=-73.65,40.50,-73.575,40.575&width=768&height=640&format=image/png"),
            (true, "service=WMTS&version=1.0.0&request=GetTile&layer=enc&style=day&tilematrixset=WebMercatorQuad&tilematrix=16&tilerow=24674&tilecol=19370&format=image/png"),
        ];
        for (tile, query) in views {
            let request = || serve(rt.clone(), Some(query.into()), HeaderMap::new(), tile);
            let pixels = |response: Response| async move {
                assert_eq!(response.status(), 200);
                assert_eq!(response.headers()["content-type"], "image/png");
                axum::body::to_bytes(response.into_body(), 4 << 20)
                    .await
                    .unwrap()
            };
            let expected = pixels(request().await).await;
            // Occupy the only worker without relying on request timing or CPU speed.
            let worker = rt.workers.acquire().await.unwrap();
            let busy = request().await;
            assert_eq!(busy.status(), 503);
            assert_eq!(busy.headers()["retry-after"], "2");
            drop(worker);
            assert_eq!(pixels(request().await).await, expected);
        }
    }

    #[tokio::test]
    async fn probes_request_metadata_and_scrape_isolation() {
        // No chart files needed for routing, shutdown and instrumentation checks.
        let mut opts = Options::parse_from(["enc-server"]);
        opts.file = Some(serde_yaml_ng::from_str(
            "server: {listen: '127.0.0.1:0', public_url: 'http://localhost', delivery: example}"
        ).unwrap());
        let rt = build_runtime(
            &opts,
            Arc::new(Holdings {
                basemap: None,
                registry: Registry::default(),
                sample: false,
                test: None,
            }),
            Arc::default(),
            None,
            "http://localhost/".to_owned(),
        )
        .unwrap();
        let router = routes(&rt, &opts).unwrap();
        let get = |path: &str| {
            router.clone().oneshot(
                Request::get(path)
                    .header("authorization", "Bearer do-not-log")
                    .body(Body::empty())
                    .unwrap(),
            )
        };
        assert_eq!(get("/livez").await.unwrap().status(), 200);
        for path in ["/readyz", "/healthz", "/wms", "/layers"] {
            let response = get(path).await.unwrap();
            assert_eq!(response.status(), 503);
            assert_eq!(response.headers()["retry-after"], "2");
        }
        rt.startup_seconds.set(1.).unwrap();
        let ready = get("/healthz").await.unwrap();
        assert_eq!(ready.status(), 200);
        assert!(ready.headers()["x-enc-revision"]
            .to_str()
            .unwrap()
            .starts_with("example-"));
        let bad = get("/wms?request=GetMap&bbox=sensitive").await.unwrap();
        assert_eq!(bad.status(), 400);
        assert_ne!(
            ready.headers()["x-request-id"],
            bad.headers()["x-request-id"]
        );
        assert_eq!(get("/metrics").await.unwrap().status(), 404);
        for path in ["/viewer", "/viewer?layer=&mode=wms"] {
            let redirect = get(path).await.unwrap();
            assert_eq!(redirect.status(), 307);
            assert_eq!(redirect.headers()["location"], "./");
        }
        // With no ordinary layers, default-on search must stay unavailable.
        for path in ["/features/", "/search.js", "/cells/enc"] {
            assert_eq!(get(path).await.unwrap().status(), 404);
        }
        let scrape = operations::scrape(State(rt.clone())).await;
        assert_eq!(scrape.status(), 200);
        let text = axum::body::to_bytes(scrape.into_body(), 65536)
            .await
            .unwrap();
        let text = std::str::from_utf8(&text).unwrap();
        assert!(text.contains(r#"rustmap_http_requests_total{operation="wms_map",status="400"} 1"#));
        assert!(text.contains("rustmap_http_active_requests 0"));
        assert!(text.contains("rustmap_render_workers 2"));
        assert!(text.contains("rustmap_cache_disk_active 0"));
        assert!(!text.contains("sensitive") && !text.contains("do-not-log"));
        rt.draining.store(true, Ordering::Release);
        for path in ["/readyz", "/healthz", "/wms"] {
            let response = get(path).await.unwrap();
            assert_eq!(response.status(), 503);
            assert_eq!(response.headers()["retry-after"], "2");
        }
        assert_eq!(get("/livez").await.unwrap().status(), 200);
    }
}
