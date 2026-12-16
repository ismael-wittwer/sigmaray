//! Completing a panorama one perspective view at a time.
//!
//! Image models paint flat, perspective pictures, so a sphere is completed by cutting views
//! that overlap the known part, letting a filler paint each view's unknown area and projecting
//! the result back. Views are ordered outward from the known content (a horizon ring, then the
//! zenith and nadir), so every view has context to continue. Whatever no view covers is
//! closed with a smooth fill. Used by `sky.cloud`; the filler can be any inpainter.

use glam::Vec3;
use rayon::prelude::*;
use sigmaray_core::Image;
use sigmaray_sdk::prelude::*;

use super::fill::smooth_fill;
use super::projection::{View, bilinear, equirect_dir, render_view};

/// Horizon views every ~half field of view, starting at `start_yaw` and alternating sides
/// (so each overlaps content painted before it), then the zenith and nadir with a wider view.
pub fn sphere_views(start_yaw: f32, fov: f32) -> Vec<View> {
    let count = (360.0 / (fov * 0.5)).ceil().max(4.0) as i32;
    let step = 360.0 / count as f32;
    // 0, 1, -1, 2, -2, ...: `count` distinct steps around the ring.
    let order = (0..count).map(|k| if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) });
    let mut out: Vec<View> = order.map(|k| View::new(start_yaw + k as f32 * step, 0.0, fov, 1.0)).collect();
    let pole_fov = (fov + 20.0).min(150.0);
    out.push(View::new(start_yaw, 90.0, pole_fov, 1.0));
    out.push(View::new(start_yaw, -90.0, pole_fov, 1.0));
    out
}

/// Unit direction of every pixel centre of a `w x h` equirect.
pub fn pixel_dirs(w: u32, h: u32) -> Vec<Vec3> {
    (0..w * h).into_par_iter().map(|i| equirect_dir(((i % w) as f32 + 0.5) / w as f32, ((i / w) as f32 + 0.5) / h as f32)).collect()
}

/// Normalised view coordinates of `d` if it falls inside the view, `margin` from its border.
fn inside(view: &View, d: Vec3, margin: f32) -> Option<(f32, f32)> {
    view.uv(d).filter(|(u, v)| *u >= margin && *u <= 1.0 - margin && *v >= margin && *v <= 1.0 - margin)
}

/// Views from `views` that still have unknown pixels once the views before them are painted.
pub fn plan(dirs: &[Vec3], known: &[f32], views: &[View], min_pixels: usize) -> Vec<View> {
    let mut sim: Vec<bool> = known.iter().map(|k| *k >= 0.5).collect();
    let mut out = Vec::new();
    for v in views {
        let hits: Vec<usize> = dirs.par_iter().enumerate().filter(|(i, d)| !sim[*i] && inside(v, **d, 0.0).is_some()).map(|(i, _)| i).collect();
        if hits.len() >= min_pixels {
            for i in hits {
                sim[i] = true;
            }
            out.push(*v);
        }
    }
    out
}

/// Paint the unknown pixels of `pano` (where `known` < 0.5) view by view. `fill(view, mask)`
/// gets a `size x size` perspective view and a mask (white = paint) and returns the painted view.
/// Returns the number of views painted. `known` is updated; pixels no view reached are closed
/// with a smooth fill.
pub fn complete<F>(pano: &mut Image, known: &mut [f32], views: &[View], size: u32, ctx: &RunContext, mut fill: F) -> Result<usize>
where
    F: FnMut(usize, &Image, &Image) -> Result<Image>,
{
    let (w, h) = pano.dims();
    let ch = pano.channels() as usize;
    let dirs = pixel_dirs(w, h);
    let mut painted = 0;
    for (vi, view) in views.iter().enumerate() {
        ctx.check_cancelled()?;
        let known_img = Image::from_vec(w, h, 1, known.to_vec())?;
        let mask = Image::from_fn(size, size, 1, |x, y, px| {
            let d = view.dir((x as f32 + 0.5) / size as f32, (y as f32 + 0.5) / size as f32);
            let (u, v) = super::projection::equirect_uv(d);
            let mut k = [0.0];
            bilinear(&known_img, u * w as f32, v * h as f32, true, &mut k);
            px[0] = if k[0] < 0.5 { 1.0 } else { 0.0 };
        });
        if mask.data().iter().all(|v| *v == 0.0) {
            continue;
        }
        let shot = render_view(pano, view, size, size);
        let result = fill(vi, &shot, &mask)?;
        if result.dims() != (size, size) {
            return Err(Error::other(format!("the filler returned {}x{} for a {size}x{size} view", result.width(), result.height())));
        }
        let result = if result.channels() as usize == ch { result } else { result.to_channels(ch as u8) };
        let margin = 0.5 / size as f32;
        let updates: Vec<(usize, Vec<f32>)> = dirs
            .par_iter()
            .enumerate()
            .filter(|(i, _)| known[*i] < 1.0)
            .filter_map(|(i, d)| {
                let (u, v) = inside(view, *d, margin)?;
                let mut px = vec![0.0f32; ch];
                bilinear(&result, u * size as f32, v * size as f32, false, &mut px);
                Some((i, px))
            })
            .collect();
        let data = pano.data_mut();
        for (i, px) in updates {
            let k = known[i];
            for c in 0..ch {
                data[i * ch + c] = data[i * ch + c] * k + px[c] * (1.0 - k);
            }
            known[i] = 1.0;
        }
        painted += 1;
    }
    let hole: Vec<bool> = known.iter().map(|k| *k < 0.5).collect();
    if hole.iter().any(|b| *b) {
        *pano = smooth_fill(pano, &hole, true);
        known.iter_mut().for_each(|k| *k = 1.0);
    }
    Ok(painted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_cover_the_sphere() {
        let views = sphere_views(0.0, 90.0);
        assert_eq!(views.len(), 10);
        let dirs = pixel_dirs(128, 64);
        let uncovered = dirs.iter().filter(|d| !views.iter().any(|v| inside(v, **d, 0.0).is_some())).count();
        assert_eq!(uncovered, 0);
    }

    #[test]
    fn complete_paints_only_unknown_pixels_and_plans_skip_known_views() {
        let (w, h) = (128, 64);
        let mut pano = Image::filled(w, h, 3, &[0.25; 4]);
        let dirs = pixel_dirs(w, h);
        // Known cap of ~72 degrees around +Z: wider than the front view's ~55 degree corners.
        let mut known: Vec<f32> = dirs.iter().map(|d| if d.z > 0.3 { 1.0 } else { 0.0 }).collect();
        let views = sphere_views(0.0, 90.0);
        let planned = plan(&dirs, &known, &views, 4);
        assert!(planned.len() < views.len(), "the view facing the known area is skipped");
        let mut calls = 0;
        let n = complete(&mut pano, &mut known, &planned, 64, &RunContext::new(), |_, shot, mask| {
            calls += 1;
            assert_eq!(shot.dims(), mask.dims());
            Ok(Image::filled(64, 64, 3, &[1.0; 4]))
        })
        .unwrap();
        assert_eq!(n, calls);
        assert!(known.iter().all(|k| *k == 1.0));
        let front = (h / 2 * w + w / 2) as usize;
        assert_eq!(pano.data()[front * 3], 0.25);
        assert!(pano.data()[(h / 2 * w) as usize * 3] > 0.9, "the back was painted");
    }
}
