//! Sky and environment maps: projection conversion, seam and pole repair, and skies made from
//! ordinary photos. Cloud outpainting lives in `sigmaray-ai` (`sky.cloud`) and builds on
//! [`views`].

mod check;
mod convert;
pub mod fill;
mod make;
mod photo;
pub mod projection;
mod repair;
pub mod views;

pub use check::{Check, CheckParams};
pub use convert::{Convert, ConvertParams, Converted, convert_sky, input_sky};
pub use make::{Make, MakeParams, SkyInput};
pub use photo::{FromPhoto, FromPhotoParams, PhotoMethod, auto_width, photo_to_equirect};
pub use projection::{CubeLayout, FACES, Projection, Sky, View};
pub use repair::{HoleFill, MapProjection, PoleFix, Repair, RepairParams, SeamFix, repair_equirect};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sigmaray_core::{Image, MapKind};
use sigmaray_sdk::prelude::*;

/// Projection of an input sky map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum InputProjection {
    /// Guess from the aspect ratio: 2:1 equirect, cross / strip / 3x2 grid cube, 1:1 mirror ball.
    #[default]
    Auto,
    Equirect,
    Cube,
    MirrorBall,
    Angular,
}

/// Cube layout of an input image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum LayoutChoice {
    /// Detect from the aspect ratio.
    #[default]
    Auto,
    HorizontalCross,
    VerticalCross,
    Strip,
    VerticalStrip,
    Grid,
}

impl LayoutChoice {
    fn get(self) -> Option<CubeLayout> {
        match self {
            LayoutChoice::Auto => None,
            LayoutChoice::HorizontalCross => Some(CubeLayout::HorizontalCross),
            LayoutChoice::VerticalCross => Some(CubeLayout::VerticalCross),
            LayoutChoice::Strip => Some(CubeLayout::Strip),
            LayoutChoice::VerticalStrip => Some(CubeLayout::VerticalStrip),
            LayoutChoice::Grid => Some(CubeLayout::Grid),
        }
    }
}

/// Interpret `img` as a sky map. Under `Auto`, square images become `square` and other
/// aspect ratios that are neither 2:1 nor a cube layout are read as equirect.
pub fn read_sky(img: &Image, from: InputProjection, layout: LayoutChoice, square: Projection) -> Result<Sky> {
    let (w, h) = img.dims();
    let cube = |img: &Image| -> Result<Sky> {
        let l = match layout.get() {
            Some(l) => l,
            None => CubeLayout::detect(w, h).map(|d| d.0).ok_or_else(|| Error::input(format!("{w}x{h} is not a cube map layout (4:3 or 3:4 cross, 6:1 or 1:6 strip, 3:2 grid)")))?,
        };
        Ok(Sky::Cube(l.split(img)?.into_iter().map(Some).collect()))
    };
    Ok(match from {
        InputProjection::Equirect => Sky::Equirect(img.clone()),
        InputProjection::Cube => cube(img)?,
        InputProjection::MirrorBall => Sky::MirrorBall(img.clone()),
        InputProjection::Angular => Sky::Angular(img.clone()),
        InputProjection::Auto => {
            if w == 2 * h {
                Sky::Equirect(img.clone())
            } else if layout.get().is_some() || (w != h && CubeLayout::detect(w, h).is_some()) {
                cube(img)?
            } else if w == h {
                match square {
                    Projection::Angular => Sky::Angular(img.clone()),
                    Projection::Cube => cube(img)?,
                    Projection::Equirect => Sky::Equirect(img.clone()),
                    Projection::MirrorBall => Sky::MirrorBall(img.clone()),
                }
            } else {
                Sky::Equirect(img.clone())
            }
        }
    })
}

/// Separate face inputs (`px` .. `nz`) as a cube map, if any are connected.
pub fn read_faces(inputs: &Ports) -> Result<Option<Sky>> {
    let faces: Vec<Option<Image>> = FACES.iter().map(|f| inputs.opt_image(f).map(|i| i.as_ref().clone())).collect();
    let Some(first) = faces.iter().flatten().next() else { return Ok(None) };
    let n = first.width();
    for (name, f) in FACES.iter().zip(&faces) {
        if let Some(f) = f
            && (f.width() != n || f.height() != n)
        {
            return Err(Error::input(format!("face '{name}' is {}x{}; faces must be square and the same size ({n}x{n})", f.width(), f.height())));
        }
    }
    let ch = faces.iter().flatten().map(|f| f.channels()).max().unwrap_or(3);
    Ok(Some(Sky::Cube(faces.into_iter().map(|f| f.map(|f| if f.channels() == ch { f } else { f.to_channels(ch) })).collect())))
}

/// Tag an output as an environment map, keeping its colour space.
pub fn env(mut img: Image) -> Image {
    img.kind = MapKind::Environment;
    img
}

/// Adds the six optional face ports (`px` .. `nz`) as inputs or outputs.
pub(crate) fn face_ports(mut d: GeneratorDescriptor, input: bool) -> GeneratorDescriptor {
    const DOCS: [&str; 6] = ["+X face (right)", "-X face (left)", "+Y face (up)", "-Y face (down)", "+Z face (front)", "-Z face (back)"];
    for (name, doc) in FACES.iter().zip(DOCS) {
        let p = PortSpec::image(*name).kind(MapKind::Environment).doc(doc);
        d = if input { d.input(p) } else { d.output(p) };
    }
    d
}

pub(crate) fn mask_image(w: u32, h: u32, v: Vec<f32>) -> Image {
    Image::from_vec(w, h, 1, v).expect("mask size").with_kind(MapKind::Mask)
}
