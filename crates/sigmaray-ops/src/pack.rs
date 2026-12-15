//! Channel packing for game engines.

use sigmaray_sdk::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum PackPreset {
    /// R = AO, G = Roughness, B = Metallic (Unreal Engine).
    #[default]
    UnrealOrm,
    /// R = Occlusion, G = Roughness, B = Metallic (glTF 2.0).
    GltfOrm,
    /// R = AO, G = Roughness, B = Metallic (Godot ORM material).
    GodotOrm,
    /// R = Metallic, G = AO, B = Detail mask, A = Smoothness (Unity HDRP Mask Map).
    UnityHdrpMask,
    /// RGB = Metallic, A = Smoothness (Unity URP/Built-in metallic map).
    UnityUrpMetallic,
    /// Follow `layout`, or use the r/g/b/a inputs directly when it is empty.
    Custom,
}

/// Where one channel of a custom layout takes its value from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum PackSource {
    Ao,
    Roughness,
    Metallic,
    DetailMask,
    Height,
    Cavity,
    Curvature,
    /// The channel's `value`.
    #[default]
    Constant,
}

impl PackSource {
    pub const ALL: [PackSource; 8] =
        [PackSource::Ao, PackSource::Roughness, PackSource::Metallic, PackSource::DetailMask, PackSource::Height, PackSource::Cavity, PackSource::Curvature, PackSource::Constant];

    /// The input port this source reads, if any.
    pub fn input(self) -> Option<&'static str> {
        match self {
            PackSource::Ao => Some("ao"),
            PackSource::Roughness => Some("roughness"),
            PackSource::Metallic => Some("metallic"),
            PackSource::DetailMask => Some("detail_mask"),
            PackSource::Height => Some("height"),
            PackSource::Cavity => Some("cavity"),
            PackSource::Curvature => Some("curvature"),
            PackSource::Constant => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(default)]
pub struct PackChannel {
    pub source: PackSource,
    /// Write 1 - value, e.g. smoothness from roughness.
    pub invert: bool,
    /// The value of a constant channel.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub value: f32,
}

impl PackPreset {
    pub const ALL: [PackPreset; 6] =
        [PackPreset::UnrealOrm, PackPreset::GltfOrm, PackPreset::GodotOrm, PackPreset::UnityHdrpMask, PackPreset::UnityUrpMetallic, PackPreset::Custom];

    pub fn as_str(self) -> &'static str {
        match self {
            PackPreset::UnrealOrm => "unreal_orm",
            PackPreset::GltfOrm => "gltf_orm",
            PackPreset::GodotOrm => "godot_orm",
            PackPreset::UnityHdrpMask => "unity_hdrp_mask",
            PackPreset::UnityUrpMetallic => "unity_urp_metallic",
            PackPreset::Custom => "custom",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PackParams {
    pub preset: PackPreset,
    /// Value used for channels whose input is missing.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub fill: f32,
    /// Default AO when no AO input is given.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub default_ao: f32,
    /// Default roughness when no roughness input is given.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub default_roughness: f32,
    /// Default metallic when no metallic input is given.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub default_metallic: f32,
    /// With the custom preset: the R, G, B and A channels in order (1 to 4). Missing inputs fall back to the defaults above.
    #[schemars(extend("x-ui" = {"widget": "json", "group": "Advanced"}))]
    pub layout: Vec<PackChannel>,
}

impl Default for PackParams {
    fn default() -> Self {
        Self { preset: PackPreset::UnrealOrm, fill: 0.0, default_ao: 1.0, default_roughness: 0.5, default_metallic: 0.0, layout: Vec::new() }
    }
}

#[generator]
#[derive(Default)]
pub struct PackChannels;

enum Src<'a> {
    Img(&'a Image),
    Const(f32),
    InvertedImg(&'a Image),
}

impl TypedGenerator for PackChannels {
    type Params = PackParams;

    fn describe() -> GeneratorDescriptor {
        let gray = |n: &str, k: MapKind| PortSpec::image(n).kind(k);
        GeneratorDescriptor::new("pack.channels", 1, "Pack channels", Category::Utility)
            .description(
                "Packs grayscale maps into one texture using engine presets (Unreal ORM, glTF ORM, Godot ORM, Unity HDRP mask map, Unity URP metallic), a custom channel layout or custom r/g/b/a inputs.",
            )
            .alias("pack")
            .input(gray("ao", MapKind::AmbientOcclusion))
            .input(gray("roughness", MapKind::Roughness))
            .input(gray("metallic", MapKind::Metallic))
            .input(gray("detail_mask", MapKind::Mask))
            .input(gray("height", MapKind::Height))
            .input(gray("cavity", MapKind::Cavity))
            .input(gray("curvature", MapKind::Curvature))
            .input(gray("r", MapKind::Generic))
            .input(gray("g", MapKind::Generic))
            .input(gray("b", MapKind::Generic))
            .input(gray("a", MapKind::Generic))
            .output(PortSpec::image("packed").kind(MapKind::Packed).required())
            .tiling()
            .example("Unreal ORM", "sigmaray pack --ao ao.png --roughness r.png --metallic m.png --preset unreal_orm -o out/")
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let gray: std::collections::BTreeMap<&str, Image> = ["ao", "roughness", "metallic", "detail_mask", "height", "cavity", "curvature", "r", "g", "b", "a"]
            .into_iter()
            .filter_map(|n| inputs.opt_image(n).map(|i| (n, i.to_channels(1))))
            .collect();
        let size = gray.values().next().map(|i| i.dims()).ok_or_else(|| Error::input("pack.channels needs at least one input map"))?;
        for (n, img) in &gray {
            if img.dims() != size {
                return Err(Error::input(format!("input '{n}' is {}x{}, expected {}x{}", img.width(), img.height(), size.0, size.1)));
            }
        }
        let get = |n: &str, default: f32| gray.get(n).map(Src::Img).unwrap_or(Src::Const(default));
        let smooth = || gray.get("roughness").map(Src::InvertedImg).unwrap_or(Src::Const(1.0 - p.default_roughness));
        let channels: Vec<Src> = match p.preset {
            PackPreset::UnrealOrm | PackPreset::GltfOrm | PackPreset::GodotOrm => {
                vec![get("ao", p.default_ao), get("roughness", p.default_roughness), get("metallic", p.default_metallic)]
            }
            PackPreset::UnityHdrpMask => vec![get("metallic", p.default_metallic), get("ao", p.default_ao), get("detail_mask", 1.0), smooth()],
            PackPreset::UnityUrpMetallic => {
                vec![get("metallic", p.default_metallic), get("metallic", p.default_metallic), get("metallic", p.default_metallic), smooth()]
            }
            PackPreset::Custom if !p.layout.is_empty() => {
                if p.layout.len() > 4 {
                    return Err(Error::params(format!("the layout has {} channels; a texture holds at most 4 (R, G, B, A)", p.layout.len())));
                }
                p.layout
                    .iter()
                    .map(|c| {
                        let Some(port) = c.source.input() else { return Src::Const(c.value) };
                        match (gray.get(port), c.invert) {
                            (Some(img), false) => Src::Img(img),
                            (Some(img), true) => Src::InvertedImg(img),
                            (None, invert) => {
                                let v = match c.source {
                                    PackSource::Ao => p.default_ao,
                                    PackSource::Roughness => p.default_roughness,
                                    PackSource::Metallic => p.default_metallic,
                                    PackSource::DetailMask => 1.0,
                                    _ => p.fill,
                                };
                                Src::Const(if invert { 1.0 - v } else { v })
                            }
                        }
                    })
                    .collect()
            }
            PackPreset::Custom => {
                let mut c = vec![get("r", p.fill), get("g", p.fill), get("b", p.fill)];
                if gray.contains_key("a") {
                    c.push(get("a", 1.0));
                }
                c
            }
        };
        let n = channels.len() as u8;
        let out = Image::from_fn(size.0, size.1, n, |x, y, px| {
            for (c, src) in channels.iter().enumerate() {
                px[c] = match src {
                    Src::Img(i) => i.get(x, y, 0),
                    Src::InvertedImg(i) => 1.0 - i.get(x, y, 0),
                    Src::Const(v) => *v,
                };
            }
        })
        .with_kind(MapKind::Packed);
        Ok(Ports::single("packed", out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orm_layout() {
        let ao = Image::filled(2, 2, 1, &[0.1]);
        let r = Image::filled(2, 2, 1, &[0.2]);
        let inputs = Ports::new().with("ao", ao).with("roughness", r);
        let g = sigmaray_sdk::Typed::new(PackChannels);
        let out = sigmaray_sdk::Generator::run(&g, &mut RunContext::new(), inputs, serde_json::json!({"preset": "unreal_orm"})).unwrap();
        let px = out.image("packed").unwrap().pixel(0, 0).to_vec();
        assert_eq!(px, vec![0.1, 0.2, 0.0]);
    }

    #[test]
    fn custom_layout() {
        let r = Image::filled(2, 2, 1, &[0.25]);
        let h = Image::filled(2, 2, 1, &[0.75]);
        let inputs = Ports::new().with("roughness", r).with("height", h);
        let layout = serde_json::json!([
            { "source": "height" },
            { "source": "constant", "value": 0.5 },
            { "source": "ao" },
            { "source": "roughness", "invert": true },
        ]);
        let g = sigmaray_sdk::Typed::new(PackChannels);
        let out = sigmaray_sdk::Generator::run(&g, &mut RunContext::new(), inputs, serde_json::json!({"preset": "custom", "layout": layout})).unwrap();
        let px = out.image("packed").unwrap().pixel(0, 0).to_vec();
        assert_eq!(px, vec![0.75, 0.5, 1.0, 0.75]);
    }
}
