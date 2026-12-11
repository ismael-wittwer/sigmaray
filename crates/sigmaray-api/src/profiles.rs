//! Shared storage for JSON profiles: built-ins compiled into the binary plus `{id}.json` files in a config folder.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;
use sigmaray_core::{Error, Result};

pub(crate) trait Profile: Serialize + DeserializeOwned + Clone {
    /// "export profile", "packing profile": used in messages.
    const KIND: &'static str;
    fn id(&self) -> &str;
    fn validate(&self) -> Result<()>;
    fn set_builtin(&mut self, builtin: bool);
}

pub(crate) fn config_dir(name: &str) -> PathBuf {
    directories::ProjectDirs::from("dev", "sigmaray", "sigmaray").map(|d| d.config_dir().join(name)).unwrap_or_else(|| PathBuf::from(".sigmaray").join(name))
}

/// File stems of custom profiles: lower-case letters, digits, `_` and `-`.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

pub(crate) fn builtins<T: Profile>(texts: &[&str]) -> Vec<T> {
    texts
        .iter()
        .map(|text| {
            let mut p: T = serde_json::from_str(text).unwrap_or_else(|e| panic!("a built-in {} is invalid: {e}", T::KIND));
            p.set_builtin(true);
            p
        })
        .collect()
}

/// `builtin` followed by the valid files in `dir`, plus `(file, error)` for the rest.
pub(crate) fn load_from<T: Profile>(builtin: Vec<T>, dir: &Path) -> (Vec<T>, Vec<(String, String)>) {
    let mut all = builtin;
    let mut errors = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return (all, errors) };
    let mut files: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    for file in files {
        let loaded = std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|text| serde_json::from_str::<T>(&text).map_err(|e| e.to_string())).and_then(|p| {
            p.validate().map_err(|e| e.to_string())?;
            if all.iter().any(|q| q.id() == p.id()) {
                return Err(format!("the id '{}' is already taken", p.id()));
            }
            Ok(p)
        });
        match loaded {
            Ok(p) => all.push(p),
            Err(e) => errors.push((file.display().to_string(), e)),
        }
    }
    (all, errors)
}

pub(crate) fn save_to<T: Profile>(builtin: &[T], dir: &Path, profile: &T) -> Result<PathBuf> {
    profile.validate()?;
    if builtin.iter().any(|p| p.id() == profile.id()) {
        return Err(Error::params(format!("'{}' is a built-in {}; save a copy under another id", profile.id(), T::KIND)));
    }
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}.json", profile.id()));
    let mut copy = profile.clone();
    copy.set_builtin(false);
    let mut text = serde_json::to_string_pretty(&copy).map_err(Error::other)?;
    text.push('\n');
    std::fs::write(&path, text)?;
    Ok(path)
}

pub(crate) fn delete_from<T: Profile>(builtin: &[T], dir: &Path, id: &str) -> Result<()> {
    if builtin.iter().any(|p| p.id() == id) {
        return Err(Error::params(format!("'{id}' is a built-in {} and can't be deleted", T::KIND)));
    }
    let path = dir.join(format!("{id}.json"));
    if !valid_id(id) || !path.is_file() {
        return Err(Error::NotFound(format!("{} '{id}'", T::KIND)));
    }
    std::fs::remove_file(path)?;
    Ok(())
}
