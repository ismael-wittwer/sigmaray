use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use sigmaray_core::{Error, Result};

use crate::{Generator, GeneratorDescriptor, GeneratorRegistration};

/// All generators known to a host, indexed by id and version.
#[derive(Default, Clone)]
pub struct Registry {
    generators: BTreeMap<String, BTreeMap<u32, Arc<dyn Generator>>>,
    aliases: HashMap<String, String>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registry populated with every generator registered via `#[generator]` in linked crates.
    pub fn from_inventory() -> Self {
        let mut r = Self::new();
        for reg in inventory::iter::<GeneratorRegistration> {
            if let Err(e) = r.register((reg.factory)()) {
                eprintln!("warning: {e}");
            }
        }
        r
    }

    pub fn register(&mut self, g: Arc<dyn Generator>) -> Result<()> {
        let d = g.descriptor();
        d.validate().map_err(Error::other)?;
        let versions = self.generators.entry(d.id.clone()).or_default();
        if versions.contains_key(&d.version) {
            return Err(Error::other(format!("generator '{}' registered twice", d.versioned_id())));
        }
        for a in &d.aliases {
            self.aliases.entry(a.clone()).or_insert_with(|| d.id.clone());
        }
        versions.insert(d.version, g);
        Ok(())
    }

    /// Remove every version of a generator (used when a plugin is disabled).
    pub fn unregister(&mut self, id: &str) {
        self.generators.remove(id);
        self.aliases.retain(|_, v| v != id);
    }

    /// Look up `id`, `id@version` or an alias. Without a version, the latest is returned.
    pub fn get(&self, key: &str) -> Option<Arc<dyn Generator>> {
        let (id, version) = match key.split_once('@') {
            Some((id, v)) => (id, v.parse::<u32>().ok()),
            None => (key, None),
        };
        let id = self.aliases.get(id).map(String::as_str).unwrap_or(id);
        let versions = self.generators.get(id)?;
        match version {
            Some(v) => versions.get(&v).cloned(),
            None => versions.values().next_back().cloned(),
        }
    }

    pub fn resolve(&self, key: &str) -> Result<Arc<dyn Generator>> {
        self.get(key).ok_or_else(|| {
            let mut msg = format!("unknown generator '{key}'");
            let suggestions = self.suggest(key);
            if !suggestions.is_empty() {
                msg.push_str(&format!("; did you mean {}?", suggestions.join(", ")));
            }
            Error::NotFound(msg)
        })
    }

    fn suggest(&self, key: &str) -> Vec<String> {
        let needle = key.split('@').next().unwrap_or(key).to_lowercase();
        let tail = needle.rsplit('.').next().unwrap_or(&needle).to_string();
        self.generators.keys().filter(|id| id.contains(&tail) || needle.contains(id.as_str())).take(5).cloned().collect()
    }

    /// Latest version of every generator.
    pub fn list(&self) -> Vec<Arc<dyn Generator>> {
        self.generators.values().filter_map(|v| v.values().next_back().cloned()).collect()
    }

    /// Every registered version.
    pub fn list_all_versions(&self) -> Vec<Arc<dyn Generator>> {
        self.generators.values().flat_map(|v| v.values().cloned()).collect()
    }

    pub fn descriptors(&self) -> Vec<GeneratorDescriptor> {
        self.list().iter().map(|g| g.descriptor().clone()).collect()
    }

    pub fn aliases(&self) -> &HashMap<String, String> {
        &self.aliases
    }

    pub fn len(&self) -> usize {
        self.generators.len()
    }

    pub fn is_empty(&self) -> bool {
        self.generators.is_empty()
    }
}
