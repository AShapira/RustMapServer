//! Request telemetry shared by the application routes. The scrape router is separate.
use super::{response, Runtime};
use crate::cache;
use axum::{
    extract::{MatchedPath, Request, State},
    http::StatusCode,
    middleware::Next,
    response::Response,
};
use prometheus::{
    core::Collector, HistogramOpts, HistogramVec, IntCounter, IntCounterVec, IntGauge, IntGaugeVec,
    TextEncoder,
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use std::time::Instant;

pub(super) struct Operations {
    request_seq: AtomicU64,
    instance: u128,
    sample_percent: u64,
    active: IntGauge,
    requests: IntCounterVec,
    duration: HistogramVec,
    pub tile_rejected: IntCounter,
    pub revision: String,
    pub disk_limit: u64,
}

impl Operations {
    pub fn new(revision: String, disk_limit: u64) -> Result<Self, String> {
        let sample_percent = std::env::var("RUSTMAP_LOG_SUCCESS_PERCENT")
            .unwrap_or_else(|_| "0".into())
            .parse::<u64>()
            .ok()
            .filter(|v| *v <= 100)
            .ok_or("RUSTMAP_LOG_SUCCESS_PERCENT must be 0..100")?;
        Ok(Self {
            request_seq: AtomicU64::new(0),
            instance: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            sample_percent,
            active: IntGauge::new(
                "rustmap_http_active_requests",
                "Currently executing requests.",
            )
            .unwrap(),
            requests: IntCounterVec::new(
                prometheus::Opts::new(
                    "rustmap_http_requests_total",
                    "Completed application requests.",
                ),
                &["operation", "status"],
            )
            .unwrap(),
            duration: HistogramVec::new(
                HistogramOpts::new(
                    "rustmap_http_duration_seconds",
                    "Request handling time to response headers.",
                )
                .buckets(vec![
                    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1., 2., 5., 10., 30.,
                ]),
                &["operation"],
            )
            .unwrap(),
            tile_rejected: IntCounter::new(
                "rustmap_tile_rejections_total",
                "Requests refused at tile admission.",
            )
            .unwrap(),
            revision,
            disk_limit,
        })
    }
}

// Never copy arbitrary request parameters or paths into log fields or metric labels.
fn operation(route: &str, query: &str) -> &'static str {
    match route {
        "/wms" | "/wmts" => {
            for (key, value) in form_urlencoded::parse(query.as_bytes()) {
                if key.eq_ignore_ascii_case("request") {
                    return match (route, value.to_ascii_lowercase().as_str()) {
                        ("/wms", "getmap") => "wms_map",
                        ("/wmts", "gettile") => "wmts_tile",
                        ("/wms", "getfeatureinfo") => "wms_info",
                        ("/wmts", "getfeatureinfo") => "wmts_info",
                        (_, "getcapabilities") => "capabilities",
                        _ => "invalid",
                    };
                }
            }
            "invalid"
        }
        "/healthz" | "/readyz" | "/livez" => "probe",
        "/cache" => "cache",
        "/cells/{id}" | "/layers" => "catalogue",
        path if path.starts_with("/features") => "features",
        "" => "unmatched",
        _ => "viewer",
    }
}

struct Active<'a>(&'a IntGauge);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.dec();
    }
}

pub(super) async fn observe(State(rt): State<Arc<Runtime>>, req: Request, next: Next) -> Response {
    let start = Instant::now();
    let op = operation(
        req.extensions()
            .get::<MatchedPath>()
            .map_or("", MatchedPath::as_str),
        req.uri().query().unwrap_or(""),
    );
    let ops = &rt.ops;
    let seq = ops.request_seq.fetch_add(1, Ordering::Relaxed);
    let id = format!("{:x}-{seq:x}", ops.instance);
    ops.active.inc();
    let _active = Active(&ops.active);
    let mut reply = if op != "probe" && !rt.accepting_requests() {
        super::unavailable()
    } else {
        next.run(req).await
    };
    let status = reply.status();
    let seconds = start.elapsed().as_secs_f64();
    ops.requests.with_label_values(&[op, status.as_str()]).inc();
    ops.duration.with_label_values(&[op]).observe(seconds);
    reply
        .headers_mut()
        .insert("x-request-id", id.parse().unwrap());
    reply
        .headers_mut()
        .insert("x-enc-revision", ops.revision.parse().unwrap());
    let duration_ms = seconds * 1000.;
    if op == "probe" && status == StatusCode::SERVICE_UNAVAILABLE && !rt.accepting_requests() {
        // Expected while warming or draining.
    } else if status.is_client_error() || status.is_server_error() {
        tracing::error!(request_id=%id, operation=op, status=status.as_u16(), duration_ms, "request failed");
    } else if op != "probe" && (seq.wrapping_mul(37) % 100) < ops.sample_percent {
        tracing::info!(request_id=%id, operation=op, status=status.as_u16(), duration_ms, "request completed");
    }
    reply
}

pub(super) async fn scrape(State(rt): State<Arc<Runtime>>) -> Response {
    // Reading store usage can wait behind a disk write. Don't block a Tokio I/O thread.
    match tokio::task::spawn_blocking(move || encode(&rt)).await {
        Ok(Ok(text)) => response(
            StatusCode::OK,
            "text/plain; version=0.0.4; charset=utf-8",
            text,
        ),
        _ => super::unavailable(),
    }
}

fn encode(rt: &Runtime) -> prometheus::Result<String> {
    let ops = &rt.ops;
    let mut families = ops.requests.collect();
    families.extend(ops.duration.collect());
    families.extend(ops.active.collect());
    families.extend(ops.tile_rejected.collect());
    families.extend(rt.workers.delay.collect());
    families.extend(rt.workers.rejected.collect());
    let snapshot = rt.current();
    let registry = &snapshot.holdings.registry;
    // All named sources use the same decoded-cell cache and budget.
    let ordinary = registry.layers.values().next();
    let (ram, budget) = ordinary.map_or((0, 0), |l| l.catalog.cache_usage());
    let store = rt.storage.store(cache::Part::Index);
    let warmup = rt.warmup.get();
    let gauges = [
        (
            "warmup_areas",
            "Areas warmed at startup.",
            warmup.map_or(0, |w| w.areas as u64),
        ),
        (
            "warmup_tiles",
            "WMTS tiles requested at startup.",
            warmup.map_or(0, |w| w.tiles as u64),
        ),
        (
            "render_workers",
            "Configured render slots.",
            rt.workers.capacity as u64,
        ),
        (
            "render_busy",
            "Render slots in use.",
            rt.workers.busy() as u64,
        ),
        (
            "render_queued",
            "Jobs waiting for a render slot.",
            rt.workers.queued() as u64,
        ),
        (
            "catalogue_cells",
            "Active S-57 cells summed across named sources, counting each source independently.",
            registry
                .layers
                .values()
                .map(|l| l.catalog.cells().len() as u64)
                .sum(),
        ),
        (
            "catalogue_warnings",
            "Startup catalogue warnings.",
            registry.warnings.len() as u64,
        ),
        ("cache_ram_bytes", "Decoded cell cache usage.", ram as u64),
        (
            "cache_ram_limit_bytes",
            "Decoded cell budget.",
            budget as u64,
        ),
        (
            "cache_disk_bytes",
            "Allocated disk cache bytes.",
            store.map_or(0, cache::Store::usage),
        ),
        (
            "cache_disk_limit_bytes",
            "Configured disk cache budget.",
            ops.disk_limit,
        ),
        (
            "cache_disk_active",
            "Disk cache is active.",
            u64::from(store.is_some()),
        ),
        (
            "cache_disk_peak_bytes",
            "Peak disk cache bytes.",
            cache::PEAK_DISK.load(Ordering::Relaxed),
        ),
    ];
    for (key, help, value) in gauges {
        let gauge = IntGauge::new(format!("rustmap_{key}"), help)?;
        gauge.set(value as i64);
        families.extend(gauge.collect());
    }
    let startup = prometheus::Gauge::new("rustmap_startup_seconds", "Time to serving readiness.")?;
    startup.set(*rt.startup_seconds.get().unwrap_or(&0.));
    families.extend(startup.collect());
    let warming = prometheus::Gauge::new(
        "rustmap_warmup_seconds",
        "Time spent warming caches before readiness.",
    )?;
    warming.set(warmup.map_or(0., |w| w.seconds));
    families.extend(warming.collect());
    let delivery = IntGaugeVec::new(
        prometheus::Opts::new("rustmap_delivery_info", "Current chart delivery."),
        &["revision"],
    )?;
    delivery.with_label_values(&[&ops.revision]).set(1);
    families.extend(delivery.collect());
    let events = IntCounterVec::new(
        prometheus::Opts::new("rustmap_cache_events_total", "Process cache counters."),
        &["event"],
    )?;
    for (name, value) in cache::counters().filter(|(key, _)| *key != "PEAK_DISK") {
        events
            .with_label_values(&[&name.to_ascii_lowercase()])
            .inc_by(value);
    }
    families.extend(events.collect());
    TextEncoder::new().encode_to_string(&families)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_are_bounded() {
        assert_eq!(operation("/wms", "ReQUest=getMap&layers=user"), "wms_map");
        assert_eq!(operation("/wmts", "REQUEST=secret"), "invalid");
        assert_eq!(
            operation("/features/collections/{collection}", "id=secret"),
            "features"
        );
        assert_eq!(operation("", "token=secret"), "unmatched");
    }
}
