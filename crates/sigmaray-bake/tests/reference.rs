//! Compares Sigmaray's tangent-space normal bake with one made by Blender's Cycles baker on the
//! same meshes. Fixtures come from `tools/blender/bake_reference.py`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use sigmaray_bake::{BakeMap, BakeSettings, bake};
use sigmaray_core::MapKind;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(name)
}

fn unit(p: &[f32]) -> [f32; 3] {
    let v = [p[0] * 2.0 - 1.0, p[1] * 2.0 - 1.0, p[2] * 2.0 - 1.0];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / l, v[1] / l, v[2] / l]
}

fn no_progress(_: f32, _: &str) -> sigmaray_core::Result<()> {
    Ok(())
}

#[test]
fn normal_bake_matches_blender_cycles() {
    let low = sigmaray_io::load_mesh(fixture("reference_low.obj")).unwrap();
    let high = sigmaray_io::load_mesh(fixture("reference_high.obj")).unwrap();
    let reference = sigmaray_io::load_image(fixture("reference_normal_blender.png"), Some(MapKind::Normal)).unwrap();
    let (w, h) = reference.dims();

    let settings = BakeSettings {
        width: w,
        height: h,
        supersample: 2,
        maps: vec![BakeMap::Normal],
        // Blender's cage extrusion; rays start that far out and travel through the surface.
        front: 0.2,
        back: 0.2,
        y_sign: 1.0,
        ao_rays: 1,
        ao_distance: 0.1,
        ao_ground: false,
        thickness_rays: 1,
        thickness_distance: 0.1,
        curvature_strength: 1.0,
        dilation: 8,
        id_colors: BTreeMap::new(),
        seed: 0,
    };
    let result = bake(&low, &high, None, &settings, None, &no_progress).unwrap();
    let ours = &result.maps[0].1;
    assert_eq!(ours.dims(), (w, h));

    let border = 4;
    let mut errors = vec![];
    for y in border..h - border {
        for x in border..w - border {
            let (a, b) = (unit(ours.pixel(x, y)), unit(reference.pixel(x, y)));
            let dot = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).clamp(-1.0, 1.0);
            errors.push(dot.acos().to_degrees());
        }
    }
    errors.sort_by(f32::total_cmp);
    let mean = errors.iter().sum::<f32>() / errors.len() as f32;
    let p99 = errors[errors.len() * 99 / 100];
    eprintln!("angular error vs Blender: mean {mean:.2} deg, p99 {p99:.2} deg, max {:.2} deg", errors[errors.len() - 1]);
    // Measured at 0.09 / 0.53 degrees; the margin covers 8-bit quantisation and normal weighting.
    assert!(mean < 0.4, "mean angular error {mean:.2} deg");
    assert!(p99 < 1.5, "99th percentile angular error {p99:.2} deg");
}
