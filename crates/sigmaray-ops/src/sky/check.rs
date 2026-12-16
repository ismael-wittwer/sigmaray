use serde_json::json;

use super::repair::{MapProjection, cube_edges, cube_layout, is_cube, smooth_1d};
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(default)]
pub struct CheckParams {
    /// Projection of `image`.
    pub projection: MapProjection,
    /// Cube layout of `image` when it is a cube map.
    pub layout: LayoutChoice,
}

fn diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).take(3).map(|(x, y)| (x - y).abs()).sum()
}

/// Mean absolute difference between horizontal neighbours inside an image.
fn interior(img: &Image) -> f32 {
    let (w, h) = img.dims();
    let mut sum = 0.0f64;
    for y in 0..h {
        for x in 1..w {
            sum += diff(img.pixel(x, y), img.pixel(x - 1, y)) as f64;
        }
    }
    ((sum / (h as f64 * (w as f64 - 1.0).max(1.0))) as f32).max(1e-4)
}

/// Spread of the rows closest to a pole relative to the spread of the whole image (0 = clean).
fn pole_spread(img: &Image, top: bool) -> f32 {
    let (w, h) = img.dims();
    let ch = img.channels().min(3) as usize;
    let std = |rows: &mut dyn Iterator<Item = u32>| -> f32 {
        let mut s = vec![0.0f64; ch];
        let mut s2 = vec![0.0f64; ch];
        let mut n = 0.0f64;
        for y in rows {
            for x in 0..w {
                for (c, (a, b)) in s.iter_mut().zip(s2.iter_mut()).enumerate() {
                    let v = img.get(x, y, c) as f64;
                    *a += v;
                    *b += v * v;
                }
                n += 1.0;
            }
        }
        (0..ch).map(|c| ((s2[c] / n - (s[c] / n).powi(2)).max(0.0)).sqrt() as f32).sum::<f32>() / ch as f32
    };
    let rows = (h / 180).max(1);
    let global = std(&mut (0..h)).max(1e-4);
    let local = if top { std(&mut (0..rows)) } else { std(&mut (h - rows..h)) };
    local / global
}

fn verdict(score: f32) -> &'static str {
    if score < 1.5 {
        "seamless"
    } else if score < 2.5 {
        "faint seam"
    } else {
        "visible seam"
    }
}

fn heat(e: f32, interior: f32) -> f32 {
    ((e / interior - 1.3) / 1.2).clamp(0.0, 1.0)
}

#[generator]
#[derive(Default)]
pub struct Check;

impl TypedGenerator for Check {
    type Params = CheckParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("sky.check", 1, "Sky: seam check", Category::Sky)
            .description(
                "Measures how seamless a sky map is. `score` is the seam-to-interior contrast ratio of the 360 degree seam (equirect) or the worst cube edge: about 1 is seamless, above 2 is visible. The report also rates the poles (0 = clean, above 0.15 = pinched or smeared).",
            )
            .alias("sky-check")
            .input(PortSpec::image("image").kind(MapKind::Environment).required())
            .output(PortSpec::image("heatmap").kind(MapKind::SeamError).required().doc("Seam and pole error (0 = none, 1 = strong)"))
            .output(PortSpec::scalar("score").required().doc("Seam ratio (1 = seamless)"))
            .output(PortSpec::json("report").required())
            .example("Is this panorama seamless?", "sigmaray sky.check pano.hdr --json")
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let (w, h) = img.dims();
        let (score, heatmap, report) = if is_cube(img, p.projection, p.layout) {
            let layout = cube_layout(img, p.layout)?;
            let faces = layout.split(img)?;
            let n = faces[0].width();
            let inner = faces.iter().map(interior).sum::<f32>() / 6.0;
            let band = (n / 32).clamp(1, 8);
            let mut heat_faces: Vec<Image> = (0..6).map(|_| Image::new(n, n, 1)).collect();
            let mut worst = 0.0f32;
            let mut total = 0.0f32;
            for (f, texels, (ix, iy), across) in cube_edges(n) {
                let errs: Vec<f32> = texels.iter().zip(&across).map(|(&(x, y), &(g, gx, gy))| diff(faces[f].pixel(x, y), faces[g].pixel(gx, gy))).collect();
                let mean = errs.iter().sum::<f32>() / errs.len() as f32;
                worst = worst.max(mean / inner);
                total += mean / inner;
                let smooth = smooth_1d(&errs, 1, (n as f32 / 64.0).max(1.0), false);
                for (i, &(x, y)) in texels.iter().enumerate() {
                    for k in 0..band {
                        let (px, py) = (x as i64 + (ix * k as i32) as i64, y as i64 + (iy * k as i32) as i64);
                        let v = &mut heat_faces[f].pixel_mut(px as u32, py as u32)[0];
                        *v = v.max(heat(smooth[i], inner) * (1.0 - k as f32 / band as f32));
                    }
                }
            }
            let report = json!({ "projection": "cube", "layout": layout, "score": worst, "mean_edge": total / 24.0, "verdict": verdict(worst) });
            (worst, layout.assemble(&heat_faces), report)
        } else {
            let inner = interior(img);
            let seam: Vec<f32> = (0..h).map(|y| diff(img.pixel(0, y), img.pixel(w - 1, y))).collect();
            let ratio = seam.iter().sum::<f32>() / h as f32 / inner;
            let (top, bottom) = (pole_spread(img, true), pole_spread(img, false));
            let smooth = smooth_1d(&seam, 1, (h as f32 / 64.0).max(1.0), false);
            let band = (w / 128).clamp(1, 8) as i64;
            let cap = (h / 36).max(1);
            let pole_heat = |s: f32| ((s - 0.1) / 0.3).clamp(0.0, 1.0);
            let heatmap = Image::from_fn_gray(w, h, |x, y| {
                let dx = (x as i64).min(w as i64 - 1 - x as i64);
                let mut v: f32 = if dx < band { heat(smooth[y as usize], inner) * (1.0 - dx as f32 / band as f32) } else { 0.0 };
                if y < cap {
                    v = v.max(pole_heat(top) * (1.0 - y as f32 / cap as f32));
                }
                if y >= h - cap {
                    v = v.max(pole_heat(bottom) * (1.0 - (h - 1 - y) as f32 / cap as f32));
                }
                v
            });
            let poles = |s: f32| if s < 0.15 { "clean" } else { "pinched or smeared" };
            let report = json!({
                "projection": "equirect",
                "score": ratio,
                "seam": ratio,
                "verdict": verdict(ratio),
                "pole_top": top,
                "pole_bottom": bottom,
                "poles": { "top": poles(top), "bottom": poles(bottom) },
                "aspect_ok": w == 2 * h,
            });
            (ratio, heatmap, report)
        };
        let mut out = Ports::single("heatmap", heatmap.with_kind(MapKind::SeamError));
        out.insert("score", Value::Scalar(score as f64));
        out.insert("report", Value::Json(report));
        Ok(out)
    }
}
