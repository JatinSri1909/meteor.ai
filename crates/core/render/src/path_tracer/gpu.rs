use super::{GpuTimings, PathTraceOptions, World};
use bytemuck::{Pod, Zeroable};
use math::{Mat4, Vec4};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use wgpu::util::{BufferInitDescriptor, DeviceExt};
use wgpu::*;

pub(super) struct PackedScene {
    pub data: Vec<[f32; 4]>,
    pub offsets: [u32; 4],
    pub sky: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Config {
    inverse: [[f32; 4]; 4],
    image: [u32; 4],
    options: [u32; 4],
    offsets: [u32; 4],
    sky: [u32; 4],
    lens_eye: [f32; 4],
    lens_right: [f32; 4],
    lens_up: [f32; 4],
    lens_forward: [f32; 4],
}

struct FrameBuffers {
    pixels: u64,
    denoise: bool,
    guides: Buffer,
    radiance: Buffer,
    filtered: Option<Buffer>,
    rgba: Buffer,
    staging: Buffer,
}

struct Context {
    device: Device,
    queue: Queue,
    trace: ComputePipeline,
    filter: ComputePipeline,
    finish: ComputePipeline,
    scene: Option<(Vec<[f32; 4]>, Buffer)>,
    frame: Option<FrameBuffers>,
    lost: Arc<AtomicBool>,
    adapter: String,
    timestamps: bool,
}

static CONTEXT: Mutex<Option<Context>> = Mutex::new(None);

pub(super) fn render(
    world: &World<'_>,
    camera: &super::ResolvedCamera,
    inverse: Mat4,
    w: usize,
    h: usize,
    options: PathTraceOptions,
    exposure: f32,
) -> Result<(Vec<u8>, GpuTimings), String> {
    if options.samples > 512 {
        return Err("GPU path tracing supports at most 512 samples per request. Use the CPU for larger sample counts".into());
    }
    let started = std::time::Instant::now();
    let packed = world.gpu_scene()?;
    let pack_ms = started.elapsed().as_secs_f64() * 1000.0;
    let mut cache = CONTEXT
        .lock()
        .map_err(|_| "GPU renderer lock was poisoned")?;
    if cache
        .as_ref()
        .is_some_and(|c| c.lost.load(Ordering::Relaxed))
    {
        *cache = None;
    }
    if cache.is_none() {
        *cache = Some(Context::new()?);
    }
    let (pixels, mut timings) = cache
        .as_mut()
        .unwrap()
        .render(packed, camera, inverse, w, h, options, exposure)?;
    timings.pack_ms = pack_ms;
    Ok((pixels, timings))
}

impl Context {
    fn new() -> Result<Self, String> {
        let instance = Instance::new(&InstanceDescriptor {
            backends: Backends::DX12 | Backends::VULKAN | Backends::METAL,
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
            power_preference: PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .filter(|adapter| adapter.get_info().device_type != DeviceType::Cpu)
        .ok_or("No headless hardware GPU adapter found (DX12, Vulkan, or Metal)")?;
        let info = adapter.get_info();
        let features = adapter.features() & Features::TIMESTAMP_QUERY;
        let (device, queue) = pollster::block_on(adapter.request_device(
            &DeviceDescriptor {
                required_limits: adapter.limits(),
                required_features: features,
                ..Default::default()
            },
            None,
        ))
        .map_err(|e| format!("Could not initialize GPU device: {e}"))?;
        let lost = Arc::new(AtomicBool::new(false));
        let notify = Arc::clone(&lost);
        device.set_device_lost_callback(move |_, _| notify.store(true, Ordering::Relaxed));
        device.push_error_scope(ErrorFilter::Validation);
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Meteor path tracing"),
            source: ShaderSource::Wgsl(include_str!("path_trace.wgsl").into()),
        });
        let pipeline = |entry| {
            device.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let trace = pipeline("trace_image");
        let filter = pipeline("filter_image");
        let finish = pipeline("finish_image");
        if let Some(error) = pollster::block_on(device.pop_error_scope()) {
            return Err(format!("Could not compile GPU renderer: {error}"));
        }
        Ok(Self {
            device,
            queue,
            trace,
            filter,
            finish,
            scene: None,
            frame: None,
            lost,
            adapter: format!("{} ({:?})", info.name, info.backend),
            timestamps: features.contains(Features::TIMESTAMP_QUERY),
        })
    }

    fn initialized(&self, label: &str, contents: &[u8], usage: BufferUsages) -> Buffer {
        self.device.create_buffer_init(&BufferInitDescriptor {
            label: Some(label),
            contents,
            usage,
        })
    }

    fn buffer(&self, label: &str, size: u64, usage: BufferUsages) -> Buffer {
        self.device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        })
    }

    fn bind(&self, pipeline: &ComputePipeline, buffers: &[(u32, &Buffer)]) -> BindGroup {
        let entries: Vec<_> = buffers
            .iter()
            .map(|&(binding, buffer)| BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        self.device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    fn render(
        &mut self,
        packed: PackedScene,
        camera: &super::ResolvedCamera,
        inverse: Mat4,
        w: usize,
        h: usize,
        options: PathTraceOptions,
        exposure: f32,
    ) -> Result<(Vec<u8>, GpuTimings), String> {
        let bytes = bytemuck::cast_slice(&packed.data);
        let pixels = (w * h) as u64;
        let limits = self.device.limits();
        let limit = u64::from(limits.max_storage_buffer_binding_size).min(limits.max_buffer_size);
        if (bytes.len() as u64).max(pixels * 32) > limit {
            return Err("Render exceeds this GPU's storage buffer limit".into());
        }
        let mut config = Config {
            inverse: std::array::from_fn(|column| {
                let mut unit = [0.0; 4];
                unit[column] = 1.0;
                let c = inverse * Vec4::new(unit[0], unit[1], unit[2], unit[3]);
                [c.x, c.y, c.z, c.w]
            }),
            image: [w as u32, h as u32, options.samples, options.max_bounces],
            options: [options.seed, exposure.to_bits(), 0, options.denoise as u32],
            offsets: packed.offsets,
            sky: packed.sky,
            lens_eye: {
                let r = camera.thin_lens().map_or(0.0, |(r, _)| r);
                [camera.eye.x, camera.eye.y, camera.eye.z, r]
            },
            lens_right: {
                let fd = camera.thin_lens().map_or(0.0, |(_, fd)| fd);
                [camera.right.x, camera.right.y, camera.right.z, fd]
            },
            lens_up: [camera.up.x, camera.up.y, camera.up.z, camera.near],
            lens_forward: [
                camera.forward.x,
                camera.forward.y,
                camera.forward.z,
                camera.far,
            ],
        };
        self.device.push_error_scope(ErrorFilter::Validation);
        self.device.push_error_scope(ErrorFilter::OutOfMemory);
        if !self
            .scene
            .as_ref()
            .is_some_and(|(old, _)| bytemuck::cast_slice::<_, u8>(old) == bytes)
        {
            let buffer = self.initialized("Scene and BVH", bytes, BufferUsages::STORAGE);
            self.scene = Some((packed.data, buffer));
        }
        let scene = &self.scene.as_ref().unwrap().1;
        let uniform = self.initialized(
            "Camera and render options",
            bytemuck::bytes_of(&config),
            BufferUsages::UNIFORM,
        );
        if !self
            .frame
            .as_ref()
            .is_some_and(|frame| frame.pixels == pixels && frame.denoise == options.denoise)
        {
            self.frame = Some(FrameBuffers {
                pixels,
                denoise: options.denoise,
                guides: self.buffer(
                    "Surface guides",
                    if options.denoise { pixels * 32 } else { 32 },
                    BufferUsages::STORAGE,
                ),
                radiance: self.buffer("Radiance", pixels * 16, BufferUsages::STORAGE),
                filtered: options
                    .denoise
                    .then(|| self.buffer("Filtered radiance", pixels * 16, BufferUsages::STORAGE)),
                rgba: self.buffer(
                    "RGBA",
                    pixels * 4,
                    BufferUsages::STORAGE | BufferUsages::COPY_SRC,
                ),
                staging: self.buffer(
                    "Readback",
                    pixels * 4 + 80,
                    BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                ),
            });
        }
        // The context lock leases the frame until readback finishes.
        let frame = self.frame.as_ref().unwrap();
        let guides = &frame.guides;
        let first = &frame.radiance;
        let rgba = &frame.rgba;
        let staging = &frame.staging;
        let query_count = if options.denoise { 10 } else { 4 };
        let queries = self.timestamps.then(|| {
            self.device.create_query_set(&QuerySetDescriptor {
                label: Some("Render timings"),
                ty: QueryType::Timestamp,
                count: query_count,
            })
        });
        let query_bytes = if self.timestamps {
            u64::from(query_count) * 8
        } else {
            0
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let groups = ((w as u32).div_ceil(8), (h as u32).div_ceil(8));
        {
            // Short dispatches allow desktop GPU work to be scheduled between bands.
            let timestamp_writes = queries
                .as_ref()
                .map(|query_set| ComputePassTimestampWrites {
                    query_set,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                });
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: None,
                timestamp_writes,
            });
            pass.set_pipeline(&self.trace);
            let band = (512 / options.samples).clamp(8, 128).next_multiple_of(8);
            for y in (0..h).step_by(band as usize) {
                config.sky[2] = y as u32;
                let params = self.initialized(
                    "Trace band",
                    bytemuck::bytes_of(&config),
                    BufferUsages::UNIFORM,
                );
                let bind = self.bind(
                    &self.trace,
                    &[(0, &params), (1, scene), (2, guides), (3, first)],
                );
                pass.set_bind_group(0, &bind, &[]);
                pass.dispatch_workgroups(groups.0, band.min(h as u32 - y as u32).div_ceil(8), 1);
            }
        }
        let mut next_query = 2;
        let mut dispatch = |pipeline: &ComputePipeline, group: &BindGroup| {
            let timestamp_writes = queries
                .as_ref()
                .map(|query_set| ComputePassTimestampWrites {
                    query_set,
                    beginning_of_pass_write_index: Some(next_query),
                    end_of_pass_write_index: Some(next_query + 1),
                });
            next_query += 2;
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: None,
                timestamp_writes,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(groups.0, groups.1, 1);
        };
        let mut result = first;
        if let Some(second) = &frame.filtered {
            for step in [1, 2, 4] {
                config.options[2] = step;
                let params = self.initialized(
                    "Filter step",
                    bytemuck::bytes_of(&config),
                    BufferUsages::UNIFORM,
                );
                let out = if step == 2 { first } else { second };
                let bind = self.bind(
                    &self.filter,
                    &[(0, &params), (2, guides), (3, result), (4, out)],
                );
                dispatch(&self.filter, &bind);
                result = out;
            }
        }
        let finish = self.bind(&self.finish, &[(0, &uniform), (3, result), (5, rgba)]);
        dispatch(&self.finish, &finish);
        encoder.copy_buffer_to_buffer(rgba, 0, staging, 0, pixels * 4);
        if let Some(queries) = &queries {
            let resolved = self.buffer(
                "Resolved timestamps",
                query_bytes,
                BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC,
            );
            encoder.resolve_query_set(queries, 0..query_count, &resolved, 0);
            encoder.copy_buffer_to_buffer(&resolved, 0, staging, pixels * 4, query_bytes);
        }
        let submitted = std::time::Instant::now();
        self.queue.submit([encoder.finish()]);
        let oom = pollster::block_on(self.device.pop_error_scope());
        let validation = pollster::block_on(self.device.pop_error_scope());
        if let Some(error) = oom.or(validation) {
            return Err(format!("GPU render failed: {error}"));
        }
        let slice = staging.slice(..pixels * 4 + query_bytes);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        loop {
            let _ = self.device.poll(Maintain::Poll);
            if let Ok(result) = rx.try_recv() {
                result.map_err(|e| format!("GPU readback failed: {e}"))?;
                break;
            }
            if self.lost.load(Ordering::Relaxed) || submitted.elapsed().as_secs() >= 60 {
                self.lost.store(true, Ordering::Relaxed);
                return Err("GPU readback timed out or the device was lost".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        if self.lost.load(Ordering::Relaxed) {
            return Err("GPU device was lost during rendering".into());
        }
        let mut timings = GpuTimings {
            adapter: self.adapter.clone(),
            pack_ms: 0.0,
            wait_ms: submitted.elapsed().as_secs_f64() * 1000.0,
            trace_ms: None,
            filter_ms: None,
            finish_ms: None,
        };
        let data = slice.get_mapped_range();
        if self.timestamps {
            let values = data[pixels as usize * 4..]
                .chunks_exact(8)
                .map(|v| u64::from_le_bytes(v.try_into().unwrap()))
                .collect::<Vec<_>>();
            let period = f64::from(self.queue.get_timestamp_period()) / 1e6;
            let duration =
                |pair: usize| values[pair * 2 + 1].saturating_sub(values[pair * 2]) as f64 * period;
            timings.trace_ms = Some(duration(0));
            timings.filter_ms = options
                .denoise
                .then(|| duration(1) + duration(2) + duration(3));
            timings.finish_ms = Some(duration(if options.denoise { 4 } else { 1 }));
        }
        let bytes = data[..pixels as usize * 4].to_vec();
        drop(data);
        staging.unmap();
        Ok((bytes, timings))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shader_validates_without_an_adapter() {
        let source = include_str!("path_trace.wgsl");
        let module = wgpu::naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
    }

    #[test]
    #[ignore = "requires a headless hardware adapter"]
    fn recreates_the_context_after_device_destruction() {
        use crate::renderer::{
            render_path_traced, CameraView, PathTraceBackend, PathTraceOptions, RenderOptions,
            ShadingMode,
        };
        use scene::Scene;
        let scene = Scene::new();
        let view = RenderOptions {
            width: 128,
            height: 128,
            view: CameraView::Perspective,
            shading: ShadingMode::Solid,
            ..RenderOptions::default()
        };
        let settings = PathTraceOptions {
            backend: PathTraceBackend::Gpu,
            samples: 1,
            max_bounces: 1,
            ..PathTraceOptions::default()
        };
        let original = render_path_traced(&scene, &view, settings).unwrap().png;
        {
            let cache = super::CONTEXT.lock().unwrap();
            let context = cache.as_ref().unwrap();
            context.device.destroy();
            let _ = context.device.poll(wgpu::Maintain::Poll);
            assert!(context.lost.load(std::sync::atomic::Ordering::Relaxed));
        }
        let recovered = render_path_traced(&scene, &view, settings).unwrap();
        assert_eq!(recovered.backend, PathTraceBackend::Gpu);
        assert_eq!(recovered.png, original);
    }
}
