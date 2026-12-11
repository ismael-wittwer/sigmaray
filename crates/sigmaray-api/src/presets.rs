//! Export profiles: file names, image format, normal-map convention and channel packing per target engine.
//!
//! Built-in profiles are JSON files compiled into the binary (`presets/*.json`); custom profiles use the
//! same format and live as `{id}.json` in [`user_presets_dir`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sigmaray_core::{BitDepth, Error, Result};
use sigmaray_io::ImageFormat;

use crate::pack_profiles::pack_profiles;
use crate::profiles::{Profile, builtins, config_dir, delete_from, load_from, save_to, valid_id};

/// Logical maps a profile can name.
pub const PRESET_MAPS: [&str; 10] = ["albedo", "height", "normal", "ao", "roughness", "metallic", "displacement", "cavity", "curvature", "packed"];

const BUILTIN: [&str; 7] = [
    include_str!("../presets/unreal.json"),
    include_str!("../presets/unity_hdrp.json"),
    include_str!("../presets/unity_urp.json"),
    include_str!("../presets/godot.json"),
    include_str!("../presets/gltf.json"),
    include_str!("../presets/blender.json"),
    include_str!("../presets/separate.json"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NormalFormat {
    /// Green up.
    #[default]
    OpenGl,
    /// Green down.
    DirectX,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportPreset {
    /// File stem of a custom profile: lower-case letters, digits, `_` and `-`.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub normal_format: NormalFormat,
    /// `pack.channels` preset for the packed texture, if the engine uses one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<String>,
    /// File name without extension. `{suffix}` is the map's suffix, `{name}` the material name and `{map}` the map id.
    #[serde(default = "default_naming")]
    pub naming: String,
    /// Image format for maps that don't set their own.
    #[serde(default = "default_format")]
    pub format: ImageFormat,
    /// Per-map overrides; maps without an entry use their id as the suffix.
    #[serde(default)]
    pub maps: BTreeMap<String, PresetMap>,
    /// Set by the loader, never read from files.
    #[serde(default, skip_deserializing)]
    pub builtin: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PresetMap {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ImageFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<BitDepth>,
    /// Turn the map on or off when the profile is picked. Unset leaves the user's choice, except for the
    /// packed sources, which default to off when the profile packs and on when it doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export: Option<bool>,
}

fn default_naming() -> String {
    "{name}_{suffix}".into()
}

fn default_format() -> ImageFormat {
    ImageFormat::Png
}

impl ExportPreset {
    /// The output path template for `map`, with `{name}` left for the recipe runner to fill in.
    pub fn file_name(&self, map: &str) -> String {
        let entry = self.maps.get(map);
        let suffix = entry.and_then(|m| m.suffix.as_deref()).unwrap_or(map);
        let format = entry.and_then(|m| m.format).unwrap_or(self.format);
        format!("{}.{}", self.naming.replace("{suffix}", suffix).replace("{map}", map), format.extension())
    }

    pub fn validate(&self) -> Result<()> {
        let bad = |msg: String| Err(Error::params(format!("export profile '{}': {msg}", self.id)));
        if !valid_id(&self.id) {
            return bad("the id may only use lower-case letters, digits, '_' and '-'".into());
        }
        if self.name.trim().is_empty() {
            return bad("the name is empty".into());
        }
        if self.pack.as_deref().is_some_and(|p| !valid_id(p)) {
            return bad(format!("'{}' is not a packing profile id", self.pack.as_deref().unwrap_or_default()));
        }
        if !self.naming.contains("{suffix}") && !self.naming.contains("{map}") {
            return bad("the naming pattern needs {suffix} or {map}, or every map would get the same file name".into());
        }
        for (map, entry) in &self.maps {
            if !PRESET_MAPS.contains(&map.as_str()) {
                return bad(format!("unknown map '{map}' (expected one of {})", PRESET_MAPS.join(", ")));
            }
            if entry.suffix.as_deref().is_some_and(|s| s.trim().is_empty()) {
                return bad(format!("the suffix of '{map}' is empty"));
            }
        }
        let mut seen = BTreeMap::new();
        for map in PRESET_MAPS {
            let file = self.file_name(map);
            if file.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')) {
                return bad(format!("'{file}' is not a valid file name"));
            }
            if let Some(other) = seen.insert(file.clone(), map) {
                return bad(format!("'{other}' and '{map}' would both be written to {file}"));
            }
        }
        Ok(())
    }
}

/// Profiles that ship with Sigmaray.
pub fn builtin_presets() -> Vec<ExportPreset> {
    builtins(&BUILTIN)
}

/// Where custom profiles are stored.
pub fn user_presets_dir() -> PathBuf {
    config_dir("export-profiles")
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PresetReport {
    pub presets: Vec<ExportPreset>,
    /// `(file, error)` for custom profiles that could not be loaded.
    pub errors: Vec<(String, String)>,
}

/// Built-in profiles followed by the custom ones in [`user_presets_dir`].
pub fn load_export_presets() -> PresetReport {
    load_presets_from(&user_presets_dir())
}

/// Every profile; custom files that fail to load are left out.
pub fn export_presets() -> Vec<ExportPreset> {
    load_export_presets().presets
}

pub fn load_presets_from(dir: &Path) -> PresetReport {
    let (presets, errors) = load_from(builtin_presets(), dir);
    PresetReport { presets, errors }
}

/// Write a custom profile to [`user_presets_dir`], replacing one with the same id.
pub fn save_user_preset(preset: &ExportPreset) -> Result<PathBuf> {
    if let Some(pack) = &preset.pack
        && !pack_profiles().iter().any(|p| &p.id == pack)
    {
        return Err(Error::params(format!("export profile '{}': there is no packing profile '{pack}'", preset.id)));
    }
    save_preset_to(&user_presets_dir(), preset)
}

pub fn save_preset_to(dir: &Path, preset: &ExportPreset) -> Result<PathBuf> {
    save_to(&builtin_presets(), dir, preset)
}

pub fn delete_user_preset(id: &str) -> Result<()> {
    delete_preset_from(&user_presets_dir(), id)
}

pub fn delete_preset_from(dir: &Path, id: &str) -> Result<()> {
    delete_from(&builtin_presets(), dir, id)
}

impl Profile for ExportPreset {
    const KIND: &'static str = "export profile";

    fn id(&self) -> &str {
        &self.id
    }

    fn validate(&self) -> Result<()> {
        ExportPreset::validate(self)
    }

    fn set_builtin(&mut self, builtin: bool) {
        self.builtin = builtin;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_profiles_are_valid() {
        let all = builtin_presets();
        assert_eq!(all.len(), BUILTIN.len());
        for p in &all {
            p.validate().unwrap();
            assert!(p.builtin);
        }
    }

    #[test]
    fn file_names_follow_the_profile() {
        let all = builtin_presets();
        let get = |id: &str| all.iter().find(|p| p.id == id).unwrap();
        assert_eq!(get("unreal").file_name("albedo"), "T_{name}_BC.png");
        assert_eq!(get("unreal").file_name("cavity"), "T_{name}_cavity.png");
        assert_eq!(get("blender").file_name("displacement"), "{name}_Displacement.exr");
        assert_eq!(get("separate").file_name("roughness"), "{name}_roughness.png");
        assert_eq!(get("unreal").normal_format, NormalFormat::DirectX);
    }

    #[test]
    fn custom_profiles_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = builtin_presets().into_iter().find(|p| p.id == "unreal").unwrap();
        p.id = "studio".into();
        p.name = "Studio".into();
        p.format = ImageFormat::Tga;
        p.normal_format = NormalFormat::OpenGl;
        p.maps.entry("normal".into()).or_default().suffix = Some("Nrm".into());
        save_preset_to(dir.path(), &p).unwrap();

        let report = load_presets_from(dir.path());
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let loaded = report.presets.iter().find(|q| q.id == "studio").unwrap();
        assert!(!loaded.builtin);
        assert_eq!(loaded.file_name("normal"), "T_{name}_Nrm.tga");
        assert_eq!(loaded.normal_format, NormalFormat::OpenGl);

        delete_preset_from(dir.path(), "studio").unwrap();
        assert!(load_presets_from(dir.path()).presets.iter().all(|q| q.id != "studio"));
    }

    #[test]
    fn rejects_bad_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = builtin_presets().into_iter().find(|p| p.id == "separate").unwrap();
        assert!(save_preset_to(dir.path(), &p).is_err(), "built-in ids are reserved");
        p.id = "flat".into();
        p.naming = "{name}".into();
        assert!(save_preset_to(dir.path(), &p).is_err(), "every map would share one file");
        p.naming = "{name}_{suffix}".into();
        p.maps.insert("albedo".into(), PresetMap { suffix: Some("normal".into()), ..Default::default() });
        assert!(save_preset_to(dir.path(), &p).is_err(), "albedo collides with normal");

        std::fs::write(dir.path().join("broken.json"), "{ \"id\": ").unwrap();
        assert_eq!(load_presets_from(dir.path()).errors.len(), 1);
    }
}
