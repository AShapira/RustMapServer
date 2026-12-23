//! Validate each source independently and publish it under its configured name.
use super::*;
use crate::config::Config;

pub struct Named {
    pub title: String,
    pub catalog: Catalog,
}
#[derive(Default)]
pub struct Registry {
    pub layers: BTreeMap<String, Named>,
    pub warnings: Vec<String>,
}

impl Registry {
    pub fn load(cfg: &Config, budget: usize, storage: Arc<disk::Cache>) -> Result<Self, String> {
        let mut registry = Self::default();
        let shared = Arc::new(Shared::default());
        for (name, input) in &cfg.sources {
            let start = std::time::Instant::now();
            let mut catalog = source::configured(input)
                .and_then(|g| Catalog::from_groups(g, budget, storage.clone(), shared.clone()))
                .map_err(|e| format!("Source {name}: {e}"))?;
            tracing::info!(source=%name, active_cells=catalog.cells().len(), duration_ms=start.elapsed().as_millis() as u64, "Source loaded");
            catalog.generation = disk::key(&[name.as_bytes(), &catalog.generation]);
            registry.layers.insert(
                name.clone(),
                Named {
                    title: input.title.clone().unwrap_or_else(|| name.clone()),
                    catalog,
                },
            );
        }
        Ok(registry)
    }
}
