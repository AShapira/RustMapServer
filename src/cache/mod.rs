//! Optional, disposable S-57 data. No global cache hook in the shared decoder.
mod store;
use clap::{Args, ValueEnum};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc,
    },
};
pub use store::Store;

#[derive(Args, Default)]
pub struct Config {
    /// Existing private writable directory dedicated to this instance (Linux).
    #[arg(long, requires = "charts")]
    pub cache_dir: Option<PathBuf>,
    /// Total disk allowance including incomplete writes.
    #[arg(long,default_value_t=2048, value_parser=clap::value_parser!(u32).range(1..))]
    pub disk_cache_mib: u32,
    /// Stop admitting writes below this amount of free space.
    #[arg(long, default_value_t = 10240)]
    pub cache_min_free_mib: u32,
    /// Select independent disk components.
    #[arg(long, value_enum, value_delimiter = ',', requires = "cache_dir")]
    pub cache_parts: Vec<Part>,
    /// Emit aggregate counters to stderr on SIGUSR1.
    #[arg(long)]
    pub cache_stats: bool,
}

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq)]
pub enum Part {
    Index,
    Cells,
    Tiles,
}
pub type Key = [u8; 32];

pub fn key(parts: &[&[u8]]) -> Key {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().into()
}

// Include runtime inputs as well as the import schema. Missing dictionary
// paths must not alias a configured set when an operator changes deployments.
pub fn importer() -> Key {
    let mut h = Sha256::new();
    h.update(include_bytes!("../chart/decoder.rs"));
    h.update(gdal::version::version_info("--version"));
    h.update(include_bytes!("../chart/records.rs"));
    h.update(include_bytes!("../chart/source.rs"));
    // Also cover the default GDAL installation when GDAL_DATA is unset.
    for file in [c"s57objectclasses.csv", c"s57attributes.csv"] {
        // SAFETY: both C strings are static; copy the borrowed result before the next call.
        let found = unsafe { gdal_sys::CPLFindFile(c"gdal".as_ptr(), file.as_ptr()) };
        if !found.is_null() {
            let path = unsafe { std::ffi::CStr::from_ptr(found) }.to_string_lossy();
            if let Ok(bytes) = std::fs::read(path.as_ref()) {
                h.update(key(&[&bytes]));
            }
        }
    }
    for var in ["S57_CSV", "GDAL_DATA", "OGR_S57_OPTIONS"] {
        let path = gdal::config::get_config_option(var, "").unwrap_or_default();
        h.update(key(&[var.as_bytes(), path.as_bytes()]));
        if !path.is_empty() && var != "OGR_S57_OPTIONS" {
            for name in ["s57objectclasses.csv", "s57attributes.csv"] {
                if let Ok(bytes) = std::fs::read(Path::new(&path).join(name)) {
                    h.update(key(&[&bytes]));
                }
            }
        }
    }
    h.finalize().into()
}

#[derive(Default)]
pub struct Cache {
    disk: Option<Store>,
    parts: Vec<Part>,
}

impl Cache {
    pub fn open(cfg: &Config, inputs: &[&Path]) -> Result<Arc<Self>, String> {
        let Some(root) = cfg.cache_dir.as_deref() else {
            return Ok(Arc::default());
        };
        let disk = Store::open(
            root,
            inputs,
            u64::from(cfg.disk_cache_mib) << 20,
            u64::from(cfg.cache_min_free_mib) << 20,
        )?;
        Ok(Arc::new(Self {
            disk,
            parts: cfg.cache_parts.clone(),
        }))
    }
    pub fn store(&self, p: Part) -> Option<&Store> {
        self.disk
            .as_ref()
            .filter(|_| self.parts.is_empty() || self.parts.contains(&p))
    }
    pub fn check_paths(&self, inputs: &[&Path]) -> Result<(), String> {
        if let Some(s) = &self.disk {
            s.check_paths(inputs)?;
        }
        Ok(())
    }
}

macro_rules! metrics {
    ($($name:ident),+) => {
        $(pub static $name:AtomicU64=AtomicU64::new(0);)+
        pub fn counters() -> impl Iterator<Item=(&'static str,u64)> {
            [$( (stringify!($name), $name.load(Relaxed)), )+].into_iter()
        }
        pub fn report(cache:&Cache) {
            let bytes=cache.disk.as_ref().map_or(0,Store::usage);
            tracing::info!("Cache stats {}", serde_json::json!({
                $(stringify!($name):$name.load(Relaxed),)+
                "disk_bytes":bytes
            }));
        }
    }
}
metrics!(
    INDEX_HITS,
    IMPORTS,
    CELL_HITS,
    DECODES,
    REVIEW_BUILDS,
    REVIEW_HITS,
    RAM_HITS,
    RAM_MISSES,
    TILE_MISSES,
    EVICT_RAM,
    TILE_HITS,
    DRAWS,
    JOINED,
    EVICTIONS,
    WRITES,
    SKIPS,
    WRITE_ERRORS,
    CORRUPT,
    PEAK_DISK
);
pub fn count(metric: &AtomicU64) {
    metric.fetch_add(1, Relaxed);
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
