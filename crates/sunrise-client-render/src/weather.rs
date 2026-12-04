//! Rain and snow columns around the camera (`WeatherEffectRenderer`).
//!
//! Vanilla draws each column as one camera-facing quad whose texture
//! coordinates run past 0..1 (`v` advances a quarter of the texture per block,
//! so `rain.png` repeats every 4 blocks) and relies on a repeating sampler.
//! The live renderer repeats UVs inside the atlas sprite in its shader, using
//! cached coordinate-only [`Parameters`]. The reference [`tile`] path splits
//! at whole repeats and remains available for CPU callers and parity probes.
use sunrise_core::random::{LegacyRandom, RandomSource};

/// `WeatherEffectRenderer.ColumnInstance`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    pub x: i32,
    pub z: i32,
    pub bottom_y: i32,
    pub top_y: i32,
    pub u_offset: f32,
    pub v_offset: f32,
    /// Vanilla packed light (`LightCoordsUtil.pack`: block << 4 | sky << 20).
    pub light_coords: i32,
}

/// One vertex of a column quad, in vanilla's emission order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnVertex {
    /// Camera-relative position.
    pub pos: [f32; 3],
    /// Texture coordinates before wrapping (the sampler repeats).
    pub uv: [f32; 2],
    /// ARGB (`ARGB.white(alpha)`).
    pub color: u32,
    pub light_coords: i32,
}

/// The random seed of a column (`extractRenderState`).
pub fn column_seed(x: i32, z: i32) -> i32 {
    sunrise_render_core::weather_column_seed(x, z)
}

/// The column's random source, seeded as `random.setSeed(seed)`.
pub fn column_random(x: i32, z: i32) -> LegacyRandom {
    LegacyRandom::new(i64::from(column_seed(x, z)))
}

/// Coordinate-only random values. Keep the snow bases as doubles: rounding them
/// before adding the float drift changes vanilla's UVs at rounding boundaries.
#[derive(Clone, Copy, Debug)]
pub struct Parameters {
    pub rain_speed: f32,
    pub rain_tick_offset: f32,
    pub snow_base: [f64; 2],
    pub snow_drift: [f32; 2],
}
impl Parameters {
    pub fn new(x: i32, z: i32) -> Self {
        let rain_speed = 3.0 + column_random(x, z).next_float();
        let mut random = column_random(x, z);
        let u = random.next_double();
        let du = random.next_gaussian() as f32;
        let v = random.next_double();
        let dv = random.next_gaussian() as f32;
        Self {
            rain_speed,
            rain_tick_offset: (x
                .wrapping_mul(x)
                .wrapping_mul(3121)
                .wrapping_add(x.wrapping_mul(45_238_971))
                .wrapping_add(z.wrapping_mul(z).wrapping_mul(418_711))
                .wrapping_add(z.wrapping_mul(13761))
                & 255) as f32,
            snow_base: [u, v],
            snow_drift: [du, dv],
        }
    }

    /// CPU reference for fixtures and GPU differential tests. The public random
    /// source helpers below retain their original draw/advancement semantics.
    #[allow(clippy::too_many_arguments)]
    pub fn column(
        self,
        snow: bool,
        ticks: i64,
        x: i32,
        bottom_y: i32,
        top_y: i32,
        z: i32,
        light_coords: i32,
        partial: f32,
    ) -> Column {
        let time = (ticks & 131_071) as f32 + partial;
        let (u_offset, v_offset, light_coords) = if snow {
            let u = (self.snow_base[0] + f64::from(time * 0.01 * self.snow_drift[0])) as f32;
            let v = (self.snow_base[1] + f64::from(time * self.snow_drift[1] * 0.001)) as f32;
            let fall = -((ticks & 511) as f32 + partial) / 512.0;
            let (block, sky) = (light_coords >> 4 & 15, light_coords >> 20 & 15);
            (
                u,
                fall + v,
                ((block * 3 + 15) / 4) << 4 | ((sky * 3 + 15) / 4) << 20,
            )
        } else {
            let offset = -(((ticks & 131_071) as f32 + self.rain_tick_offset) + partial) / 32.0
                * self.rain_speed;
            (0.0, offset % 32.0, light_coords)
        };
        Column {
            x,
            z,
            bottom_y,
            top_y,
            u_offset,
            v_offset,
            light_coords,
        }
    }
}

/// Direct-mapped 32x32 cache: at most 1024 coordinate keys, including after
/// teleports or radius changes. Full keys disambiguate collisions and wrapping.
/// Nothing world-dependent is cached, so dimension/biome/pack changes need no
/// invalidation; the caller still samples heights, precipitation and light.
pub struct ParameterCache {
    entries: Box<[Option<((i32, i32), Parameters)>]>,
}
impl Default for ParameterCache {
    fn default() -> Self {
        Self {
            entries: vec![None; 32 * 32].into_boxed_slice(),
        }
    }
}
impl ParameterCache {
    pub fn get(&mut self, x: i32, z: i32) -> Parameters {
        let index = ((z as u32 & 31) * 32 + (x as u32 & 31)) as usize;
        let entry = &mut self.entries[index];
        if let Some((key, parameters)) = entry
            && *key == (x, z)
        {
            return *parameters;
        }
        let parameters = Parameters::new(x, z);
        *entry = Some(((x, z), parameters));
        parameters
    }
}

pub use sunrise_render_core::{
    WEATHER_GRID_CELLS, WEATHER_GRID_SIDE, WEATHER_KIND_NONE, WEATHER_KIND_RAIN, WEATHER_KIND_SNOW,
    WEATHER_MAX_RADIUS, WeatherGrid as Grid, WeatherGridCell as GridCell,
    WeatherSnowParam as SnowParam, WeatherTime as Time, WeatherVertex as Vertex,
    weather_half_sizes_gpu, weather_rain_params,
};

/// Invalidation key for [`GridCache`]: the camera's integer block, clamped radius, and world /
/// biome / lighting revisions that affect column height, precipitation type, or light level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridKey {
    pub origin: [i32; 3],
    pub radius: i32,
    pub sea_level: i32,
    pub biome_zoom_seed: i64,
    pub dim_tag: u64,
    pub world_revision: u64,
    pub chunk_revision: u64,
    pub light_revision: u64,
}

/// Caches the compact `32 × 32` weather column grid (`4 KiB`) across sub-block frames so the
/// surrounding heightmap, biome precipitation, and block/sky light are queried only when the
/// camera crosses a block boundary or world/lighting state changes.
#[derive(Default)]
pub struct GridCache {
    key: Option<GridKey>,
    parameters: ParameterCache,
    grid: Grid,
}

impl GridCache {
    /// Update per-frame camera/intensity/sprite state and rebuild the `32 × 32` grid only when
    /// `key` changed.
    ///
    /// `sample_column(x, z)` returns `Some((bottom_y, top_y, is_snow, raw_light))` for active
    /// precipitation columns (`top_y > bottom_y`), or `None` when dry/skipped.
    pub fn prepare(
        &mut self,
        key: GridKey,
        camera: [f64; 3],
        intensity: f32,
        rects: [[f32; 4]; 2],
        mut sample_column: impl FnMut(i32, i32) -> Option<(i32, i32, bool, u8)>,
    ) -> Option<&Grid> {
        if intensity <= 0.0 {
            return None;
        }
        let radius = key.radius.clamp(0, WEATHER_MAX_RADIUS);
        let key = GridKey { radius, ..key };
        if self.key != Some(key) {
            self.grid.cells.fill(GridCell::EMPTY);
            self.grid.snow_params.clear();
            let [cx, cy, cz] = key.origin;
            let mut rain_count = 0u32;
            let mut snow_count = 0u32;
            for z in cz.saturating_sub(radius)..=cz.saturating_add(radius) {
                let dz = z - cz;
                for x in cx.saturating_sub(radius)..=cx.saturating_add(radius) {
                    let dx = x - cx;
                    // The camera's own column divides 0/0 in vanilla (`column_size`) and renders
                    // zero pixels; leaving it empty avoids NaN geometry in GPU/HDR passes.
                    if dx == 0 && dz == 0 {
                        continue;
                    }
                    let Some((y0, y1, snow, raw_light)) = sample_column(x, z) else {
                        continue;
                    };
                    if y1 <= y0 {
                        continue;
                    }
                    let slot = Grid::index(dx, dz);
                    if snow {
                        let params = self.parameters.get(x, z);
                        let snow_idx = self.grid.snow_params.len() as u32;
                        self.grid
                            .snow_params
                            .push(SnowParam::new(params.snow_base, params.snow_drift));
                        self.grid.cells[slot] =
                            GridCell::pack(y0 - cy, y1 - cy, raw_light, true, snow_idx);
                        snow_count += 1;
                    } else {
                        self.grid.cells[slot] =
                            GridCell::pack(y0 - cy, y1 - cy, raw_light, false, 0);
                        rain_count += 1;
                    }
                }
            }
            self.grid.origin = key.origin;
            self.grid.radius = radius;
            self.grid.rain_count = rain_count;
            self.grid.snow_count = snow_count;
            self.grid.generation = self.grid.generation.wrapping_add(1).max(1);
            self.key = Some(key);
        }
        self.grid.camera = camera;
        self.grid.intensity = intensity;
        self.grid.rects = rects;
        (!self.grid.is_empty()).then_some(&self.grid)
    }

    /// The last built grid, if any.
    pub fn grid(&self) -> &Grid {
        &self.grid
    }
}

/// CPU fallback / reference expansion of a compact [`Grid`] into legacy [`Vertex`] quads (rain
/// first, then snow, in exact vanilla `(z, x)` order).
pub fn expand_grid_to_vertices(grid: &Grid) -> Vec<Vertex> {
    if grid.is_empty() {
        return Vec::new();
    }
    let [cx, cy, cz] = grid.origin;
    let radius = grid.radius.clamp(0, WEATHER_MAX_RADIUS);
    let mut out = Vec::with_capacity(grid.total_columns() as usize * 4);
    for (pass_kind, snow) in [(WEATHER_KIND_RAIN, false), (WEATHER_KIND_SNOW, true)] {
        if (!snow && grid.rain_count == 0) || (snow && grid.snow_count == 0) {
            continue;
        }
        let rect = grid.rects[usize::from(snow)];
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
                let cell = grid.cells[Grid::index(dx, dz)];
                if cell.kind() != pass_kind {
                    continue;
                }
                let column = Column {
                    x,
                    z,
                    bottom_y: cy + cell.bottom_rel(),
                    top_y: cy + cell.top_rel(),
                    u_offset: 0.0,
                    v_offset: 0.0,
                    light_coords: cell.light_coords(snow),
                };
                let parameters = if snow {
                    let sp = grid.snow_params[cell.snow_index() as usize];
                    Parameters {
                        rain_speed: 0.0,
                        rain_tick_offset: 0.0,
                        snow_base: [
                            f64::from_bits(u64::from(sp.u_lo) | (u64::from(sp.u_hi) << 32)),
                            f64::from_bits(u64::from(sp.v_lo) | (u64::from(sp.v_hi) << 32)),
                        ],
                        snow_drift: [sp.drift_u, sp.drift_v],
                    }
                } else {
                    let (rain_speed, rain_tick_offset) = weather_rain_params(x, z);
                    Parameters {
                        rain_speed,
                        rain_tick_offset,
                        snow_base: [0.0, 0.0],
                        snow_drift: [0.0, 0.0],
                    }
                };
                out.extend(vertices(
                    &column,
                    parameters,
                    snow,
                    grid.camera,
                    radius,
                    grid.intensity,
                    rect,
                ));
            }
        }
    }
    out
}

/// Emit a single quad, retaining column_quad's position, fade, UV rounding and
/// light semantics. The zero phase leaves the shader to animate both UV axes.
pub fn vertices(
    column: &Column,
    parameters: Parameters,
    snow: bool,
    camera: [f64; 3],
    radius: i32,
    intensity: f32,
    rect: [f32; 4],
) -> [Vertex; 4] {
    let quad = column_quad(
        column,
        camera,
        if snow { 0.8 } else { 1.0 },
        radius,
        intensity,
    );
    let lc = column.light_coords;
    let light = ((lc >> 20 & 15) * 16) as u32 | (((lc >> 4 & 15) * 16) as u32) << 8;
    let [u, v] = parameters.snow_base.map(f64::to_bits);
    quad.map(|q| Vertex {
        pos: q.pos,
        uv: q.uv,
        rect,
        animation: [
            parameters.rain_speed,
            parameters.rain_tick_offset,
            parameters.snow_drift[0],
            parameters.snow_drift[1],
        ],
        bases: [u as u32, (u >> 32) as u32, v as u32, (v >> 32) as u32],
        color: q.color,
        light,
        snow: u32::from(snow),
    })
}

/// `createRainColumnInstance`.
#[allow(clippy::too_many_arguments)]
pub fn rain_column(
    random: &mut impl RandomSource,
    ticks: i64,
    x: i32,
    bottom_y: i32,
    top_y: i32,
    z: i32,
    light_coords: i32,
    partial: f32,
) -> Column {
    let wrapped_ticks = (ticks & 131_071) as i32;
    let tick_offset = x
        .wrapping_mul(x)
        .wrapping_mul(3121)
        .wrapping_add(x.wrapping_mul(45_238_971))
        .wrapping_add(z.wrapping_mul(z).wrapping_mul(418_711))
        .wrapping_add(z.wrapping_mul(13761))
        & 0xFF;
    let speed = 3.0 + random.next_float();
    let offset = -((wrapped_ticks + tick_offset) as f32 + partial) / 32.0 * speed;
    Column {
        x,
        z,
        bottom_y,
        top_y,
        u_offset: 0.0,
        v_offset: offset % 32.0,
        light_coords,
    }
}

/// `createSnowColumnInstance`: snow drifts sideways and is brightened.
#[allow(clippy::too_many_arguments)]
pub fn snow_column(
    random: &mut impl RandomSource,
    ticks: i64,
    x: i32,
    bottom_y: i32,
    top_y: i32,
    z: i32,
    light_coords: i32,
    partial: f32,
) -> Column {
    let wrapped_ticks = (ticks & 131_071) as i32;
    let time = wrapped_ticks as f32 + partial;
    let u = random.next_double();
    let u = (u + f64::from(time * 0.01 * random.next_gaussian() as f32)) as f32;
    let v = random.next_double();
    let v = (v + f64::from(time * random.next_gaussian() as f32 * 0.001)) as f32;
    let v_offset = -((ticks & 511) as f32 + partial) / 512.0;
    let (block, sky) = (light_coords >> 4 & 15, light_coords >> 20 & 15);
    Column {
        x,
        z,
        bottom_y,
        top_y,
        u_offset: u,
        v_offset: v_offset + v,
        light_coords: ((block * 3 + 15) / 4) << 4 | ((sky * 3 + 15) / 4) << 20,
    }
}

/// The constructor's 32x32 table of horizontal column half-widths, indexed
/// relative to the camera block. The camera's own column divides 0 by 0.
fn column_size(index: usize) -> (f32, f32) {
    sunrise_render_core::weather_column_size(index)
}

/// `prepareInstances` for one column: rain uses `max_alpha` 1, snow 0.8.
pub fn column_quad(
    column: &Column,
    camera: [f64; 3],
    max_alpha: f32,
    radius: i32,
    intensity: f32,
) -> [ColumnVertex; 4] {
    let radius_sq = (radius * radius) as f32;
    let relative_x = (f64::from(column.x) + 0.5 - camera[0]) as f32;
    let relative_z = (f64::from(column.z) + 0.5 - camera[2]) as f32;
    let distance_sq = relative_x * relative_x + relative_z * relative_z;
    let t = (distance_sq / radius_sq).min(1.0);
    let alpha = (max_alpha + t * (0.5 - max_alpha)) * intensity;
    let color = ((alpha * 255.0).floor() as i32 as u32) << 24 | 0xFF_FFFF;
    let index = (column.z - camera[2].floor() as i32 + 16) * 32
        + (column.x - camera[0].floor() as i32 + 16);
    let (size_x, size_z) = column_size(index as usize);
    let (half_x, half_z) = (size_x / 2.0, size_z / 2.0);
    let (x0, x1) = (relative_x - half_x, relative_x + half_x);
    let y1 = (f64::from(column.top_y) - camera[1]) as f32;
    let y0 = (f64::from(column.bottom_y) - camera[1]) as f32;
    let (z0, z1) = (relative_z - half_z, relative_z + half_z);
    let (u0, u1) = (column.u_offset, column.u_offset + 1.0);
    let v0 = column.bottom_y as f32 * 0.25 + column.v_offset;
    let v1 = column.top_y as f32 * 0.25 + column.v_offset;
    let vertex = |pos, uv| ColumnVertex {
        pos,
        uv,
        color,
        light_coords: column.light_coords,
    };
    [
        vertex([x0, y1, z0], [u0, v0]),
        vertex([x1, y1, z1], [u1, v0]),
        vertex([x1, y0, z1], [u1, v1]),
        vertex([x0, y0, z0], [u0, v1]),
    ]
}

/// Split a column quad (vertices as [`column_quad`] emits them: top edge
/// `u0..u1` at `v0`, bottom edge at `v1`) at every whole texture repeat.
/// Each piece gets positions on the quad and texture coordinates in `0..=1`
/// of one repeat, ready to map onto an atlas sprite.
pub fn tile(quad: &[ColumnVertex; 4], mut emit: impl FnMut([[f32; 3]; 4], [[f32; 2]; 4])) {
    let [u0, v0] = quad[0].uv;
    let [u1, v1] = quad[2].uv;
    let (top_left, top_right) = (quad[0].pos, quad[1].pos);
    let (bottom_right, bottom_left) = (quad[2].pos, quad[3].pos);
    let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    };
    // Position at fraction s across (u) and t down (v) the quad.
    let at = |s: f32, t: f32| {
        lerp3(
            lerp3(top_left, top_right, s),
            lerp3(bottom_left, bottom_right, s),
            t,
        )
    };
    if !(u1 > u0 && v1 > v0) {
        return;
    }
    for (va, vb) in pieces(v0, v1) {
        let repeat_v = va.floor();
        let (ta, tb) = ((va - v0) / (v1 - v0), (vb - v0) / (v1 - v0));
        let (la, lb) = (va - repeat_v, vb - repeat_v);
        for (ua, ub) in pieces(u0, u1) {
            let repeat_u = ua.floor();
            let (sa, sb) = ((ua - u0) / (u1 - u0), (ub - u0) / (u1 - u0));
            let (ka, kb) = (ua - repeat_u, ub - repeat_u);
            emit(
                [at(sa, ta), at(sb, ta), at(sb, tb), at(sa, tb)],
                [[ka, la], [kb, la], [kb, lb], [ka, lb]],
            );
        }
    }
}

/// `a..b` cut at every whole number in between, as consecutive pairs
/// (without allocating: this runs for every column of every frame).
fn pieces(a: f32, b: f32) -> impl Iterator<Item = (f32, f32)> {
    let first = a.floor() + 1.0;
    let cuts = move || {
        std::iter::once(a)
            .chain(
                (0..)
                    .map(move |k| first + k as f32)
                    .take_while(move |&k| k < b),
            )
            .chain(std::iter::once(b))
    };
    cuts().zip(cuts().skip(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_size_table_matches_original_arithmetic() {
        for z in 0..32 {
            for x in 0..32 {
                let delta_x = x as f32 - 16.0;
                let delta_z = z as f32 - 16.0;
                let distance = f64::from(delta_x * delta_x + delta_z * delta_z).sqrt() as f32;
                let expected = [-delta_z / distance, delta_x / distance];
                let actual = column_size(z * 32 + x);
                for (actual, expected) in [actual.0, actual.1].into_iter().zip(expected) {
                    if x == 16 && z == 16 {
                        assert!(expected.is_nan());
                        assert!(actual.is_nan());
                    } else {
                        assert_eq!(actual.to_bits(), expected.to_bits(), "column ({x}, {z})");
                    }
                }
            }
        }
    }

    #[test]
    fn cached_parameters_match_original_random_draws() {
        let mut cache = ParameterCache::default();
        for i in 0..2048i32 {
            let x = i.wrapping_mul(45_238_971);
            let z = i.wrapping_mul(-418_711).wrapping_add(i32::MIN);
            for ticks in [i64::MIN, -1, 0, 511, 512, 131_071, 131_072, i64::MAX] {
                for partial in [0.0, 0.5, 0.999] {
                    for snow in [false, true] {
                        let mut random = column_random(x, z);
                        let reference = if snow {
                            snow_column(&mut random, ticks, x, -64, 320, z, 0xf000f0, partial)
                        } else {
                            rain_column(&mut random, ticks, x, -64, 320, z, 0xf000f0, partial)
                        };
                        assert_eq!(
                            cache
                                .get(x, z)
                                .column(snow, ticks, x, -64, 320, z, 0xf000f0, partial),
                            reference
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn parameter_cache_reuses_full_keys_and_stays_bounded() {
        let mut cache = ParameterCache::default();
        let expected = cache.get(-1, i32::MAX);
        // A changed entry proves that a hit does not regenerate random values.
        let index = 31 * 32 + 31;
        cache.entries[index].as_mut().unwrap().1.rain_speed = 123.0;
        assert_eq!(cache.get(-1, i32::MAX).rain_speed, 123.0);
        // Colliding positions must replace the entry, rather than reuse it.
        cache.get(31, -1);
        assert_eq!(cache.get(-1, i32::MAX).rain_speed, expected.rain_speed);
        for i in 0..100_000i32 {
            cache.get(i.wrapping_mul(3121), i.wrapping_mul(418_711));
        }
        assert_eq!(cache.entries.len(), 1024);
        assert!(cache.entries.iter().flatten().count() <= 1024);
    }

    #[test]
    fn unsplit_vertices_keep_live_geometry_light_and_atlas_inputs() {
        let x = i32::MAX - 5;
        let z = i32::MIN + 5;
        let parameters = Parameters::new(x, z);
        let camera = [f64::from(x) - 2.25, 80.75, f64::from(z) + 0.25];
        for (bottom_y, top_y, light_coords, radius, intensity, rect) in [
            (64, 90, 0, 5, 0.25, [0.1, 0.2, 0.03, 0.04]),
            (85, 95, 0xf000f0, 10, 1.0, [0.5, 0.5, 0.1, 0.2]),
        ] {
            let column = Column {
                x,
                z,
                bottom_y,
                top_y,
                light_coords,
                u_offset: 0.0,
                v_offset: 0.0,
            };
            let quad = column_quad(&column, camera, 1.0, radius, intensity);
            let vertices = vertices(&column, parameters, false, camera, radius, intensity, rect);
            for (a, b) in vertices.iter().zip(quad) {
                assert_eq!(a.pos, b.pos);
                assert_eq!(a.uv, b.uv);
                assert_eq!(a.color, b.color);
                assert_eq!(a.rect, rect);
                assert_eq!(a.light, if light_coords == 0 { 0 } else { 0xf0f0 });
            }
        }
    }

    #[test]
    fn rain_repeats_every_four_blocks() {
        let column = Column {
            x: 3,
            z: 0,
            bottom_y: 60,
            top_y: 80,
            u_offset: 0.0,
            v_offset: 0.0,
            light_coords: 15 << 20,
        };
        let quad = column_quad(&column, [0.5, 70.0, 0.5], 1.0, 10, 1.0);
        // 20 blocks of rain: five repeats of the texture, split at each seam.
        let mut pieces = Vec::new();
        tile(&quad, |pos, uv| pieces.push((pos, uv)));
        assert_eq!(pieces.len(), 5);
        for (pos, uv) in &pieces {
            assert!(((pos[0][1] - pos[3][1]) - 4.0).abs() < 1e-4);
            assert_eq!(uv[0], [0.0, 0.0]);
            assert_eq!(uv[2], [1.0, 1.0]);
        }
    }

    #[test]
    fn snow_drifts_across_one_seam() {
        let column = Column {
            x: 3,
            z: 2,
            bottom_y: 64,
            top_y: 66,
            u_offset: 0.25,
            v_offset: 0.0,
            light_coords: 0,
        };
        let quad = column_quad(&column, [0.5, 70.0, 0.5], 0.8, 10, 1.0);
        let mut pieces = Vec::new();
        tile(&quad, |pos, uv| pieces.push((pos, uv)));
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].1[0], [0.25, 0.0]);
        assert_eq!(pieces[1].1[2], [0.25, 0.5]);
    }

    #[test]
    fn pieces_cut_at_whole_numbers() {
        let all = |a, b| pieces(a, b).collect::<Vec<_>>();
        assert_eq!(all(0.25, 2.5), [(0.25, 1.0), (1.0, 2.0), (2.0, 2.5)]);
        assert_eq!(all(1.0, 2.0), [(1.0, 2.0)]);
        assert_eq!(all(-0.5, 0.5), [(-0.5, 0.0), (0.0, 0.5)]);
        assert_eq!(all(3.25, 3.75), [(3.25, 3.75)]);
    }

    #[test]
    fn camera_column_is_degenerate() {
        let column = Column {
            x: 0,
            z: 0,
            bottom_y: 60,
            top_y: 80,
            u_offset: 0.0,
            v_offset: 0.0,
            light_coords: 0,
        };
        let quad = column_quad(&column, [0.5, 70.0, 0.5], 1.0, 10, 1.0);
        for vertex in quad {
            assert!(vertex.pos[0].is_nan());
            assert!(vertex.pos[2].is_nan());
            assert!(vertex.pos[1].is_finite());
        }
    }

    #[test]
    fn weather_grid_packing_and_expansion_matches_cpu_reference_bit_for_bit() {
        let rain_rect = [0.1, 0.2, 0.015625, 0.0625];
        let snow_rect = [0.3, 0.4, 0.015625, 0.0625];
        let rects = [rain_rect, snow_rect];

        for &(cx, cy, cz, radius, mode) in &[
            (10, 70, -25, 10, 0u8),                   // rain-only
            (-500, 120, 900, 10, 1u8),                // snow-only
            (100, 64, -100, 15, 2u8),                 // mixed rain + snow at max radius 15
            (i32::MAX - 5, 80, i32::MIN + 5, 5, 2u8), // extreme world coordinates
        ] {
            let camera = [
                f64::from(cx) + 0.37,
                f64::from(cy) + 0.62,
                f64::from(cz) + 0.81,
            ];
            let intensity = 0.75;
            let sample = |x: i32, z: i32| -> Option<(i32, i32, bool, u8)> {
                let top = cy - 4 + ((x.wrapping_mul(3) ^ z.wrapping_mul(5)) & 7);
                let y0 = cy.saturating_sub(radius).max(top);
                let y1 = cy.saturating_add(radius).max(top);
                if y1 <= y0 {
                    return None;
                }
                let snow = match mode {
                    0 => false,
                    1 => true,
                    _ => {
                        let m = (x.wrapping_add(z)).rem_euclid(3);
                        if m == 0 {
                            return None;
                        }
                        m == 2
                    }
                };
                let raw_light = (x ^ z) as u8;
                Some((y0, y1, snow, raw_light))
            };

            // CPU reference (exact pre-grid weather_geometry logic, skipping camera column).
            let mut param_cache = ParameterCache::default();
            let mut ref_rain = Vec::new();
            let mut ref_snow = Vec::new();
            for z in cz.saturating_sub(radius)..=cz.saturating_add(radius) {
                for x in cx.saturating_sub(radius)..=cx.saturating_add(radius) {
                    if x == cx && z == cz {
                        continue;
                    }
                    let Some((y0, y1, snow, raw_light)) = sample(x, z) else {
                        continue;
                    };
                    let parameters = param_cache.get(x, z);
                    let coords = i32::from(raw_light & 15) << 4 | i32::from(raw_light >> 4) << 20;
                    let lc = if snow {
                        let (block, sky) = (coords >> 4 & 15, coords >> 20 & 15);
                        ((block * 3 + 15) / 4) << 4 | ((sky * 3 + 15) / 4) << 20
                    } else {
                        coords
                    };
                    let column = Column {
                        x,
                        z,
                        bottom_y: y0,
                        top_y: y1,
                        u_offset: 0.0,
                        v_offset: 0.0,
                        light_coords: lc,
                    };
                    let verts = vertices(
                        &column,
                        parameters,
                        snow,
                        camera,
                        radius,
                        intensity,
                        rects[usize::from(snow)],
                    );
                    if snow {
                        ref_snow.extend(verts);
                    } else {
                        ref_rain.extend(verts);
                    }
                }
            }
            ref_rain.extend(ref_snow);

            let mut grid_cache = GridCache::default();
            let key = GridKey {
                origin: [cx, cy, cz],
                radius,
                sea_level: 63,
                biome_zoom_seed: 0,
                dim_tag: 0,
                world_revision: 1,
                chunk_revision: 1,
                light_revision: 1,
            };
            let grid = grid_cache
                .prepare(key, camera, intensity, rects, sample)
                .expect("active weather grid");
            assert_eq!(
                std::mem::size_of_val(grid.cells.as_slice()),
                4096,
                "32x32 grid must be exactly 4 KiB"
            );
            if mode == 0 {
                assert!(grid.snow_params.is_empty(), "rain-only needs 0 snow params");
            }
            let got = expand_grid_to_vertices(grid);
            assert_eq!(got.len(), ref_rain.len());
            for (i, (g, r)) in got.iter().zip(&ref_rain).enumerate() {
                assert_eq!(g.pos.map(f32::to_bits), r.pos.map(f32::to_bits), "pos {i}");
                assert_eq!(g.uv.map(f32::to_bits), r.uv.map(f32::to_bits), "uv {i}");
                assert_eq!(
                    g.rect.map(f32::to_bits),
                    r.rect.map(f32::to_bits),
                    "rect {i}"
                );
                assert_eq!(g.color, r.color, "color {i}");
                assert_eq!(g.light, r.light, "light {i}");
                assert_eq!(g.snow, r.snow, "snow {i}");
                if g.snow == 0 {
                    assert_eq!(
                        g.animation[0].to_bits(),
                        r.animation[0].to_bits(),
                        "rain_speed {i}"
                    );
                    assert_eq!(
                        g.animation[1].to_bits(),
                        r.animation[1].to_bits(),
                        "rain_tick_offset {i}"
                    );
                } else {
                    assert_eq!(
                        g.animation[2].to_bits(),
                        r.animation[2].to_bits(),
                        "snow_du {i}"
                    );
                    assert_eq!(
                        g.animation[3].to_bits(),
                        r.animation[3].to_bits(),
                        "snow_dv {i}"
                    );
                    assert_eq!(g.bases, r.bases, "snow_bases {i}");
                }
            }
        }
    }

    #[test]
    fn weather_grid_cache_reuses_grid_within_block_and_invalidates_on_changes() {
        let mut cache = GridCache::default();
        let rects = [[0.0, 0.0, 0.1, 0.1], [0.1, 0.1, 0.1, 0.1]];
        let mut key = GridKey {
            origin: [10, 70, 20],
            radius: 5,
            sea_level: 63,
            biome_zoom_seed: 0,
            dim_tag: 0,
            world_revision: 1,
            chunk_revision: 1,
            light_revision: 1,
        };
        let mut queries = 0usize;
        let gen1 = cache
            .prepare(key, [10.1, 70.1, 20.1], 1.0, rects, |_, _| {
                queries += 1;
                Some((65, 75, false, 0xF0))
            })
            .unwrap()
            .generation;
        assert!(queries > 0);
        let first_queries = queries;

        // Smooth sub-block movement and intensity changes must NOT re-query world or bump generation.
        for (fx, fy, fz, intensity) in [
            (10.5, 70.2, 20.9, 0.8),
            (10.99, 70.99, 20.01, 0.4),
            (10.0, 70.0, 20.0, 1.0),
        ] {
            let g = cache
                .prepare(key, [fx, fy, fz], intensity, rects, |_, _| {
                    queries += 1;
                    Some((65, 75, false, 0xF0))
                })
                .unwrap();
            assert_eq!(g.generation, gen1);
            assert_eq!(queries, first_queries);
            assert_eq!(g.intensity, intensity);
        }

        // Crossing a block boundary or bumping any revision invalidates and advances generation.
        key.origin[0] = 11;
        let gen2 = cache
            .prepare(key, [11.01, 70.1, 20.1], 1.0, rects, |_, _| {
                queries += 1;
                Some((65, 75, false, 0xF0))
            })
            .unwrap()
            .generation;
        assert_ne!(gen2, gen1);
        assert!(queries > first_queries);

        key.light_revision += 1;
        let gen3 = cache
            .prepare(key, [11.01, 70.1, 20.1], 1.0, rects, |_, _| {
                Some((65, 75, false, 0xE2))
            })
            .unwrap()
            .generation;
        assert_ne!(gen3, gen2);
    }

    #[test]
    fn wgsl_48bit_rain_params_match_legacy_random_bit_for_bit() {
        // Exact Rust mirror of `weather_mul48` + `weather_rain_params` in `weather_gpu.wgsl`.
        fn mul48(a_lo: u32, a_hi: u32, b_lo: u32, b_hi: u32) -> (u32, u32) {
            let a0 = a_lo & 0xffff;
            let a1 = a_lo >> 16;
            let b0 = b_lo & 0xffff;
            let b1 = b_lo >> 16;
            let p00 = a0.wrapping_mul(b0);
            let p01 = a0.wrapping_mul(b1);
            let p10 = a1.wrapping_mul(b0);
            let p11 = a1.wrapping_mul(b1);
            let mid = (p00 >> 16)
                .wrapping_add(p01 & 0xffff)
                .wrapping_add(p10 & 0xffff);
            let lo = (p00 & 0xffff) | ((mid & 0xffff) << 16);
            let hi = (mid >> 16)
                .wrapping_add(p01 >> 16)
                .wrapping_add(p10 >> 16)
                .wrapping_add(p11)
                .wrapping_add(a_lo.wrapping_mul(b_hi))
                .wrapping_add(a_hi.wrapping_mul(b_lo));
            (lo, hi & 0xffff)
        }
        fn wgsl_rain_params(x: i32, z: i32) -> (f32, f32) {
            let xu = x as u32;
            let zu = z as u32;
            let ax = xu
                .wrapping_mul(xu)
                .wrapping_mul(3121)
                .wrapping_add(xu.wrapping_mul(45_238_971));
            let bz = zu
                .wrapping_mul(zu)
                .wrapping_mul(418_711)
                .wrapping_add(zu.wrapping_mul(13_761));
            let seed_u = ax ^ bz;
            let seed_hi = if (seed_u & 0x8000_0000) != 0 {
                0xffff
            } else {
                0
            };
            const MULT_LO: u32 = 0xdeec_e66d;
            const MULT_HI: u32 = 0x0005;
            let (p_lo, p_hi) = mul48(
                seed_u ^ MULT_LO,
                (seed_hi ^ MULT_HI) & 0xffff,
                MULT_LO,
                MULT_HI,
            );
            let n_lo = p_lo.wrapping_add(11);
            let carry = u32::from(n_lo < p_lo);
            let n_hi = p_hi.wrapping_add(carry) & 0xffff;
            let bits24 = (n_lo >> 24) | (n_hi << 8);
            let speed = 3.0 + bits24 as f32 * (1.0 / 16_777_216.0);
            let tick_offset = (ax.wrapping_add(bz) & 255) as f32;
            (speed, tick_offset)
        }

        let mut coords = vec![
            (0, 0),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (i32::MAX, i32::MIN),
            (i32::MIN, i32::MAX),
            (i32::MAX, i32::MAX),
            (i32::MIN, i32::MIN),
        ];
        for i in 0..4096i32 {
            coords.push((
                i.wrapping_mul(45_238_971),
                i.wrapping_mul(-418_711).wrapping_add(i32::MIN),
            ));
        }
        for (x, z) in coords {
            let p = Parameters::new(x, z);
            let (speed, tick_offset) = wgsl_rain_params(x, z);
            assert_eq!(
                speed.to_bits(),
                p.rain_speed.to_bits(),
                "speed at ({x},{z})"
            );
            assert_eq!(
                tick_offset.to_bits(),
                p.rain_tick_offset.to_bits(),
                "tick_offset at ({x},{z})"
            );
        }
    }
}
