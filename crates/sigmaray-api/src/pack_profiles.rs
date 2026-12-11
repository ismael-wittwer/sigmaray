//! Packing profiles: which map goes into each channel of a packed texture.
//!
//! Export profiles name one by id in `pack`. The built-ins (`pack-profiles/*.json`) share their ids with the
//! `pack.channels` presets; custom profiles live as `{id}.json` in [`user_pack_profiles_dir`] and run as the
//! `custom` preset with their channels as the `layout`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sigmaray_core::{Error, Result};

use crate::presets::export_presets;
use crate::profiles::{Profile, builtins, config_dir, delete_from, load_from, save_to, valid_id};

/// What a channel can hold: a map, the HDRP detail mask, or a constant.
pub const PACK_SOURCES: [&str; 8] = ["ao", "roughness", "metallic", "detail_mask", "height", "cavity", "curvature", "constant"];

const BUILTIN: [&str; 5] = [
    include_str!("../pack-profiles/unreal_orm.json"),
    include_str!("../pack-profiles/gltf_orm.json"),
    include_str!("../pack-profiles/godot_orm.json"),
    include_str!("../pack-profiles/unity_hdrp_mask.json"),
    include_str!("../pack-profiles/unity_urp_metallic.json"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// R, G, B and optionally A, in order.
    pub channels: Vec<PackChannel>,
    /// Set by the loader, never read from files.
    #[serde(default, skip_deserializing)]
    pub builtin: bool,
}

/// One channel, in the same shape as a `pack.channels` layout entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackChannel {
    /// One of [`PACK_SOURCES`].
    pub source: String,
    /// Write 1 - value, e.g. smoothness from roughness.
    #[serde(default)]
    pub invert: bool,
    /// The value of a constant channel.
    #[serde(default)]
    pub value: f32,
}

impl PackProfile {
    pub fn validate(&self) -> Result<()> {
        let bad = |msg: String| Err(Error::params(format!("packing profile '{}': {msg}", self.id)));
        if !valid_id(&self.id) {
            return bad("the id may only use lower-case letters, digits, '_' and '-'".into());
        }
        if self.name.trim().is_empty() {
            return bad("the name is empty".into());
        }
        if self.channels.is_empty() || self.channels.len() > 4 {
            return bad(format!("it has {} channels; a texture holds 1 to 4 (R, G, B, A)", self.channels.len()));
        }
        for (c, name) in self.channels.iter().zip(["R", "G", "B", "A"]) {
            if !PACK_SOURCES.contains(&c.source.as_str()) {
                return bad(format!("{name} reads '{}' (expected one of {})", c.source, PACK_SOURCES.join(", ")));
            }
            if !(0.0..=1.0).contains(&c.value) {
                return bad(format!("the {name} value {} is outside 0 to 1", c.value));
            }
        }
        if self.channels.iter().all(|c| c.source == "constant") {
            return bad("every channel is a constant; pack at least one map".into());
        }
        Ok(())
    }
}

impl Profile for PackProfile {
    const KIND: &'static str = "packing profile";

    fn id(&self) -> &str {
        &self.id
    }

    fn validate(&self) -> Result<()> {
        PackProfile::validate(self)
    }

    fn set_builtin(&mut self, builtin: bool) {
        self.builtin = builtin;
    }
}

/// Layouts that ship with Sigmaray, one per `pack.channels` preset.
pub fn builtin_pack_profiles() -> Vec<PackProfile> {
    builtins(&BUILTIN)
}

/// Where custom packing profiles are stored.
pub fn user_pack_profiles_dir() -> PathBuf {
    config_dir("pack-profiles")
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PackProfileReport {
    pub profiles: Vec<PackProfile>,
    /// `(file, error)` for custom profiles that could not be loaded.
    pub errors: Vec<(String, String)>,
}

/// Built-in profiles followed by the custom ones in [`user_pack_profiles_dir`].
pub fn load_pack_profiles() -> PackProfileReport {
    load_pack_profiles_from(&user_pack_profiles_dir())
}

/// Every packing profile; custom files that fail to load are left out.
pub fn pack_profiles() -> Vec<PackProfile> {
    load_pack_profiles().profiles
}

pub fn load_pack_profiles_from(dir: &Path) -> PackProfileReport {
    let (profiles, errors) = load_from(builtin_pack_profiles(), dir);
    PackProfileReport { profiles, errors }
}

/// Write a custom profile to [`user_pack_profiles_dir`], replacing one with the same id.
pub fn save_user_pack_profile(profile: &PackProfile) -> Result<PathBuf> {
    save_pack_profile_to(&user_pack_profiles_dir(), profile)
}

pub fn save_pack_profile_to(dir: &Path, profile: &PackProfile) -> Result<PathBuf> {
    save_to(&builtin_pack_profiles(), dir, profile)
}

/// Delete a custom profile, unless an export profile still packs with it.
pub fn delete_user_pack_profile(id: &str) -> Result<()> {
    let users: Vec<String> = export_presets().into_iter().filter(|p| p.pack.as_deref() == Some(id)).map(|p| p.name).collect();
    if !users.is_empty() {
        return Err(Error::params(format!("packing profile '{id}' is used by {}; pick another packing there first", users.join(", "))));
    }
    delete_pack_profile_from(&user_pack_profiles_dir(), id)
}

pub fn delete_pack_profile_from(dir: &Path, id: &str) -> Result<()> {
    delete_from(&builtin_pack_profiles(), dir, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigmaray_sdk::prelude::*;

    #[test]
    fn builtin_profiles_are_valid() {
        let all = builtin_pack_profiles();
        assert_eq!(all.len(), BUILTIN.len());
        for p in &all {
            p.validate().unwrap();
            assert!(p.builtin);
        }
    }

    /// Each built-in layout, run as a custom layout, packs exactly like the preset of the same id.
    #[test]
    fn builtin_layouts_match_the_op_presets() {
        let img = |v: f32| Image::filled(2, 2, 1, &[v]);
        let inputs = || Ports::new().with("ao", img(0.1)).with("roughness", img(0.3)).with("metallic", img(0.7));
        let g = sigmaray_sdk::Typed::new(sigmaray_ops::pack::PackChannels);
        let run = |params: serde_json::Value| sigmaray_sdk::Generator::run(&g, &mut RunContext::new(), inputs(), params).unwrap().image("packed").unwrap().pixel(0, 0).to_vec();
        for p in builtin_pack_profiles() {
            let preset = run(serde_json::json!({ "preset": p.id }));
            let layout = run(serde_json::json!({ "preset": "custom", "layout": p.channels }));
            assert_eq!(preset, layout, "{}", p.id);
        }
    }

    #[test]
    fn custom_profiles_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = builtin_pack_profiles().into_iter().find(|p| p.id == "unity_hdrp_mask").unwrap();
        p.id = "studio_mask".into();
        p.name = "Studio mask".into();
        p.channels[2] = PackChannel { source: "cavity".into(), invert: false, value: 0.0 };
        save_pack_profile_to(dir.path(), &p).unwrap();

        let report = load_pack_profiles_from(dir.path());
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let loaded = report.profiles.iter().find(|q| q.id == "studio_mask").unwrap();
        assert!(!loaded.builtin);
        assert_eq!(loaded.channels, p.channels);

        delete_pack_profile_from(dir.path(), "studio_mask").unwrap();
        assert!(load_pack_profiles_from(dir.path()).profiles.iter().all(|q| q.id != "studio_mask"));
    }

    #[test]
    fn rejects_bad_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = builtin_pack_profiles().into_iter().find(|p| p.id == "unreal_orm").unwrap();
        assert!(save_pack_profile_to(dir.path(), &p).is_err(), "built-in ids are reserved");
        p.id = "mine".into();
        p.channels[0].source = "albedo".into();
        assert!(save_pack_profile_to(dir.path(), &p).is_err(), "unknown source");
        p.channels = vec![PackChannel { source: "constant".into(), invert: false, value: 1.0 }; 3];
        assert!(save_pack_profile_to(dir.path(), &p).is_err(), "nothing packed");
        p.channels = vec![PackChannel { source: "ao".into(), invert: false, value: 0.0 }; 5];
        assert!(save_pack_profile_to(dir.path(), &p).is_err(), "too many channels");
    }
}
