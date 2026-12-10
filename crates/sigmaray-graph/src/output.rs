use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sigmaray_core::{BitDepth, Error, Image, Result};
use sigmaray_io::{ImageFormat, SaveOptions, save_image};

/// What to do when an output file already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Overwrite {
    /// Fail with `output_exists` (safe default for agents).
    #[default]
    Error,
    Replace,
    Skip,
}

impl std::str::FromStr for Overwrite {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "error" => Ok(Self::Error),
            "replace" | "always" => Ok(Self::Replace),
            "skip" | "never" => Ok(Self::Skip),
            _ => Err(format!("unknown overwrite policy '{s}' (expected error, replace or skip)")),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct WrittenFile {
    pub from: String,
    pub path: String,
    pub kind: String,
    pub color_space: String,
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub bit_depth: BitDepth,
    pub sha256: String,
    pub skipped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidecar: Option<String>,
}

/// Expand `{name}`, `{node}`, `{port}`, `{kind}` and `{ext}` placeholders.
pub fn output_path(template: &str, name: &str, node: &str, port: &str, kind: &str, ext: &str) -> String {
    template.replace("{name}", name).replace("{node}", node).replace("{port}", port).replace("{kind}", kind).replace("{ext}", ext)
}

/// Write one image output, honouring the overwrite policy. Writes a JSON sidecar when metadata is given.
pub fn write_image_output(img: &Image, path: &Path, from: &str, bit_depth: Option<BitDepth>, overwrite: Overwrite, metadata: Option<&serde_json::Value>) -> Result<WrittenFile> {
    let format = ImageFormat::from_path(path)?;
    let depth = format.supported_depth(bit_depth.unwrap_or_else(|| img.kind.default_bit_depth()));
    let mut written = WrittenFile {
        from: from.to_string(),
        path: path.display().to_string(),
        kind: img.kind.to_string(),
        color_space: serde_json::to_value(img.color_space.file_encoding()).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default(),
        width: img.width(),
        height: img.height(),
        channels: img.channels(),
        bit_depth: depth,
        sha256: String::new(),
        skipped: false,
        sidecar: None,
    };
    if path.exists() {
        match overwrite {
            Overwrite::Error => return Err(Error::OutputExists(path.display().to_string())),
            Overwrite::Skip => {
                written.skipped = true;
                return Ok(written);
            }
            Overwrite::Replace => {}
        }
    }
    save_image(img, path, SaveOptions { bit_depth: Some(depth), quality: 95 })?;
    written.sha256 = file_sha256(path)?;
    if let Some(meta) = metadata {
        let side: PathBuf = path.with_extension("json");
        std::fs::write(&side, serde_json::to_vec_pretty(meta).unwrap_or_default())?;
        written.sidecar = Some(side.display().to_string());
    }
    Ok(written)
}

pub fn file_sha256(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path)?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}
