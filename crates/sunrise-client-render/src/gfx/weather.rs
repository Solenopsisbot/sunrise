//! Weather's unsplit quads (legacy fallback) and GPU-procedural `32 × 32` weather grid expander
//! (`weather_gpu.wgsl`), using the entity atlas/lightmap resources.
use crate::weather::{
    Grid, SnowParam, Time, Vertex, WEATHER_GRID_CELLS, WEATHER_KIND_RAIN, WEATHER_KIND_SNOW,
    expand_grid_to_vertices, weather_half_sizes_gpu,
};
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GridUniform {
    time: [f32; 4],
    origin_offset_intensity: [f32; 4],
    rain_rect: [f32; 4],
    snow_rect: [f32; 4],
    origin_block_radius: [i32; 4],
    dispatch: [u32; 4],
}

struct GpuGrid {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    cells: wgpu::Buffer,
    snow: wgpu::Buffer,
    snow_capacity: usize,
    sizes: wgpu::Buffer,
    uploaded_generation: u64,
    instances: u32,
}

impl GpuGrid {
    fn new(
        device: &wgpu::Device,
        adapter: &wgpu::Adapter,
        (format, linear): (wgpu::TextureFormat, bool),
        entities: &wgpu::BindGroupLayout,
    ) -> Option<Self> {
        let downlevel = adapter.get_downlevel_capabilities().flags;
        if !downlevel.contains(wgpu::DownlevelFlags::VERTEX_STORAGE)
            || device.limits().max_storage_buffers_per_shader_stage < 2
            || std::env::var_os("SUNRISE_NO_GPU_WEATHER").is_some()
        {
            return None;
        }
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty,
            count: None,
        };
        let uniform_ty = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let storage_ty = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GPU weather grid layout"),
            entries: &[
                entry(3, uniform_ty),
                entry(4, storage_ty),
                entry(5, storage_ty),
                entry(6, uniform_ty),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("GPU weather grid pipeline layout"),
            bind_group_layouts: &[Some(entities), Some(&layout)],
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("GPU weather grid"),
            source: wgpu::ShaderSource::Wgsl(
                (super::entity_shader() + include_str!("../weather_gpu.wgsl")).into(),
            ),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("GPU weather"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_weather_grid"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: Some(depth_stencil()),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_weather"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &super::linear_blend::frame_constants(format, linear),
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GPU weather grid uniform"),
            size: std::mem::size_of::<GridUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cells = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GPU weather grid cells"),
            size: (WEATHER_GRID_CELLS * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let snow_capacity = 64;
        let snow = Self::snow_buffer(device, snow_capacity);
        let half_sizes = weather_half_sizes_gpu();
        let sizes = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("GPU weather half sizes"),
            contents: bytemuck::cast_slice(&half_sizes),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let group = Self::bind(device, &layout, &uniform, &cells, &snow, &sizes);

        let internal_err = pollster::block_on(internal.pop());
        if let Some(e) = internal_err.or(pollster::block_on(validation.pop())) {
            log::warn!("Sunrise renderer: falling back to CPU weather vertices ({e})");
            return None;
        }
        Some(Self {
            pipeline,
            layout,
            group,
            uniform,
            cells,
            snow,
            snow_capacity,
            sizes,
            uploaded_generation: 0,
            instances: 0,
        })
    }

    fn snow_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GPU weather snow params"),
            size: (capacity.max(1) * std::mem::size_of::<SnowParam>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn bind(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        cells: &wgpu::Buffer,
        snow: &wgpu::Buffer,
        sizes: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GPU weather grid"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: cells.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: snow.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: sizes.as_entire_binding(),
                },
            ],
        })
    }

    fn prepare(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        uploads: &mut super::upload::Uploads,
        grid: &Grid,
        time: Time,
    ) {
        if grid.is_empty() {
            self.instances = 0;
            return;
        }
        if grid.generation != self.uploaded_generation {
            uploads.buffer(
                encoder,
                &self.cells,
                0,
                bytemuck::cast_slice(grid.cells.as_slice()),
            );
            if !grid.snow_params.is_empty() {
                if grid.snow_params.len() > self.snow_capacity {
                    self.snow_capacity = grid.snow_params.len().next_power_of_two();
                    self.snow = Self::snow_buffer(device, self.snow_capacity);
                    self.group = Self::bind(
                        device,
                        &self.layout,
                        &self.uniform,
                        &self.cells,
                        &self.snow,
                        &self.sizes,
                    );
                }
                uploads.buffer(
                    encoder,
                    &self.snow,
                    0,
                    bytemuck::cast_slice(&grid.snow_params),
                );
            }
            self.uploaded_generation = grid.generation;
        }

        let span = (grid.radius * 2 + 1) as u32;
        let stride = span * span;
        let (first_kind, passes) = match (grid.rain_count > 0, grid.snow_count > 0) {
            (true, true) => (WEATHER_KIND_RAIN, 2u32),
            (true, false) => (WEATHER_KIND_RAIN, 1u32),
            (false, true) => (WEATHER_KIND_SNOW, 1u32),
            (false, false) => {
                self.instances = 0;
                return;
            }
        };
        let off = grid.origin_offset();
        let uniform = GridUniform {
            time: time.values,
            origin_offset_intensity: [off[0], off[1], off[2], grid.intensity],
            rain_rect: grid.rects[0],
            snow_rect: grid.rects[1],
            origin_block_radius: [grid.origin[0], grid.origin[1], grid.origin[2], grid.radius],
            dispatch: [span, stride, first_kind, 0],
        };
        uploads.buffer(encoder, &self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.instances = stride * passes;
    }
}

pub(crate) struct Weather {
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    vertices: wgpu::Buffer,
    capacity: usize,
    count: u32,
    gpu_grid: Option<GpuGrid>,
    grid_active: bool,
}
impl Weather {
    /// The weather's pipeline onto a frame of `format`, holding linear light when `linear`.
    pub fn new(
        device: &wgpu::Device,
        adapter: &wgpu::Adapter,
        (format, linear): (wgpu::TextureFormat, bool),
        entities: &wgpu::BindGroupLayout,
        shader: &wgpu::ShaderModule,
    ) -> Self {
        let bindings = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Weather time"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Weather layout"),
            bind_group_layouts: &[Some(entities), Some(&bindings)],
            ..Default::default()
        });
        let attributes = wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Float32x4,
            3=>Float32x4,4=>Uint32x4,5=>Unorm8x4,6=>Uint8x4,7=>Uint32];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Weather"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_weather"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: Some(depth_stencil()),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_weather"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &super::linear_blend::frame_constants(format, linear),
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Weather time"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Weather time"),
            layout: &bindings,
            entries: &[wgpu::BindGroupEntry {
                binding: 1,
                resource: uniform.as_entire_binding(),
            }],
        });
        let gpu_grid = GpuGrid::new(device, adapter, (format, linear), entities);
        Self {
            pipeline,
            group,
            uniform,
            vertices: Self::buffer(device, 4),
            capacity: 4,
            count: 0,
            gpu_grid,
            grid_active: false,
        }
    }
    fn buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Weather vertices"),
            size: (capacity * std::mem::size_of::<Vertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
    /// Prepare either the GPU-procedural `32 × 32` weather grid (preferred when `grid` is provided
    /// and vertex storage is supported) or the legacy vertex buffer fallback. Returns the number
    /// of legacy quads that need the shared quad index buffer (`0` on the GPU-procedural path).
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        uploads: &mut super::upload::Uploads,
        grid: Option<&Grid>,
        vertices: &[Vertex],
        time: Time,
    ) -> u32 {
        self.grid_active = false;
        self.count = 0;
        if let Some(grid) = grid {
            if grid.is_empty() {
                if let Some(gpu) = &mut self.gpu_grid {
                    gpu.instances = 0;
                }
                return 0;
            }
            if let Some(gpu) = &mut self.gpu_grid {
                gpu.prepare(device, encoder, uploads, grid, time);
                self.grid_active = gpu.instances > 0;
                return 0;
            }
            // Downlevel fallback without vertex storage: expand compact grid on CPU.
            let expanded = expand_grid_to_vertices(grid);
            self.prepare_vertices(device, encoder, uploads, &expanded, time);
            return expanded.len() as u32 / 4;
        }
        self.prepare_vertices(device, encoder, uploads, vertices, time);
        vertices.len() as u32 / 4
    }
    fn prepare_vertices(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        uploads: &mut super::upload::Uploads,
        vertices: &[Vertex],
        time: Time,
    ) {
        self.count = vertices.len() as u32;
        if vertices.is_empty() {
            return;
        }
        if vertices.len() > self.capacity {
            self.capacity = vertices.len().next_power_of_two();
            self.vertices = Self::buffer(device, self.capacity);
        }
        uploads.buffer(encoder, &self.vertices, 0, bytemuck::cast_slice(vertices));
        uploads.buffer(encoder, &self.uniform, 0, bytemuck::bytes_of(&time));
    }
    /// The classic pipeline, for its layouts.
    pub fn pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }
    /// The GPU-procedural weather `@group(1)` layout, when supported.
    pub fn grid_layout(&self) -> Option<&wgpu::BindGroupLayout> {
        self.gpu_grid.as_ref().map(|g| &g.layout)
    }
    /// `draw` with another pipeline pair (`legacy`, `gpu_grid`) matching `Oit`'s feature stages.
    pub fn draw_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        legacy_pipeline: &wgpu::RenderPipeline,
        grid_pipeline: Option<&wgpu::RenderPipeline>,
        entities: &wgpu::BindGroup,
    ) {
        if self.grid_active
            && let (Some(gpu), Some(pipeline)) = (&self.gpu_grid, grid_pipeline)
            && gpu.instances > 0
        {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, entities, &[]);
            pass.set_bind_group(1, &gpu.group, &[]);
            pass.draw(0..6, 0..gpu.instances);
            return;
        }
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(legacy_pipeline);
        pass.set_bind_group(0, entities, &[]);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.draw_indexed(0..self.count / 4 * 6, 0, 0..1);
    }
    /// Draws the streaks.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, entities: &wgpu::BindGroup) {
        if self.grid_active
            && let Some(gpu) = &self.gpu_grid
            && gpu.instances > 0
        {
            pass.set_pipeline(&gpu.pipeline);
            pass.set_bind_group(0, entities, &[]);
            pass.set_bind_group(1, &gpu.group, &[]);
            pass.draw(0..6, 0..gpu.instances);
            return;
        }
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, entities, &[]);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        // The renderer binds the shared triangle-list quad indices.
        pass.draw_indexed(0..self.count / 4 * 6, 0, 0..1);
    }
}

/// RenderPipelines.WEATHER: depth-tested, but no depth write, so the water
/// and glass drawn behind the rain still show through it.
fn depth_stencil() -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: wgpu::TextureFormat::Depth32Float,
        depth_write_enabled: Some(false),
        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
        stencil: Default::default(),
        bias: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use crate::weather::{Parameters, Time};
    use wgpu::util::DeviceExt;

    #[test]
    fn weather_writes_no_depth() {
        let depth = super::depth_stencil();
        assert_eq!(depth.depth_write_enabled, Some(false));
        assert_eq!(
            depth.depth_compare,
            Some(wgpu::CompareFunction::GreaterEqual)
        );
    }

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct Case {
        animation: [f32; 4],
        bases: [u32; 4],
        time: [f32; 4],
        uv: [f32; 2],
        snow: u32,
        _pad: u32,
    }

    /// Execute the production WGSL math, rather than a Rust translation of it.
    /// Requires a GPU; run explicitly on renderer changes, not on headless CI.
    #[test]
    #[ignore = "requires a Vulkan/Metal/DX12 adapter"]
    fn weather_shader_uvs_match_legacy_bits() {
        let _gpu = crate::gfx::test_gpu::lock();
        let adapter = crate::gfx::test_gpu::adapter().unwrap();
        eprintln!("weather parity adapter: {:?}", adapter.get_info());
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
        let mut cases = Vec::new();
        let mut expected = Vec::new();
        for i in 0..4096i32 {
            let x = i.wrapping_mul(45_238_971);
            let z = i.wrapping_mul(-418_711).wrapping_add(i32::MIN);
            let p = Parameters::new(x, z);
            let bases = p.snow_base.map(f64::to_bits);
            for ticks in [-1, 0, 511, 512, 131_071, 131_072, i64::MAX] {
                let partial = [0.0, 0.5, 0.999, f32::from_bits(0x3f7fffff)][i as usize % 4];
                for snow in [false, true] {
                    let column = p.column(snow, ticks, x, -64, 320, z, 0, partial);
                    let uv = [1.0, if i & 1 == 0 { -16.0 } else { 80.0 }];
                    cases.push(Case {
                        animation: [
                            p.rain_speed,
                            p.rain_tick_offset,
                            p.snow_drift[0],
                            p.snow_drift[1],
                        ],
                        bases: [
                            bases[0] as u32,
                            (bases[0] >> 32) as u32,
                            bases[1] as u32,
                            (bases[1] >> 32) as u32,
                        ],
                        time: Time::new(ticks, partial).values,
                        uv,
                        snow: u32::from(snow),
                        _pad: 0,
                    });
                    expected.push([
                        (uv[0] + column.u_offset).to_bits(),
                        (uv[1] + column.v_offset).to_bits(),
                    ]);
                }
            }
        }
        // Force halfway rounding, cancellation, zero, tiny bases and either
        // sign of drift. Gaussian seeds alone rarely land on exact midpoints.
        for base in [
            0.0,
            2.0f64.powi(-53),
            0.5,
            0.5 + 2.0f64.powi(-25),
            0.5 + 2.0f64.powi(-25) + 2.0f64.powi(-53),
            0.5 + 2.0f64.powi(-14) + 2.0f64.powi(-53),
            1.0 - 2.0f64.powi(-53),
        ] {
            for delta in [0.0f32, -0.0, -0.5, 0.5, 1024.0, -1024.0, 2.0f32.powi(-40)] {
                // time=100, u scale=.01 -> delta exactly, v is unused.
                let bits = base.to_bits();
                cases.push(Case {
                    animation: [3.0, 0.0, delta, 0.0],
                    bases: [bits as u32, (bits >> 32) as u32, 0, 0],
                    time: [100.0, 0.0, 0.0, 0.0],
                    uv: [0.0, 0.0],
                    snow: 1,
                    _pad: 0,
                });
                expected.push([((base + f64::from(delta)) as f32).to_bits(), 0]);
            }
        }
        let expected: Vec<[u32; 4]> = expected
            .into_iter()
            .map(|bits| {
                let uv = bits.map(f32::from_bits);
                let texel = [
                    256 + ((uv[0] - uv[0].floor()) * 16.0).floor() as u32,
                    512 + ((uv[1] - uv[1].floor()) * 32.0).floor() as u32,
                ];
                [bits[0], bits[1], texel[0], texel[1]]
            })
            .collect();
        let math = include_str!("../entity.wgsl")
            .split("// WEATHER_MATH_BEGIN")
            .nth(1)
            .unwrap()
            .split("// WEATHER_MATH_END")
            .next()
            .unwrap();
        let source = format!(
            "{math}\n{}",
            r#"
    struct Case { animation: vec4<f32>, bases: vec4<u32>, time: vec4<f32>, uv: vec2<f32>, snow: u32, pad: u32 }
    @group(0) @binding(0) var<storage, read> cases: array<Case>;
    @group(0) @binding(1) var<storage, read_write> results: array<vec4<u32>>;
    @compute @workgroup_size(64) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&cases) { return; }
    let c = cases[id.x];
    let uv = c.uv + weather_phase(c.animation, c.bases, c.snow, c.time);
    let texel = weather_texel(uv, vec4(0.25, 0.5, 0.015625, 0.03125), vec2(1024u));
    results[id.x] = vec4(bitcast<vec2<u32>>(uv), vec2<u32>(texel));
    }"#
        );
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Weather parity"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Weather parity"),
            layout: None,
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&cases),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let size = (expected.len() * 16) as u64;
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((cases.len() as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, size);
        queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        readback.map_async(wgpu::MapMode::Read, .., move |r| tx.send(r).unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        rx.recv().unwrap().unwrap();
        let mapped = readback.get_mapped_range(..).unwrap();
        let actual: &[[u32; 4]] = bytemuck::cast_slice(&mapped);
        for (i, (actual, expected)) in actual.iter().zip(&expected).enumerate() {
            assert_eq!(
                actual, expected,
                "case {i}, snow={}, time={:?}, animation={:?}",
                cases[i].snow, cases[i].time, cases[i].animation
            );
        }
        eprintln!("{} GPU weather UV cases matched bit for bit", cases.len());
    }
}
