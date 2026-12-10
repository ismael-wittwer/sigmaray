//! Plugin discovery, installation, enable/disable and capability approvals.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sigmaray_core::{Error, Result};
use sigmaray_sdk::process::WireGenerator;
use sigmaray_sdk::{Capability, Generator, Registry};

use crate::declarative::load_generator;
use crate::manifest::{PLUGIN_FILE, PluginKind, PluginManifest};
use crate::process::ProcessPlugin;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    User,
    Project,
    /// Loaded straight from a path (`--plugin-dir`, `plugin test`).
    Dev,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PluginState {
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    approved: Vec<Capability>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StateFile {
    #[serde(default)]
    plugins: BTreeMap<String, PluginState>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstalledPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: PluginKind,
    pub description: String,
    pub license: String,
    pub dir: PathBuf,
    pub scope: Scope,
    pub enabled: bool,
    pub capabilities: Vec<Capability>,
    pub approved: Vec<Capability>,
    /// Declared capabilities the user has not approved yet; the plugin is not loaded until they are.
    pub pending_approval: Vec<Capability>,
    #[serde(skip)]
    pub manifest: PluginManifest,
}

#[derive(Debug, Default, Serialize)]
pub struct LoadReport {
    /// plugin id -> generator ids
    pub loaded: BTreeMap<String, Vec<String>>,
    /// plugin id -> reason
    pub skipped: BTreeMap<String, String>,
    pub errors: BTreeMap<String, String>,
}

pub struct PluginManager {
    pub user_dir: PathBuf,
    pub project_dir: Option<PathBuf>,
    state_path: PathBuf,
    cache_dir: PathBuf,
}

fn project_dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("dev", "sigmaray", "sigmaray")
}

impl PluginManager {
    pub fn new(user_dir: PathBuf, project_dir: Option<PathBuf>, state_path: PathBuf, cache_dir: PathBuf) -> Self {
        Self { user_dir, project_dir, state_path, cache_dir }
    }

    /// Default locations, overridable with `SIGMARAY_PLUGIN_DIR` and `SIGMARAY_CONFIG_DIR`.
    pub fn from_env() -> Self {
        let dirs = project_dirs();
        let user_dir = std::env::var_os("SIGMARAY_PLUGIN_DIR")
            .map(PathBuf::from)
            .or_else(|| dirs.as_ref().map(|d| d.data_dir().join("plugins")))
            .unwrap_or_else(|| PathBuf::from(".sigmaray/user-plugins"));
        let config_override = std::env::var_os("SIGMARAY_CONFIG_DIR").map(PathBuf::from);
        let config = config_override.clone().or_else(|| dirs.as_ref().map(|d| d.config_dir().to_path_buf())).unwrap_or_else(|| PathBuf::from(".sigmaray"));
        let cache_dir = match (&config_override, &dirs) {
            (None, Some(d)) => d.cache_dir().join("plugins"),
            _ => config.join("cache"),
        };
        let project_dir = std::env::current_dir().ok().map(|d| d.join(".sigmaray").join("plugins")).filter(|d| d.is_dir());
        Self::new(user_dir, project_dir, config.join("plugins.json"), cache_dir)
    }

    fn read_state(&self) -> StateFile {
        std::fs::read_to_string(&self.state_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn write_state(&self, s: &StateFile) -> Result<()> {
        if let Some(p) = self.state_path.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(&self.state_path, serde_json::to_string_pretty(s)?)?;
        Ok(())
    }

    fn describe(&self, dir: &Path, scope: Scope, state: &StateFile) -> Result<InstalledPlugin> {
        let manifest = PluginManifest::load(dir)?;
        let st = state.plugins.get(&manifest.plugin.id).cloned().unwrap_or(PluginState { enabled: scope != Scope::Project, approved: vec![] });
        let pending: Vec<Capability> = manifest.required_capabilities().iter().filter(|c| !st.approved.contains(c)).copied().collect();
        Ok(InstalledPlugin {
            id: manifest.plugin.id.clone(),
            name: manifest.plugin.name.clone(),
            version: manifest.plugin.version.clone(),
            kind: manifest.plugin.kind,
            description: manifest.plugin.description.clone(),
            license: manifest.plugin.license.clone(),
            dir: dir.to_path_buf(),
            scope,
            enabled: st.enabled,
            capabilities: manifest.required_capabilities(),
            approved: st.approved,
            pending_approval: pending,
            manifest,
        })
    }

    /// Every plugin folder in the user and project plugin directories.
    pub fn discover(&self) -> (Vec<InstalledPlugin>, Vec<(PathBuf, Error)>) {
        let state = self.read_state();
        let mut found = vec![];
        let mut errors = vec![];
        let roots = [(Some(self.user_dir.clone()), Scope::User), (self.project_dir.clone(), Scope::Project)];
        for (root, scope) in roots {
            let Some(root) = root else { continue };
            let Ok(entries) = std::fs::read_dir(&root) else { continue };
            let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.join(PLUGIN_FILE).is_file()).collect();
            dirs.sort();
            for d in dirs {
                match self.describe(&d, scope, &state) {
                    Ok(p) => found.push(p),
                    Err(e) => errors.push((d, e)),
                }
            }
        }
        (found, errors)
    }

    pub fn get(&self, id: &str) -> Result<InstalledPlugin> {
        self.discover().0.into_iter().find(|p| p.id == id).ok_or_else(|| Error::NotFound(format!("plugin '{id}' is not installed")))
    }

    /// Copy a plugin folder into the user (or project) plugin directory.
    pub fn install(&self, src: &Path, project: bool, approve: &[Capability], build: bool) -> Result<InstalledPlugin> {
        let manifest = PluginManifest::load(src)?;
        if build {
            let cmd = manifest.process.as_ref().and_then(|p| p.build.clone()).or_else(|| manifest.wasm.as_ref().and_then(|w| w.build.clone()));
            if let Some(cmd) = cmd {
                run_shell(&cmd, src)?;
            }
        }
        let root = if project { std::env::current_dir()?.join(".sigmaray").join("plugins") } else { self.user_dir.clone() };
        let dest = root.join(&manifest.plugin.id);
        if dest.exists() {
            std::fs::remove_dir_all(&dest)?;
        }
        copy_dir(src, &dest)?;
        for rel in manifest.process.as_ref().map(|p| p.command.as_str()).into_iter().chain(manifest.wasm.as_ref().map(|w| w.component.as_str())) {
            bundle_artifact(src, &dest, rel)?;
        }
        let mut state = self.read_state();
        let entry = state.plugins.entry(manifest.plugin.id.clone()).or_default();
        entry.enabled = true;
        for c in approve {
            if manifest.required_capabilities().contains(c) && !entry.approved.contains(c) {
                entry.approved.push(*c);
            }
        }
        self.write_state(&state)?;
        let _ = std::fs::remove_file(self.cache_path(&manifest.plugin.id));
        self.describe(&dest, if project { Scope::Project } else { Scope::User }, &state)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let p = self.get(id)?;
        std::fs::remove_dir_all(&p.dir)?;
        let mut state = self.read_state();
        state.plugins.remove(id);
        self.write_state(&state)?;
        let _ = std::fs::remove_file(self.cache_path(id));
        Ok(())
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        self.get(id)?;
        let mut state = self.read_state();
        state.plugins.entry(id.to_string()).or_default().enabled = enabled;
        self.write_state(&state)
    }

    pub fn approve(&self, id: &str, caps: &[Capability]) -> Result<InstalledPlugin> {
        let p = self.get(id)?;
        let mut state = self.read_state();
        let entry = state.plugins.entry(id.to_string()).or_insert(PluginState { enabled: true, approved: vec![] });
        for c in caps {
            if !p.capabilities.contains(c) {
                return Err(Error::params(format!("plugin '{id}' does not declare capability '{}'", cap_str(*c))));
            }
            if !entry.approved.contains(c) {
                entry.approved.push(*c);
            }
        }
        self.write_state(&state)?;
        self.get(id)
    }

    /// Load every enabled plugin whose capabilities are all approved.
    pub fn load_into(&self, registry: &mut Registry) -> LoadReport {
        let mut report = LoadReport::default();
        let (plugins, errors) = self.discover();
        for (dir, e) in errors {
            report.errors.insert(dir.display().to_string(), e.to_string());
        }
        for p in plugins {
            if !p.enabled {
                report.skipped.insert(p.id.clone(), "disabled".into());
                continue;
            }
            if !p.pending_approval.is_empty() {
                let caps: Vec<&str> = p.pending_approval.iter().map(|c| cap_str(*c)).collect();
                report.skipped.insert(p.id.clone(), format!("capabilities not approved: {} (run `sigmaray plugin approve {} --all`)", caps.join(", "), p.id));
                continue;
            }
            match self.load_plugin(&p, registry) {
                Ok(ids) => {
                    report.loaded.insert(p.id.clone(), ids);
                }
                Err(e) => {
                    report.errors.insert(p.id.clone(), e.to_string());
                }
            }
        }
        report
    }

    /// Instantiate a plugin's generators and add them to the registry. Plugins may override
    /// built-ins by registering a higher version of the same id.
    pub fn load_plugin(&self, p: &InstalledPlugin, registry: &mut Registry) -> Result<Vec<String>> {
        let gens = self.instantiate(p)?;
        let mut ids = vec![];
        for g in gens {
            let d = g.descriptor();
            if let Some(c) = d.capabilities.iter().find(|c| !p.capabilities.contains(c)) {
                return Err(Error::input(format!("generator '{}' needs capability '{}' which plugin '{}' does not declare", d.id, cap_str(*c), p.id)));
            }
            ids.push(d.versioned_id());
            registry.register(g)?;
        }
        Ok(ids)
    }

    pub fn instantiate(&self, p: &InstalledPlugin) -> Result<Vec<Arc<dyn Generator>>> {
        let m = &p.manifest;
        match m.plugin.kind {
            PluginKind::Declarative => {
                let files = m.generator_files(&p.dir);
                if files.is_empty() {
                    return Err(Error::input(format!("plugin '{}' has no generator.toml files", p.id)));
                }
                files.iter().map(|f| load_generator(f, &p.id, &m.plugin.capabilities)).collect()
            }
            PluginKind::Process => {
                let section = m.process.clone().expect("validated");
                let plugin = ProcessPlugin::new(&p.id, &p.dir, section.clone());
                let described = self.cached_describe(p, &section.command, &|| plugin.describe())?;
                Ok(plugin.generators(described))
            }
            PluginKind::Wasm => {
                let file = m.wasm.as_ref().map(|w| w.component.clone()).unwrap_or_default();
                crate::wasm::load(p, &|describe| self.cached_describe(p, &file, describe))
            }
        }
    }

    /// Generator descriptions are cached per plugin and invalidated when the manifest or the
    /// executable changes, so startup does not have to launch every plugin.
    fn cached_describe(&self, p: &InstalledPlugin, file: &str, describe: &dyn Fn() -> Result<Vec<WireGenerator>>) -> Result<Vec<WireGenerator>> {
        let fingerprint = fingerprint(&p.dir, file);
        let cache = self.cache_path(&p.id);
        let cached: Option<Vec<WireGenerator>> = std::fs::read_to_string(&cache)
            .ok()
            .and_then(|t| serde_json::from_str::<Json>(&t).ok())
            .filter(|v| v["fingerprint"] == json!(fingerprint))
            .and_then(|v| serde_json::from_value(v["generators"].clone()).ok());
        if let Some(c) = cached {
            return Ok(c);
        }
        let d = describe()?;
        if let Some(parent) = cache.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&cache, json!({ "fingerprint": fingerprint, "generators": d }).to_string());
        Ok(d)
    }

    fn cache_path(&self, id: &str) -> PathBuf {
        self.cache_dir.join(format!("{id}.json"))
    }

    /// Load installed plugins plus development folders (`--plugin-dir`, granted all capabilities).
    pub fn load_all(&self, registry: &mut Registry, dev_dirs: &[PathBuf]) -> LoadReport {
        let mut report = if std::env::var_os("SIGMARAY_NO_PLUGINS").is_some() { LoadReport::default() } else { self.load_into(registry) };
        for dir in dev_dirs {
            let res = self.load_dev(dir).and_then(|p| self.load_plugin(&p, registry).map(|ids| (p.id, ids)));
            match res {
                Ok((id, ids)) => {
                    report.loaded.insert(id, ids);
                }
                Err(e) => {
                    report.errors.insert(dir.display().to_string(), e.to_string());
                }
            }
        }
        report
    }

    /// Load a plugin folder directly (development and `plugin test`); all capabilities are granted.
    pub fn load_dev(&self, dir: &Path) -> Result<InstalledPlugin> {
        let manifest = PluginManifest::load(dir)?;
        Ok(InstalledPlugin {
            id: manifest.plugin.id.clone(),
            name: manifest.plugin.name.clone(),
            version: manifest.plugin.version.clone(),
            kind: manifest.plugin.kind,
            description: manifest.plugin.description.clone(),
            license: manifest.plugin.license.clone(),
            dir: dir.to_path_buf(),
            scope: Scope::Dev,
            enabled: true,
            capabilities: manifest.required_capabilities(),
            approved: manifest.required_capabilities(),
            pending_approval: vec![],
            manifest,
        })
    }
}

pub fn cap_str(c: Capability) -> &'static str {
    match c {
        Capability::Gpu => "gpu",
        Capability::AiLocal => "ai-local",
        Capability::Network => "network",
        Capability::Filesystem => "filesystem",
    }
}

fn fingerprint(dir: &Path, command: &str) -> String {
    let stamp = |p: &Path| {
        std::fs::metadata(p)
            .ok()
            .map(|m| format!("{}:{}", m.len(), m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis()).unwrap_or(0)))
            .unwrap_or_default()
    };
    let artifact = crate::process::resolve_artifact(dir, command).map(|p| stamp(&p)).unwrap_or_default();
    format!("{}|{}", stamp(&dir.join(PLUGIN_FILE)), artifact)
}

/// Copy a build output that lives outside the plugin folder (e.g. under `$CARGO_TARGET_DIR`) to
/// where the manifest expects it, so installed plugins are self-contained.
fn bundle_artifact(src: &Path, dest: &Path, rel: &str) -> Result<()> {
    let Some(found) = crate::process::resolve_artifact(src, rel) else { return Ok(()) };
    if found.starts_with(src) {
        return Ok(());
    }
    let mut to = dest.join(rel);
    if let Some(ext) = found.extension().filter(|_| to.extension().is_none()) {
        to.set_extension(ext);
    }
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::copy(&found, &to)?;
    Ok(())
}

fn run_shell(cmd: &str, dir: &Path) -> Result<()> {
    let status = if cfg!(windows) {
        std::process::Command::new("cmd").args(["/C", cmd]).current_dir(dir).status()
    } else {
        std::process::Command::new("sh").args(["-c", cmd]).current_dir(dir).status()
    }?;
    if !status.success() {
        return Err(Error::other(format!("build command failed ({status}): {cmd}")));
    }
    Ok(())
}

fn copy_dir(src: &Path, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let name = e.file_name();
        let n = name.to_string_lossy();
        let path = e.path();
        if path.is_dir() {
            if n == ".git" || n == "node_modules" || n == "__pycache__" {
                continue;
            }
            // Keep build outputs a plugin references (e.g. target/release/<bin>), skip the rest of target/.
            if n == "target" {
                for sub in ["release", "wasm32-wasip2/release"] {
                    let s = path.join(sub);
                    if s.is_dir() {
                        for f in std::fs::read_dir(&s)?.flatten().filter(|f| f.path().is_file()) {
                            let to = dest.join("target").join(sub);
                            std::fs::create_dir_all(&to)?;
                            std::fs::copy(f.path(), to.join(f.file_name()))?;
                        }
                    }
                }
                continue;
            }
            copy_dir(&path, &dest.join(&name))?;
        } else {
            std::fs::copy(&path, dest.join(&name))?;
        }
    }
    Ok(())
}
