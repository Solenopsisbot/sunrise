//! Hierarchical-Z (Hi-Z) reversed-Z min-depth pyramid for conservative GPU occlusion culling.
//!
//! Builds a conservative min-depth mip chain from the world pass's `Depth32Float` buffer:
//! - On devices with `wgpu::Features::SUBGROUP` (Vulkan, DX12 SM6+, Metal), runs a single-pass
//!   subgroup SPD (Single-Pass Downsampler) shader (`hiz_spd.wgsl`) that reduces all mip levels
//!   up to 4096x4096 in **one** compute dispatch using `subgroupShuffleXor`, LDS, and coherent
//!   atomic Mip-5 handoff.
//! - On devices without `SUBGROUP` (or for resolutions > 4096px tail mips), runs a portable
//!   non-subgroup compute fallback (`hiz_fallback.wgsl`) that produces bit-exact identical mips
//!   in 2–3 dispatches inside a single compute pass.
//!
//! Every mip level uses `ceil(prev_dim / 2)` dimensions and treats out-of-bounds source pixels as
//! `1.0` (the identity for reversed-Z `min` on `[0.0, 1.0]`). Consequently:
//! - Every 64x64 source tile reduces strictly within itself to 1 texel at Mip 5 (zero tile
//!   boundary overlap, zero odd-dimension 3x3 edge leaks).
//! - Any screen pixel rectangle `[px0..=px1] x [py0..=py1]` of span `S = max(px1 - px0 + 1, py1 - py0 + 1)`
//!   is conservatively covered by at most 2x2 texels at mip `ceil_log2(S) - 1`, whose `min` is
//!   guaranteed `<= min` of every depth pixel inside `[px0..=px1] x [py0..=py1]`.
//!
//! HDR parity (`docs/hdr-passes.md`): this pass only reads `Depth32Float` and writes an internal
//! `f32` storage buffer; it never reads, filters, or modifies colour or alpha targets.

use super::{
    pack_timing::{PassTiming, compute_parts},
    upload::Uploads,
};
#[cfg(test)]
use glam::{Mat4, Vec3};

/// Maximum mip levels in `HizParams::mips` (covers up to 16384x16384 source depth).
pub(crate) const MAX_MIPS: usize = 14;

/// Reversed-Z near-plane clip threshold (`z >= NEAR_DEPTH * w` counts as visible untested).
/// Matches `gpu_culling.wgsl`'s `NEAR_DEPTH`: reversed depth is 1.0 at the near plane and
/// falls toward 0.0 at the far plane; `0.5` protects anything within ~2x the near distance,
/// behind the camera (`w <= 0`), or NaN.
#[cfg(test)]
pub(crate) const NEAR_DEPTH: f32 = 0.5;

/// `hiz_spd.wgsl` / `hiz_fallback.wgsl` / `gpu_hiz_test.wgsl` / `cull_hiz.wgsl` `HizParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct HizParams {
    /// `[src_w, src_h, mip_count, flags]` (bit 0 = single_pass).
    pub src_info: [u32; 4],
    /// `[tiles_x (= w5), tiles_y (= h5), total_tiles, 0]`.
    pub tile_info: [u32; 4],
    /// Per mip `m` in `0..MAX_MIPS`: `[width, height, base_offset, 0]`.
    pub mips: [[u32; 4]; MAX_MIPS],
}

/// CPU-computed layout of a Hi-Z min-depth pyramid for a given `(src_w, src_h)` depth buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HizLayout {
    pub src_w: u32,
    pub src_h: u32,
    pub mip_count: u32,
    pub tiles_x: u32,
    pub tiles_y: u32,
    pub single_pass: bool,
    pub total_texels: u32,
    pub mips: [[u32; 4]; MAX_MIPS],
}

impl HizLayout {
    /// Compute the exact `ceil(dim / 2)` mip chain for a `(src_w, src_h)` depth buffer.
    pub(crate) fn new(src_w: u32, src_h: u32) -> Self {
        let src_w = src_w.max(1);
        let src_h = src_h.max(1);
        let tiles_x = src_w.div_ceil(64);
        let tiles_y = src_h.div_ceil(64);
        let single_pass = tiles_x <= 64 && tiles_y <= 64;

        let mut mips = [[0u32; 4]; MAX_MIPS];
        let mut w = src_w.div_ceil(2);
        let mut h = src_h.div_ceil(2);
        let mut offset = 0u32;
        let mut mip_count = 0u32;

        for slot in &mut mips {
            *slot = [w, h, offset, 0];
            offset = offset
                .checked_add(w.saturating_mul(h))
                .expect("Hi-Z pyramid texels fit in u32");
            mip_count += 1;
            if w == 1 && h == 1 {
                break;
            }
            w = w.div_ceil(2);
            h = h.div_ceil(2);
        }

        Self {
            src_w,
            src_h,
            mip_count,
            tiles_x,
            tiles_y,
            single_pass,
            total_texels: offset.max(1),
            mips,
        }
    }

    pub(crate) fn params(&self, allow_single_pass: bool) -> HizParams {
        let sp = allow_single_pass && self.single_pass;
        HizParams {
            src_info: [self.src_w, self.src_h, self.mip_count, u32::from(sp)],
            tile_info: [self.tiles_x, self.tiles_y, self.tiles_x * self.tiles_y, 0],
            mips: self.mips,
        }
    }

    /// Texel width, height and base offset of mip `m`.
    #[inline]
    pub(crate) fn mip(&self, m: u32) -> (u32, u32, u32) {
        let [w, h, off, _] = self.mips[m as usize];
        (w, h, off)
    }
}

/// Tests read the pyramid buffer back to verify bit-exact equality with the CPU reference.
const TEST_READ: wgpu::BufferUsages = if cfg!(test) {
    wgpu::BufferUsages::COPY_SRC
} else {
    wgpu::BufferUsages::empty()
};

/// Whether subgroup SPD is requested (true when the device supports `SUBGROUP` and
/// `SUNRISE_HIZ_FALLBACK` is not set to `"1"`).
fn subgroup_spd_enabled(device: &wgpu::Device) -> bool {
    device.features().contains(wgpu::Features::SUBGROUP)
        && std::env::var("SUNRISE_HIZ_FALLBACK").as_deref() != Ok("1")
}

/// GPU Hi-Z min-depth pyramid generator and storage buffer.
///
/// Shared between `GpuCulling` and `Cull` so a frame builds at most one pyramid.
pub(crate) struct HizPyramid {
    spd_pipeline: Option<wgpu::ComputePipeline>,
    spd_layout: Option<wgpu::BindGroupLayout>,
    fallback_src: wgpu::ComputePipeline,
    fallback_mip6: wgpu::ComputePipeline,
    fallback_mip12: wgpu::ComputePipeline,
    fallback_layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    pyramid: wgpu::Buffer,
    pyramid_capacity: u64,
    atomic_state: wgpu::Buffer,
    atomic_capacity: u64,
    bound_depth: Option<wgpu::TextureView>,
    spd_group: Option<wgpu::BindGroup>,
    fallback_group: Option<wgpu::BindGroup>,
    size: [u32; 2],
    layout: HizLayout,
    generation: u64,
    force_fallback: bool,
}

impl HizPyramid {
    /// Creates the Hi-Z pyramid pipelines and initial buffers, or `None` if shader compilation
    /// fails on this device.
    pub(crate) fn new(device: &wgpu::Device) -> Option<Self> {
        Self::new_with_mode(device, !subgroup_spd_enabled(device))
    }

    pub(crate) fn new_with_mode(device: &wgpu::Device, force_fallback: bool) -> Option<Self> {
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);

        let buf_entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let depth_entry = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let rw_storage = wgpu::BufferBindingType::Storage { read_only: false };

        let fallback_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Hi-Z fallback"),
            entries: &[
                buf_entry(0, wgpu::BufferBindingType::Uniform),
                depth_entry,
                buf_entry(2, rw_storage),
            ],
        });
        let fallback_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Hi-Z fallback"),
            source: wgpu::ShaderSource::Wgsl(include_str!("hiz_fallback.wgsl").into()),
        });
        let fallback_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Hi-Z fallback"),
            bind_group_layouts: &[Some(&fallback_layout)],
            ..Default::default()
        });
        let make_fallback = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("Hi-Z fallback"),
                layout: Some(&fallback_pl),
                module: &fallback_module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let fallback_src = make_fallback("downsample_src");
        let fallback_mip6 = make_fallback("downsample_mip6");
        let fallback_mip12 = make_fallback("downsample_mip12");

        let (spd_pipeline, spd_layout) =
            if !force_fallback && device.features().contains(wgpu::Features::SUBGROUP) {
                let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("Hi-Z SPD"),
                    entries: &[
                        buf_entry(0, wgpu::BufferBindingType::Uniform),
                        depth_entry,
                        buf_entry(2, rw_storage),
                        buf_entry(3, rw_storage),
                    ],
                });
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("Hi-Z SPD"),
                    source: wgpu::ShaderSource::Wgsl(include_str!("hiz_spd.wgsl").into()),
                });
                let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Hi-Z SPD"),
                    bind_group_layouts: &[Some(&layout)],
                    ..Default::default()
                });
                let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("Hi-Z SPD"),
                    layout: Some(&pl),
                    module: &module,
                    entry_point: Some("spd_build"),
                    compilation_options: Default::default(),
                    cache: None,
                });
                (Some(pipeline), Some(layout))
            } else {
                (None, None)
            };

        let internal_err = pollster::block_on(internal.pop());
        if let Some(e) = internal_err.or(pollster::block_on(validation.pop())) {
            log::warn!("Sunrise renderer: Hi-Z pyramid unavailable ({e})");
            return None;
        }

        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Hi-Z params"),
            size: std::mem::size_of::<HizParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let init_pyramid_words = 1024u64;
        let pyramid = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Hi-Z pyramid"),
            size: init_pyramid_words * 4,
            usage: wgpu::BufferUsages::STORAGE | TEST_READ,
            mapped_at_creation: false,
        });
        // Counter [0] + coherent Mip-5 handoff [1..]. Zero-initialized by WebGPU spec.
        let init_atomic_words = 4097u64;
        let atomic_state = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Hi-Z atomic state"),
            size: init_atomic_words * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Some(Self {
            spd_pipeline,
            spd_layout,
            fallback_src,
            fallback_mip6,
            fallback_mip12,
            fallback_layout,
            params,
            pyramid,
            pyramid_capacity: init_pyramid_words,
            atomic_state,
            atomic_capacity: init_atomic_words,
            bound_depth: None,
            spd_group: None,
            fallback_group: None,
            size: [0, 0],
            layout: HizLayout::new(1, 1),
            generation: 1,
            force_fallback,
        })
    }

    /// Whether the single-pass subgroup SPD path is active.
    pub(crate) fn uses_subgroups(&self) -> bool {
        self.spd_pipeline.is_some() && !self.force_fallback
    }

    /// Monotonically incremented whenever the backing `pyramid` buffer is recreated.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn params_buffer(&self) -> &wgpu::Buffer {
        &self.params
    }

    pub(crate) fn pyramid_buffer(&self) -> &wgpu::Buffer {
        &self.pyramid
    }

    #[cfg(test)]
    pub(crate) fn layout(&self) -> HizLayout {
        self.layout
    }

    /// Builds the reversed-Z min-depth Hi-Z pyramid from `depth_view` (a `Depth32Float` view with
    /// `TEXTURE_BINDING`). Resizes buffers and updates uniforms lazily only when dimensions change.
    pub(crate) fn build(
        &mut self,
        device: &wgpu::Device,
        uploads: &mut Uploads,
        encoder: &mut wgpu::CommandEncoder,
        depth_view: &wgpu::TextureView,
        timing: Option<&mut PassTiming>,
    ) {
        let tex = depth_view.texture();
        let size = [tex.width().max(1), tex.height().max(1)];
        let mut rebind = self.bound_depth.as_ref() != Some(depth_view);

        if size != self.size {
            self.size = size;
            self.layout = HizLayout::new(size[0], size[1]);

            let needed_words = u64::from(self.layout.total_texels);
            if needed_words > self.pyramid_capacity {
                self.pyramid_capacity = needed_words.next_power_of_two();
                self.pyramid = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Hi-Z pyramid"),
                    size: self.pyramid_capacity * 4,
                    usage: wgpu::BufferUsages::STORAGE | TEST_READ,
                    mapped_at_creation: false,
                });
                self.generation += 1;
                rebind = true;
            }

            if self.spd_pipeline.is_some() {
                let needed_atomic = 1 + u64::from(self.layout.tiles_x * self.layout.tiles_y);
                if needed_atomic > self.atomic_capacity {
                    self.atomic_capacity = needed_atomic.next_power_of_two();
                    self.atomic_state = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("Hi-Z atomic state"),
                        size: self.atomic_capacity * 4,
                        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    rebind = true;
                }
            }

            let params = self.layout.params(self.uses_subgroups());
            uploads.buffer(encoder, &self.params, 0, bytemuck::bytes_of(&params));
        }

        if rebind {
            self.bound_depth = Some(depth_view.clone());
            self.fallback_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Hi-Z fallback"),
                layout: &self.fallback_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(depth_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.pyramid.as_entire_binding(),
                    },
                ],
            }));
            self.spd_group = self.spd_layout.as_ref().map(|layout| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Hi-Z SPD"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.params.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(depth_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: self.pyramid.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: self.atomic_state.as_entire_binding(),
                        },
                    ],
                })
            });
        }

        let tiles_x = self.layout.tiles_x;
        let tiles_y = self.layout.tiles_y;
        let mip_count = self.layout.mip_count;
        let single_pass = self.layout.single_pass;

        if let (Some(spd), Some(spd_group)) = (&self.spd_pipeline, &self.spd_group)
            && !self.force_fallback
        {
            if single_pass || mip_count <= 6 {
                let mut build = |pass: &mut wgpu::ComputePass<'_>| {
                    pass.set_bind_group(0, spd_group, &[]);
                    pass.set_pipeline(spd);
                    pass.dispatch_workgroups(tiles_x, tiles_y, 1);
                };
                compute_parts(encoder, timing, "Hi-Z", &mut [("spd", &mut build)]);
            } else {
                // > 4096px resolution: subgroup SPD builds Mips 0..5, then fallback reduces Mips 6..13.
                let fb_group = self.fallback_group.as_ref().expect("fallback group");
                let (w5, h5, _) = self.layout.mip(5);
                let tail6 = [w5.div_ceil(64), h5.div_ceil(64)];
                let tail12 = (mip_count > 12).then(|| {
                    let (w11, h11, _) = self.layout.mip(11);
                    [w11.div_ceil(64), h11.div_ceil(64)]
                });
                let mut build = |pass: &mut wgpu::ComputePass<'_>| {
                    pass.set_bind_group(0, spd_group, &[]);
                    pass.set_pipeline(spd);
                    pass.dispatch_workgroups(tiles_x, tiles_y, 1);
                    pass.set_bind_group(0, fb_group, &[]);
                    pass.set_pipeline(&self.fallback_mip6);
                    pass.dispatch_workgroups(tail6[0], tail6[1], 1);
                    if let Some([tx, ty]) = tail12 {
                        pass.set_pipeline(&self.fallback_mip12);
                        pass.dispatch_workgroups(tx, ty, 1);
                    }
                };
                compute_parts(encoder, timing, "Hi-Z", &mut [("spd_tail", &mut build)]);
            }
            return;
        }

        let fb_group = self.fallback_group.as_ref().expect("fallback group");
        let tail6 = (mip_count > 6).then(|| {
            let (w5, h5, _) = self.layout.mip(5);
            [w5.div_ceil(64), h5.div_ceil(64)]
        });
        let tail12 = (mip_count > 12).then(|| {
            let (w11, h11, _) = self.layout.mip(11);
            [w11.div_ceil(64), h11.div_ceil(64)]
        });
        let mut build = |pass: &mut wgpu::ComputePass<'_>| {
            pass.set_bind_group(0, fb_group, &[]);
            pass.set_pipeline(&self.fallback_src);
            pass.dispatch_workgroups(tiles_x, tiles_y, 1);
            if let Some([tx, ty]) = tail6 {
                pass.set_pipeline(&self.fallback_mip6);
                pass.dispatch_workgroups(tx, ty, 1);
            }
            if let Some([tx, ty]) = tail12 {
                pass.set_pipeline(&self.fallback_mip12);
                pass.dispatch_workgroups(tx, ty, 1);
            }
        };
        compute_parts(encoder, timing, "Hi-Z", &mut [("fallback", &mut build)]);
    }
}

/// CPU reference: selects the conservative 2x2 covering mip level and texel bounds
/// `(mip, tx0, tx1, ty0, ty1)` for an inclusive pixel rectangle `[px0..=px1] x [py0..=py1]`.
#[cfg(test)]
pub(crate) fn select_mip_cpu(
    px0: u32,
    px1: u32,
    py0: u32,
    py1: u32,
    layout: &HizLayout,
) -> (u32, u32, u32, u32, u32) {
    let span = (px1 - px0 + 1).max(py1 - py0 + 1);
    let shift = if span > 2 {
        32 - (span - 1).leading_zeros()
    } else {
        1
    };
    let mip = (shift - 1).min(layout.mip_count - 1);
    let actual_shift = mip + 1;
    let (w, h, _) = layout.mip(mip);
    let tx0 = (px0 >> actual_shift).min(w - 1);
    let tx1 = (px1 >> actual_shift).min(w - 1);
    let ty0 = (py0 >> actual_shift).min(h - 1);
    let ty1 = (py1 >> actual_shift).min(h - 1);
    (mip, tx0, tx1, ty0, ty1)
}

/// CPU reference: builds the exact reversed-Z min-depth Hi-Z pyramid from a row-major
/// `src_w x src_h` depth buffer (`depth[y * src_w + x]` in `[0.0, 1.0]`).
#[cfg(test)]
pub(crate) fn build_cpu_pyramid(src_w: u32, src_h: u32, depth: &[f32]) -> (HizLayout, Vec<f32>) {
    assert_eq!(depth.len(), (src_w as usize) * (src_h as usize));
    let layout = HizLayout::new(src_w, src_h);
    let mut pyramid = vec![1.0f32; layout.total_texels as usize];

    let load_src = |x: u32, y: u32| -> f32 {
        if x < src_w && y < src_h {
            depth[(y * src_w + x) as usize]
        } else {
            1.0
        }
    };

    // Mip 0 from source.
    let (w0, h0, off0) = layout.mip(0);
    for y in 0..h0 {
        for x in 0..w0 {
            let d00 = load_src(x * 2, y * 2);
            let d10 = load_src(x * 2 + 1, y * 2);
            let d01 = load_src(x * 2, y * 2 + 1);
            let d11 = load_src(x * 2 + 1, y * 2 + 1);
            pyramid[(off0 + y * w0 + x) as usize] = d00.min(d10).min(d01.min(d11));
        }
    }

    // Mips 1..mip_count.
    for m in 1..layout.mip_count {
        let (pw, ph, poff) = layout.mip(m - 1);
        let (w, h, off) = layout.mip(m);
        let (prev_slice, cur_slice) = pyramid.split_at_mut(off as usize);
        let load_prev = |x: u32, y: u32| -> f32 {
            if x < pw && y < ph {
                prev_slice[(poff + y * pw + x) as usize]
            } else {
                1.0
            }
        };
        for y in 0..h {
            for x in 0..w {
                let d00 = load_prev(x * 2, y * 2);
                let d10 = load_prev(x * 2 + 1, y * 2);
                let d01 = load_prev(x * 2, y * 2 + 1);
                let d11 = load_prev(x * 2 + 1, y * 2 + 1);
                cur_slice[(y * w + x) as usize] = d00.min(d10).min(d01.min(d11));
            }
        }
    }

    (layout, pyramid)
}

/// CPU reference matching `gpu_hiz_test.wgsl` and `cull_hiz.wgsl`:
/// returns `true` if the camera-relative AABB `[box_lo, box_hi]` may be visible against
/// the reversed-Z min-depth Hi-Z pyramid, and `false` only when mathematically guaranteed
/// to be occluded or completely outside the viewport.
#[cfg(test)]
pub(crate) fn aabb_visible_cpu(
    box_lo: Vec3,
    box_hi: Vec3,
    view_proj: Mat4,
    layout: &HizLayout,
    pyramid: &[f32],
) -> bool {
    // Camera-inside or within 1 block of the AABB: always visible.
    if box_lo.x <= 1.0
        && box_lo.y <= 1.0
        && box_lo.z <= 1.0
        && box_hi.x >= -1.0
        && box_hi.y >= -1.0
        && box_hi.z >= -1.0
    {
        return true;
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut max_z = 0.0f32;

    for c in 0..8u32 {
        let corner = Vec3::new(
            if (c & 1) != 0 { box_hi.x } else { box_lo.x },
            if (c & 2) != 0 { box_hi.y } else { box_lo.y },
            if (c & 4) != 0 { box_hi.z } else { box_lo.z },
        );
        let p = view_proj * corner.extend(1.0);
        if p.w.is_nan() || p.z.is_nan() || p.w <= 1e-6 || p.z >= NEAR_DEPTH * p.w {
            return true;
        }
        let nx = p.x / p.w;
        let ny = p.y / p.w;
        let nz = p.z / p.w;
        if !nx.is_finite() || !ny.is_finite() || !nz.is_finite() {
            return true;
        }
        min_x = min_x.min(nx);
        min_y = min_y.min(ny);
        max_x = max_x.max(nx);
        max_y = max_y.max(ny);
        max_z = max_z.max(nz);
    }

    if max_x < -1.0 || min_x > 1.0 || max_y < -1.0 || min_y > 1.0 {
        return false;
    }

    let wf = layout.src_w as f32;
    let hf = layout.src_h as f32;
    let px0 = (((min_x * 0.5 + 0.5) * wf).floor() - 1.0).clamp(0.0, wf - 1.0) as u32;
    let px1 = ((max_x * 0.5 + 0.5) * wf).ceil().clamp(0.0, wf - 1.0) as u32;
    let py0 = (((0.5 - max_y * 0.5) * hf).floor() - 1.0).clamp(0.0, hf - 1.0) as u32;
    let py1 = ((0.5 - min_y * 0.5) * hf).ceil().clamp(0.0, hf - 1.0) as u32;

    let (mip, tx0, tx1, ty0, ty1) = select_mip_cpu(px0, px1, py0, py1, layout);
    let (w, _, base) = layout.mip(mip);
    let d00 = pyramid[(base + ty0 * w + tx0) as usize];
    let d10 = pyramid[(base + ty0 * w + tx1) as usize];
    let d01 = pyramid[(base + ty1 * w + tx0) as usize];
    let d11 = pyramid[(base + ty1 * w + tx1) as usize];
    let hiz_min_z = d00.min(d10).min(d01.min(d11));
    max_z.partial_cmp(&hiz_min_z) != Some(std::cmp::Ordering::Less)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec4;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn unit(&mut self) -> f32 {
            (self.next() >> 40) as f32 / (1u64 << 24) as f32
        }
        fn range(&mut self, lo: i32, hi: i32) -> i32 {
            let span = (hi - lo + 1) as u64;
            lo + ((self.next() >> 16) % span) as i32
        }
    }

    /// Both `hiz_spd.wgsl` (with subgroups) and `hiz_fallback.wgsl` (without subgroups) parse,
    /// validate, and translate cleanly to SPIR-V, HLSL, and MSL.
    #[test]
    fn shaders_validate_and_translate_all_backends() {
        use naga::valid::{Capabilities as C, ValidationFlags};
        let cases = [
            ("hiz_spd.wgsl", include_str!("hiz_spd.wgsl"), C::all()),
            (
                "hiz_fallback.wgsl",
                include_str!("hiz_fallback.wgsl"),
                C::all() - C::SUBGROUP - C::SUBGROUP_BARRIER - C::EARLY_DEPTH_TEST,
            ),
        ];
        for (name, src, caps) in cases {
            let module =
                naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{name} parse: {e}"));
            let info = naga::valid::Validator::new(ValidationFlags::all(), caps)
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name} validate: {e:?}"));

            // SPIR-V
            let spv_opts = naga::back::spv::Options {
                lang_version: (1, 3),
                ..Default::default()
            };
            let spv = naga::back::spv::write_vec(&module, &info, &spv_opts, None)
                .unwrap_or_else(|e| panic!("{name} SPIR-V: {e}"));
            assert!(!spv.is_empty(), "{name}: empty SPIR-V");

            // HLSL
            for entry in &module.entry_points {
                let mut hlsl = String::new();
                naga::back::hlsl::Writer::new(
                    &mut hlsl,
                    &naga::back::hlsl::Options {
                        shader_model: naga::back::hlsl::ShaderModel::V6_0,
                        ..Default::default()
                    },
                    &naga::back::hlsl::PipelineOptions {
                        entry_point: Some((entry.stage, entry.name.clone())),
                    },
                )
                .write(&module, &info, None)
                .unwrap_or_else(|e| panic!("{name} {} HLSL: {e}", entry.name));
                assert!(!hlsl.is_empty());
            }

            // MSL
            let mut msl = String::new();
            let msl_opts = naga::back::msl::Options {
                lang_version: (2, 4),
                ..Default::default()
            };
            naga::back::msl::Writer::new(&mut msl)
                .write(&module, &info, &msl_opts, &Default::default())
                .unwrap_or_else(|e| panic!("{name} MSL: {e}"));
            assert!(!msl.is_empty(), "{name}: empty MSL");
        }
    }

    /// `HizParams` layout in Rust matches `hiz_spd.wgsl` and `hiz_fallback.wgsl` byte-for-byte.
    #[test]
    fn hiz_params_layout_matches_shaders() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<HizParams>(), 256);
        for (name, src) in [
            ("hiz_spd.wgsl", include_str!("hiz_spd.wgsl")),
            ("hiz_fallback.wgsl", include_str!("hiz_fallback.wgsl")),
        ] {
            let module = naga::front::wgsl::parse_str(src).unwrap();
            let mut layouter = naga::proc::Layouter::default();
            layouter.update(module.to_ctx()).unwrap();
            let (handle, ty) = module
                .types
                .iter()
                .find(|(_, t)| t.name.as_deref() == Some("HizParams"))
                .unwrap_or_else(|| panic!("{name}: HizParams missing"));
            assert_eq!(layouter[handle].size as usize, size_of::<HizParams>());
            let naga::TypeInner::Struct { members, .. } = &ty.inner else {
                panic!("{name}: HizParams not struct");
            };
            let by_name: Vec<_> = members
                .iter()
                .map(|m| (m.name.as_deref().unwrap(), m.offset as usize))
                .collect();
            assert_eq!(
                by_name,
                vec![
                    ("src_info", offset_of!(HizParams, src_info)),
                    ("tile_info", offset_of!(HizParams, tile_info)),
                    ("mips", offset_of!(HizParams, mips)),
                ],
                "{name}"
            );
        }
    }

    /// Row-major subgroup XOR reduction in `hiz_spd.wgsl`:
    /// - In 16x16 (`lane = ly * 16 + lx`), XOR masks `1` and `16` pair every 2x2 quad
    ///   strictly inside each 32-lane subgroup.
    /// - In 8x8 (`lane = y2 * 8 + x2`), XOR masks `1, 8` (Mip 3) and `2, 16` (Mip 4)
    ///   reduce every 4x4 block strictly inside each 32-lane subgroup without a barrier.
    #[test]
    fn row_major_subgroup_xor_reduces_exact_2x2_and_4x4_blocks() {
        // 16x16 -> 8x8 via XOR 1, 16.
        let mut grid16 = [0.0f32; 256];
        for (i, v) in grid16.iter_mut().enumerate() {
            *v = ((i * 37 + 11) % 257) as f32 / 257.0;
        }
        let mut m2_sub = [0.0f32; 64];
        for lane in 0..256usize {
            assert_eq!(lane / 32, (lane ^ 1) / 32, "XOR 1 crosses 32-lane subgroup");
            assert_eq!(
                lane / 32,
                (lane ^ 16) / 32,
                "XOR 16 crosses 32-lane subgroup"
            );
            let a = grid16[lane].min(grid16[lane ^ 1]);
            let b = grid16[lane ^ 16].min(grid16[lane ^ 16 ^ 1]);
            let v = a.min(b);
            let (lx, ly) = (lane & 15, lane >> 4);
            if (lx & 1) == 0 && (ly & 1) == 0 {
                m2_sub[(ly >> 1) * 8 + (lx >> 1)] = v;
            }
        }
        for y2 in 0..8 {
            for x2 in 0..8 {
                let want = grid16[(y2 * 2) * 16 + x2 * 2]
                    .min(grid16[(y2 * 2) * 16 + x2 * 2 + 1])
                    .min(grid16[(y2 * 2 + 1) * 16 + x2 * 2])
                    .min(grid16[(y2 * 2 + 1) * 16 + x2 * 2 + 1]);
                assert_eq!(m2_sub[y2 * 8 + x2], want, "Mip 2 ({x2}, {y2})");
            }
        }
        // 8x8 -> 4x4 -> 2x2 via XOR 1, 8, 2, 16.
        let mut m3_sub = [0.0f32; 16];
        let mut m4_sub = [0.0f32; 4];
        let step = |arr: &[f32; 64], mask: usize| -> [f32; 64] {
            std::array::from_fn(|l| {
                assert_eq!(l / 32, (l ^ mask) / 32, "XOR {mask} crosses subgroup");
                arr[l].min(arr[l ^ mask])
            })
        };
        let s1 = step(&m2_sub, 1);
        let s2 = step(&s1, 8);
        for l in 0..64 {
            if (l & 9) == 0 {
                let (x3, y3) = ((l & 7) >> 1, (l >> 3) >> 1);
                m3_sub[y3 * 4 + x3] = s2[l];
            }
        }
        let s3 = step(&s2, 2);
        let s4 = step(&s3, 16);
        for l in 0..64 {
            if (l & 27) == 0 {
                let (x4, y4) = ((l >> 2) & 1, (l >> 5) & 1);
                m4_sub[y4 * 2 + x4] = s4[l];
            }
        }
        for y3 in 0..4 {
            for x3 in 0..4 {
                let want = m2_sub[(y3 * 2) * 8 + x3 * 2]
                    .min(m2_sub[(y3 * 2) * 8 + x3 * 2 + 1])
                    .min(m2_sub[(y3 * 2 + 1) * 8 + x3 * 2])
                    .min(m2_sub[(y3 * 2 + 1) * 8 + x3 * 2 + 1]);
                assert_eq!(m3_sub[y3 * 4 + x3], want, "Mip 3 ({x3}, {y3})");
            }
        }
        for y4 in 0..2 {
            for x4 in 0..2 {
                let want = m3_sub[(y4 * 2) * 4 + x4 * 2]
                    .min(m3_sub[(y4 * 2) * 4 + x4 * 2 + 1])
                    .min(m3_sub[(y4 * 2 + 1) * 4 + x4 * 2])
                    .min(m3_sub[(y4 * 2 + 1) * 4 + x4 * 2 + 1]);
                assert_eq!(m4_sub[y4 * 2 + x4], want, "Mip 4 ({x4}, {y4})");
            }
        }
    }

    /// Across even, odd, prime, tiny, non-square, 1080p, 1440p, 4K, and 8K sizes:
    /// - Mip 5 dimensions equal `(tiles_x, tiles_y)` when `mip_count > 5`.
    /// - Every mip texel equals the exact minimum of its covered source pixel rectangle.
    /// - Every possible pixel rectangle `[px0..=px1] x [py0..=py1]` selects a 2x2 (or smaller)
    ///   texel footprint (`tx1 - tx0 <= 1 && ty1 - ty0 <= 1`) whose min is `<=` every pixel in
    ///   the rectangle (zero odd-dimension edge leaks!).
    #[test]
    fn pyramid_exact_min_and_conservative_2x2_coverage_for_odd_and_even_sizes() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for &(w, h) in &[
            (1, 1),
            (2, 1),
            (1, 3),
            (3, 5),
            (5, 3),
            (7, 13),
            (16, 16),
            (17, 31),
            (63, 65),
            (64, 64),
            (65, 129),
            (137, 89),
            (257, 131),
        ] {
            let depth: Vec<f32> = (0..(w * h) as usize)
                .map(|_| {
                    if rng.next().is_multiple_of(11) {
                        0.0
                    } else {
                        rng.unit()
                    }
                })
                .collect();
            let (layout, pyr) = build_cpu_pyramid(w, h, &depth);
            if layout.mip_count > 5 {
                let (w5, h5, _) = layout.mip(5);
                assert_eq!((w5, h5), (layout.tiles_x, layout.tiles_y), "{w}x{h}");
            }
            let (wl, hl, _) = layout.mip(layout.mip_count - 1);
            assert_eq!((wl, hl), (1, 1), "{w}x{h} ends at 1x1");

            // Check every texel of every mip against brute-force source rectangle min.
            for m in 0..layout.mip_count {
                let (mw, mh, off) = layout.mip(m);
                let step = 1u32 << (m + 1);
                for ty in 0..mh {
                    for tx in 0..mw {
                        let x_end = ((tx + 1) * step).min(w);
                        let y_end = ((ty + 1) * step).min(h);
                        let mut expected = 1.0f32;
                        for sy in (ty * step)..y_end {
                            for sx in (tx * step)..x_end {
                                expected = expected.min(depth[(sy * w + sx) as usize]);
                            }
                        }
                        let got = pyr[(off + ty * mw + tx) as usize];
                        assert_eq!(
                            got.to_bits(),
                            expected.to_bits(),
                            "{w}x{h} mip {m} ({tx},{ty}): got {got} != {expected}"
                        );
                    }
                }
            }

            // Check random pixel rectangles including single-pixel & right/bottom edge rects.
            for _ in 0..300 {
                let x0 = rng.range(0, w as i32 - 1) as u32;
                let x1 = rng.range(x0 as i32, w as i32 - 1) as u32;
                let y0 = rng.range(0, h as i32 - 1) as u32;
                let y1 = rng.range(y0 as i32, h as i32 - 1) as u32;
                let (mip, tx0, tx1, ty0, ty1) = select_mip_cpu(x0, x1, y0, y1, &layout);
                assert!(tx1 - tx0 <= 1, "{w}x{h} [{x0}..={x1}] -> [{tx0}..={tx1}]");
                assert!(ty1 - ty0 <= 1, "{w}x{h} [{y0}..={y1}] -> [{ty0}..={ty1}]");
                let (mw, _, base) = layout.mip(mip);
                let hiz_min = pyr[(base + ty0 * mw + tx0) as usize]
                    .min(pyr[(base + ty0 * mw + tx1) as usize])
                    .min(
                        pyr[(base + ty1 * mw + tx0) as usize]
                            .min(pyr[(base + ty1 * mw + tx1) as usize]),
                    );
                for sy in y0..=y1 {
                    for sx in x0..=x1 {
                        let px = depth[(sy * w + sx) as usize];
                        assert!(
                            hiz_min <= px,
                            "{w}x{h} rect [{x0}..={x1}]x[{y0}..={y1}]: hiz_min {hiz_min} > pixel ({sx},{sy})={px}"
                        );
                    }
                }
            }
        }

        // Standard and extreme display resolutions fit within MAX_MIPS.
        for &(w, h, sp) in &[
            (1366, 768, true),
            (1920, 1080, true),
            (2560, 1440, true),
            (3840, 2160, true),
            (4096, 4096, true),
            (5120, 2880, false),
            (7680, 4320, false),
            (16384, 16384, false),
        ] {
            let layout = HizLayout::new(w, h);
            assert!(layout.mip_count <= MAX_MIPS as u32, "{w}x{h}");
            assert_eq!(layout.single_pass, sp, "{w}x{h}");
            let (wl, hl, _) = layout.mip(layout.mip_count - 1);
            assert_eq!((wl, hl), (1, 1), "{w}x{h}");
        }
    }

    /// Zero-false-occlusion mathematical proof across randomized scenes:
    /// - Camera inside AABB or within 1 block: ALWAYS visible.
    /// - AABB crossing near plane or behind camera: ALWAYS visible.
    /// - Non-finite / NaN view_proj: ALWAYS visible.
    /// - Any visible interior point of the AABB with `frag_z >= depth[px, py]` implies
    ///   `aabb_visible_cpu == true` (zero false occlusion!).
    /// - A box strictly behind an opaque wall (`max_z < wall_z`) IS culled (positive signal!).
    /// - Sky (`0.0`) NEVER culls any in-viewport box.
    /// - Touching occluder depth (`max_z == wall_z`) stays visible (reversed-Z `>=` polarity).
    #[test]
    fn conservative_hiz_aabb_test_has_zero_false_occlusion() {
        let (w, h) = (160u32, 91u32); // deliberately odd height!
        let mut rng = Rng(0x6A09_E667_F3BC_C908);

        // 1. Camera inside AABB / near plane / NaN transform -> ALWAYS visible even against
        //    a solid near-plane wall at depth 1.0!
        let full_wall = vec![1.0f32; (w * h) as usize];
        let (wall_layout, wall_pyr) = build_cpu_pyramid(w, h, &full_wall);
        let proj = super::super::world_projection(70.0, w as f32 / h as f32, 512.0);
        let view = crate::camera::view_matrix(0.0, 0.0);
        let vp = proj * view;

        // Camera at origin inside [-2, 2]^3.
        assert!(aabb_visible_cpu(
            Vec3::splat(-2.0),
            Vec3::splat(2.0),
            vp,
            &wall_layout,
            &wall_pyr
        ));
        // Camera within 1 block of AABB.
        assert!(aabb_visible_cpu(
            Vec3::new(0.5, -2.0, -2.0),
            Vec3::new(16.0, 14.0, 14.0),
            vp,
            &wall_layout,
            &wall_pyr
        ));
        // AABB crossing near plane (just in front of camera).
        assert!(aabb_visible_cpu(
            Vec3::new(-4.0, -4.0, -0.1),
            Vec3::new(4.0, 4.0, 16.0),
            vp,
            &wall_layout,
            &wall_pyr
        ));
        // NaN matrix: conservatively visible.
        assert!(aabb_visible_cpu(
            Vec3::new(-8.0, -8.0, 32.0),
            Vec3::new(8.0, 8.0, 48.0),
            Mat4::from_cols(Vec4::NAN, Vec4::Y, Vec4::Z, Vec4::W),
            &wall_layout,
            &wall_pyr
        ));

        // 2. Empty sky (depth 0.0 everywhere — e.g. fast 180-degree turn before Phase 2!):
        //    EVERY in-viewport AABB must pass!
        let sky = vec![0.0f32; (w * h) as usize];
        let (sky_layout, sky_pyr) = build_cpu_pyramid(w, h, &sky);
        for d in [4.0f32, 16.0, 64.0, 256.0, 480.0] {
            // Looking south (+Z in camera::view_matrix(0, 0) is +Z forward? Let's test both signs!).
            let p_pos = vp * Vec4::new(0.0, 0.0, d, 1.0);
            let sign = if p_pos.w > 0.0 { 1.0 } else { -1.0 };
            let lo = Vec3::new(-8.0, -8.0, sign * d);
            let hi = Vec3::new(8.0, 8.0, sign * d + 16.0);
            let (lo, hi) = (lo.min(hi), lo.max(hi));
            assert!(
                aabb_visible_cpu(lo, hi, vp, &sky_layout, &sky_pyr),
                "sky must never cull box at d={d}"
            );
        }

        // 3. Exact reversed-Z polarity test: wall at distance 20, test boxes at d=10 (in front),
        //    d=20 (touching), d=40 (strictly behind).
        let p_test = vp * Vec4::new(0.0, 0.0, 20.0, 1.0);
        let fwd = if p_test.w > 0.0 { 1.0f32 } else { -1.0f32 };
        let wall_clip = vp * Vec4::new(0.0, 0.0, fwd * 20.0, 1.0);
        let wall_z = wall_clip.z / wall_clip.w;
        assert!(wall_z > 0.0 && wall_z < 1.0);
        let wall_depth = vec![wall_z; (w * h) as usize];
        let (wl, wp) = build_cpu_pyramid(w, h, &wall_depth);

        let make_box = |z_near: f32, z_far: f32| {
            let a = Vec3::new(-2.0, -2.0, fwd * z_near);
            let b = Vec3::new(2.0, 2.0, fwd * z_far);
            (a.min(b), a.max(b))
        };
        let (front_lo, front_hi) = make_box(8.0, 16.0);
        assert!(
            aabb_visible_cpu(front_lo, front_hi, vp, &wl, &wp),
            "box in front of wall must stay visible"
        );
        let (touch_lo, touch_hi) = make_box(20.0, 32.0);
        assert!(
            aabb_visible_cpu(touch_lo, touch_hi, vp, &wl, &wp),
            "box touching wall depth (GreaterEqual) must stay visible"
        );
        let (behind_lo, behind_hi) = make_box(24.0, 40.0);
        assert!(
            !aabb_visible_cpu(behind_lo, behind_hi, vp, &wl, &wp),
            "box strictly behind full-screen opaque wall must be culled"
        );

        // 4. Randomized zero-false-occlusion oracle across 40 cameras with partial occluders
        //    (left half occluder wall, right half sky/far terrain, random holes) and 2,000 boxes:
        //    sample 27 interior points (3x3x3 grid including corners/faces/center) of every AABB;
        //    if ANY point projects on-screen with `pt_z >= depth[px, py]`, the Hi-Z test MUST
        //    return `true`!
        let mut total_visible_oracle = 0usize;
        let mut total_culled = 0usize;
        for _ in 0..40 {
            let yaw = rng.unit() * 360.0;
            let pitch = rng.unit() * 140.0 - 70.0;
            let fov = 40.0 + rng.unit() * 60.0;
            let far = 128.0 + rng.unit() * 512.0;
            let jitter = Mat4::from_translation(Vec3::new(
                (rng.unit() - 0.5) / w as f32,
                (rng.unit() - 0.5) / h as f32,
                0.0,
            ));
            let m = jitter
                * super::super::world_projection(fov, w as f32 / h as f32, far)
                * crate::camera::view_matrix(yaw, pitch);

            // Build a synthetic depth buffer: near wall on part of screen, holes & sky elsewhere.
            let wall_d = 0.02 + rng.unit() * 0.25;
            let split_x = rng.range(20, w as i32 - 20) as u32;
            let hole_x = rng.range(5, split_x as i32 - 1) as u32;
            let hole_y = rng.range(5, h as i32 - 5) as u32;
            let mut depth = vec![0.0f32; (w * h) as usize];
            for y in 0..h {
                for x in 0..w {
                    if x < split_x && !(x == hole_x && y == hole_y) {
                        depth[(y * w + x) as usize] = wall_d;
                    }
                }
            }
            let (layout, pyr) = build_cpu_pyramid(w, h, &depth);

            for _ in 0..50 {
                let ox = rng.range(-120, 120) as f32;
                let oy = rng.range(-80, 80) as f32;
                let oz = rng.range(-120, 120) as f32;
                let sx = 4.0 + rng.unit() * 16.0;
                let sy = 4.0 + rng.unit() * 16.0;
                let sz = 4.0 + rng.unit() * 16.0;
                let lo = Vec3::new(ox, oy, oz);
                let hi = lo + Vec3::new(sx, sy, sz);

                // Check if any sample point inside the AABB is visible against `depth`.
                let mut oracle_visible = false;
                for iz in 0..=2 {
                    for iy in 0..=2 {
                        for ix in 0..=2 {
                            let pt = Vec3::new(
                                lo.x + sx * (ix as f32 * 0.5),
                                lo.y + sy * (iy as f32 * 0.5),
                                lo.z + sz * (iz as f32 * 0.5),
                            );
                            let clip = m * pt.extend(1.0);
                            if clip.w > 0.0 {
                                let ndc = clip.truncate() / clip.w;
                                if ndc.x >= -1.0
                                    && ndc.x <= 1.0
                                    && ndc.y >= -1.0
                                    && ndc.y <= 1.0
                                    && ndc.z >= 0.0
                                    && ndc.z <= 1.0
                                {
                                    let px = ((ndc.x * 0.5 + 0.5) * w as f32)
                                        .floor()
                                        .clamp(0.0, (w - 1) as f32)
                                        as u32;
                                    let py = ((0.5 - ndc.y * 0.5) * h as f32)
                                        .floor()
                                        .clamp(0.0, (h - 1) as f32)
                                        as u32;
                                    if ndc.z >= depth[(py * w + px) as usize] {
                                        oracle_visible = true;
                                    }
                                }
                            }
                        }
                    }
                }

                let got = aabb_visible_cpu(lo, hi, m, &layout, &pyr);
                if oracle_visible {
                    assert!(
                        got,
                        "FALSE OCCLUSION: box [{lo}..{hi}] had visible sample point but Hi-Z culled it"
                    );
                    total_visible_oracle += 1;
                } else if !got {
                    total_culled += 1;
                }
            }
        }
        assert!(total_visible_oracle > 100, "exercised visible boxes");
        assert!(total_culled > 100, "exercised culled boxes");
    }

    /// GPU verification: both subgroup SPD (`hiz_spd.wgsl`) and portable fallback
    /// (`hiz_fallback.wgsl`) produce bit-exact identical Hi-Z pyramids matching the CPU reference
    /// across even, odd, prime, non-square, tiny, and 1080p resolutions.
    #[test]
    #[ignore = "daily"]
    fn gpu_hiz_spd_and_fallback_match_cpu_bit_exact() {
        let _gpu = crate::gfx::test_gpu::lock();
        let Some(adapter) = crate::gfx::test_gpu::adapter() else {
            return;
        };
        let subgroups = adapter.features() & wgpu::Features::SUBGROUP;
        let Some((device, queue)) = crate::gfx::test_gpu::optional_device_with(
            &adapter,
            &wgpu::DeviceDescriptor {
                required_features: subgroups,
                ..Default::default()
            },
        ) else {
            return;
        };

        let mut rng = Rng(0xBB67_AE85_84CA_A73B);
        let sizes = [
            (1u32, 1u32),
            (5, 3),
            (17, 31),
            (64, 64),
            (137, 89),
            (513, 67),
            (1366, 768),
            (1920, 1080),
        ];

        let mut modes: Vec<(&str, HizPyramid)> = vec![(
            "fallback",
            HizPyramid::new_with_mode(&device, true).expect("fallback Hi-Z"),
        )];
        if !subgroups.is_empty() {
            modes.push((
                "spd",
                HizPyramid::new_with_mode(&device, false).expect("SPD Hi-Z"),
            ));
        }

        let mut uploads = Uploads::new(&device);
        for &(w, h) in &sizes {
            let depth: Vec<f32> = (0..(w * h) as usize)
                .map(|_| {
                    if rng.next().is_multiple_of(13) {
                        0.0
                    } else {
                        rng.unit()
                    }
                })
                .collect();
            let (expected_layout, expected_pyr) = build_cpu_pyramid(w, h, &depth);

            // Upload depth data into a Depth32Float texture via a copy or shader; simplest portable
            // path is creating an R32Float texture? Wait: Depth32Float cannot be written via
            // queue.write_texture on all backends — render a full-screen pass writing depth from
            // a storage buffer!
            let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Hi-Z test depth"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let depth_view = depth_tex.create_view(&Default::default());
            write_test_depth(&device, &queue, &depth_view, w, h, &depth);

            for (label, hiz) in &mut modes {
                // Run twice at the same size to verify SPD counter reset works across frames!
                for iter in 0..2 {
                    let mut encoder = device.create_command_encoder(&Default::default());
                    hiz.build(&device, &mut uploads, &mut encoder, &depth_view, None);
                    uploads.finish(&encoder);
                    queue.submit([encoder.finish()]);

                    assert_eq!(hiz.layout(), expected_layout);
                    let bytes = u64::from(expected_layout.total_texels) * 4;
                    let raw = super::super::gpu_culling::tests::read(
                        &device,
                        &queue,
                        hiz.pyramid_buffer(),
                        bytes,
                    );
                    let got: Vec<f32> = raw.into_iter().map(f32::from_bits).collect();
                    assert_eq!(
                        got.len(),
                        expected_pyr.len(),
                        "{label} {w}x{h} iter {iter}: length"
                    );
                    for (idx, (&g, &e)) in got.iter().zip(&expected_pyr).enumerate() {
                        assert_eq!(
                            g.to_bits(),
                            e.to_bits(),
                            "{label} {w}x{h} iter {iter} texel {idx}: got {g} != {e}"
                        );
                    }
                }
            }
        }
    }

    /// Helper: populates a `Depth32Float` render target with exact `depth` values via a
    /// full-screen fragment shader (`@builtin(frag_depth)`).
    pub(crate) fn write_test_depth(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        depth_view: &wgpu::TextureView,
        w: u32,
        h: u32,
        depth: &[f32],
    ) {
        use wgpu::util::DeviceExt;
        const SHADER: &str = "
@group(0) @binding(0) var<uniform> dims: vec4<u32>;
@group(0) @binding(1) var<storage, read> src: array<f32>;

@vertex
fn vs(@builtin(vertex_index) v: u32) -> @builtin(position) vec4<f32> {
    let x = f32((v & 1u) * 4u) - 1.0;
    let y = f32((v & 2u) * 2u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
    let x = u32(pos.x);
    let y = u32(pos.y);
    return src[y * dims.x + x];
}
";
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Hi-Z test depth writer"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let dims_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(&[w, h, 0u32, 0u32]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let src_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(depth),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Hi-Z test depth writer"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: dims_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: src_buf.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Write test depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);
    }
}
