//! The `bake` generator.

use std::collections::BTreeMap;

use sigmaray_sdk::prelude::*;

use crate::bake::{BakeMap, BakeSettings, bake};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum NormalFormat {
    /// Green channel up (Blender, Unity, Godot, glTF).
    #[default]
    Opengl,
    /// Green channel down (Unreal, 3ds Max, Substance DirectX).
    Directx,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct BakeParams {
    /// Maps to bake.
    pub maps: Vec<BakeMap>,
    /// Output width and height in pixels.
    #[schemars(range(min = 16, max = 16384), extend("x-cli-alias" = "res"))]
    pub resolution: u32,
    /// Samples per texel for anti-aliasing: 1, 4, 9 or 16.
    #[schemars(range(min = 1, max = 16))]
    pub supersample: u32,
    /// How far above the low-poly surface rays start (fraction of the mesh size, or mesh units with `absolute_distances`). Ignored where a cage is given.
    #[schemars(range(min = 0.0))]
    pub front_distance: f32,
    /// How far below the low-poly surface rays continue.
    #[schemars(range(min = 0.0))]
    pub back_distance: f32,
    /// Interpret all distances in mesh units instead of fractions of the mesh size.
    pub absolute_distances: bool,
    /// Tangent-space normal convention.
    pub normal_format: NormalFormat,
    /// Rays per texel for ambient occlusion and bent normals.
    #[schemars(range(min = 1, max = 1024))]
    pub ao_rays: u32,
    /// Occlusion search distance.
    #[schemars(range(min = 0.0))]
    pub ao_distance: f32,
    /// Treat a ground plane below the high-poly mesh as an occluder.
    pub ao_ground: bool,
    /// Rays per texel for thickness.
    #[schemars(range(min = 1, max = 1024))]
    pub thickness_rays: u32,
    /// Thickness search distance.
    #[schemars(range(min = 0.0))]
    pub thickness_distance: f32,
    /// Contrast of the curvature map.
    #[schemars(range(min = 0.0, max = 10.0))]
    pub curvature_strength: f32,
    /// Padding around UV islands, in pixels.
    #[schemars(range(min = 0, max = 256))]
    pub dilation: u32,
    /// Material name to `#RRGGBB` for the material ID map (others get stable automatic colours).
    pub id_colors: BTreeMap<String, String>,
}

impl Default for BakeParams {
    fn default() -> Self {
        Self {
            maps: vec![BakeMap::Normal, BakeMap::Ao, BakeMap::Curvature, BakeMap::Height],
            resolution: 2048,
            supersample: 4,
            front_distance: 0.02,
            back_distance: 0.02,
            absolute_distances: false,
            normal_format: NormalFormat::Opengl,
            ao_rays: 64,
            ao_distance: 0.1,
            ao_ground: false,
            thickness_rays: 32,
            thickness_distance: 0.2,
            curvature_strength: 1.0,
            dilation: 16,
            id_colors: BTreeMap::new(),
        }
    }
}

fn parse_hex(s: &str) -> Option<[f32; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0])
}

#[generator]
#[derive(Default)]
pub struct Bake;

impl Bake {
    pub const ID: &'static str = "bake.mesh";
}

impl TypedGenerator for Bake {
    type Params = BakeParams;

    fn describe() -> GeneratorDescriptor {
        let mut d = GeneratorDescriptor::new(Bake::ID, 1, "Bake high to low poly", Category::Bake)
            .alias("bake")
            .description(
                "Projects a high-poly mesh onto a low-poly mesh's UVs: tangent-space normals (MikkTSpace, matching Blender, Unreal and Unity), object-space normals, ambient occlusion, bent normals, curvature, thickness, position, height, material ID and vertex colours. Rays start above the low-poly surface (front_distance) or on an optional cage with the low-poly topology, and run on the GPU when one is available.",
            )
            .input(PortSpec::mesh("low").required().doc("Low-poly mesh with UVs (obj, gltf, glb, ply, fbx)"))
            .input(PortSpec::mesh("high").required().doc("High-poly mesh"))
            .input(PortSpec::mesh("cage").doc("Cage with the low-poly topology (optional)"));
        for m in BakeMap::ALL {
            d = d.output(PortSpec::image(m.port()).kind(m.kind()));
        }
        d.output(PortSpec::json("report").required().doc("Backend, coverage, ray misses, height range and warnings"))
            .capability(Capability::Gpu)
            .example("Normal, AO and curvature at 4K", "sigmaray bake --low low.fbx --high high.obj --maps normal,ao,curvature --res 4096 -o out/")
            .example("With a cage and DirectX normals", "sigmaray bake --low low.obj --high high.obj --cage cage.obj --normal-format directx -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let low = inputs.mesh("low")?;
        let high = inputs.mesh("high")?;
        let cage = inputs.opt_mesh("cage");
        if p.maps.is_empty() {
            return Err(Error::params(
                "`maps` is empty; choose some of normal, object_normal, ao, bent_normal, curvature, thickness, position, height, material_id, vertex_color, mask, ray_miss",
            ));
        }
        let ss = (p.supersample as f32).sqrt().round() as u32;
        if ss * ss != p.supersample || !(1..=4).contains(&ss) {
            return Err(Error::params("supersample must be 1, 4, 9 or 16"));
        }
        let mut id_colors = BTreeMap::new();
        for (name, hex) in &p.id_colors {
            id_colors.insert(name.clone(), parse_hex(hex).ok_or_else(|| Error::params(format!("id_colors['{name}']: expected #RRGGBB, got '{hex}'")))?);
        }
        let (lo, hi) = low.bounds();
        let (hlo, hhi) = high.bounds();
        let size = if p.absolute_distances { 1.0 } else { (hi - lo).length().max((hhi - hlo).length()).max(1e-6) };
        let mut maps = p.maps.clone();
        maps.sort();
        maps.dedup();
        let resolution = if ctx.is_preview() { p.resolution.min(512) } else { p.resolution };
        let settings = BakeSettings {
            width: resolution,
            height: resolution,
            supersample: if ctx.is_preview() { 1 } else { ss },
            maps,
            front: p.front_distance * size,
            back: p.back_distance * size,
            y_sign: if p.normal_format == NormalFormat::Directx { -1.0 } else { 1.0 },
            ao_rays: if ctx.is_preview() { p.ao_rays.min(16) } else { p.ao_rays },
            ao_distance: p.ao_distance * size,
            ao_ground: p.ao_ground,
            thickness_rays: if ctx.is_preview() { p.thickness_rays.min(8) } else { p.thickness_rays },
            thickness_distance: p.thickness_distance * size,
            curvature_strength: p.curvature_strength,
            dilation: p.dilation,
            id_colors,
            seed: ctx.seed() as u32,
        };
        let gpu = ctx.gpu();
        let cancel = ctx.cancel_token().clone();
        let ctx_ref = &*ctx;
        let progress = move |f: f32, msg: &str| -> Result<()> {
            ctx_ref.progress(f, msg);
            if cancel.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
        };
        let result = bake(low, high, cage.map(|c| c.as_ref()), &settings, gpu, &progress)?;
        let mut out = Ports::new();
        for (m, img) in result.maps {
            out.insert(m.port(), img);
        }
        out.insert("report", result.report);
        Ok(out)
    }
}
