//! GPU pixel regression test for `add_section_geometry` `SectionQuad.color` alpha (#8662).
use super::{Globals, TERRAIN_ATTRIBUTES, section_instance, terrain_shader};
use crate::mesher::{TerrainVertex, fluid_face, pack_mod_quad_vertices};
use mod_api::SectionQuad;
use wgpu::TextureFormat as F;
use wgpu::util::DeviceExt;

fn read_pixel(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut encoder: wgpu::CommandEncoder,
    texture: &wgpu::Texture,
) -> [f32; 4] {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = buffer.slice(..16);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let raw: [u8; 4] = data[..4].try_into().unwrap();
    raw.map(|c| f32::from(c) / 255.0)
}

#[test]
#[ignore = "daily"]
fn translucent_section_quad_multiplies_sprite_alpha_without_affecting_vanilla_or_solid_emission() {
    let _gpu = crate::gfx::test_gpu::lock();
    let adapter = crate::gfx::test_gpu::adapter().expect("GPU adapter required for daily gpu test");
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("section quad alpha terrain shader"),
        source: wgpu::ShaderSource::Wgsl(terrain_shader().into()),
    });

    let mut entries = Vec::new();
    for binding in 0..13u32 {
        let ty = if binding == 0 {
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            }
        } else if binding == 2 || binding == 4 {
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)
        } else {
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                multisampled: false,
                view_dimension: if binding != 3 && binding != 12 {
                    wgpu::TextureViewDimension::D2Array
                } else {
                    wgpu::TextureViewDimension::D2
                },
            }
        };
        entries.push(wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        });
    }
    let bindings = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &entries,
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&bindings)],
        ..Default::default()
    });

    let mut globals: Globals = bytemuck::Zeroable::zeroed();
    globals.view_proj = glam::Mat4::IDENTITY.to_cols_array_2d();
    globals.fog = [1e6, 2e6, 1e6, 2e6];
    globals.filtering = [0.0, 16.0, 0.0, 0.0];
    // Enable HDR lighting mark output on non-float frame so bogus emission on solid mod quads
    // shows up directly in the output alpha (< 0.75 instead of 1.0).
    globals.hdr_light = [0.0, 0.0, 1.0, 0.0];
    globals.hdr_windows = [[0.0, 0.0, 0.0, 0.0], [1.0, 1.0, 1.0, 1.0]];

    let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::bytes_of(&globals),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let make_tex = |layers: u32, data: &[u8]| {
        device.create_texture_with_data(
            &queue,
            &wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: layers,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: F::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            data,
        )
    };
    // Layer 0: white sprite with 80% alpha (204/255). Layer 1: fully opaque white sprite.
    let sprites = make_tex(2, &[255, 255, 255, 204, 255, 255, 255, 255]).create_view(
        &wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        },
    );
    let lightmap = make_tex(1, &[255, 255, 255, 255]).create_view(&Default::default());
    let thresholds = make_tex(1, &[0, 0, 0, 0]).create_view(&Default::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());

    let resources: Vec<_> = entries
        .iter()
        .map(|entry| wgpu::BindGroupEntry {
            binding: entry.binding,
            resource: match entry.ty {
                wgpu::BindingType::Buffer { .. } => uniform.as_entire_binding(),
                wgpu::BindingType::Sampler(_) => wgpu::BindingResource::Sampler(&sampler),
                wgpu::BindingType::Texture {
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    ..
                } => wgpu::BindingResource::TextureView(&sprites),
                _ => wgpu::BindingResource::TextureView(if entry.binding == 12 {
                    &thresholds
                } else {
                    &lightmap
                }),
            },
        })
        .collect();
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &bindings,
        entries: &resources,
    });

    let instance_attr = wgpu::vertex_attr_array![5 => Float32x4];
    let buffers = [
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<TerrainVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &TERRAIN_ATTRIBUTES,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<[f32; 4]>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &instance_attr,
        }),
    ];
    let instance_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::bytes_of(&section_instance([0.0; 3], 1.0)),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let indices_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::cast_slice(&[0u16, 1, 2, 0, 2, 3]),
        usage: wgpu::BufferUsages::INDEX,
    });

    let draw_quad = |entry: &str,
                     blend: wgpu::BlendState,
                     write_mask: wgpu::ColorWrites,
                     clear: [f64; 4],
                     vertices: [TerrainVertex; 4]|
     -> [f32; 4] {
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_terrain"),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: F::Rgba8Unorm,
                    blend: Some(blend),
                    write_mask,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: F::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear[0],
                            g: clear[1],
                            b: clear[2],
                            a: clear[3],
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.set_vertex_buffer(1, instance_buf.slice(..));
            pass.set_index_buffer(indices_buf.slice(..), wgpu::IndexFormat::Uint16);
            pass.draw_indexed(0..6, 0, 0..1);
        }
        read_pixel(&device, &queue, encoder, &target)
    };

    let fullscreen_quad = |color: u32, translucent: bool| SectionQuad {
        positions: [
            [-1.0, -1.0, 0.5],
            [1.0, -1.0, 0.5],
            [1.0, 1.0, 0.5],
            [-1.0, 1.0, 0.5],
        ],
        uvs: [[0.5, 0.5]; 4],
        color,
        light: [15, 15],
        translucent,
    };

    // 1. Translucent mod quad with 25% alpha (0x40) over an 80% alpha sprite (layer 0):
    //    effective alpha = (64/255) * (204/255) ≈ 0.2008.
    let faded = pack_mod_quad_vertices(&fullscreen_quad(0x40FF_FFFF, true), 0);
    let px = draw_quad(
        "fs_translucent",
        wgpu::BlendState::ALPHA_BLENDING,
        wgpu::ColorWrites::ALL,
        [0.0, 0.0, 0.0, 0.0],
        faded,
    );
    let expected_alpha = (64.0 / 255.0) * (204.0 / 255.0);
    assert!(
        (px[0] - expected_alpha).abs() < 0.02,
        "expected blended red ≈ {expected_alpha}, got {px:?}"
    );
    assert!(
        (px[3] - expected_alpha).abs() < 0.02,
        "expected blended alpha ≈ {expected_alpha}, got {px:?}"
    );

    // 2. Translucent mod quad with 0 alpha is discarded: replace blending would show any write.
    let invisible = pack_mod_quad_vertices(&fullscreen_quad(0x00FF_FFFF, true), 1);
    let px = draw_quad(
        "fs_translucent",
        wgpu::BlendState::REPLACE,
        wgpu::ColorWrites::ALL,
        [0.0, 0.0, 1.0, 1.0],
        invisible,
    );
    assert!(
        px[0].abs() < 0.01 && (px[2] - 1.0).abs() < 0.01 && (px[3] - 1.0).abs() < 0.01,
        "0-alpha translucent mod quad should discard, got {px:?}"
    );

    // 3. Vanilla translucent water quad (fluid_face sets alpha byte to 0x8F, bit 15 clear):
    //    must keep full sprite alpha (0.8), NOT multiply by 0x8F/255.
    let water_color = fluid_face(0xFFFF_FFFF, 0);
    let water = std::array::from_fn(|i| {
        let p = fullscreen_quad(0, true).positions[i];
        TerrainVertex::new(p, [0.5, 0.5], 0, water_color, (15 * 16) | (15 * 16) << 8)
    });
    let px = draw_quad(
        "fs_translucent",
        wgpu::BlendState::ALPHA_BLENDING,
        wgpu::ColorWrites::ALL,
        [0.0, 0.0, 0.0, 0.0],
        water,
    );
    assert!(
        (px[3] - 204.0 / 255.0).abs() < 0.02,
        "vanilla water must keep full sprite alpha 0.8, got {px:?}"
    );

    // 4. fs_translucent_mark: faded mod quad (sprite.a=1.0, color.a=0x40/255 < 0.6) must discard
    //    and leave an existing HDR mark (0.25) untouched; vanilla water (sprite.a=0.8 >= 0.6)
    //    must still overwrite alpha to 1.0.
    let faded_opaque_sprite = pack_mod_quad_vertices(&fullscreen_quad(0x40FF_FFFF, true), 1);
    let px = draw_quad(
        "fs_translucent_mark",
        wgpu::BlendState::REPLACE,
        wgpu::ColorWrites::ALPHA,
        [0.0, 0.0, 0.0, 0.25],
        faded_opaque_sprite,
    );
    assert!(
        (px[3] - 0.25).abs() < 0.02,
        "faded mod quad must not wipe HDR mark, got {px:?}"
    );
    let px = draw_quad(
        "fs_translucent_mark",
        wgpu::BlendState::REPLACE,
        wgpu::ColorWrites::ALPHA,
        [0.0, 0.0, 0.0, 0.25],
        water,
    );
    assert!(
        (px[3] - 1.0).abs() < 0.02,
        "vanilla water must still clear HDR mark, got {px:?}"
    );

    // 5. Solid mod quad with arbitrary alpha (0x1E) must not get bogus HDR emission in fs_solid:
    //    output alpha stays 1.0 (unmarked), not < 0.75.
    let solid_mod = pack_mod_quad_vertices(&fullscreen_quad(0x1EFF_FFFF, false), 1);
    let px = draw_quad(
        "fs_solid",
        wgpu::BlendState::REPLACE,
        wgpu::ColorWrites::ALL,
        [0.0, 0.0, 0.0, 0.0],
        solid_mod,
    );
    assert!(
        (px[3] - 1.0).abs() < 0.01,
        "solid mod quad with 0x1E alpha must stay unmarked (alpha 1.0), got {px:?}"
    );
}
