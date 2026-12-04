//! Rain and snow drawn by a shader pack's `gbuffers_weather` (spec 2.3): the game's weather
//! quads as entity vertices, their UV animation applied here rather than in Sunrise's weather
//! shader, each kind textured from its own copy of its sprite so that the pack's `texture`
//! repeats it across the column as a standalone rain or snow texture would.

pub use sunrise_render_core::{
    Vertex, WEATHER_KIND_RAIN, WEATHER_KIND_SNOW, WEATHER_MAX_RADIUS, WeatherGrid,
    WeatherTime as Time, WeatherVertex, weather_column_size, weather_rain_params,
};

/// This frame's rain and snow, when the pack draws them: their vertices, the quad indices, the
/// quads of each kind (rain, snow), each kind's sprite, and a number that changes with them.
pub struct Weather {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub quads: [std::ops::Range<u32>; 2],
    pub sprites: [Option<wgpu::TextureView>; 2],
    pub generation: u64,
}

/// What `gbuffers_weather` reads from a weather vertex: camera-relative position, the UV in
/// repeats of the sprite, colour (with vanilla's fade) and light. Weather has no normal; the
/// pack sees straight up.
pub fn inputs() -> sunrise_shaders::GbuffersInputs {
    let declarations =
        "layout(location = 0) in vec3 hz_v_pos;\nlayout(location = 1) in vec2 hz_v_uv;\n\
         layout(location = 2) in uint hz_v_overlay;\nlayout(location = 3) in vec4 hz_v_color;\n\
         layout(location = 4) in uvec4 hz_v_light;\nlayout(location = 5) in vec4 hz_v_normal;\n"
            .to_owned();
    let body = "    hz_Vertex = vec4(hz_v_pos, 1.0);\n    \
         hz_MultiTexCoord0 = vec4(hz_v_uv, 0.0, 1.0);\n    \
         hz_MultiTexCoord1 = vec4(float(hz_v_light.y), float(hz_v_light.x), 0.0, 1.0);\n    \
         hz_MultiTexCoord2 = hz_MultiTexCoord1;\n    \
         hz_Color = hz_v_color;\n    \
         hz_Normal = vec3(0.0, 1.0, 0.0);\n"
        .to_owned();
    let attributes = [
        ("vaPosition", "hz_Vertex.xyz"),
        ("vaUV0", "hz_v_uv"),
        ("vaUV2", "ivec2(hz_MultiTexCoord1.xy)"),
        ("vaColor", "hz_Color"),
        ("vaNormal", "hz_Normal"),
    ];
    sunrise_shaders::GbuffersInputs {
        declarations,
        body,
        attributes: attributes
            .iter()
            .map(|&(n, v)| (n.to_owned(), v.to_owned()))
            .collect(),
        after: String::new(),
        // Vanilla's weather drops texels below 0.1, as Sunrise's own weather shader does.
        alpha_test: Some(sunrise_shaders::AlphaTest {
            op: ">",
            reference: 0.1,
        }),
        parts: None,
        item_id_declared: false,
        far_depth: false,
        paged_maps: false,
        water_mask: false,
        water_patches: false,
    }
}

/// The UV phase of `v` at `time`: `weather_phase` of entity.wgsl, on the CPU.
pub fn phase(v: &WeatherVertex, time: Time) -> [f32; 2] {
    let [ticks, fall_ticks, partial, _] = time.values;
    let a = v.animation;
    if v.snow == 0 {
        let t = ticks + a[1] + partial;
        return [0.0, (-t / 32.0 * a[0]) % 32.0];
    }
    let t = ticks + partial;
    let du = t * 0.01 * a[2];
    let dv = t * a[3] * 0.001;
    let base = |lo: u32, hi: u32| f64::from_bits(u64::from(lo) | u64::from(hi) << 32);
    let u = (base(v.bases[0], v.bases[1]) + f64::from(du)) as f32;
    let v_base = (base(v.bases[2], v.bases[3]) + f64::from(dv)) as f32;
    [u, -(fall_ticks + partial) / 512.0 + v_base]
}

/// One kind's sprite copied out of the shared atlas: the sprite's rectangle (bits) and its view.
type Sprite = Option<([u32; 4], wgpu::TextureView)>;

/// The pack's weather vertices and the rain and snow sprites, kept across frames.
pub struct PackWeather {
    vertices: wgpu::Buffer,
    capacity: usize,
    scratch: Vec<Vertex>,
    sprites: [Sprite; 2],
    /// Bumped when a sprite is copied again.
    generation: u64,
}

impl PackWeather {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            vertices: Self::buffer(device, 64),
            capacity: 64,
            scratch: Vec::new(),
            sprites: [None, None],
            generation: 0,
        }
    }

    fn buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Shader pack weather"),
            size: (capacity * std::mem::size_of::<Vertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// This frame's rain then snow (the game emits them in that order) as entity vertices, and
    /// the sprites they read. `None` when there is none.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        upload_buffer: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Buffer, u64, &[u8]),
        atlas: &wgpu::Texture,
        weather: &[WeatherVertex],
        time: Time,
        indices: &wgpu::Buffer,
    ) -> Option<Weather> {
        if weather.is_empty() {
            return None;
        }
        let rain = weather.iter().take_while(|v| v.snow == 0).count() as u32 / 4;
        let snow = weather.len() as u32 / 4 - rain;
        for (kind, first) in [(0, weather.first()), (1, weather.get(rain as usize * 4))] {
            let Some(first) = first.filter(|v| v.snow as usize == kind) else {
                continue;
            };
            let key = first.rect.map(f32::to_bits);
            if self.sprites[kind].as_ref().is_none_or(|s| s.0 != key) {
                let view = copy_sprite(device, encoder, atlas, first.rect);
                self.sprites[kind] = Some((key, view));
                self.generation += 1;
            }
        }
        self.scratch.clear();
        self.scratch.extend(weather.iter().map(|v| {
            let [du, dv] = phase(v, time);
            Vertex {
                pos: v.pos,
                uv: [v.uv[0] + du, v.uv[1] + dv],
                layer: 0,
                color: v.color,
                light: v.light,
                normal: [0; 4],
                glint_uv: [0.0, 0.0],
            }
        }));
        if self.scratch.len() > self.capacity {
            self.capacity = self.scratch.len().next_power_of_two();
            self.vertices = Self::buffer(device, self.capacity);
        }
        upload_buffer(
            encoder,
            &self.vertices,
            0,
            bytemuck::cast_slice(&self.scratch),
        );
        let view = |k: usize| self.sprites[k].as_ref().map(|s| s.1.clone());
        Some(Weather {
            vertices: self.vertices.clone(),
            indices: indices.clone(),
            quads: [0..rain, rain..rain + snow],
            sprites: [view(0), view(1)],
            generation: self.generation,
        })
    }

    /// Expand a compact [`WeatherGrid`] directly into entity vertices for `gbuffers_weather`
    /// without constructing intermediate 80-byte [`WeatherVertex`] quads.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_grid(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        upload_buffer: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Buffer, u64, &[u8]),
        atlas: &wgpu::Texture,
        grid: &WeatherGrid,
        time: Time,
        indices: &wgpu::Buffer,
    ) -> Option<Weather> {
        if grid.is_empty() {
            return None;
        }
        for (kind, count) in [(0usize, grid.rain_count), (1usize, grid.snow_count)] {
            if count == 0 {
                continue;
            }
            let rect = grid.rects[kind];
            let key = rect.map(f32::to_bits);
            if self.sprites[kind].as_ref().is_none_or(|s| s.0 != key) {
                let view = copy_sprite(device, encoder, atlas, rect);
                self.sprites[kind] = Some((key, view));
                self.generation += 1;
            }
        }
        self.scratch.clear();
        let [cx, cy, cz] = grid.origin;
        let radius = grid.radius.clamp(0, WEATHER_MAX_RADIUS);
        let radius_sq = (radius * radius) as f32;
        let off = grid.origin_offset();
        let [ticks, fall_ticks, partial, _] = time.values;
        let mut rain = 0u32;
        let mut snow = 0u32;

        for (pass_kind, is_snow) in [(WEATHER_KIND_RAIN, false), (WEATHER_KIND_SNOW, true)] {
            if (!is_snow && grid.rain_count == 0) || (is_snow && grid.snow_count == 0) {
                continue;
            }
            let max_alpha = if is_snow { 0.8f32 } else { 1.0f32 };
            for dz in -radius..=radius {
                let Some(z) = cz.checked_add(dz) else {
                    continue;
                };
                for dx in -radius..=radius {
                    if dx == 0 && dz == 0 {
                        continue;
                    }
                    let Some(x) = cx.checked_add(dx) else {
                        continue;
                    };
                    let slot = WeatherGrid::index(dx, dz);
                    let cell = grid.cells[slot];
                    if cell.kind() != pass_kind {
                        continue;
                    }
                    let rel_x = dx as f32 + off[0];
                    let rel_z = dz as f32 + off[2];
                    let y0 = cell.bottom_rel() as f32 + off[1];
                    let y1 = cell.top_rel() as f32 + off[1];
                    let (sx, sz) = weather_column_size(slot);
                    let (hx, hz) = (sx / 2.0, sz / 2.0);
                    let (x0, x1) = (rel_x - hx, rel_x + hx);
                    let (z0, z1) = (rel_z - hz, rel_z + hz);

                    let dist_sq = rel_x * rel_x + rel_z * rel_z;
                    let t = (dist_sq / radius_sq).min(1.0);
                    let alpha = (max_alpha + t * (0.5 - max_alpha)) * grid.intensity;
                    let color = ((alpha * 255.0).floor() as i32 as u32) << 24 | 0xFF_FFFF;
                    let light = cell.packed_entity_light(is_snow);

                    let (du, dv) = if is_snow {
                        let sp = grid.snow_params[cell.snow_index() as usize];
                        let t = ticks + partial;
                        let base = |lo: u32, hi: u32| {
                            f64::from_bits(u64::from(lo) | (u64::from(hi) << 32))
                        };
                        let u = (base(sp.u_lo, sp.u_hi) + f64::from(t * 0.01 * sp.drift_u)) as f32;
                        let v = (base(sp.v_lo, sp.v_hi) + f64::from(t * sp.drift_v * 0.001)) as f32;
                        (u, -(fall_ticks + partial) / 512.0 + v)
                    } else {
                        let (speed, tick_offset) = weather_rain_params(x, z);
                        let t = ticks + tick_offset + partial;
                        (0.0, (-t / 32.0 * speed) % 32.0)
                    };
                    let bottom_y = cy + cell.bottom_rel();
                    let top_y = cy + cell.top_rel();
                    let v0 = bottom_y as f32 * 0.25 + dv;
                    let v1 = top_y as f32 * 0.25 + dv;
                    let u0 = du;
                    let u1 = 1.0 + du;
                    for (pos, uv) in [
                        ([x0, y1, z0], [u0, v0]),
                        ([x1, y1, z1], [u1, v0]),
                        ([x1, y0, z1], [u1, v1]),
                        ([x0, y0, z0], [u0, v1]),
                    ] {
                        self.scratch.push(Vertex {
                            pos,
                            uv,
                            layer: 0,
                            color,
                            light,
                            normal: [0; 4],
                            glint_uv: [0.0, 0.0],
                        });
                    }
                    if is_snow {
                        snow += 1;
                    } else {
                        rain += 1;
                    }
                }
            }
        }
        if self.scratch.is_empty() {
            return None;
        }
        if self.scratch.len() > self.capacity {
            self.capacity = self.scratch.len().next_power_of_two();
            self.vertices = Self::buffer(device, self.capacity);
        }
        upload_buffer(
            encoder,
            &self.vertices,
            0,
            bytemuck::cast_slice(&self.scratch),
        );
        let view = |k: usize| self.sprites[k].as_ref().map(|s| s.1.clone());
        Some(Weather {
            vertices: self.vertices.clone(),
            indices: indices.clone(),
            quads: [0..rain, rain..rain + snow],
            sprites: [view(0), view(1)],
            generation: self.generation,
        })
    }
}

/// A texture holding the atlas's texels under `rect` (normalised x, y, width, height), as
/// Sunrise's weather shader reads them (`weather_texel`).
pub fn copy_sprite(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    atlas: &wgpu::Texture,
    rect: [f32; 4],
) -> wgpu::TextureView {
    let size = [atlas.width() as f32, atlas.height() as f32];
    let origin = [0, 1].map(|i| (rect[i] * size[i]).round() as u32);
    let extent = [0, 1].map(|i| ((rect[i + 2] * size[i]).round() as u32).max(1));
    let extent = [0, 1].map(|i| {
        extent[i].min(
            [atlas.width(), atlas.height()][i]
                .saturating_sub(origin[i])
                .max(1),
        )
    });
    let size = wgpu::Extent3d {
        width: extent[0],
        height: extent[1],
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Shader pack weather sprite"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: atlas.format(),
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    encoder.copy_texture_to_texture(
        wgpu::TexelCopyTextureInfo {
            texture: atlas,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: origin[0],
                y: origin[1],
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        size,
    );
    texture.create_view(&Default::default())
}
