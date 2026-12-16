use super::convert::{Converted, convert_sky};
use super::photo::{FromPhotoParams, auto_width, photo_to_equirect};
use super::repair::{RepairParams, repair_cube, repair_equirect};
use super::*;

/// What the input of `sky.make` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum SkyInput {
    /// 2:1 = equirect, cube layouts = cube map, anything else = photo. Mirror balls and angular maps must be named.
    #[default]
    Auto,
    Photo,
    Equirect,
    Cube,
    MirrorBall,
    Angular,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MakeParams {
    /// What `image` is.
    pub input: SkyInput,
    /// Photo input: how the rest of the sphere is made.
    #[schemars(extend("x-ui" = {"group": "Photo"}))]
    pub method: PhotoMethod,
    /// Photo input: horizontal field of view in degrees.
    #[schemars(range(min = 10.0, max = 270.0), extend("x-ui" = {"group": "Photo"}))]
    pub fov: f32,
    /// Photo input: camera tilt in degrees, positive when looking up.
    #[schemars(range(min = -60.0, max = 60.0), extend("x-ui" = {"group": "Photo"}))]
    pub pitch: f32,
    /// Projected input: repair the seam and poles and fill blind spots or missing faces.
    pub repair: bool,
    /// Output projection.
    pub to: Projection,
    /// Layout of the cube map image when `to` is `cube`.
    pub layout: CubeLayout,
    /// Output size: equirect width, cube face size or disc diameter. 0 = automatic.
    #[schemars(range(min = 0, max = 16384))]
    pub size: u32,
    /// Turn the result around the vertical axis, in degrees.
    #[schemars(range(min = -180.0, max = 180.0))]
    pub yaw: f32,
}

impl Default for MakeParams {
    fn default() -> Self {
        Self { input: SkyInput::Auto, method: PhotoMethod::Synthesize, fov: 70.0, pitch: 0.0, repair: true, to: Projection::Equirect, layout: CubeLayout::HorizontalCross, size: 0, yaw: 0.0 }
    }
}

fn resolve(img: &Image, input: SkyInput) -> SkyInput {
    if input != SkyInput::Auto {
        return input;
    }
    let (w, h) = img.dims();
    if w == 2 * h {
        SkyInput::Equirect
    } else if w != h && CubeLayout::detect(w, h).is_some() {
        SkyInput::Cube
    } else {
        SkyInput::Photo
    }
}

#[generator]
#[derive(Default)]
pub struct Make;

impl TypedGenerator for Make {
    type Params = MakeParams;

    fn describe() -> GeneratorDescriptor {
        let d = GeneratorDescriptor::new("sky.make", 1, "Make sky", Category::Sky)
            .description(
                "One step from any input to a seamless sky: photos are extended to a full sphere (sky.from_photo), projected maps are repaired (sky.seamless; mirror ball blind spots are filled) and the result is written as equirect, cube map, mirror ball or angular map. Generative completion: sky.cloud (BYOK).",
            )
            .alias("sky")
            .input(PortSpec::image("image").kind(MapKind::Environment).required().doc("Photo or sky map"))
            .output(PortSpec::image("image").kind(MapKind::Environment).required())
            .output(PortSpec::image("mask").kind(MapKind::Mask).required().doc("Synthesised or repaired area"));
        face_ports(d, false)
            .example("Photo to a seamless equirect", "sigmaray sky photo.jpg -o out/")
            .example("Repair a panorama and write a cube cross", "sigmaray sky pano.hdr --to cube -o out/")
            .example("Mirror ball to a panorama", "sigmaray sky ball.jpg --input mirror_ball -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let repair = RepairParams::default();
        let (sky, mask) = match resolve(img, p.input) {
            SkyInput::Photo => {
                let width = if p.to == Projection::Equirect && p.size > 0 { p.size } else { auto_width(img.width(), p.fov) };
                let (pano, mask) = photo_to_equirect(ctx, img, &FromPhotoParams { method: p.method, fov: p.fov, pitch: p.pitch, width, ..Default::default() })?;
                (Sky::Equirect(pano), Sky::Equirect(mask))
            }
            SkyInput::Equirect | SkyInput::Auto => {
                let (pano, changed) = if p.repair { repair_equirect(ctx, img, None, &repair)? } else { (img.as_ref().clone(), vec![0.0; img.pixel_count()]) };
                let (w, h) = pano.dims();
                (Sky::Equirect(env(pano)), Sky::Equirect(mask_image(w, h, changed)))
            }
            SkyInput::Cube => {
                let layout = super::repair::cube_layout(img, LayoutChoice::Auto)?;
                let mut faces = layout.split(img)?;
                let n = faces[0].width();
                let changed = if p.repair { repair_cube(ctx, &mut faces, None, &repair)? } else { (0..6).map(|_| Image::new(n, n, 1)).collect() };
                (Sky::Cube(faces.into_iter().map(|f| Some(env(f))).collect()), Sky::Cube(changed.into_iter().map(Some).collect()))
            }
            kind @ (SkyInput::MirrorBall | SkyInput::Angular) => {
                let src = if kind == SkyInput::MirrorBall { Sky::MirrorBall(img.as_ref().clone()) } else { Sky::Angular(img.as_ref().clone()) };
                let width = src.natural_size(Projection::Equirect);
                let conv = convert_sky(ctx, &src, Projection::Equirect, CubeLayout::default(), width, 0.0, 0, 20.0)?;
                let hole: Option<Vec<bool>> = conv.mask.as_ref().map(|m| m.data().iter().map(|v| *v > 0.5).collect());
                let (pano, changed) = if p.repair {
                    repair_equirect(ctx, &conv.image, hole.as_deref(), &repair)?
                } else {
                    let n = conv.image.pixel_count();
                    (conv.image, conv.mask.map(|m| m.into_vec()).unwrap_or_else(|| vec![0.0; n]))
                };
                let (w, h) = pano.dims();
                (Sky::Equirect(env(pano)), Sky::Equirect(mask_image(w, h, changed)))
            }
        };
        ctx.check_cancelled()?;
        let keep = matches!((&sky, p.to), (Sky::Equirect(_), Projection::Equirect)) && p.yaw == 0.0 && (p.size == 0 || p.size == sky.template().width());
        let (out, mask_out) = if keep {
            let (Sky::Equirect(i), Sky::Equirect(m)) = (sky, mask) else { unreachable!() };
            (Converted { image: i, faces: None, mask: None }, m)
        } else {
            let out = convert_sky(ctx, &sky, p.to, p.layout, p.size, p.yaw, 0, 0.0)?;
            let size = match p.to {
                Projection::Equirect => out.image.width(),
                Projection::Cube => out.image.width() / p.layout.grid().0,
                _ => out.image.width(),
            };
            let m = convert_sky(ctx, &mask, p.to, p.layout, size, p.yaw, 1, 0.0)?.image;
            (out, m)
        };
        let mut ports = out.into_ports();
        ports.insert("mask", mask_out.with_kind(MapKind::Mask));
        Ok(ports)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_to_cube_cross() {
        let photo = Image::from_fn(64, 48, 3, |x, y, px| px.copy_from_slice(&[x as f32 / 64.0, y as f32 / 48.0, 0.5]));
        let p = MakeParams { to: Projection::Cube, size: 32, ..Default::default() };
        let out = Make.run_typed(&mut RunContext::new(), &Ports::single("image", photo), p).unwrap();
        assert_eq!(out.image("image").unwrap().dims(), (128, 96));
        assert_eq!(out.image("pz").unwrap().dims(), (32, 32));
        assert_eq!(out.image("mask").unwrap().dims(), (128, 96));
    }

    #[test]
    fn equirect_input_is_repaired_in_place() {
        let pano = Image::from_fn(128, 64, 3, |x, _, px| px.copy_from_slice(&[x as f32 / 128.0; 3])).with_kind(MapKind::Environment);
        let out = Make.run_typed(&mut RunContext::new(), &Ports::single("image", pano.clone()), MakeParams::default()).unwrap();
        let img = out.image("image").unwrap();
        assert_eq!(img.dims(), (128, 64));
        assert!((img.get(0, 32, 0) - img.get(127, 32, 0)).abs() < 0.02, "the ramp's seam is blended");
        assert_eq!(img.get(64, 32, 0), pano.get(64, 32, 0));
    }
}
