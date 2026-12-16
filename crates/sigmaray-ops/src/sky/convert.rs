use super::projection::{auto_supersample, face_dir, render, target_dir};
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ConvertParams {
    /// Projection of `image`. Separate face inputs are always read as a cube map.
    pub from: InputProjection,
    /// Cube layout of `image` when it is a cube map.
    pub input_layout: LayoutChoice,
    /// Output projection.
    pub to: Projection,
    /// Layout of the cube map image when `to` is `cube`. The faces are also returned separately.
    pub layout: CubeLayout,
    /// Output size in pixels: equirect width, cube face size or disc diameter. 0 = keep the input's detail.
    #[schemars(range(min = 0, max = 16384))]
    pub size: u32,
    /// Turn the sky around the vertical axis, in degrees. Positive values bring what was on the right to the centre.
    #[schemars(range(min = -180.0, max = 180.0))]
    pub yaw: f32,
    /// Sub-samples per pixel and axis. 0 = automatic (more when the output is smaller than the input).
    #[schemars(range(min = 0, max = 8))]
    pub supersample: u32,
    /// Mirror ball input: directions within this many degrees of the blind spot behind the ball are marked in `mask`.
    #[schemars(range(min = 0.0, max = 90.0))]
    pub blind_spot: f32,
}

impl Default for ConvertParams {
    fn default() -> Self {
        Self { from: InputProjection::Auto, input_layout: LayoutChoice::Auto, to: Projection::Equirect, layout: CubeLayout::HorizontalCross, size: 0, yaw: 0.0, supersample: 0, blind_spot: 20.0 }
    }
}

/// Result of rendering a sky into another projection.
pub struct Converted {
    pub image: Image,
    /// Cube faces in [`FACES`] order when the target is a cube map.
    pub faces: Option<Vec<Image>>,
    /// Fraction of each pixel without source data, when the source has gaps.
    pub mask: Option<Image>,
}

impl Converted {
    pub fn into_ports(self) -> Ports {
        let mut out = Ports::single("image", self.image);
        if let Some(faces) = self.faces {
            for (name, f) in FACES.iter().zip(faces) {
                out.insert(*name, f);
            }
        }
        if let Some(m) = self.mask {
            out.insert("mask", m);
        }
        out
    }
}

/// Render `sky` as `to`. `size` 0 keeps the source's detail, `ss` 0 picks supersampling.
#[allow(clippy::too_many_arguments)]
pub fn convert_sky(ctx: &RunContext, sky: &Sky, to: Projection, layout: CubeLayout, size: u32, yaw_deg: f32, ss: u32, blind_spot_deg: f32) -> Result<Converted> {
    let size = if size == 0 { sky.natural_size(to) } else { size.max(2) };
    let ss = if ss == 0 { auto_supersample(sky, to, size) } else { ss };
    let blind_cos = if matches!(sky, Sky::MirrorBall(_)) { blind_spot_deg.to_radians().cos() } else { 1.0 };
    let yaw = yaw_deg.to_radians();
    let gaps = sky.has_gaps();
    ctx.progress(0.05, "projecting");
    let (image, faces, mask) = match to {
        Projection::Cube => {
            let mut faces = Vec::with_capacity(6);
            let mut masks = Vec::with_capacity(6);
            for f in 0..6 {
                ctx.check_cancelled()?;
                ctx.progress(0.1 + 0.8 * f as f32 / 6.0, "projecting cube faces");
                let n = size as f32;
                let (img, m) = render(sky, size, size, ss, yaw, blind_cos, |fx, fy| Some(face_dir(f, fx / n, fy / n)));
                faces.push(env(img));
                masks.push(m.with_kind(MapKind::Mask));
            }
            let image = env(layout.assemble(&faces));
            let mask = layout.assemble(&masks).with_kind(MapKind::Mask);
            (image, Some(faces), mask)
        }
        _ => {
            let (w, h) = if to == Projection::Equirect { (size, (size / 2).max(1)) } else { (size, size) };
            let (img, m) = render(sky, w, h, ss, yaw, blind_cos, target_dir(to, w, h));
            (env(img), None, m.with_kind(MapKind::Mask))
        }
    };
    ctx.progress(1.0, "done");
    Ok(Converted { image, faces, mask: gaps.then_some(mask) })
}

/// The sky connected to a generator: `image` (read with `from` / `layout`) or the six face ports.
pub fn input_sky(inputs: &Ports, from: InputProjection, layout: LayoutChoice, square: Projection) -> Result<Sky> {
    match inputs.opt_image("image") {
        Some(img) => read_sky(img, from, layout, square),
        None => read_faces(inputs)?.ok_or_else(|| Error::input("connect `image` or the cube faces `px` .. `nz`")),
    }
}

#[generator]
#[derive(Default)]
pub struct Convert;

impl TypedGenerator for Convert {
    type Params = ConvertParams;

    fn describe() -> GeneratorDescriptor {
        let d = GeneratorDescriptor::new("sky.convert", 1, "Sky: convert projection", Category::Sky)
            .description(
                "Reprojects a sky or environment map between equirectangular (2:1), cube map (cross, strip or 3x2 grid, or six separate faces), mirror ball and angular map. Values are resampled in their own colour space, so HDR maps stay HDR.",
            )
            .input(PortSpec::image("image").kind(MapKind::Environment).doc("Sky map in any supported projection"));
        let d = face_ports(d, true)
            .output(PortSpec::image("image").kind(MapKind::Environment).required())
            .output(PortSpec::image("mask").kind(MapKind::Mask).doc("Areas the source does not cover (mirror ball blind spot, missing faces)"));
        face_ports(d, false)
            .example("Equirect HDRI to a cube cross", "sigmaray sky.convert sky.hdr --to cube -o out/")
            .example("Mirror ball photo to a 4K panorama", "sigmaray sky.convert ball.jpg --from mirror_ball --size 4096 -o out/")
            .example("Six faces to an equirect", "sigmaray sky.convert --px px.png --nx nx.png --py py.png --ny ny.png --pz pz.png --nz nz.png -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let sky = input_sky(inputs, p.from, p.input_layout, Projection::MirrorBall)?;
        Ok(convert_sky(ctx, &sky, p.to, p.layout, p.size, p.yaw, p.supersample, p.blind_spot)?.into_ports())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sky::projection::equirect_dir;

    /// Smooth equirect whose colour encodes the direction.
    pub(crate) fn dir_pano(w: u32) -> Image {
        let h = w / 2;
        Image::from_fn(w, h, 3, |x, y, px| {
            let d = equirect_dir((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            px.copy_from_slice(&[d.x * 0.5 + 0.5, d.y * 0.5 + 0.5, d.z * 0.5 + 0.5]);
        })
        .with_kind(MapKind::Environment)
    }

    fn mean_abs_diff(a: &Image, b: &Image) -> f32 {
        a.data().iter().zip(b.data()).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.data().len() as f32
    }

    #[test]
    fn equirect_cube_equirect_roundtrip() {
        let ctx = RunContext::new();
        let pano = dir_pano(256);
        let cube = convert_sky(&ctx, &Sky::Equirect(pano.clone()), Projection::Cube, CubeLayout::HorizontalCross, 0, 0.0, 0, 20.0).unwrap();
        assert_eq!(cube.image.dims(), (256, 192));
        let faces = cube.faces.unwrap();
        // The +Z face centre looks forward, the +X face right, +Y up.
        let c = |f: &Image| f.pixel(32, 32).to_vec();
        assert!(c(&faces[4])[2] > 0.95 && c(&faces[0])[0] > 0.95 && c(&faces[2])[1] > 0.95);
        let sky = read_sky(&cube.image, InputProjection::Auto, LayoutChoice::Auto, Projection::MirrorBall).unwrap();
        assert!(matches!(sky, Sky::Cube(_)));
        let back = convert_sky(&ctx, &sky, Projection::Equirect, CubeLayout::HorizontalCross, 256, 0.0, 0, 20.0).unwrap();
        assert!(mean_abs_diff(&back.image, &pano) < 0.01, "{}", mean_abs_diff(&back.image, &pano));
        assert!(back.mask.is_none());
    }

    #[test]
    fn mirror_ball_roundtrip_keeps_the_front_and_masks_the_blind_spot() {
        let ctx = RunContext::new();
        let pano = dir_pano(256);
        let ball = convert_sky(&ctx, &Sky::Equirect(pano.clone()), Projection::MirrorBall, CubeLayout::Grid, 256, 0.0, 0, 20.0).unwrap();
        assert_eq!(ball.image.dims(), (256, 256));
        assert!(ball.image.pixel(128, 128)[2] > 0.95, "centre of the ball shows +Z");
        assert_eq!(ball.image.pixel(0, 0), &[0.0, 0.0, 0.0], "outside the disc is black");
        let back = convert_sky(&ctx, &Sky::MirrorBall(ball.image), Projection::Equirect, CubeLayout::Grid, 256, 0.0, 0, 20.0).unwrap();
        let mask = back.mask.unwrap();
        // Front (centre) is covered, the back (left/right edges at the horizon) is the blind spot.
        assert_eq!(mask.get(128, 64, 0), 0.0);
        assert!(mask.get(0, 64, 0) > 0.5);
        let (a, b) = (back.image.pixel(128, 64), pano.pixel(128, 64));
        assert!((a[2] - b[2]).abs() < 0.02);
    }

    #[test]
    fn yaw_turns_the_view() {
        let ctx = RunContext::new();
        let pano = dir_pano(128);
        let turned = convert_sky(&ctx, &Sky::Equirect(pano), Projection::Equirect, CubeLayout::Grid, 128, 90.0, 1, 0.0).unwrap();
        // The centre now shows what was on the right (+X).
        assert!(turned.image.pixel(64, 32)[0] > 0.95);
    }

    #[test]
    fn missing_faces_are_masked() {
        let face = Image::filled(16, 16, 3, &[0.5; 4]).with_kind(MapKind::Environment);
        let mut inputs = Ports::new();
        for f in ["px", "nx", "pz", "nz"] {
            inputs.insert(f, face.clone());
        }
        let out = Convert.run_typed(&mut RunContext::new(), &inputs, ConvertParams::default()).unwrap();
        let mask = out.image("mask").unwrap();
        assert!(mask.get(0, 0, 0) > 0.9, "the top (missing +Y face) is masked");
        assert_eq!(mask.get(32, 16, 0), 0.0);
    }
}
