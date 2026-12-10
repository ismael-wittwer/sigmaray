//! GPU compute for Sigmaray.
//!
//! All kernels share one binding convention so that built-in kernels and WGSL plugin generators
//! are dispatched by the same code:
//!
//! ```wgsl
//! struct Dims { width: u32, height: u32, count: u32, extra: u32 }
//! @group(0) @binding(0) var<uniform> dims: Dims;
//! @group(0) @binding(1) var<storage, read> params: array<f32>;
//! @group(0) @binding(2) var<storage, read> in0: array<f32>;        // one binding per input
//! @group(0) @binding(2 + N) var<storage, read_write> out: array<f32>;
//! @compute @workgroup_size(8, 8) fn main(@builtin(global_invocation_id) gid: vec3<u32>) { ... }
//! ```

pub mod kernels;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use serde::Serialize;
use sigmaray_core::{Error, Result};
use wgpu::util::DeviceExt;

pub const WORKGROUP: u32 = 8;

/// Preferred compute device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DevicePreference {
    #[default]
    Auto,
    Gpu,
    Cpu,
}

impl std::str::FromStr for DevicePreference {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "auto" => Ok(Self::Auto),
            "gpu" => Ok(Self::Gpu),
            "cpu" => Ok(Self::Cpu),
            _ => Err(format!("unknown device '{s}' (expected auto, gpu or cpu)")),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GpuInfo {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub max_storage_buffer_binding_size: u64,
}

struct Kernel {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

pub struct GpuContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: GpuInfo,
    kernels: Mutex<HashMap<String, Arc<Kernel>>>,
    /// Serializes dispatches so validation error scopes don't interleave.
    dispatch_lock: Mutex<()>,
}

/// A kernel invocation following the shared binding convention.
pub struct Dispatch<'a> {
    /// Cache key for the compiled pipeline (e.g. "builtin/normal_from_height" or a plugin id).
    pub key: &'a str,
    pub source: &'a str,
    /// Logical grid size; one invocation per (x, y).
    pub width: u32,
    pub height: u32,
    pub count: u32,
    pub extra: u32,
    pub params: &'a [f32],
    pub inputs: &'a [&'a [f32]],
    /// Number of f32 values in the output buffer.
    pub output_len: usize,
}

/// A storage buffer kept on the GPU across dispatches (e.g. a BVH traced by many ray batches).
pub struct GpuBuffer {
    buffer: wgpu::Buffer,
    len: usize,
}

impl GpuBuffer {
    /// Number of f32 values.
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

static GLOBAL: OnceLock<Option<Arc<GpuContext>>> = OnceLock::new();

impl GpuContext {
    /// Shared process-wide context, created on first use. Returns `None` when no adapter is
    /// available or `SIGMARAY_DEVICE=cpu` is set.
    pub fn global() -> Option<Arc<GpuContext>> {
        GLOBAL
            .get_or_init(|| {
                if std::env::var("SIGMARAY_DEVICE").is_ok_and(|v| v == "cpu") {
                    return None;
                }
                match GpuContext::new() {
                    Ok(ctx) => Some(Arc::new(ctx)),
                    Err(e) => {
                        tracing::info!("GPU unavailable, using CPU: {e}");
                        None
                    }
                }
            })
            .clone()
    }

    /// The context for GPU tests. Without an adapter the test should skip (`None`), unless the
    /// `gpu-tests` feature is on, as on GPU CI runners, where a missing adapter is a failure.
    pub fn for_tests() -> Option<Arc<GpuContext>> {
        let ctx = Self::global();
        if ctx.is_none() {
            if cfg!(feature = "gpu-tests") {
                panic!("the gpu-tests feature is on but no GPU adapter is available");
            }
            eprintln!("skipping: no GPU adapter (enable the gpu-tests feature to require one)");
        }
        ctx
    }

    /// Resolve a device preference to an optional context.
    pub fn for_preference(pref: DevicePreference) -> Result<Option<Arc<GpuContext>>> {
        match pref {
            DevicePreference::Cpu => Ok(None),
            DevicePreference::Auto => Ok(Self::global()),
            DevicePreference::Gpu => Self::global().map(Some).ok_or_else(|| Error::Gpu("no GPU adapter available".into())),
        }
    }

    pub fn new() -> Result<Self> {
        pollster::block_on(Self::new_async())
    }

    async fn new_async() -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })
            .await
            .map_err(|e| Error::Gpu(e.to_string()))?;
        let ai = adapter.get_info();
        if ai.device_type == wgpu::DeviceType::Cpu && std::env::var("SIGMARAY_ALLOW_SOFTWARE_GPU").is_err() {
            return Err(Error::Gpu("only a software adapter is available".into()));
        }
        let limits = adapter.limits();
        let required_limits = wgpu::Limits {
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            max_buffer_size: limits.max_buffer_size,
            max_storage_buffers_per_shader_stage: limits.max_storage_buffers_per_shader_stage.min(16),
            max_compute_workgroups_per_dimension: limits.max_compute_workgroups_per_dimension,
            ..wgpu::Limits::default()
        };
        let (device, queue) =
            adapter.request_device(&wgpu::DeviceDescriptor { label: Some("sigmaray"), required_limits, ..Default::default() }).await.map_err(|e| Error::Gpu(e.to_string()))?;
        device.on_uncaptured_error(Arc::new(|e: wgpu::Error| tracing::error!("uncaptured wgpu error: {e}")));
        let info = GpuInfo {
            name: ai.name.clone(),
            backend: format!("{:?}", ai.backend),
            device_type: format!("{:?}", ai.device_type),
            driver: format!("{} {}", ai.driver, ai.driver_info).trim().to_string(),
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size as u64,
        };
        Ok(Self { device, queue, info, kernels: Mutex::new(HashMap::new()), dispatch_lock: Mutex::new(()) })
    }

    pub fn info(&self) -> &GpuInfo {
        &self.info
    }

    /// Whether a buffer of `floats` f32 values fits into a single storage binding.
    pub fn fits(&self, floats: usize) -> bool {
        (floats as u64 * 4) <= self.info.max_storage_buffer_binding_size
    }

    fn kernel(&self, key: &str, source: &str, num_inputs: usize) -> Result<Arc<Kernel>> {
        let cache_key = format!("{key}#{num_inputs}");
        if let Some(k) = self.kernels.lock().get(&cache_key) {
            return Ok(k.clone());
        }
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(key), source: wgpu::ShaderSource::Wgsl(source.into()) });
        let storage = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let mut entries = vec![
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            storage(1, true),
        ];
        for i in 0..num_inputs {
            entries.push(storage(2 + i as u32, true));
        }
        entries.push(storage(2 + num_inputs as u32, false));
        let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(key), entries: &entries });
        let pipeline_layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(key), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(key),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        if let Some(err) = pollster::block_on(scope.pop()) {
            return Err(Error::Gpu(format!("kernel '{key}' failed to compile: {err}")));
        }
        let k = Arc::new(Kernel { pipeline, layout });
        self.kernels.lock().insert(cache_key, k.clone());
        Ok(k)
    }

    /// Compile (or fetch from cache) a kernel without running it. Useful for validating plugin shaders.
    pub fn validate_kernel(&self, key: &str, source: &str, num_inputs: usize) -> Result<()> {
        let _guard = self.dispatch_lock.lock();
        self.kernel(key, source, num_inputs).map(|_| ())
    }

    /// Upload `data` once for use in many [`GpuContext::dispatch_resident`] calls.
    pub fn upload(&self, data: &[f32]) -> Result<GpuBuffer> {
        if !self.fits(data.len()) {
            return Err(Error::Gpu("buffer exceeds the GPU storage buffer limit".into()));
        }
        let mut padded = data.to_vec();
        if padded.len() < 4 {
            padded.resize(4, 0.0);
        }
        let buffer = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("resident"),
            contents: bytemuck::cast_slice(&padded),
            usage: wgpu::BufferUsages::STORAGE,
        });
        Ok(GpuBuffer { buffer, len: data.len() })
    }

    /// Run a kernel and read back its output buffer.
    pub fn dispatch(&self, d: &Dispatch<'_>) -> Result<Vec<f32>> {
        self.dispatch_resident(d, &[])
    }

    /// Like [`GpuContext::dispatch`], with `resident` buffers bound before `d.inputs`
    /// (bindings `2..2 + resident.len()`).
    pub fn dispatch_resident(&self, d: &Dispatch<'_>, resident: &[&GpuBuffer]) -> Result<Vec<f32>> {
        let _guard = self.dispatch_lock.lock();
        for (i, inp) in d.inputs.iter().enumerate() {
            if !self.fits(inp.len()) {
                return Err(Error::Gpu(format!("input {i} exceeds the GPU storage buffer limit")));
            }
        }
        if !self.fits(d.output_len) {
            return Err(Error::Gpu("output exceeds the GPU storage buffer limit".into()));
        }
        let kernel = self.kernel(d.key, d.source, resident.len() + d.inputs.len())?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let dev = &self.device;
        let dims = [d.width, d.height, d.count, d.extra];
        let dims_buf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("dims"), contents: bytemuck::cast_slice(&dims), usage: wgpu::BufferUsages::UNIFORM });
        let padded = |v: &[f32]| -> Vec<f32> {
            let mut p = v.to_vec();
            if p.len() < 4 {
                p.resize(4, 0.0);
            }
            p
        };
        let param_buf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("params"),
            contents: bytemuck::cast_slice(&padded(d.params)),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let input_bufs: Vec<wgpu::Buffer> = d
            .inputs
            .iter()
            .map(|inp| {
                dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("input"), contents: bytemuck::cast_slice(&padded(inp)), usage: wgpu::BufferUsages::STORAGE })
            })
            .collect();
        let out_size = (d.output_len.max(4) * 4) as u64;
        let out_buf = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("output"),
            size: out_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("staging"),
            size: out_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut entries =
            vec![wgpu::BindGroupEntry { binding: 0, resource: dims_buf.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: param_buf.as_entire_binding() }];
        let bound: Vec<&wgpu::Buffer> = resident.iter().map(|r| &r.buffer).chain(input_bufs.iter()).collect();
        for (i, b) in bound.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry { binding: 2 + i as u32, resource: b.as_entire_binding() });
        }
        entries.push(wgpu::BindGroupEntry { binding: 2 + bound.len() as u32, resource: out_buf.as_entire_binding() });
        let bind_group = dev.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(d.key), layout: &kernel.layout, entries: &entries });

        let mut encoder = dev.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(d.key) });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(d.key), timestamp_writes: None });
            pass.set_pipeline(&kernel.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(d.width.div_ceil(WORKGROUP), d.height.div_ceil(WORKGROUP), 1);
        }
        encoder.copy_buffer_to_buffer(&out_buf, 0, &staging, 0, out_size);
        self.queue.submit([encoder.finish()]);
        if let Some(err) = pollster::block_on(scope.pop()) {
            return Err(Error::Gpu(format!("kernel '{}' failed: {err}", d.key)));
        }

        let (tx, rx) = std::sync::mpsc::channel();
        staging.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).map_err(|e| Error::Gpu(e.to_string()))?;
        rx.recv().map_err(|e| Error::Gpu(e.to_string()))?.map_err(|e| Error::Gpu(e.to_string()))?;
        let out = {
            let view = staging.get_mapped_range(..).map_err(|e| Error::Gpu(e.to_string()))?;
            let floats: &[f32] = bytemuck::cast_slice(&view);
            floats[..d.output_len].to_vec()
        };
        staging.unmap();
        Ok(out)
    }
}
