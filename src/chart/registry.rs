//! Independently validate each source before ranking complete cell chains.
use super::*;
use crate::{config::Config, ogc};

pub struct Named {
    pub title: String,
    pub catalog: Catalog,
}
#[derive(Default)]
pub struct Registry {
    pub layers: BTreeMap<String, Named>,
    pub warnings: Vec<String>,
}

type Version = (u32, u32);
#[derive(Default)]
struct Candidates<'a> {
    active: Vec<(&'a str, &'a Catalog, usize)>,
    cancellations: Vec<Option<Version>>,
}
impl<'a> Candidates<'a> {
    fn winner(&self) -> Result<Option<(&'a Catalog, usize)>, String> {
        let version = |c: &Catalog, i: usize| (c.metadata[i].edition, c.metadata[i].update);
        let Some(&(name, c, i)) = self.active.iter().max_by_key(|(_, c, i)| version(c, *i)) else {
            return Ok(None);
        };
        let latest = version(c, i);
        if self.cancellations.iter().flatten().any(|v| *v >= latest) {
            return Ok(None);
        }
        if self.cancellations.contains(&None) {
            return Err("cancellation has no comparable edition".into());
        }
        for &(other, d, j) in &self.active {
            if version(d, j) == latest && d.keys[j] != c.keys[i] {
                return Err(format!(
                    "{other} and {name} disagree on edition {}, update {}",
                    latest.0, latest.1
                ));
            }
        }
        Ok(Some((c, i)))
    }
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
        if !registry.layers.is_empty() {
            let mut all = BTreeMap::<&str, Candidates>::new();
            for (name, layer) in &registry.layers {
                let c = &layer.catalog;
                for (i, m) in c.metadata.iter().enumerate() {
                    all.entry(&m.id).or_default().active.push((name, c, i));
                }
                for (id, version) in &c.cancelled {
                    all.entry(id).or_default().cancellations.push(*version);
                }
            }
            let mut combined = Catalog::empty(budget, storage, shared);
            let mut generation = Sha256::new();
            generation.update(ogc::OPEN);
            for (id, copies) in all {
                match copies.winner() {
                    Ok(Some((c, i))) => {
                        generation.update(c.keys[i]);
                        combined.add(c.metadata[i].clone(), c.sources[i].clone(), c.keys[i]);
                    }
                    Ok(None) => (),
                    Err(reason) => {
                        let message = format!("All charts omitted {id}: {reason}.");
                        tracing::warn!("Warning: {message}");
                        registry.warnings.push(message);
                    }
                }
            }
            combined.generation = generation.finalize().into();
            registry.layers.insert(
                ogc::OPEN.into(),
                Named {
                    title: "All charts".into(),
                    catalog: combined,
                },
            );
        }
        Ok(registry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example(edition: u32, update: u32, key: u8) -> Catalog {
        let mut c = Catalog::empty(8192, Arc::default(), Arc::default());
        c.metadata.push(CellMeta {
            classes: vec![],
            id: "US5NY1AI".to_owned(),
            edition,
            update,
            scale: 12000,
            usage: 5,
            bbox: [0.; 4],
            coverage: vec![],
            exclusions: vec![],
        });
        c.keys.push([key; 32]);
        c
    }

    #[test]
    fn compare_complete_versions_in_either_order() {
        let old = example(4, 9, 1);
        let current = example(5, 0, 2);
        let newest = example(5, 1, 3);
        let different = example(5, 1, 4);
        let mut set = Candidates {
            active: vec![("old", &old, 0), ("current", &current, 0)],
            ..Default::default()
        };
        let key = |s: &Candidates| s.winner().unwrap().map(|(c, i)| c.keys[i][0]);
        assert_eq!(key(&set), Some(2));
        set.active.extend([("a", &newest, 0), ("b", &newest, 0)]);
        assert_eq!(key(&set), Some(3));
        set.active.reverse();
        assert_eq!(key(&set), Some(3));
        set.active.push(("c", &different, 0));
        assert!(set.winner().is_err());
        set.active.reverse();
        assert!(set.winner().is_err());
    }

    #[test]
    fn cancellation_cannot_resurrect_an_older_copy() {
        let c = example(5, 3, 1);
        let mut set = Candidates {
            active: vec![("a", &c, 0)],
            cancellations: vec![Some((4, 8))],
        };
        assert!(set.winner().unwrap().is_some());
        set.cancellations.push(None);
        assert!(set.winner().is_err());
        set.cancellations.push(Some((5, 4)));
        assert!(set.winner().unwrap().is_none());
    }
}
