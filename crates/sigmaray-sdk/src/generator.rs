use std::sync::Arc;

use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;
use sigmaray_core::Result;

use crate::{GeneratorDescriptor, Ports, RunContext, schema};

/// The contract every generator implements.
pub trait Generator: Send + Sync {
    /// Identity, ports, capabilities and docs.
    fn descriptor(&self) -> &GeneratorDescriptor;

    /// JSON Schema of the params object, including UI hints (`x-ui`).
    fn params_schema(&self) -> Json;

    /// Params used when none are given.
    fn default_params(&self) -> Json {
        schema::defaults_from_schema(&self.params_schema())
    }

    fn run(&self, ctx: &mut RunContext, inputs: Ports, params: Json) -> Result<Ports>;

    /// Fast path for live proxy previews. Defaults to [`Generator::run`].
    fn preview(&self, ctx: &mut RunContext, inputs: Ports, params: Json) -> Result<Ports> {
        self.run(ctx, inputs, params)
    }
}

/// Convenience trait: implement this with a typed params struct and wrap it in [`Typed`]
/// (the `#[generator]` attribute does the wrapping and registration).
pub trait TypedGenerator: Send + Sync + 'static {
    /// Params struct. Use `#[serde(default)]` so partial params are accepted.
    type Params: DeserializeOwned + Serialize + JsonSchema + Default;

    fn describe() -> GeneratorDescriptor;

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, params: Self::Params) -> Result<Ports>;

    fn preview_typed(&self, ctx: &mut RunContext, inputs: &Ports, params: Self::Params) -> Result<Ports> {
        self.run_typed(ctx, inputs, params)
    }
}

/// Adapts a [`TypedGenerator`] to [`Generator`]: caches the descriptor and schema, validates
/// params (rejecting unknown keys so agent typos fail loudly) and checks cancellation.
pub struct Typed<G: TypedGenerator> {
    inner: G,
    descriptor: GeneratorDescriptor,
    schema: Json,
}

impl<G: TypedGenerator> Typed<G> {
    pub fn new(inner: G) -> Self {
        let schema = schema::schema_for::<G::Params>();
        Self { inner, descriptor: G::describe(), schema }
    }

    pub fn inner(&self) -> &G {
        &self.inner
    }

    fn parse(&self, params: Json) -> Result<G::Params> {
        schema::parse_params::<G::Params>(&self.descriptor.id, &self.schema, params)
    }
}

impl<G: TypedGenerator> Generator for Typed<G> {
    fn descriptor(&self) -> &GeneratorDescriptor {
        &self.descriptor
    }

    fn params_schema(&self) -> Json {
        self.schema.clone()
    }

    fn default_params(&self) -> Json {
        schema::tidy_floats(serde_json::to_value(G::Params::default()).unwrap_or(Json::Object(Default::default())))
    }

    fn run(&self, ctx: &mut RunContext, inputs: Ports, params: Json) -> Result<Ports> {
        ctx.check_cancelled()?;
        let p = self.parse(params)?;
        self.inner.run_typed(ctx, &inputs, p)
    }

    fn preview(&self, ctx: &mut RunContext, inputs: Ports, params: Json) -> Result<Ports> {
        ctx.check_cancelled()?;
        let p = self.parse(params)?;
        self.inner.preview_typed(ctx, &inputs, p)
    }
}

/// Link-time registration record created by `#[generator]`.
pub struct GeneratorRegistration {
    pub factory: fn() -> Arc<dyn Generator>,
}
