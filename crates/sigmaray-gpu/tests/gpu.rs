//! GPU tests are skipped when no hardware adapter is present (e.g. headless CI).

use sigmaray_core::{Image, Wrap};
use sigmaray_gpu::{GpuContext, kernels};

fn ctx() -> Option<std::sync::Arc<GpuContext>> {
    GpuContext::for_tests()
}

#[test]
fn normal_of_ramp_points_left() {
    let Some(ctx) = ctx() else { return };
    let h = Image::from_fn_gray(32, 32, |x, _| x as f32 / 31.0);
    let n = kernels::normal_from_height(&ctx, &h, 31.0, 0, 1.0, Wrap::Clamp).unwrap();
    let px = n.pixel(16, 16);
    // Height rises to the right, so the normal tilts towards -X.
    assert!(px[0] < 0.4, "{px:?}");
    assert!((px[1] - 0.5).abs() < 0.01, "{px:?}");
}

#[test]
fn flat_height_has_no_occlusion() {
    let Some(ctx) = ctx() else { return };
    let h = Image::filled(16, 16, 1, &[0.5]);
    let ao = kernels::horizon_ao(&ctx, &h, 4.0, 8, 4, 10.0, Wrap::Repeat).unwrap();
    assert!(ao.data().iter().all(|&v| (v - 1.0).abs() < 1e-4));
}

#[test]
fn trace_single_triangle() {
    let Some(ctx) = ctx() else { return };
    // One leaf node containing one triangle in the z = 0 plane.
    let nodes = [-1.0, -1.0, 0.0, f32::from_bits(0), 1.0, 1.0, 0.0, f32::from_bits(1)];
    let tris = [-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0];
    let rays = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 10.0, 5.0, 5.0, 1.0, 0.0, 0.0, 0.0, -1.0, 10.0];
    let hits = kernels::trace(&ctx, &nodes, &tris, &rays, false).unwrap();
    assert!((hits[0].t - 1.0).abs() < 1e-5);
    assert!(hits[1].t < 0.0);
}

#[test]
fn bad_shader_reports_error() {
    let Some(ctx) = ctx() else { return };
    let err = ctx.validate_kernel("test/bad", "this is not wgsl", 1).unwrap_err();
    assert!(err.to_string().contains("failed to compile"));
}
