use std::collections::BTreeMap;
use std::path::PathBuf;

use criterion::{Criterion, criterion_group, criterion_main};
use sigmaray_bake::{BakeMap, BakeSettings, bake};
use sigmaray_gpu::GpuContext;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(name)
}

fn settings(maps: &[BakeMap], size: u32) -> BakeSettings {
    BakeSettings {
        width: size,
        height: size,
        supersample: 2,
        maps: maps.to_vec(),
        front: 0.2,
        back: 0.2,
        y_sign: 1.0,
        ao_rays: 32,
        ao_distance: 0.2,
        ao_ground: false,
        thickness_rays: 16,
        thickness_distance: 0.2,
        curvature_strength: 1.0,
        dilation: 8,
        id_colors: BTreeMap::new(),
        seed: 0,
    }
}

fn no_progress(_: f32, _: &str) -> sigmaray_core::Result<()> {
    Ok(())
}

fn bench(c: &mut Criterion) {
    let low = sigmaray_io::load_mesh(fixture("reference_low.obj")).unwrap();
    let high = sigmaray_io::load_mesh(fixture("reference_high.obj")).unwrap();
    let normal = settings(&[BakeMap::Normal], 512);
    let full = settings(&[BakeMap::Normal, BakeMap::Ao, BakeMap::Curvature, BakeMap::Height], 512);
    c.bench_function("bake_normal_512_cpu", |b| b.iter(|| bake(&low, &high, None, &normal, None, &no_progress).unwrap()));
    c.bench_function("bake_normal_ao_curvature_height_512_cpu", |b| b.iter(|| bake(&low, &high, None, &full, None, &no_progress).unwrap()));
    if let Some(gpu) = GpuContext::global() {
        c.bench_function("bake_normal_512_gpu", |b| b.iter(|| bake(&low, &high, None, &normal, Some(&gpu), &no_progress).unwrap()));
        c.bench_function("bake_normal_ao_curvature_height_512_gpu", |b| b.iter(|| bake(&low, &high, None, &full, Some(&gpu), &no_progress).unwrap()));
    }
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(10);
    targets = bench
}
criterion_main!(benches);
