//! A Sigmaray generator written in Rust and served over the subprocess plugin protocol.
//! The same code works as a built-in: only `main` is plugin-specific.

use sigmaray_sdk::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[schemars(crate = "sigmaray_sdk::schemars")]
#[serde(default)]
pub struct Params {
    /// Number of grey levels.
    #[schemars(range(min = 2, max = 64))]
    pub levels: u32,
}

impl Default for Params {
    fn default() -> Self {
        Self { levels: 6 }
    }
}

#[generator]
#[derive(Default)]
pub struct Terrace;

impl TypedGenerator for Terrace {
    type Params = Params;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("examples.terrace", 1, "Terrace height", Category::Height)
            .description("Quantizes a height map into terraces.")
            .input(PortSpec::image("height").kind(MapKind::Height).required())
            .output(PortSpec::image("height").kind(MapKind::Height))
            .tiling()
            .example("Six terraces", "sigmaray examples.terrace height.png --levels 6 -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Params) -> Result<Ports> {
        let h = inputs.image("height")?;
        let n = p.levels.max(2) as f32 - 1.0;
        ctx.progress(0.5, "terracing");
        let out = h.map(|v| (v * n).round() / n);
        Ok(Ports::single("height", out))
    }
}

fn main() -> std::io::Result<()> {
    sigmaray_sdk::process::serve_inventory()
}
