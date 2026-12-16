use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{BitDepth, ColorSpace};

/// Semantic meaning of an image. Drives color handling, default file formats and GUI display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum MapKind {
    #[default]
    Generic,
    BaseColor,
    Albedo,
    Height,
    Displacement,
    Normal,
    ObjectNormal,
    BentNormal,
    AmbientOcclusion,
    Roughness,
    Metallic,
    Specular,
    Cavity,
    Curvature,
    Thickness,
    Position,
    MaterialId,
    VertexColor,
    Mask,
    Packed,
    SeamError,
    Depth,
    // A sky or environment map (equirectangular, cube map, mirror ball or angular map). A doc
    // comment here would turn the JSON schema's plain `enum` into a `oneOf`.
    Environment,
}

impl MapKind {
    pub const ALL: &'static [MapKind] = &[
        MapKind::Generic,
        MapKind::BaseColor,
        MapKind::Albedo,
        MapKind::Height,
        MapKind::Displacement,
        MapKind::Normal,
        MapKind::ObjectNormal,
        MapKind::BentNormal,
        MapKind::AmbientOcclusion,
        MapKind::Roughness,
        MapKind::Metallic,
        MapKind::Specular,
        MapKind::Cavity,
        MapKind::Curvature,
        MapKind::Thickness,
        MapKind::Position,
        MapKind::MaterialId,
        MapKind::VertexColor,
        MapKind::Mask,
        MapKind::Packed,
        MapKind::SeamError,
        MapKind::Depth,
        MapKind::Environment,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            MapKind::Generic => "generic",
            MapKind::BaseColor => "base_color",
            MapKind::Albedo => "albedo",
            MapKind::Height => "height",
            MapKind::Displacement => "displacement",
            MapKind::Normal => "normal",
            MapKind::ObjectNormal => "object_normal",
            MapKind::BentNormal => "bent_normal",
            MapKind::AmbientOcclusion => "ambient_occlusion",
            MapKind::Roughness => "roughness",
            MapKind::Metallic => "metallic",
            MapKind::Specular => "specular",
            MapKind::Cavity => "cavity",
            MapKind::Curvature => "curvature",
            MapKind::Thickness => "thickness",
            MapKind::Position => "position",
            MapKind::MaterialId => "material_id",
            MapKind::VertexColor => "vertex_color",
            MapKind::Mask => "mask",
            MapKind::Packed => "packed",
            MapKind::SeamError => "seam_error",
            MapKind::Depth => "depth",
            MapKind::Environment => "environment",
        }
    }

    /// Whether the map stores color (and thus is sRGB-encoded in 8/16-bit files).
    pub fn is_color(self) -> bool {
        matches!(self, MapKind::BaseColor | MapKind::Albedo | MapKind::VertexColor | MapKind::MaterialId | MapKind::Environment)
    }

    pub fn color_space(self) -> ColorSpace {
        if self.is_color() { ColorSpace::Linear } else { ColorSpace::NonColor }
    }

    /// Bit depth that preserves the map's precision when exporting.
    pub fn default_bit_depth(self) -> BitDepth {
        match self {
            MapKind::Height | MapKind::Normal | MapKind::ObjectNormal | MapKind::BentNormal => BitDepth::U16,
            MapKind::Displacement | MapKind::Position | MapKind::Depth | MapKind::Environment => BitDepth::F32,
            _ => BitDepth::U8,
        }
    }

    pub fn default_extension(self) -> &'static str {
        match self.default_bit_depth() {
            BitDepth::F32 => "exr",
            _ => "png",
        }
    }
}

impl std::fmt::Display for MapKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for MapKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        MapKind::ALL.iter().copied().find(|k| k.as_str() == s).ok_or_else(|| format!("unknown map kind '{s}'"))
    }
}
