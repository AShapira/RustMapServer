//! The file is a complete startup configuration, independent of legacy CLI flags.
use crate::{cache, ogc};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub presentation: crate::presentation::Presentation,
    pub server: Server,
    pub overview: Option<Overview>,
    #[serde(default)]
    pub cache: Cache,
    #[serde(default)]
    pub warmup: Warmup,
    #[serde(default)]
    pub s63_sample: Sample,
    #[serde(default, deserialize_with = "unique_map")]
    pub sources: BTreeMap<String, Input>,
    #[serde(default = "default_root")]
    pub charts_root: PathBuf,
}
#[derive(Clone, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Level {
    pub layer: String,
    pub min_scale: u32,
}

#[derive(Clone, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overview {
    pub coastline: PathBuf,
    #[serde(default)]
    pub standalone: Standalone,
    #[serde(default = "multiplier")]
    pub scale_multiplier: f64,
    #[serde(default = "attribution")]
    pub attribution: String,
    #[serde(default = "levels")]
    pub levels: Vec<Level>,
}

#[derive(Clone, serde::Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Standalone {
    pub enabled: bool,
    pub id: String,
    pub title: String,
}

impl Default for Standalone {
    fn default() -> Self {
        Self {
            enabled: true,
            id: "basemap".into(),
            title: "World basemap".into(),
        }
    }
}

fn validate_layer(id: &str, title: Option<&str>) -> Result<(), String> {
    if id.is_empty()
        || matches!(id, "." | "..")
        || id.len() > 96
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        || [ogc::OPEN, ogc::TEST]
            .iter()
            .any(|x| id.eq_ignore_ascii_case(x))
    {
        return Err(format!("Invalid or reserved layer ID: {id}"));
    }
    if title.is_some_and(|t| t.trim().is_empty() || t.chars().any(char::is_control)) {
        return Err(format!("Invalid title for {id}"));
    }
    Ok(())
}

fn multiplier() -> f64 {
    4.
}
fn attribution() -> String {
    "Overture Maps · © OpenStreetMap contributors (ODbL)".to_string()
}

fn levels() -> Vec<Level> {
    [
        ("world", 100_000_000),
        ("coarse", 25_000_000),
        ("medium", 5_000_000),
        ("fine", 500_000),
        ("detailed", 0),
    ]
    .into_iter()
    .map(|(name, min_scale)| Level {
        layer: format!("land_{name}"),
        min_scale,
    })
    .collect()
}

impl Overview {
    pub fn layer(&self, scale: f64) -> &str {
        &self
            .levels
            .iter()
            .find(|l| scale >= l.min_scale as f64)
            .expect("validated scale ranges")
            .layer
    }

    fn validate(&mut self, root: &Path) -> Result<(), String> {
        if !self.scale_multiplier.is_finite() || self.scale_multiplier <= 0. {
            return Err("overview.scale_multiplier must be finite and positive".into());
        }
        if self.levels.last().is_none_or(|l| l.min_scale != 0)
            || self
                .levels
                .windows(2)
                .any(|w| w[0].min_scale <= w[1].min_scale)
            || self
                .levels
                .iter()
                .any(|l| l.layer.trim().is_empty() || l.layer.chars().any(char::is_control))
        {
            return Err(
                "overview.levels requires named layers with decreasing min_scale ending at zero"
                    .into(),
            );
        }
        self.coastline = root
            .join(&self.coastline)
            .canonicalize()
            .map_err(|e| format!("overview.coastline: {e}"))?;
        if !self.coastline.starts_with(root) || !self.coastline.is_file() {
            return Err("overview.coastline requires a GeoPackage file under charts_root".into());
        }
        Ok(())
    }
}

// Serde's default map visitor silently overwrites duplicate keys.
pub(crate) fn unique_map<'de, D, V>(d: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct Unique<V>(std::marker::PhantomData<V>);
    impl<'de, V: Deserialize<'de>> serde::de::Visitor<'de> for Unique<V> {
        type Value = BTreeMap<String, V>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a mapping with unique keys")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut entries = BTreeMap::new();
            while let Some((id, value)) = map.next_entry::<String, V>()? {
                if entries.contains_key(&id) {
                    return Err(serde::de::Error::custom(format!("duplicate key: {id}")));
                }
                entries.insert(id, value);
            }
            Ok(entries)
        }
    }
    d.deserialize_map(Unique(std::marker::PhantomData))
}
fn default_root() -> PathBuf {
    "/charts".into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub listen: std::net::SocketAddr,
    pub public_url: String,
    #[serde(default)]
    pub wmts: bool,
    /// Enable read-only OGC API Features for all ordinary S-57 sources.
    #[serde(default = "features_enabled")]
    pub features: bool,
    #[serde(default = "workers")]
    pub workers: u32,
    #[serde(default = "queue_size")]
    pub queue_size: u32,
    #[serde(default = "queue_timeout")]
    pub queue_timeout_ms: u64,
    #[serde(default)]
    pub metrics_listen: Option<std::net::SocketAddr>,
    #[serde(default)]
    pub delivery: Option<String>,
}
fn features_enabled() -> bool {
    true
}
fn queue_size() -> u32 {
    8
}
fn queue_timeout() -> u64 {
    250
}
fn workers() -> u32 {
    2
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Warmup {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub areas: Vec<Area>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    pub longitude: f64,
    pub latitude: f64,
    pub zoom: u32,
    pub layer: Option<String>,
}

impl Warmup {
    fn validate(&mut self, sources: &BTreeMap<String, Input>) -> Result<(), String> {
        if self.areas.len() > 16 {
            return Err("warmup.areas allows at most 16 entries".into());
        }
        for (i, area) in self.areas.iter_mut().enumerate() {
            if !(-180.0..=180.0).contains(&area.longitude)
                || !(-85.0..=85.0).contains(&area.latitude)
                || !(2..ogc::LAST_ZOOM).contains(&area.zoom)
            {
                return Err(format!("warmup.areas[{i}] requires longitude -180..180, latitude -85..85 and zoom 2..21"));
            }
            if area.layer.is_none() && sources.len() == 1 {
                area.layer = sources.keys().next().cloned();
            }
            let layer = area.layer.as_ref().ok_or_else(|| {
                format!("warmup.areas[{i}].layer is required unless exactly one S-57 source is configured")
            })?;
            if !sources.contains_key(layer) {
                return Err(format!("warmup.areas[{i}] requires an ordinary S-57 layer"));
            }
        }
        Ok(())
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub enabled: bool,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub title: Option<String>,
    pub catalog: Option<PathBuf>,
    pub directory: Option<PathBuf>,
    pub cell: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cache {
    pub enabled: bool,
    pub directory: PathBuf,
    pub disk_mib: u32,
    pub min_free_mib: u32,
    pub memory_mib: u32,
    pub stats: bool,
}
impl Default for Cache {
    fn default() -> Self {
        Self {
            enabled: true,
            directory: "/cache/s57".into(),
            disk_mib: 2048,
            min_free_mib: 256,
            memory_mib: 256,
            stats: false,
        }
    }
}

impl Cache {
    pub fn prepare(&self, inputs: &[&Path]) -> Result<cache::Config, String> {
        let mut cfg = cache::Config {
            disk_cache_mib: self.disk_mib,
            cache_min_free_mib: self.min_free_mib,
            cache_stats: self.stats,
            ..Default::default()
        };
        if !self.enabled {
            return Ok(cfg);
        }
        let dir = &self.directory;
        let parent = dir
            .parent()
            .ok_or("cache.directory needs a private parent volume")?;
        let real = parent
            .canonicalize()
            .map_err(|e| format!("Mount the cache volume at {}: {e}", parent.display()))?;
        if !dir.is_absolute() || real != parent || dir.file_name().is_none() {
            return Err("Supply an absolute direct cache path".into());
        }
        for p in inputs {
            let p = p.canonicalize().map_err(|e| e.to_string())?;
            if dir.starts_with(&p) || p.starts_with(dir) {
                return Err("Cache overlaps input".into());
            }
        }
        #[cfg(unix)]
        if !dir.exists() {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .map_err(|e| format!("Cannot create private cache {}: {e}", dir.display()))?;
        }
        cfg.cache_dir = Some(dir.clone());
        Ok(cfg)
    }
}
impl Config {
    pub fn read(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut c: Self =
            serde_yaml_ng::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        c.warmup.validate(&c.sources)?;
        if c.server.queue_size > 1024 || !(1..=60_000).contains(&c.server.queue_timeout_ms) {
            return Err("Invalid queue_size (0..1024) or queue_timeout_ms (1..60000)".into());
        }
        if let Some(id) = &c.server.delivery {
            if id.is_empty()
                || id.len() > 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                return Err("server.delivery must be 1..64 ASCII letters, digits, dots, hyphens or underscores".into());
            }
        }
        if !(1..=64).contains(&c.server.workers)
            || !(1..=16384).contains(&c.cache.memory_mib)
            || c.cache.disk_mib == 0
        {
            return Err(
                "Invalid workers (1..64), memory_mib (1..16384) or disk_mib (must be positive)"
                    .into(),
            );
        }
        if c.sources.is_empty() && c.overview.is_none() {
            if !c.s63_sample.enabled {
                return Err("Configure a source, a standalone basemap or the test sample".into());
            }
            c.cache.enabled = false;
            return Ok(c);
        }
        c.charts_root = c
            .charts_root
            .canonicalize()
            .map_err(|e| format!("charts_root: {e}"))?;
        if !c.charts_root.is_dir() {
            return Err("charts_root must be a directory".into());
        }
        if let Some(o) = &mut c.overview {
            let layer = &o.standalone;
            if layer.enabled {
                validate_layer(&layer.id, Some(&layer.title))?;
                if c.sources
                    .keys()
                    .any(|id| id.eq_ignore_ascii_case(&layer.id))
                {
                    return Err(format!(
                        "overview.standalone.id conflicts with source: {}",
                        layer.id
                    ));
                }
            } else if c.sources.is_empty() {
                return Err("A hidden basemap requires an S-57 source".into());
            }
            o.validate(&c.charts_root)?;
        }
        for (id, src) in &mut c.sources {
            validate_layer(id, src.title.as_deref())?;
            let mut paths = [&mut src.catalog, &mut src.directory, &mut src.cell]
                .into_iter()
                .flatten();
            let p = paths
                .next()
                .ok_or_else(|| format!("{id}: missing source path"))?;
            if paths.next().is_some() {
                return Err(format!(
                    "{id}: specify only one of catalog, directory or cell"
                ));
            }
            *p = c
                .charts_root
                .join(&*p)
                .canonicalize()
                .map_err(|e| format!("{id} ({}): {e}", p.display()))?;
            if !p.starts_with(&c.charts_root) {
                return Err(format!("{id}: path outside charts_root"));
            }
        }
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_scale_ranges_are_inclusive_and_ordered() {
        let mut o: Overview = serde_yaml_ng::from_str("coastline: land.gpkg").unwrap();
        assert_eq!(o.scale_multiplier, 4.);
        assert_eq!(o.layer(100_000_000.), "land_world");
        assert_eq!(o.layer(99_999_999.), "land_coarse");
        assert_eq!(o.levels.len(), 5);
        assert_eq!(o.layer(500_000.), "land_fine");
        assert_eq!(o.layer(499_999.), "land_detailed");
        assert_eq!(o.layer(0.), "land_detailed");
        o.scale_multiplier = f64::NAN;
        assert!(o
            .validate(Path::new("."))
            .unwrap_err()
            .contains("multiplier"));
        o.scale_multiplier = 2.;
        o.levels.swap(2, 3);
        assert!(o.validate(Path::new(".")).unwrap_err().contains("levels"));
        o.levels.clear();
        assert!(o.validate(Path::new(".")).unwrap_err().contains("levels"));
    }

    #[test]
    fn warmup_resolves_only_unambiguous_source_ids() {
        let mut warmup: Warmup = serde_yaml_ng::from_str(
            "enabled: true\nareas: [{longitude: 5.33, latitude: 50.55, zoom: 14}]",
        )
        .unwrap();
        let mut sources = BTreeMap::from([("river".into(), Input::default())]);
        warmup.validate(&sources).unwrap();
        assert_eq!(warmup.areas[0].layer.as_deref(), Some("river"));
        sources.insert("ocean".into(), Input::default());
        warmup.validate(&sources).unwrap();
        for layer in [None, Some("enc"), Some("enc_s63_test"), Some("unknown")] {
            warmup.areas[0].layer = layer.map(str::to_owned);
            assert!(warmup.validate(&sources).is_err());
        }
    }

    #[test]
    fn defaults_and_strict_keys() {
        let base = "server: {listen: '127.0.0.1:8080', public_url: 'http://localhost'}\n";
        let c: Config = serde_yaml_ng::from_str(base).unwrap();
        assert!(c.server.features);
        let disabled: Config =
            serde_yaml_ng::from_str(&base.replace("}", ", features: false}")).unwrap();
        assert!(!disabled.server.features);
        assert!(c.cache.enabled);
        assert_eq!(c.cache.disk_mib, 2048);
        assert!(!c.warmup.enabled);
        assert!(!c.s63_sample.enabled);
        for extra in [
            "warmup: {enabled: true, area: []}",
            "cache: {enabld: false}",
            "sources:\n  a: {directory: a}\n  a: {directory: b}",
            "s63_sample: {enabled: true, path: external}",
        ] {
            assert!(serde_yaml_ng::from_str::<Config>(&format!("{base}{extra}")).is_err());
        }
    }
}
