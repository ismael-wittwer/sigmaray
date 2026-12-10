//! Core types shared by every Sigmaray crate.

pub mod color;
pub mod error;
pub mod image;
pub mod imgproc;
pub mod map;
pub mod mesh;

pub use color::ColorSpace;
pub use error::{Error, Result};
pub use image::{BitDepth, Image, Wrap};
pub use map::MapKind;
pub use mesh::Mesh;
