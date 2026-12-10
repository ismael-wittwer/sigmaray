//! High-to-low-poly baking: MikkTSpace tangents, a binned-SAH BVH, GPU ray casting (wgpu) with a
//! CPU fallback, cages, supersampling and UV-island padding. Exposed as the `bake` generator.

pub mod bake;
pub mod bvh;
pub mod generators;
pub mod tangents;
pub mod tracer;

pub use bake::{BakeMap, BakeResult, BakeSettings, bake};

/// Reference this from the host binary so the linker keeps the generator registrations.
#[inline(never)]
pub fn link() -> usize {
    std::hint::black_box(generators::Bake::ID.len())
}
