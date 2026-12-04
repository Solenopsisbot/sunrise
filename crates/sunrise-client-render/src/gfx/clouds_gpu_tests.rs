//! The compute emitter and its draw on a real device: the faces `clouds_gpu.wgsl` emits are
//! vanilla's mesh (`clouds::cells` order, `face_mask` faces) face for face, and the frame the
//! instanced draw paints is, byte for byte, the one vanilla's own mesh paints through the CPU
//! cloud pipeline (`vs_cloud_plain`).
use super::GpuClouds;
use crate::clouds::{self, CLOUD_HEIGHT, GpuFace, Input};
use crate::gfx::{Globals, Vertex, entity_draw::ENTITY_ATTRIBUTES, test_gpu};
use bytemuck::Zeroable;
use glam::{DVec3, Mat4};
use sunrise_render_core::frustum::{Frustum, frustum_planes_from_view_proj};
use wgpu::util::DeviceExt;

const SIZE: u32 = 96;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A non-square pattern that wraps within the radius, with lone cells (every side face) and
/// solid runs (no inner walls).
fn texture() -> (u32, u32, Vec<bool>) {
    let (w, h) = (24u32, 32u32);
    let cells = (0..w * h)
        .map(|i| {
            let (x, z) = (i % w, i / w);
            (x + z) % 2 == 0 || x % 5 == 0 || z % 7 == 3
        })
        .collect();
    (w, h, cells)
}

struct Case {
    camera: DVec3,
    range: i32,
    fast: bool,
    yaw: f32,
    pitch: f32,
}

fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    for fast in [false, true] {
        for (camera, range) in [
            // Below the layer, negative coordinates: the pattern wraps.
            (DVec3::new(-5000.3, 120.0, -3210.7), 6),
            // The layer's bottom exactly: both horizontal faces.
            (DVec3::new(15.2, f64::from(CLOUD_HEIGHT), 27.8), 4),
            // Inside the layer: the 3x3 cells' inward faces.
            (
                DVec3::new(99_999.7, f64::from(CLOUD_HEIGHT) + 2.0, -44.1),
                8,
            ),
            // Above, at a range whose candidates span many workgroups.
            (DVec3::new(400.0, 260.0, 800.0), 32),
            // The longest Cloud Distance: more workgroups than one scan pass covers.
            (DVec3::new(-77.0, 150.0, 13.0), 128),
        ] {
            for (yaw, pitch) in [(0.0, -30.0), (135.0, 10.0), (250.0, 80.0)] {
                out.push(Case {
                    camera,
                    range,
                    fast,
                    yaw,
                    pitch,
                });
            }
        }
    }
    out
}

fn input<'a>(texture: &'a (u32, u32, Vec<bool>), case: &Case) -> Input<'a> {
    Input {
        texture,
        uv: [0.375, 0.625],
        camera: case.camera,
        time: 123_456,
        partial_tick: 0.75,
        range: case.range,
        fast: case.fast,
        color: [0.95, 0.9, 0.85, 0.8],
        height: CLOUD_HEIGHT,
    }
}

fn read_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
    len: u64,
) -> Vec<u8> {
    if len == 0 {
        return Vec::new();
    }
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: len,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, len);
    queue.submit([encoder.finish()]);
    staging.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    staging.slice(..).get_mapped_range().unwrap().to_vec()
}

fn read_texture(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Vec<u8> {
    let pitch = (SIZE * 4).div_ceil(256) * 256;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(pitch * SIZE),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pitch),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);
    staging.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let mapped = staging.slice(..).get_mapped_range().unwrap();
    mapped
        .chunks_exact(pitch as usize)
        .flat_map(|row| row[..(SIZE * 4) as usize].to_vec())
        .collect()
}

/// The entity bind group (`entity_binding_entries`) with `globals` and white 1x1 textures.
fn entity_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    globals: &Globals,
) -> wgpu::BindGroup {
    let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::bytes_of(globals),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let white = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        Default::default(),
        &[255; 4],
    );
    let view = white.create_view(&Default::default());
    let sampler = device.create_sampler(&Default::default());
    let entries: Vec<_> = (0..8)
        .map(|binding| wgpu::BindGroupEntry {
            binding,
            resource: match binding {
                0 => uniform.as_entire_binding(),
                b if b % 2 == 0 => wgpu::BindingResource::Sampler(&sampler),
                _ => wgpu::BindingResource::TextureView(&view),
            },
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &entries,
    })
}

/// The CPU cloud pipeline as `Renderer::new` builds it (`Clouds`: back faces culled, depth
/// written, alpha blended, `vs_cloud_plain` / `fs_cloud_plain`), its uniform alone in group 1.
fn cpu_pipeline(
    device: &wgpu::Device,
    entity: &wgpu::BindGroupLayout,
    cloud: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(crate::gfx::entity_draw::entity_shader().into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(entity), Some(cloud)],
        ..Default::default()
    });
    let constants = crate::gfx::linear_blend::frame_constants(FORMAT, false);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_cloud_plain"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &ENTITY_ATTRIBUTES,
            })],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_cloud_plain"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            targets: &[Some(wgpu::ColorTargetState {
                format: FORMAT,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn target(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: SIZE,
            height: SIZE,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn begin_pass(
    encoder: &mut wgpu::CommandEncoder,
    color: &wgpu::TextureView,
    depth: &wgpu::TextureView,
) -> wgpu::RenderPass<'static> {
    encoder
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.5,
                        g: 0.7,
                        b: 1.0,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        })
        .forget_lifetime()
}

/// Every case on one device: the faces emitted for the native draw are vanilla's mesh culled per
/// cell to the frustum, a shader pack's expanded vertices are its whole mesh, and the frames the
/// instanced draw paints, at the camera and after sub-cell motion, are the frames vanilla's whole
/// mesh paints, to the byte.
#[test]
#[ignore = "daily"]
fn gpu_clouds_emit_and_draw_vanillas_mesh() {
    let _gpu = test_gpu::lock();
    let Some(adapter) = test_gpu::adapter() else {
        return;
    };
    let Some((device, queue)) = test_gpu::optional_device_with(&adapter, &Default::default())
    else {
        return;
    };
    let entity_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &crate::gfx::entity_draw::entity_binding_entries(),
    });
    let cloud_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let cloud_uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: std::mem::size_of::<clouds::Uniform>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let cloud_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &cloud_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: cloud_uniform.as_entire_binding(),
        }],
    });
    let Some(mut gpu) = GpuClouds::new(
        &device,
        &adapter,
        (FORMAT, false),
        &entity_layout,
        &cloud_uniform,
    ) else {
        test_gpu::skip_or_fail(format_args!(
            "GPU clouds need compute, vertex storage and indirect draws on {:?}",
            adapter.get_info()
        ));
        return;
    };
    let cpu = cpu_pipeline(&device, &entity_layout, &cloud_layout);
    let texture = texture();
    let mut uploads = crate::gfx::upload::Uploads::new(&device);
    let sky = [128u8, 179, 255, 255];
    let mut drawn = 0;
    for case in cases() {
        let input = input(&texture, &case);
        let label = format!(
            "camera {} range {} fast {} yaw {} pitch {}",
            case.camera, case.range, case.fast, case.yaw, case.pitch
        );
        let view = crate::gfx::View::screen(case.yaw, case.pitch, 70.0, 1.0, 4096.0);
        let view_proj = view.view_proj(Mat4::IDENTITY);
        let frustum = Frustum::from_planes(frustum_planes_from_view_proj(view_proj));
        // Native clouds cull per cell; a shader pack's (`expand_for_pack`) keep the whole disk.
        for (cull, expand_for_pack) in [(Some(&frustum), false), (None, true)] {
            // `reference_gpu_faces` is vanilla's mesh (`gpu_cloud_faces_match_vanilla_cpu_
            // reference_fast_and_fancy`), filtered by `Frustum::intersects` per cell when culling.
            let expected = clouds::reference_gpu_faces(&input, cull);
            let mut encoder = device.create_command_encoder(&Default::default());
            assert!(gpu.prepare_and_dispatch(
                &device,
                &mut encoder,
                &mut uploads,
                &cloud_uniform,
                &input,
                &frustum,
                expand_for_pack,
            ));
            uploads.finish(&encoder);
            queue.submit([encoder.finish()]);
            let indirect = read_buffer(&device, &queue, &gpu.indirect_buffer, 48);
            let count = u32::from_le_bytes(indirect[4..8].try_into().unwrap());
            let emitted: Vec<GpuFace> = bytemuck::pod_collect_to_vec(&read_buffer(
                &device,
                &queue,
                &gpu.faces_buffer,
                u64::from(count) * 8,
            ));
            let culled = cull.is_some();
            assert_eq!(emitted.len(), expected.len(), "{label} culled {culled}");
            assert!(emitted == expected, "{label} culled {culled}: faces differ");
            if expand_for_pack {
                // A shader pack's `gbuffers_clouds` draws the expanded triangles unindexed: each
                // face's vanilla quad through the quad index pattern (0, 1, 2, 0, 2, 3).
                let want: Vec<Vertex> = expected
                    .iter()
                    .flat_map(|f| {
                        let q = f.vertices(input.uv);
                        [q[0], q[1], q[2], q[0], q[2], q[3]]
                    })
                    .collect();
                let (buffer, _) = gpu.pack_vertices.as_ref().expect("pack vertices");
                let got = read_buffer(
                    &device,
                    &queue,
                    buffer,
                    (want.len() * std::mem::size_of::<Vertex>()) as u64,
                );
                assert!(
                    got == bytemuck::cast_slice::<_, u8>(&want),
                    "{label}: the shader pack's expanded vertices differ"
                );
            }
        }

        // The frames: the GPU clouds as `draw_classic` draws them, against vanilla's whole mesh
        // through the CPU pipeline, at the camera and moved within its cell.
        let mut globals = Globals::zeroed();
        globals.view_proj = view_proj.to_cols_array_2d();
        // The cloud fog's end (`fog_ends.y`) inside the disk: the faded edge is drawn too.
        globals.fog_ends = [0.0, case.range as f32 * 16.0 * 0.8, 0.0, 0.0];
        let entity = entity_group(&device, &queue, &entity_layout, &globals);
        for shift in [DVec3::ZERO, DVec3::new(0.25, 0.0, -0.25)] {
            let input = Input {
                camera: case.camera + shift,
                ..input
            };
            let vertices: Vec<Vertex> = clouds::reference_gpu_faces(&input, None)
                .iter()
                .flat_map(|f| f.vertices(input.uv))
                .collect();
            let quads = vertices.len() as u32 / 4;
            let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let indices = crate::gfx::Renderer::quad_indices(&device, quads.max(1));
            let (_, uniform) = input.gpu_state();
            let mut frames = Vec::new();
            for gpu_path in [true, false] {
                let color = target(&device, FORMAT);
                let depth = target(&device, wgpu::TextureFormat::Depth32Float);
                let (color_view, depth_view) = (
                    color.create_view(&Default::default()),
                    depth.create_view(&Default::default()),
                );
                let mut encoder = device.create_command_encoder(&Default::default());
                if gpu_path {
                    assert!(gpu.prepare_and_dispatch(
                        &device,
                        &mut encoder,
                        &mut uploads,
                        &cloud_uniform,
                        &input,
                        &frustum,
                        false,
                    ));
                } else {
                    queue.write_buffer(&cloud_uniform, 0, bytemuck::bytes_of(&uniform));
                }
                uploads.finish(&encoder);
                {
                    let mut pass = begin_pass(&mut encoder, &color_view, &depth_view);
                    if gpu_path {
                        gpu.draw_classic(&mut pass, &entity);
                    } else if quads > 0 {
                        pass.set_pipeline(&cpu);
                        pass.set_bind_group(0, &entity, &[]);
                        pass.set_bind_group(1, &cloud_group, &[]);
                        pass.set_vertex_buffer(0, vertex_buffer.slice(..));
                        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..quads * 6, 0, 0..1);
                    }
                }
                queue.submit([encoder.finish()]);
                frames.push(read_texture(&device, &queue, &color));
            }
            drawn += usize::from(frames[1].as_chunks::<4>().0.iter().any(|p| *p != sky));
            if frames[0] != frames[1] {
                let differing = frames[0]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(frames[1].as_chunks::<4>().0)
                    .filter(|(a, b)| a != b)
                    .count();
                panic!(
                    "{label} shift {shift}: {differing} pixels of the GPU clouds' frame differ \
                     from vanilla's mesh"
                );
            }
        }
    }
    assert!(drawn > 0, "no case drew a cloud");
}
