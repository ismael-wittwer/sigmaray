use criterion::{Criterion, criterion_group, criterion_main};
use sigmaray_ops::height::{HeightFromColorParams, algorithmic_height};
use sigmaray_ops::normal::{NormalFromHeightParams, normal_from_height};
use sigmaray_ops::occlusion::horizon_ao_cpu;
use sigmaray_sdk::testing::sample_image;
use sigmaray_sdk::{MapKind, RunContext, Wrap};

fn bench(c: &mut Criterion) {
    let color = sample_image(Some(MapKind::BaseColor), 512);
    let height = sample_image(Some(MapKind::Height), 512);
    c.bench_function("height_from_color_512", |b| b.iter(|| algorithmic_height(&color, &HeightFromColorParams::default())));
    let cpu = RunContext::new();
    c.bench_function("normal_from_height_512_cpu", |b| b.iter(|| normal_from_height(&cpu, &height, &NormalFromHeightParams::default())));
    let gpu = RunContext::new().with_gpu(sigmaray_gpu::GpuContext::global());
    c.bench_function("normal_from_height_512_auto", |b| b.iter(|| normal_from_height(&gpu, &height, &NormalFromHeightParams::default())));
    c.bench_function("ao_cpu_512", |b| b.iter(|| horizon_ao_cpu(&height, 24.0, 8, 8, 24.0, Wrap::Repeat)));
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(10);
    targets = bench
}
criterion_main!(benches);
