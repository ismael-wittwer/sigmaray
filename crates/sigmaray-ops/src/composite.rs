//! One-click full PBR material from a single color texture.

use serde_json::{Map, Value as Json, json};
use sigmaray_sdk::prelude::*;

use crate::common::NormalFormat;
use crate::pack::PackPreset;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PbrParams {
    /// Remove baked lighting to produce the albedo.
    pub delight: bool,
    /// Local AI depth model used for height (empty = algorithmic).
    #[schemars(extend("x-ui" = {"widget": "model", "task": "depth", "group": "AI"}))]
    pub ai_model: String,
    #[schemars(range(min = 0.0, max = 20.0), extend("x-ui" = {"group": "Normal"}))]
    pub normal_strength: f32,
    #[schemars(extend("x-ui" = {"group": "Normal"}))]
    pub normal_format: NormalFormat,
    #[schemars(range(min = 1.0, max = 128.0), extend("x-ui" = {"group": "Occlusion"}))]
    pub ao_radius: f32,
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "Material"}))]
    pub roughness: f32,
    /// Constant metallic, or -1 to detect metal heuristically.
    #[schemars(range(min = -1.0, max = 1.0), extend("x-ui" = {"group": "Material"}))]
    pub metallic: f32,
    #[schemars(range(min = 0.0, max = 10.0), extend("x-ui" = {"group": "Height"}))]
    pub displacement_scale: f32,
    /// Also produce a channel-packed texture with this preset.
    pub pack: Option<PackPreset>,
    pub tileable: bool,
    /// Per-generator param overrides, keyed by generator id, e.g. {"ao.from_height": {"steps": 24}}.
    #[schemars(extend("x-ui" = {"widget": "json", "group": "Advanced"}))]
    pub overrides: Map<String, Json>,
}

impl Default for PbrParams {
    fn default() -> Self {
        Self {
            delight: true,
            ai_model: String::new(),
            normal_strength: 1.0,
            normal_format: NormalFormat::Opengl,
            ao_radius: 24.0,
            roughness: 0.6,
            metallic: 0.0,
            displacement_scale: 1.0,
            pack: None,
            tileable: true,
            overrides: Map::new(),
        }
    }
}

#[generator]
#[derive(Default)]
pub struct PbrFromColor;

fn merged(base: Json, overrides: &Map<String, Json>, id: &str) -> Json {
    let mut base = base;
    if let (Some(obj), Some(Json::Object(o))) = (base.as_object_mut(), overrides.get(id)) {
        for (k, v) in o {
            obj.insert(k.clone(), v.clone());
        }
    }
    base
}

impl TypedGenerator for PbrFromColor {
    type Params = PbrParams;

    fn describe() -> GeneratorDescriptor {
        let img = |n: &str, k: MapKind| PortSpec::image(n).kind(k).required();
        GeneratorDescriptor::new("pbr.from_color", 1, "Full PBR set from color", Category::Composite)
            .description("Generates albedo, height, normal, AO, roughness, metallic, displacement, cavity and curvature from one color texture by chaining the registered generators (plugins that override them are used automatically).")
            .alias("pbr")
            .input(PortSpec::image("image").kind(MapKind::BaseColor).required())
            .output(img("albedo", MapKind::Albedo))
            .output(img("height", MapKind::Height))
            .output(img("normal", MapKind::Normal))
            .output(img("ao", MapKind::AmbientOcclusion))
            .output(img("roughness", MapKind::Roughness))
            .output(img("metallic", MapKind::Metallic))
            .output(img("displacement", MapKind::Displacement))
            .output(img("cavity", MapKind::Cavity))
            .output(img("curvature", MapKind::Curvature))
            .output(PortSpec::image("packed").kind(MapKind::Packed))
            .capability(Capability::Gpu)
            .tiling()
            .example("Unreal-ready material", "sigmaray pbr brick.jpg --normal-format directx --pack unreal_orm -o out/")
            .example("With AI depth", "sigmaray pbr rock.jpg --ai-model depth-anything-v2-small -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let color = inputs.image("image")?.clone();
        let o = &p.overrides;
        let t = p.tileable;
        let mut out = Ports::new();
        let mut step = 0usize;
        let total = 8.0;
        let mut next = |ctx: &RunContext, msg: &str| {
            ctx.progress(step as f32 / total, msg);
            step += 1;
        };

        next(ctx, "albedo");
        let albedo = if p.delight {
            let r = ctx.call("albedo.delight", Ports::single("image", color.clone()), merged(json!({ "tileable": t }), o, "albedo.delight"))?;
            r.image("albedo")?.clone()
        } else {
            let mut a = color.as_ref().clone();
            a.kind = MapKind::Albedo;
            std::sync::Arc::new(a)
        };
        out.insert("albedo", albedo.clone());

        next(ctx, "height");
        let r = ctx.call("height.from_color", Ports::single("image", color.clone()), merged(json!({ "ai_model": p.ai_model, "tileable": t }), o, "height.from_color"))?;
        let height = r.image("height")?.clone();
        out.insert("height", height.clone());
        let h = || Ports::single("height", height.clone());

        next(ctx, "normal");
        let r = ctx.call("normal.from_height", h(), merged(json!({ "strength": p.normal_strength, "format": p.normal_format, "tileable": t }), o, "normal.from_height"))?;
        out.insert("normal", r.image("normal")?.clone());

        next(ctx, "ambient occlusion");
        let r = ctx.call("ao.from_height", h(), merged(json!({ "radius": p.ao_radius, "tileable": t }), o, "ao.from_height"))?;
        let ao = r.image("ao")?.clone();
        out.insert("ao", ao.clone());

        next(ctx, "metallic");
        let r = ctx.call("metallic.from_color", Ports::single("image", color.clone()), merged(json!({ "constant": p.metallic }), o, "metallic.from_color"))?;
        let metallic = r.image("metallic")?.clone();
        out.insert("metallic", metallic.clone());

        next(ctx, "roughness");
        let r = ctx.call(
            "roughness.from_color",
            Ports::single("image", color.clone()).with("metallic", metallic.clone()),
            merged(json!({ "base": p.roughness, "tileable": t }), o, "roughness.from_color"),
        )?;
        let roughness = r.image("roughness")?.clone();
        out.insert("roughness", roughness.clone());

        next(ctx, "displacement, cavity, curvature");
        let r = ctx.call("displacement.from_height", h(), merged(json!({ "scale": p.displacement_scale, "tileable": t }), o, "displacement.from_height"))?;
        out.insert("displacement", r.image("displacement")?.clone());
        let r = ctx.call("cavity.from_height", h(), merged(json!({ "tileable": t }), o, "cavity.from_height"))?;
        out.insert("cavity", r.image("cavity")?.clone());
        let r = ctx.call("curvature.from_height", h(), merged(json!({ "tileable": t }), o, "curvature.from_height"))?;
        out.insert("curvature", r.image("curvature")?.clone());

        if let Some(preset) = p.pack {
            next(ctx, "packing");
            let r = ctx.call("pack.channels", Ports::new().with("ao", ao).with("roughness", roughness).with("metallic", metallic), json!({ "preset": preset }))?;
            out.insert("packed", r.image("packed")?.clone());
        }
        ctx.progress(1.0, "done");
        Ok(out)
    }
}
