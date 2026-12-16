//! Built-in generators. Each one is an ordinary SDK generator registered with `#[generator]`,
//! exactly like a third-party plugin would be.

pub mod common;
pub mod composite;
pub mod height;
pub mod material;
pub mod normal;
pub mod occlusion;
pub mod pack;
pub mod seamless;
pub mod sky;
pub mod utility;

/// Reference this from the host binary so the linker keeps the generator registrations.
#[inline(never)]
pub fn link() -> usize {
    std::hint::black_box(height::HeightFromColor::ID.len())
}
