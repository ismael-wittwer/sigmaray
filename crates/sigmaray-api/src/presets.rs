//! Export presets: file names, normal-map convention and channel packing per target engine.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ExportPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// `opengl` (green up) or `directx` (green down).
    pub normal_format: &'static str,
    /// `pack.channels` preset for the packed texture, if the engine uses one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pack: Option<&'static str>,
    /// Files to write; maps without an entry fall back to `{name}_{map}.png`.
    pub files: Vec<PresetFile>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PresetFile {
    /// Logical map: albedo, height, normal, ao, roughness, metallic, displacement, cavity, curvature or packed.
    pub map: &'static str,
    /// File name with `{name}` for the material name, including the extension.
    pub path: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<u8>,
}

const fn file(map: &'static str, path: &'static str) -> PresetFile {
    PresetFile { map, path, bit_depth: None }
}

const fn file16(map: &'static str, path: &'static str) -> PresetFile {
    PresetFile { map, path, bit_depth: Some(16) }
}

pub fn export_presets() -> Vec<ExportPreset> {
    vec![
        ExportPreset {
            id: "unreal",
            name: "Unreal Engine",
            description: "DirectX normals and an occlusion/roughness/metallic texture, named with the T_ prefix.",
            normal_format: "directx",
            pack: Some("unreal_orm"),
            files: vec![
                file("albedo", "T_{name}_BC.png"),
                file("normal", "T_{name}_N.png"),
                file("packed", "T_{name}_ORM.png"),
                file16("height", "T_{name}_H.png"),
                file16("displacement", "T_{name}_D.png"),
            ],
        },
        ExportPreset {
            id: "unity_hdrp",
            name: "Unity HDRP",
            description: "OpenGL normals and a mask map (metallic, occlusion, detail, smoothness).",
            normal_format: "opengl",
            pack: Some("unity_hdrp_mask"),
            files: vec![file("albedo", "{name}_BaseMap.png"), file("normal", "{name}_Normal.png"), file("packed", "{name}_MaskMap.png"), file16("height", "{name}_Height.png")],
        },
        ExportPreset {
            id: "unity_urp",
            name: "Unity URP",
            description: "OpenGL normals, a metallic/smoothness texture and a separate occlusion map.",
            normal_format: "opengl",
            pack: Some("unity_urp_metallic"),
            files: vec![
                file("albedo", "{name}_BaseMap.png"),
                file("normal", "{name}_Normal.png"),
                file("packed", "{name}_MetallicSmoothness.png"),
                file("ao", "{name}_Occlusion.png"),
                file16("height", "{name}_Height.png"),
            ],
        },
        ExportPreset {
            id: "godot",
            name: "Godot",
            description: "OpenGL normals and an ORM texture for ORMMaterial3D.",
            normal_format: "opengl",
            pack: Some("godot_orm"),
            files: vec![file("albedo", "{name}_albedo.png"), file("normal", "{name}_normal.png"), file("packed", "{name}_orm.png"), file16("height", "{name}_height.png")],
        },
        ExportPreset {
            id: "gltf",
            name: "glTF / three.js",
            description: "OpenGL normals and an occlusion/roughness/metallic texture as glTF 2.0 expects.",
            normal_format: "opengl",
            pack: Some("gltf_orm"),
            files: vec![file("albedo", "{name}_baseColor.png"), file("normal", "{name}_normal.png"), file("packed", "{name}_occlusionRoughnessMetallic.png")],
        },
        ExportPreset {
            id: "blender",
            name: "Blender",
            description: "OpenGL normals and separate maps, with 32-bit EXR displacement for the Displacement node.",
            normal_format: "opengl",
            pack: None,
            files: vec![
                file("albedo", "{name}_BaseColor.png"),
                file("normal", "{name}_Normal.png"),
                file("roughness", "{name}_Roughness.png"),
                file("metallic", "{name}_Metallic.png"),
                file("ao", "{name}_AO.png"),
                PresetFile { map: "displacement", path: "{name}_Displacement.exr", bit_depth: Some(32) },
            ],
        },
        ExportPreset {
            id: "separate",
            name: "Separate maps",
            description: "Every enabled map as its own PNG, OpenGL normals.",
            normal_format: "opengl",
            pack: None,
            files: vec![],
        },
    ]
}
