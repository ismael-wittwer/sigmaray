//! Sphere <-> image mappings for sky maps.
//!
//! Conventions (left-handed, Y up, as in Unity and DirectX cube maps):
//! - Equirectangular: the image centre looks down +Z, `u` grows towards +X, the top row is +Y.
//! - Cube faces use the OpenGL/DDS orientation (+X, -X, +Y, -Y, +Z, -Z) and read correctly from inside.
//! - Mirror ball: an orthographic photo of a chrome ball. The centre reflects +Z, the rim -Z (the
//!   blind spot behind the ball), and like any mirror the image is left-right reversed.
//! - Angular map (light probe): centre +Z, radius proportional to the angle, rim -Z; same
//!   handedness as the mirror ball.

use std::f32::consts::PI;

use glam::Vec3;
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sigmaray_core::{Error, Image, Result};

/// Face order of cube maps and the names of their ports.
pub const FACES: [&str; 6] = ["px", "nx", "py", "ny", "pz", "nz"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum Projection {
    /// Latitude-longitude panorama, 2:1.
    #[default]
    Equirect,
    /// Six cube faces in one image (see `layout`).
    Cube,
    /// Photo of a chrome ball, 1:1.
    MirrorBall,
    /// Angular map / light probe, 1:1.
    Angular,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum CubeLayout {
    /// 4x3 cross: +Y on top, -X +Z +X -Z across, -Y below.
    #[default]
    HorizontalCross,
    /// 3x4 cross with -Z at the bottom, upside down.
    VerticalCross,
    /// 6x1 row: +X -X +Y -Y +Z -Z.
    Strip,
    /// 1x6 column: +X -X +Y -Y +Z -Z.
    VerticalStrip,
    /// 3x2 grid: +X -X +Y over -Y +Z -Z.
    Grid,
}

impl CubeLayout {
    pub const ALL: [CubeLayout; 5] = [CubeLayout::HorizontalCross, CubeLayout::VerticalCross, CubeLayout::Strip, CubeLayout::VerticalStrip, CubeLayout::Grid];

    /// Size of the layout in faces.
    pub fn grid(self) -> (u32, u32) {
        match self {
            CubeLayout::HorizontalCross => (4, 3),
            CubeLayout::VerticalCross => (3, 4),
            CubeLayout::Strip => (6, 1),
            CubeLayout::VerticalStrip => (1, 6),
            CubeLayout::Grid => (3, 2),
        }
    }

    /// Cell of `face` and whether it is stored rotated by 180 degrees.
    pub fn cell(self, face: usize) -> (u32, u32, bool) {
        const CROSS: [(u32, u32); 6] = [(2, 1), (0, 1), (1, 0), (1, 2), (1, 1), (3, 1)];
        const GRID: [(u32, u32); 6] = [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)];
        match self {
            CubeLayout::HorizontalCross => (CROSS[face].0, CROSS[face].1, false),
            CubeLayout::VerticalCross if face == 5 => (1, 3, true),
            CubeLayout::VerticalCross => (CROSS[face].0, CROSS[face].1, false),
            CubeLayout::Strip => (face as u32, 0, false),
            CubeLayout::VerticalStrip => (0, face as u32, false),
            CubeLayout::Grid => (GRID[face].0, GRID[face].1, false),
        }
    }

    /// Layout and face size of an image whose aspect ratio matches one of the layouts.
    pub fn detect(w: u32, h: u32) -> Option<(CubeLayout, u32)> {
        CubeLayout::ALL.into_iter().find_map(|l| {
            let (c, r) = l.grid();
            let face = w / c;
            (face >= 1 && w.is_multiple_of(c) && h == face * r).then_some((l, face))
        })
    }

    /// Cut the six faces out of a layout image.
    pub fn split(self, img: &Image) -> Result<Vec<Image>> {
        let (c, r) = self.grid();
        let (w, h) = img.dims();
        if w % c != 0 || h != w / c * r {
            return Err(Error::input(format!("a {self:?} cube map must be {c}:{r}, got {w}x{h}")));
        }
        let n = w / c;
        Ok((0..6)
            .map(|f| {
                let (cx, cy, rot) = self.cell(f);
                let mut face = Image::from_fn(n, n, img.channels(), |x, y, px| {
                    let (sx, sy) = if rot { (n - 1 - x, n - 1 - y) } else { (x, y) };
                    px.copy_from_slice(img.pixel(cx * n + sx, cy * n + sy));
                });
                face.kind = img.kind;
                face.color_space = img.color_space;
                face
            })
            .collect())
    }

    /// Assemble six square faces into a layout image; empty cells are black.
    pub fn assemble(self, faces: &[Image]) -> Image {
        let n = faces[0].width();
        let (c, r) = self.grid();
        let mut out = Image::new(c * n, r * n, faces[0].channels());
        for (f, face) in faces.iter().enumerate() {
            let (cx, cy, rot) = self.cell(f);
            for y in 0..n {
                for x in 0..n {
                    let (sx, sy) = if rot { (n - 1 - x, n - 1 - y) } else { (x, y) };
                    out.pixel_mut(cx * n + x, cy * n + y).copy_from_slice(face.pixel(sx, sy));
                }
            }
        }
        out.kind = faces[0].kind;
        out.color_space = faces[0].color_space;
        out
    }
}

/// Unit direction of equirect coordinates `u, v` in [0, 1] (`v` from the top).
pub fn equirect_dir(u: f32, v: f32) -> Vec3 {
    let phi = (u - 0.5) * 2.0 * PI;
    let theta = (0.5 - v) * PI;
    Vec3::new(theta.cos() * phi.sin(), theta.sin(), theta.cos() * phi.cos())
}

/// Equirect coordinates of a unit direction.
pub fn equirect_uv(d: Vec3) -> (f32, f32) {
    let phi = d.x.atan2(d.z);
    let theta = d.y.clamp(-1.0, 1.0).asin();
    (phi / (2.0 * PI) + 0.5, 0.5 - theta / PI)
}

/// Direction through cube face texel coordinates `s, t` in [0, 1] (`t` from the top). Not normalised.
pub fn face_dir(face: usize, s: f32, t: f32) -> Vec3 {
    let (a, b) = (2.0 * s - 1.0, 2.0 * t - 1.0);
    match face {
        0 => Vec3::new(1.0, -b, -a),
        1 => Vec3::new(-1.0, -b, a),
        2 => Vec3::new(a, 1.0, b),
        3 => Vec3::new(a, -1.0, -b),
        4 => Vec3::new(a, -b, 1.0),
        _ => Vec3::new(-a, -b, -1.0),
    }
}

/// Cube face and texel coordinates hit by direction `d`.
pub fn dir_face(d: Vec3) -> (usize, f32, f32) {
    let (ax, ay, az) = (d.x.abs(), d.y.abs(), d.z.abs());
    let (face, sc, tc, ma) = if ax >= ay && ax >= az {
        if d.x > 0.0 { (0, -d.z, -d.y, ax) } else { (1, d.z, -d.y, ax) }
    } else if ay >= az {
        if d.y > 0.0 { (2, d.x, d.z, ay) } else { (3, d.x, -d.z, ay) }
    } else if d.z > 0.0 {
        (4, d.x, -d.y, az)
    } else {
        (5, -d.x, -d.y, az)
    };
    let ma = ma.max(1e-12);
    (face, (sc / ma + 1.0) * 0.5, (tc / ma + 1.0) * 0.5)
}

/// Direction reflected by a mirror ball at disc coordinates `x, y` in [-1, 1] (`y` up).
pub fn ball_dir(x: f32, y: f32) -> Option<Vec3> {
    let r2 = x * x + y * y;
    if r2 > 1.0 {
        return None;
    }
    let nz = (1.0 - r2).sqrt();
    Some(Vec3::new(-2.0 * nz * x, 2.0 * nz * y, 2.0 * nz * nz - 1.0))
}

/// Mirror ball disc coordinates of direction `d`; -Z lands on the rim.
pub fn ball_xy(d: Vec3) -> (f32, f32) {
    let n = Vec3::new(d.x, d.y, d.z + 1.0);
    let len = n.length();
    if len < 1e-6 {
        return (1.0, 0.0);
    }
    (-n.x / len, n.y / len)
}

/// Direction of angular-map disc coordinates `x, y` in [-1, 1] (`y` up).
pub fn angular_dir(x: f32, y: f32) -> Option<Vec3> {
    let r = (x * x + y * y).sqrt();
    if r > 1.0 {
        return None;
    }
    if r < 1e-7 {
        return Some(Vec3::Z);
    }
    let theta = r * PI;
    let s = theta.sin() / r;
    Some(Vec3::new(-x * s, y * s, theta.cos()))
}

/// Angular-map disc coordinates of direction `d`.
pub fn angular_xy(d: Vec3) -> (f32, f32) {
    let theta = d.z.clamp(-1.0, 1.0).acos();
    let l = (d.x * d.x + d.y * d.y).sqrt();
    if l < 1e-7 {
        return if d.z > 0.0 { (0.0, 0.0) } else { (1.0, 0.0) };
    }
    let r = theta / PI;
    (-d.x / l * r, d.y / l * r)
}

/// Rotate `d` around the vertical axis; positive angles turn +Z towards +X.
pub fn yaw(d: Vec3, radians: f32) -> Vec3 {
    let (s, c) = radians.sin_cos();
    Vec3::new(d.x * c + d.z * s, d.y, -d.x * s + d.z * c)
}

/// Bilinear sample at continuous pixel coordinates (pixel centres at `i + 0.5`). With `wrap_x`
/// the columns wrap (equirect longitude); everything else clamps.
pub fn bilinear(img: &Image, fx: f32, fy: f32, wrap_x: bool, out: &mut [f32]) {
    let (w, h) = (img.width() as i64, img.height() as i64);
    let (x, y) = (fx - 0.5, fy - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let col = |i: i64| if wrap_x { i.rem_euclid(w) } else { i.clamp(0, w - 1) } as u32;
    let row = |i: i64| i.clamp(0, h - 1) as u32;
    let (xa, xb, ya, yb) = (col(x0 as i64), col(x0 as i64 + 1), row(y0 as i64), row(y0 as i64 + 1));
    let (p00, p10, p01, p11) = (img.pixel(xa, ya), img.pixel(xb, ya), img.pixel(xa, yb), img.pixel(xb, yb));
    for (c, o) in out.iter_mut().enumerate().take(img.channels() as usize) {
        let top = p00[c] + (p10[c] - p00[c]) * tx;
        let bot = p01[c] + (p11[c] - p01[c]) * tx;
        *o = top + (bot - top) * ty;
    }
}

/// A sky map that can be sampled by direction.
pub enum Sky {
    Equirect(Image),
    /// Faces in [`FACES`] order; `None` marks a missing face.
    Cube(Vec<Option<Image>>),
    MirrorBall(Image),
    Angular(Image),
}

impl Sky {
    fn first(&self) -> &Image {
        match self {
            Sky::Equirect(i) | Sky::MirrorBall(i) | Sky::Angular(i) => i,
            Sky::Cube(f) => f.iter().flatten().next().expect("cube map without faces"),
        }
    }

    pub fn channels(&self) -> u8 {
        self.first().channels()
    }

    pub fn template(&self) -> &Image {
        self.first()
    }

    pub fn projection(&self) -> Projection {
        match self {
            Sky::Equirect(_) => Projection::Equirect,
            Sky::Cube(_) => Projection::Cube,
            Sky::MirrorBall(_) => Projection::MirrorBall,
            Sky::Angular(_) => Projection::Angular,
        }
    }

    /// Average pixels per steradian.
    pub fn density(&self) -> f32 {
        let i = self.first();
        let (w, h) = (i.width() as f32, i.height() as f32);
        match self {
            Sky::Equirect(_) => w * h / (4.0 * PI),
            Sky::Cube(_) => 6.0 * w * w / (4.0 * PI),
            Sky::MirrorBall(_) | Sky::Angular(_) => w * w / 16.0,
        }
    }

    /// Natural output size for `to`: equirect width, cube face size or disc diameter.
    pub fn natural_size(&self, to: Projection) -> u32 {
        let w = self.first().width();
        let even = |v: f32| ((v / 2.0).round() as u32 * 2).clamp(2, 16384);
        let equirect_w = match self {
            Sky::Equirect(_) => w as f32,
            Sky::Cube(_) => 4.0 * w as f32,
            Sky::MirrorBall(_) | Sky::Angular(_) => 2.0 * w as f32,
        };
        match to {
            Projection::Equirect => even(equirect_w),
            Projection::Cube => even(equirect_w / 4.0),
            Projection::MirrorBall | Projection::Angular => even(equirect_w / 2.0),
        }
    }

    /// Sample direction `d` (unit length) into `out`. Returns false where the source has no data
    /// (missing cube faces, the mirror ball's blind spot when `blind_cos` > -1).
    pub fn sample(&self, d: Vec3, blind_cos: f32, out: &mut [f32]) -> bool {
        match self {
            Sky::Equirect(img) => {
                let (u, v) = equirect_uv(d);
                bilinear(img, u * img.width() as f32, v * img.height() as f32, true, out);
                true
            }
            Sky::Cube(faces) => {
                let (f, s, t) = dir_face(d);
                match &faces[f] {
                    Some(img) => {
                        bilinear(img, s * img.width() as f32, t * img.height() as f32, false, out);
                        true
                    }
                    None => {
                        out.iter_mut().for_each(|v| *v = 0.0);
                        false
                    }
                }
            }
            Sky::MirrorBall(img) => {
                let (x, y) = ball_xy(d);
                let n = img.width() as f32;
                bilinear(img, (x + 1.0) * 0.5 * n, (1.0 - y) * 0.5 * img.height() as f32, false, out);
                -d.z < blind_cos
            }
            Sky::Angular(img) => {
                let (x, y) = angular_xy(d);
                bilinear(img, (x + 1.0) * 0.5 * img.width() as f32, (1.0 - y) * 0.5 * img.height() as f32, false, out);
                true
            }
        }
    }

    /// Whether some directions have no data (and a coverage mask is worth returning).
    pub fn has_gaps(&self) -> bool {
        match self {
            Sky::MirrorBall(_) => true,
            Sky::Cube(f) => f.iter().any(Option::is_none),
            _ => false,
        }
    }
}

/// Render `sky` into an image whose pixel `(x, y)` looks along `dir(x, y)` (`None` = outside the
/// projection, left black). Each pixel averages `ss x ss` sub-samples. Returns the image and the
/// fraction of each pixel without source data.
pub fn render<F>(sky: &Sky, w: u32, h: u32, ss: u32, yaw_rad: f32, blind_cos: f32, dir: F) -> (Image, Image)
where
    F: Fn(f32, f32) -> Option<Vec3> + Sync,
{
    let ch = sky.channels() as usize;
    let ss = ss.max(1);
    let n = (ss * ss) as f32;
    let rows: Vec<(Vec<f32>, Vec<f32>)> = (0..h)
        .into_par_iter()
        .map(|y| {
            let mut row = vec![0.0f32; w as usize * ch];
            let mut miss = vec![0.0f32; w as usize];
            let mut tmp = vec![0.0f32; ch];
            for x in 0..w {
                let px = &mut row[x as usize * ch..(x as usize + 1) * ch];
                let mut missing = 0.0;
                for j in 0..ss {
                    for i in 0..ss {
                        let fx = x as f32 + (i as f32 + 0.5) / ss as f32;
                        let fy = y as f32 + (j as f32 + 0.5) / ss as f32;
                        let Some(d) = dir(fx, fy) else { continue };
                        let d = yaw(d.normalize(), yaw_rad);
                        if !sky.sample(d, blind_cos, &mut tmp) {
                            missing += 1.0;
                        }
                        for c in 0..ch {
                            px[c] += tmp[c];
                        }
                    }
                }
                px.iter_mut().for_each(|v| *v /= n);
                miss[x as usize] = missing / n;
            }
            (row, miss)
        })
        .collect();
    let mut img = Image::new(w, h, ch as u8);
    let mut mask = Image::new(w, h, 1);
    for (y, (row, miss)) in rows.into_iter().enumerate() {
        let off = y * w as usize * ch;
        img.data_mut()[off..off + row.len()].copy_from_slice(&row);
        let off = y * w as usize;
        mask.data_mut()[off..off + miss.len()].copy_from_slice(&miss);
    }
    img.kind = sky.template().kind;
    img.color_space = sky.template().color_space;
    (img, mask)
}

/// Pixel-coordinate -> direction mapping of an output projection of `w x h` pixels.
pub fn target_dir(to: Projection, w: u32, h: u32) -> impl Fn(f32, f32) -> Option<Vec3> + Sync {
    let (wf, hf) = (w as f32, h as f32);
    move |fx, fy| {
        let (u, v) = (fx / wf, fy / hf);
        match to {
            Projection::Equirect => Some(equirect_dir(u, v)),
            Projection::MirrorBall => ball_dir(2.0 * u - 1.0, 1.0 - 2.0 * v),
            Projection::Angular => angular_dir(2.0 * u - 1.0, 1.0 - 2.0 * v),
            Projection::Cube => None,
        }
    }
}

/// Supersampling per axis that keeps the output from aliasing when it is smaller than the source.
pub fn auto_supersample(sky: &Sky, to: Projection, size: u32) -> u32 {
    let s = size as f32;
    let dst = match to {
        Projection::Equirect => s * s * 0.5 / (4.0 * PI),
        Projection::Cube => 6.0 * s * s / (4.0 * PI),
        Projection::MirrorBall | Projection::Angular => s * s / 16.0,
    };
    ((sky.density() / dst.max(1e-6)).sqrt().ceil() as u32).clamp(1, 4).max(if matches!(to, Projection::MirrorBall | Projection::Angular) { 2 } else { 1 })
}

/// A pinhole camera inside the sphere, used to place photos and to cut perspective views.
#[derive(Debug, Clone, Copy)]
pub struct View {
    pub fwd: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    /// tan(horizontal fov / 2)
    pub tan_x: f32,
    /// tan(vertical fov / 2)
    pub tan_y: f32,
}

impl View {
    /// Camera looking at `yaw_deg` (0 = +Z, positive towards +X) and `pitch_deg` (up), with a
    /// horizontal field of view of `fov_deg` and the given pixel aspect `w / h`.
    pub fn new(yaw_deg: f32, pitch_deg: f32, fov_deg: f32, aspect: f32) -> Self {
        let (yw, pt) = (yaw_deg.to_radians(), pitch_deg.to_radians());
        let fwd = Vec3::new(yw.sin() * pt.cos(), pt.sin(), yw.cos() * pt.cos());
        let right = Vec3::new(yw.cos(), 0.0, -yw.sin());
        let up = fwd.cross(right);
        let tan_x = (fov_deg.to_radians() * 0.5).tan();
        Self { fwd, right, up, tan_x, tan_y: tan_x / aspect.max(1e-6) }
    }

    /// Direction through normalised image coordinates `u, v` in [0, 1] (`v` from the top).
    pub fn dir(&self, u: f32, v: f32) -> Vec3 {
        (self.fwd + self.right * ((2.0 * u - 1.0) * self.tan_x) + self.up * ((1.0 - 2.0 * v) * self.tan_y)).normalize()
    }

    /// Normalised image coordinates of direction `d`, if it is in front of the camera.
    pub fn uv(&self, d: Vec3) -> Option<(f32, f32)> {
        let z = d.dot(self.fwd);
        if z <= 1e-4 {
            return None;
        }
        let x = d.dot(self.right) / z / self.tan_x;
        let y = d.dot(self.up) / z / self.tan_y;
        Some(((x + 1.0) * 0.5, (1.0 - y) * 0.5))
    }
}

/// Perspective image of an equirect panorama.
pub fn render_view(pano: &Image, view: &View, w: u32, h: u32) -> Image {
    let (pw, ph) = (pano.width() as f32, pano.height() as f32);
    let mut out = Image::from_fn(w, h, pano.channels(), |x, y, px| {
        let d = view.dir((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
        let (u, v) = equirect_uv(d);
        bilinear(pano, u * pw, v * ph, true, px);
    });
    out.kind = pano.kind;
    out.color_space = pano.color_space;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn equirect_roundtrip_and_orientation() {
        assert!(close(equirect_dir(0.5, 0.5), Vec3::Z));
        assert!(close(equirect_dir(0.75, 0.5), Vec3::X));
        assert!(close(equirect_dir(0.3, 0.0), Vec3::Y));
        for (u, v) in [(0.1, 0.2), (0.6, 0.7), (0.9, 0.45)] {
            let (u2, v2) = equirect_uv(equirect_dir(u, v));
            assert!((u - u2).abs() < 1e-4 && (v - v2).abs() < 1e-4);
        }
    }

    #[test]
    fn cube_faces_roundtrip_and_cross_edges_meet() {
        for f in 0..6 {
            for (s, t) in [(0.1, 0.2), (0.5, 0.5), (0.9, 0.7)] {
                let (g, s2, t2) = dir_face(face_dir(f, s, t).normalize());
                assert_eq!(g, f);
                assert!((s - s2).abs() < 1e-4 && (t - t2).abs() < 1e-4);
            }
        }
        // Horizontal cross neighbours share their edge directions.
        let l = CubeLayout::HorizontalCross;
        for (a, b) in [(1usize, 4usize), (4, 0), (0, 5)] {
            assert_eq!(l.cell(a).0 + 1, l.cell(b).0);
            for t in [0.1, 0.5, 0.9] {
                assert!(close(face_dir(a, 1.0, t).normalize(), face_dir(b, 0.0, t).normalize()));
            }
        }
        for s in [0.1, 0.5, 0.9] {
            assert!(close(face_dir(2, s, 1.0).normalize(), face_dir(4, s, 0.0).normalize()));
            assert!(close(face_dir(4, s, 1.0).normalize(), face_dir(3, s, 0.0).normalize()));
        }
    }

    #[test]
    fn layouts_split_what_they_assemble() {
        let faces: Vec<Image> = (0..6).map(|f| Image::from_fn(4, 4, 1, |x, y, px| px[0] = (f * 100 + y * 4 + x) as f32)).collect();
        for l in CubeLayout::ALL {
            let img = l.assemble(&faces);
            assert_eq!(CubeLayout::detect(img.width(), img.height()).map(|d| d.1), Some(4));
            let back = l.split(&img).unwrap();
            for f in 0..6 {
                assert_eq!(back[f].data(), faces[f].data(), "{l:?} face {f}");
            }
        }
    }

    #[test]
    fn mirror_ball_and_angular_roundtrip() {
        assert!(close(ball_dir(0.0, 0.0).unwrap(), Vec3::Z));
        assert!(close(angular_dir(0.0, 0.0).unwrap(), Vec3::Z));
        assert!(ball_dir(0.0, 1.0).unwrap().z < -0.99);
        for (x, y) in [(0.3, 0.2), (-0.5, 0.4), (0.1, -0.8)] {
            let (x2, y2) = ball_xy(ball_dir(x, y).unwrap());
            assert!((x - x2).abs() < 1e-3 && (y - y2).abs() < 1e-3);
            let (x3, y3) = angular_xy(angular_dir(x, y).unwrap());
            assert!((x - x3).abs() < 1e-3 && (y - y3).abs() < 1e-3);
        }
        // A mirror reverses left and right: the right side of the ball shows -X.
        assert!(ball_dir(0.5, 0.0).unwrap().x < 0.0);
    }

    #[test]
    fn view_projects_back_to_its_pixels() {
        let v = View::new(30.0, 20.0, 80.0, 1.5);
        for (u, w) in [(0.1, 0.2), (0.5, 0.5), (0.9, 0.8)] {
            let (u2, w2) = v.uv(v.dir(u, w)).unwrap();
            assert!((u - u2).abs() < 1e-4 && (w - w2).abs() < 1e-4);
        }
        // Image right is world +X when looking down +Z (not mirrored).
        assert!(View::new(0.0, 0.0, 90.0, 1.0).dir(1.0, 0.5).x > 0.5);
    }
}
