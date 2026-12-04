//! 8 KiB GPU-procedural instanced cloud emitter (`clouds_gpu.wgsl` + `clouds_gpu_draw.wgsl`).
//!
//! Uploads `clouds.png`'s 1-bit occupancy mask once per resource pack, runs a deterministic
//! 3-stage compute prefix-sum pass in exact vanilla 26.3 Manhattan ring order (`clouds::CellIter`),
//! and renders Classic, HDR mark, OIT, and shader-pack (`gbuffers_clouds`) clouds via
//! `draw_indirect` with zero CPU meshing or per-cell vertex uploads.

use sunrise_render_core::frustum::Frustum;
use sunrise_render_shaderpack::pack_post;

const FLAG_FAST: u32 = 1;
const FLAG_SHOW_UP: u32 = 2;
const FLAG_SHOW_DOWN: u32 = 4;
const FLAG_FRUSTUM_CULL: u32 = 8;

/// Byte offsets inside [`GpuClouds::indirect`]:
/// - `0..16`: native `DrawIndirectArgs` (`vertex_count=6, instance_count=faces, 0, 0`)
/// - `16..32`: shader-pack `DrawIndirectArgs` (`vertex_count=faces*6, instance_count=1, 0, 0`)
/// - `32..48`: `cloud_expand_pack` `DispatchWorkgroupsIndirectArgs` (`ceil(faces/64), 1, 1`)
const INDIRECT_BYTES: u64 = 48;
const PACK_INDIRECT_OFFSET: u64 = 16;
const PACK_DISPATCH_OFFSET: u64 = 32;

const WORKGROUP_SIZE: u32 = 256;
const INITIAL_WG_SLOTS: u32 = 512;
const INITIAL_FACES: u32 = 4096;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CloudGpuParams {
    frustum: [[f32; 4]; 6],
    offset: [f32; 4],
    uv: [f32; 4],
    dims: [i32; 4],
    counts: [u32; 4],
    limits: [u32; 4],
}

pub(crate) struct GpuClouds {
    count_pipeline: wgpu::ComputePipeline,
    scan_pipeline: wgpu::ComputePipeline,
    emit_pipeline: wgpu::ComputePipeline,
    expand_pack_pipeline: wgpu::ComputePipeline,
    compute_layout: wgpu::BindGroupLayout,
    pack_expand_layout: wgpu::BindGroupLayout,
    draw_layout: wgpu::BindGroupLayout,
    classic_pipeline: wgpu::RenderPipeline,
    hdr_mark_pipeline: wgpu::RenderPipeline,

    params_buffer: wgpu::Buffer,
    mask_buffer: wgpu::Buffer,
    mask_words_capacity: usize,
    mask_key: Option<(usize, usize, u32, u32)>,
    mask_has_filled: bool,

    wg_scan_buffer: wgpu::Buffer,
    wg_scan_capacity: u32,
    faces_buffer: wgpu::Buffer,
    faces_capacity: u32,
    indirect_buffer: wgpu::Buffer,
    pack_vertices: Option<(wgpu::Buffer, u32)>,

    compute_group: wgpu::BindGroup,
    draw_group: wgpu::BindGroup,
    pack_expand_group: Option<wgpu::BindGroup>,

    active: bool,
    pack_expanded: bool,
}

impl GpuClouds {
    /// Construct the GPU cloud compute and draw pipelines when the device supports compute
    /// shaders, vertex storage reads, and indirect draws.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        device: &wgpu::Device,
        adapter: &wgpu::Adapter,
        (frame_format, linear_light): (wgpu::TextureFormat, bool),
        entity_bindings: &wgpu::BindGroupLayout,
        cloud_uniform: &wgpu::Buffer,
    ) -> Option<Self> {
        let downlevel = adapter.get_downlevel_capabilities().flags;
        let limits = device.limits();
        if !super::animate::SpriteAnimator::compute(adapter, device)
            || !downlevel.contains(wgpu::DownlevelFlags::VERTEX_STORAGE)
            || !downlevel.contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION)
            || limits.max_storage_buffers_per_shader_stage < 4
            || std::env::var_os("SUNRISE_NO_GPU_CLOUDS").is_some()
        {
            return None;
        }

        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);

        let storage_entry = |binding, visibility, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let uniform_entry = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };

        let compute_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GPU clouds compute layout"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::COMPUTE),
                storage_entry(1, wgpu::ShaderStages::COMPUTE, true),
                storage_entry(2, wgpu::ShaderStages::COMPUTE, false),
                storage_entry(3, wgpu::ShaderStages::COMPUTE, false),
                storage_entry(4, wgpu::ShaderStages::COMPUTE, false),
            ],
        });
        let pack_expand_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("GPU clouds pack expand layout"),
                entries: &[
                    uniform_entry(0, wgpu::ShaderStages::COMPUTE),
                    storage_entry(3, wgpu::ShaderStages::COMPUTE, false),
                    storage_entry(5, wgpu::ShaderStages::COMPUTE, false),
                    // The indirect arguments, read-only: the same dispatch reads them as its
                    // indirect arguments, and a writable binding may not share its usage scope.
                    storage_entry(6, wgpu::ShaderStages::COMPUTE, true),
                ],
            });
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GPU clouds draw layout"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX),
                storage_entry(2, wgpu::ShaderStages::VERTEX, true),
            ],
        });

        let compute_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("GPU clouds compute"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../clouds_gpu.wgsl").into()),
        });
        let compute_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("GPU clouds compute pipeline layout"),
                bind_group_layouts: &[Some(&compute_layout)],
                ..Default::default()
            });
        let pack_expand_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("GPU clouds pack expand pipeline layout"),
                bind_group_layouts: &[Some(&pack_expand_layout)],
                ..Default::default()
            });

        let make_compute = |label, layout: &wgpu::PipelineLayout, entry_point| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                module: &compute_module,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let count_pipeline =
            make_compute("GPU clouds count", &compute_pipeline_layout, "cloud_count");
        let scan_pipeline = make_compute("GPU clouds scan", &compute_pipeline_layout, "cloud_scan");
        let emit_pipeline = make_compute("GPU clouds emit", &compute_pipeline_layout, "cloud_emit");
        let expand_pack_pipeline = make_compute(
            "GPU clouds pack expand",
            &pack_expand_pipeline_layout,
            "cloud_expand_pack",
        );

        let draw_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("GPU clouds draw"),
            source: wgpu::ShaderSource::Wgsl(
                (super::entity_shader() + include_str!("../clouds_gpu_draw.wgsl")).into(),
            ),
        });
        let render_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("GPU clouds render layout"),
            bind_group_layouts: &[Some(entity_bindings), Some(&draw_layout)],
            ..Default::default()
        });
        let frame_constants = super::linear_blend::frame_constants(frame_format, linear_light);
        let alpha_blend = wgpu::BlendState::ALPHA_BLENDING;

        let make_render = |label, fragment, depth_write, blend, write_mask| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&render_layout),
                vertex: wgpu::VertexState {
                    module: &draw_shader,
                    entry_point: Some("vs_cloud_gpu_plain"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &draw_shader,
                    entry_point: Some(fragment),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &frame_constants,
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format: frame_format,
                        blend: Some(blend),
                        write_mask,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let classic_pipeline = make_render(
            "GPU clouds",
            "fs_cloud_plain",
            true,
            alpha_blend,
            wgpu::ColorWrites::ALL,
        );
        let hdr_mark_pipeline = make_render(
            "GPU HDR cloud mark",
            "fs_hdr_cloud_mark_plain",
            false,
            wgpu::BlendState::REPLACE,
            wgpu::ColorWrites::ALPHA,
        );

        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GPU clouds params"),
            size: std::mem::size_of::<CloudGpuParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // 256×256 1-bit occupancy mask = 8 KiB (2048 u32 words).
        let mask_words_capacity = 2048;
        let mask_buffer = Self::make_mask_buffer(device, mask_words_capacity);
        let wg_scan_buffer = Self::make_wg_scan_buffer(device, INITIAL_WG_SLOTS);
        let faces_buffer = Self::make_faces_buffer(device, INITIAL_FACES);
        let indirect_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GPU clouds indirect"),
            size: INDIRECT_BYTES,
            // COPY_SRC: the tests read the emitted face count back.
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::INDIRECT
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        let compute_group = Self::bind_compute(
            device,
            &compute_layout,
            &params_buffer,
            &mask_buffer,
            &wg_scan_buffer,
            &faces_buffer,
            &indirect_buffer,
        );
        let draw_group = Self::bind_draw(device, &draw_layout, cloud_uniform, &faces_buffer);

        let internal_err = pollster::block_on(internal.pop());
        if let Some(e) = internal_err.or(pollster::block_on(validation.pop())) {
            log::warn!("Sunrise renderer: falling back to CPU cloud mesh ({e})");
            return None;
        }

        Some(Self {
            count_pipeline,
            scan_pipeline,
            emit_pipeline,
            expand_pack_pipeline,
            compute_layout,
            pack_expand_layout,
            draw_layout,
            classic_pipeline,
            hdr_mark_pipeline,
            params_buffer,
            mask_buffer,
            mask_words_capacity,
            mask_key: None,
            mask_has_filled: false,
            wg_scan_buffer,
            wg_scan_capacity: INITIAL_WG_SLOTS,
            faces_buffer,
            faces_capacity: INITIAL_FACES,
            indirect_buffer,
            pack_vertices: None,
            compute_group,
            draw_group,
            pack_expand_group: None,
            active: false,
            pack_expanded: false,
        })
    }

    fn make_mask_buffer(device: &wgpu::Device, words: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GPU clouds occupancy mask"),
            size: (words.max(1) * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn make_wg_scan_buffer(device: &wgpu::Device, slots: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GPU clouds workgroup scan"),
            size: u64::from(slots.max(2)) * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        })
    }

    fn make_faces_buffer(device: &wgpu::Device, faces: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GPU clouds faces"),
            size: u64::from(faces.max(1)) * std::mem::size_of::<crate::clouds::GpuFace>() as u64,
            // COPY_SRC: the tests read the emitted faces back.
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    fn make_pack_vertices_buffer(device: &wgpu::Device, faces: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GPU clouds pack vertices"),
            size: u64::from(faces.max(1)) * 6 * std::mem::size_of::<super::Vertex>() as u64,
            // COPY_SRC: the tests read the expanded vertices back.
            usage: wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    fn bind_compute(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        params: &wgpu::Buffer,
        mask: &wgpu::Buffer,
        wg_scan: &wgpu::Buffer,
        faces: &wgpu::Buffer,
        indirect: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GPU clouds compute"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: mask.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wg_scan.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: faces.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: indirect.as_entire_binding(),
                },
            ],
        })
    }

    fn bind_draw(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        cloud_uniform: &wgpu::Buffer,
        faces: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GPU clouds draw"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: cloud_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: faces.as_entire_binding(),
                },
            ],
        })
    }

    fn bind_pack_expand(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        params: &wgpu::Buffer,
        faces: &wgpu::Buffer,
        indirect: &wgpu::Buffer,
        pack_vertices: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GPU clouds pack expand"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: faces.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: indirect.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: pack_vertices.as_entire_binding(),
                },
            ],
        })
    }

    /// The `@group(1)` bind group layout shared with `Oit`'s GPU cloud pipelines.
    pub(crate) fn draw_layout(&self) -> &wgpu::BindGroupLayout {
        &self.draw_layout
    }

    pub(crate) fn active(&self) -> bool {
        self.active
    }

    pub(crate) fn clear(&mut self) {
        self.active = false;
        self.pack_expanded = false;
    }

    /// Upload the 1-bit occupancy mask if changed, upload per-frame cloud params, and dispatch the
    /// deterministic Manhattan-ring compute emitter.
    ///
    /// Returns `true` when GPU clouds are active for this frame, or `false` when the requested
    /// cloud distance exceeds device compute/storage limits (in which case the caller may fall
    /// back to the CPU mesh).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_and_dispatch(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        uploads: &mut super::upload::Uploads,
        cloud_uniform: &wgpu::Buffer,
        input: &crate::clouds::Input<'_>,
        frustum: &Frustum,
        expand_for_pack: bool,
    ) -> bool {
        self.active = false;
        self.pack_expanded = false;

        let (w, h, cells) = input.texture;
        if *w == 0 || *h == 0 || cells.is_empty() {
            return true;
        }
        let key = (cells.as_ptr() as usize, cells.len(), *w, *h);
        let mut rebind_compute = false;
        let mut rebind_draw = false;
        let mut rebind_pack = false;

        if self.mask_key != Some(key) {
            let (words, filled_count) = crate::clouds::pack_occupancy_bits(*w, *h, cells);
            let mask_bytes = (words.len() * 4) as u64;
            if mask_bytes > device.limits().max_storage_buffer_binding_size {
                return false;
            }
            if words.len() > self.mask_words_capacity {
                self.mask_words_capacity = words.len().next_power_of_two();
                self.mask_buffer = Self::make_mask_buffer(device, self.mask_words_capacity);
                rebind_compute = true;
            }
            uploads.buffer(encoder, &self.mask_buffer, 0, bytemuck::cast_slice(&words));
            self.mask_key = Some(key);
            self.mask_has_filled = filled_count > 0;
        }

        let (state, uniform) = input.gpu_state();
        uploads.buffer(encoder, cloud_uniform, 0, bytemuck::bytes_of(&uniform));
        if !self.mask_has_filled || state.radius < 0 {
            return true;
        }

        let total_candidates = crate::clouds::manhattan_candidates(state.radius);
        let num_workgroups = total_candidates.div_ceil(WORKGROUP_SIZE).max(1);
        let limits = device.limits();
        if num_workgroups > limits.max_compute_workgroups_per_dimension {
            return false;
        }

        let inside_layer = state.show_up && state.show_down;
        let max_faces =
            crate::clouds::max_faces_upper_bound(state.radius, state.fast, inside_layer);
        let max_faces_bytes =
            u64::from(max_faces) * std::mem::size_of::<crate::clouds::GpuFace>() as u64;
        if max_faces_bytes > limits.max_storage_buffer_binding_size {
            return false;
        }
        if expand_for_pack {
            let pack_bytes = u64::from(max_faces) * 6 * std::mem::size_of::<super::Vertex>() as u64;
            if pack_bytes > limits.max_storage_buffer_binding_size
                || pack_bytes > limits.max_buffer_size
            {
                return false;
            }
        }

        let needed_wg_slots = num_workgroups + 1;
        if needed_wg_slots > self.wg_scan_capacity {
            self.wg_scan_capacity = needed_wg_slots.next_power_of_two();
            self.wg_scan_buffer = Self::make_wg_scan_buffer(device, self.wg_scan_capacity);
            rebind_compute = true;
        }
        if max_faces > self.faces_capacity {
            self.faces_capacity = max_faces
                .next_power_of_two()
                .min((limits.max_storage_buffer_binding_size / 8) as u32);
            self.faces_buffer = Self::make_faces_buffer(device, self.faces_capacity);
            rebind_compute = true;
            rebind_draw = true;
            rebind_pack = true;
        }
        if expand_for_pack {
            let need_alloc = self
                .pack_vertices
                .as_ref()
                .is_none_or(|(_, cap)| max_faces > *cap);
            if need_alloc {
                let max_cap = (limits
                    .max_storage_buffer_binding_size
                    .min(limits.max_buffer_size)
                    / (6 * std::mem::size_of::<super::Vertex>() as u64))
                    as u32;
                let cap = max_faces.next_power_of_two().min(max_cap).max(max_faces);
                self.pack_vertices = Some((Self::make_pack_vertices_buffer(device, cap), cap));
                rebind_pack = true;
            }
        }

        if rebind_compute {
            self.compute_group = Self::bind_compute(
                device,
                &self.compute_layout,
                &self.params_buffer,
                &self.mask_buffer,
                &self.wg_scan_buffer,
                &self.faces_buffer,
                &self.indirect_buffer,
            );
        }
        if rebind_draw {
            self.draw_group =
                Self::bind_draw(device, &self.draw_layout, cloud_uniform, &self.faces_buffer);
        }
        if expand_for_pack
            && (rebind_pack || self.pack_expand_group.is_none())
            && let Some((buf, _)) = &self.pack_vertices
        {
            self.pack_expand_group = Some(Self::bind_pack_expand(
                device,
                &self.pack_expand_layout,
                &self.params_buffer,
                &self.faces_buffer,
                &self.indirect_buffer,
                buf,
            ));
        }

        let mut flags = 0u32;
        if state.fast {
            flags |= FLAG_FAST;
        }
        if state.show_up {
            flags |= FLAG_SHOW_UP;
        }
        if state.show_down {
            flags |= FLAG_SHOW_DOWN;
        }
        // Shader packs may displace vertices in `gbuffers_clouds.vsh`, so leave their cloud disk
        // unculled (matching the CPU path); native clouds frustum-cull per cell on the GPU.
        if !expand_for_pack {
            flags |= FLAG_FRUSTUM_CULL;
        }

        let off = uniform.offset();
        let params = CloudGpuParams {
            frustum: frustum.planes().map(|p| p.to_array()),
            offset: [off[0], off[1], off[2], 0.0],
            uv: [input.uv[0], input.uv[1], 0.0, 0.0],
            dims: [
                state.origin_x,
                state.origin_z,
                state.width as i32,
                state.height as i32,
            ],
            counts: [state.radius as u32, total_candidates, num_workgroups, flags],
            limits: [self.faces_capacity, 0, 0, 0],
        };
        uploads.buffer(encoder, &self.params_buffer, 0, bytemuck::bytes_of(&params));

        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("GPU clouds"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &self.compute_group, &[]);
            pass.set_pipeline(&self.count_pipeline);
            pass.dispatch_workgroups(num_workgroups, 1, 1);

            pass.set_pipeline(&self.scan_pipeline);
            pass.dispatch_workgroups(1, 1, 1);

            pass.set_pipeline(&self.emit_pipeline);
            pass.dispatch_workgroups(num_workgroups, 1, 1);

            if expand_for_pack && let Some(pack_group) = &self.pack_expand_group {
                pass.set_pipeline(&self.expand_pack_pipeline);
                pass.set_bind_group(0, pack_group, &[]);
                pass.dispatch_workgroups_indirect(&self.indirect_buffer, PACK_DISPATCH_OFFSET);
            }
        }

        self.active = true;
        self.pack_expanded = expand_for_pack;
        true
    }

    pub(crate) fn draw_classic(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        entity_group: &wgpu::BindGroup,
    ) {
        if !self.active {
            return;
        }
        pass.set_pipeline(&self.classic_pipeline);
        pass.set_bind_group(0, entity_group, &[]);
        pass.set_bind_group(1, &self.draw_group, &[]);
        pass.draw_indirect(&self.indirect_buffer, 0);
    }

    pub(crate) fn draw_hdr_mark(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        entity_group: &wgpu::BindGroup,
    ) {
        if !self.active {
            return;
        }
        pass.set_pipeline(&self.hdr_mark_pipeline);
        pass.set_bind_group(0, entity_group, &[]);
        pass.set_bind_group(1, &self.draw_group, &[]);
        pass.draw_indirect(&self.indirect_buffer, 0);
    }

    pub(crate) fn draw_oit(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        entity_group: &wgpu::BindGroup,
    ) {
        if !self.active {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, entity_group, &[]);
        pass.set_bind_group(1, &self.draw_group, &[]);
        pass.draw_indirect(&self.indirect_buffer, 0);
    }

    pub(crate) fn pack_clouds(
        &self,
        cloud_group: &wgpu::BindGroup,
        indices: &wgpu::Buffer,
    ) -> Option<pack_post::Clouds> {
        if !self.active || !self.pack_expanded {
            return None;
        }
        let (vertices, _) = self.pack_vertices.as_ref()?;
        Some(pack_post::Clouds {
            vertices: vertices.clone(),
            group: cloud_group.clone(),
            indices: indices.clone(),
            quads: 0,
            indirect: Some((self.indirect_buffer.clone(), PACK_INDIRECT_OFFSET)),
        })
    }
}

#[cfg(test)]
#[path = "clouds_gpu_tests.rs"]
mod tests;
