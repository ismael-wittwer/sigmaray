//! Baker tests on analytic meshes: a flat low-poly quad and a high-poly quad with a dome.

use std::collections::BTreeMap;
use std::sync::Arc;

use sigmaray_bake::{BakeMap, BakeSettings, bake};
use sigmaray_core::{Error, Image, Mesh};
use sigmaray_gpu::GpuContext;
use sigmaray_sdk::testing::{self, Options};
use sigmaray_sdk::{Ports, Registry, RunContext};

const DOME_R: f32 = 0.25;
const DOME_H: f32 = 0.1;

fn low() -> Mesh {
    Mesh::plane(1)
}

/// A unit quad with a smooth dome of radius 0.25 and height 0.1 in the middle.
fn high(n: u32) -> Mesh {
    let mut m = Mesh::grid(n, |u, v| {
        let (x, y) = (u - 0.5, v - 0.5);
        let r2 = (x * x + y * y) / (DOME_R * DOME_R);
        let z = if r2 < 1.0 { DOME_H * (1.0 - r2).powi(2) } else { 0.0 };
        ([x, y, z], [0.0, 0.0, 1.0])
    });
    m.normals = None;
    m.compute_normals();
    m
}

fn settings(maps: &[BakeMap]) -> BakeSettings {
    BakeSettings {
        width: 64,
        height: 64,
        supersample: 2,
        maps: maps.to_vec(),
        front: 0.15,
        back: 0.05,
        y_sign: 1.0,
        ao_rays: 64,
        ao_distance: 0.3,
        ao_ground: false,
        thickness_rays: 16,
        thickness_distance: 0.5,
        curvature_strength: 1.0,
        dilation: 4,
        id_colors: BTreeMap::new(),
        seed: 0,
    }
}

fn no_progress(_: f32, _: &str) -> sigmaray_core::Result<()> {
    Ok(())
}

fn get(maps: &[(BakeMap, Image)], m: BakeMap) -> &Image {
    &maps.iter().find(|(k, _)| *k == m).unwrap().1
}

/// Pixel at the position (x, y) of the quad (both in -0.5..0.5).
fn at(img: &Image, x: f32, y: f32) -> Vec<f32> {
    let (w, h) = img.dims();
    let px = (((x + 0.5) * w as f32) as u32).min(w - 1);
    let py = (((0.5 - y) * h as f32) as u32).min(h - 1);
    img.pixel(px, py).to_vec()
}

#[test]
fn identical_meshes_bake_a_flat_normal_map() {
    let m = high(16);
    let r = bake(&m, &m, None, &settings(&[BakeMap::Normal, BakeMap::Height, BakeMap::RayMiss, BakeMap::Mask]), None, &no_progress).unwrap();
    let n = get(&r.maps, BakeMap::Normal);
    for p in n.data().chunks(3) {
        assert!((p[0] - 0.5).abs() < 0.01 && (p[1] - 0.5).abs() < 0.01 && p[2] > 0.99, "{p:?}");
    }
    assert!(get(&r.maps, BakeMap::Height).data().iter().all(|v| (v - 0.5).abs() < 0.01));
    assert!(get(&r.maps, BakeMap::RayMiss).data().iter().all(|v| *v == 0.0));
    assert!(get(&r.maps, BakeMap::Mask).data().iter().all(|v| *v == 1.0));
    assert_eq!(r.report["ray_miss"], 0.0);
}

#[test]
fn dome_normals_follow_the_slope_in_opengl_and_directx() {
    let (lo, hi) = (low(), high(96));
    let r = bake(&lo, &hi, None, &settings(&[BakeMap::Normal]), None, &no_progress).unwrap();
    let n = get(&r.maps, BakeMap::Normal);
    let flat = at(n, -0.4, -0.4);
    assert!((flat[0] - 0.5).abs() < 0.01 && (flat[1] - 0.5).abs() < 0.01, "flat {flat:?}");
    let right = at(n, 0.12, 0.0);
    assert!(right[0] > 0.6 && (right[1] - 0.5).abs() < 0.05, "right slope {right:?}");
    let top = at(n, 0.0, 0.12);
    assert!(top[1] > 0.6 && (top[0] - 0.5).abs() < 0.05, "upper slope {top:?}");

    let dx = bake(&lo, &hi, None, &BakeSettings { y_sign: -1.0, ..settings(&[BakeMap::Normal]) }, None, &no_progress).unwrap();
    let top_dx = at(get(&dx.maps, BakeMap::Normal), 0.0, 0.12);
    assert!(top_dx[1] < 0.4, "DirectX flips green: {top_dx:?}");
}

#[test]
fn height_ao_curvature_and_thickness_describe_the_dome() {
    let (lo, hi) = (low(), high(96));
    let maps = [BakeMap::Height, BakeMap::Ao, BakeMap::Curvature, BakeMap::Thickness, BakeMap::Position, BakeMap::ObjectNormal, BakeMap::BentNormal];
    let r = bake(&lo, &hi, None, &settings(&maps), None, &no_progress).unwrap();
    let height = get(&r.maps, BakeMap::Height);
    assert!(at(height, 0.0, 0.0)[0] > 0.95, "dome top is the highest point");
    assert!((at(height, -0.4, -0.4)[0] - 0.5).abs() < 0.01, "flat area sits on the low-poly surface");
    let range = r.report["height_range"].as_f64().unwrap();
    assert!((range - DOME_H as f64).abs() < 0.005, "height range {range}");

    let ao = get(&r.maps, BakeMap::Ao);
    assert!(at(ao, -0.45, -0.45)[0] > 0.97, "open floor is unoccluded");
    assert!(at(ao, 0.0, 0.0)[0] > 0.97, "dome top is unoccluded");
    assert!(at(ao, 0.27, 0.0)[0] < at(ao, 0.45, 0.0)[0] - 0.02, "the floor next to the dome is occluded");

    let curv = get(&r.maps, BakeMap::Curvature);
    assert!(at(curv, 0.0, 0.0)[0] > 0.55, "dome top is convex: {}", at(curv, 0.0, 0.0)[0]);
    assert!((at(curv, -0.4, -0.4)[0] - 0.5).abs() < 0.02);

    let pos = get(&r.maps, BakeMap::Position);
    let p = at(pos, 0.4, -0.4);
    assert!(p[0] > 0.85 && p[1] < 0.15, "{p:?}");

    // Bent normals on the open floor point straight up.
    let bent = at(get(&r.maps, BakeMap::BentNormal), -0.45, -0.45);
    assert!(bent[2] > 0.95, "{bent:?}");

    // A single surface (no back side) has no thickness: every ray escapes.
    assert!(at(get(&r.maps, BakeMap::Thickness), -0.4, -0.4)[0] > 0.99);
}

#[test]
fn short_rays_miss_and_are_reported() {
    let (lo, hi) = (low(), high(64));
    let s = BakeSettings { front: 0.02, back: 0.02, ..settings(&[BakeMap::Normal, BakeMap::RayMiss]) };
    let r = bake(&lo, &hi, None, &s, None, &no_progress).unwrap();
    let miss = get(&r.maps, BakeMap::RayMiss);
    assert!(at(miss, 0.0, 0.0)[0] > 0.99, "rays starting below the dome top miss it");
    assert_eq!(at(miss, -0.4, -0.4)[0], 0.0);
    assert!(r.report["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("missed")));
}

#[test]
fn a_cage_replaces_the_front_distance() {
    let (lo, hi) = (low(), high(64));
    let mut cage = lo.clone();
    cage.positions.iter_mut().for_each(|p| p[2] += 0.15);
    let s = BakeSettings { front: 0.0, back: 0.02, ..settings(&[BakeMap::Height, BakeMap::RayMiss]) };
    let r = bake(&lo, &hi, Some(&cage), &s, None, &no_progress).unwrap();
    assert_eq!(r.report["ray_miss"], 0.0);
    assert!(at(get(&r.maps, BakeMap::Height), 0.0, 0.0)[0] > 0.95);

    let bad = Mesh::plane(2);
    assert!(matches!(bake(&lo, &hi, Some(&bad), &s, None, &no_progress), Err(Error::InvalidInput(_))));
}

#[test]
fn material_ids_and_vertex_colors_transfer() {
    let lo = low();
    let mut hi = high(16);
    let half = hi.triangles.len() / 2;
    hi.material_ids = Some((0..hi.triangles.len()).map(|i| (i >= half) as u32).collect());
    hi.material_names = vec!["rock".into(), "moss".into()];
    hi.colors = Some(hi.positions.iter().map(|p| [p[0] + 0.5, 0.0, 0.0, 1.0]).collect());
    let mut s = settings(&[BakeMap::MaterialId, BakeMap::VertexColor]);
    s.id_colors.insert("moss".into(), [0.0, 1.0, 0.0]);
    let r = bake(&lo, &hi, None, &s, None, &no_progress).unwrap();
    let id = get(&r.maps, BakeMap::MaterialId);
    let (bottom, top) = (at(id, 0.0, -0.4), at(id, 0.0, 0.4));
    assert_eq!(top, vec![0.0, 1.0, 0.0], "the upper half uses the given moss colour");
    assert_ne!(bottom, top);
    let vc = get(&r.maps, BakeMap::VertexColor);
    assert!(at(vc, -0.45, 0.0)[0] < 0.1 && at(vc, 0.45, 0.0)[0] > 0.9);
}

#[test]
fn supersampling_antialiases_island_borders() {
    let mut lo = low();
    // Shrink the UVs so the island border runs through texel interiors.
    for uv in lo.uvs.as_mut().unwrap() {
        uv[0] = 0.1 + uv[0] * 0.5033;
    }
    let s = BakeSettings { supersample: 4, dilation: 0, ..settings(&[BakeMap::Mask]) };
    let r = bake(&lo, &high(8), None, &s, None, &no_progress).unwrap();
    let mask = get(&r.maps, BakeMap::Mask);
    assert!(mask.data().iter().any(|v| *v > 0.05 && *v < 0.95), "border texels are partially covered");
    assert_eq!(mask.pixel(2, 30)[0], 0.0);
    assert_eq!(mask.pixel(20, 30)[0], 1.0);
}

#[test]
fn gpu_and_cpu_agree() {
    let Some(gpu) = GpuContext::for_tests() else { return };
    let (lo, hi) = (low(), high(64));
    let s = settings(&[BakeMap::Normal, BakeMap::Ao, BakeMap::Height]);
    let cpu = bake(&lo, &hi, None, &s, None, &no_progress).unwrap();
    let gpu_r = bake(&lo, &hi, None, &s, Some(&gpu), &no_progress).unwrap();
    assert_eq!(gpu_r.report["backend"], "gpu");
    for m in [BakeMap::Normal, BakeMap::Ao, BakeMap::Height] {
        let (a, b) = (get(&cpu.maps, m), get(&gpu_r.maps, m));
        let worst = a.data().iter().zip(b.data()).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max);
        assert!(worst < 0.02, "{m:?} differs by {worst}");
    }
}

#[test]
fn cancellation_stops_the_bake() {
    let cancel = |f: f32, _: &str| if f > 0.0 { Err(Error::Cancelled) } else { Ok(()) };
    let s = BakeSettings { width: 1024, height: 1024, supersample: 1, ..settings(&[BakeMap::Normal]) };
    assert!(matches!(bake(&low(), &high(16), None, &s, None, &cancel), Err(Error::Cancelled)));
}

fn registry() -> Registry {
    sigmaray_bake::link();
    Registry::from_inventory()
}

#[test]
fn bake_generator_passes_conformance_and_reports() {
    let reg = registry();
    let g = reg.get("bake.mesh").unwrap();
    testing::assert_conformance(g.as_ref(), &Options { size: 32, ..Default::default() });

    let mut inputs = Ports::new();
    inputs.insert("low", low());
    inputs.insert("high", high(48));
    let out = g
        .run(
            &mut RunContext::new(),
            inputs,
            serde_json::json!({ "maps": ["normal", "ao"], "resolution": 32, "supersample": 1, "front_distance": 0.15, "absolute_distances": true, "ao_rays": 8 }),
        )
        .unwrap();
    assert!(out.contains("normal") && out.contains("ao") && !out.contains("height"));
    let Some(sigmaray_sdk::Value::Json(report)) = out.get("report") else { panic!("no report") };
    assert_eq!(report["resolution"], serde_json::json!([32, 32]));
    assert_eq!(report["backend"], "cpu");

    let err = g.run(&mut RunContext::new(), Ports::new().with("low", low()).with("high", high(4)), serde_json::json!({ "supersample": 3 })).unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
    let _ = Arc::new(());
}
