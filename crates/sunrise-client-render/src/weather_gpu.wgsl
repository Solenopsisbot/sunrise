// GPU-procedural weather column expansion, appended to `entity.wgsl` (and to
// `entity.wgsl + oit.wgsl + oit_features.wgsl` for OIT) when vertex storage is available.
// Expands the compact `32 × 32` weather grid (4 KiB, uploaded only on block-boundary crosses)
// directly in `@vertex` using `instance_index` and exact `column_seed` / 48-bit LCG rain math.

// WEATHER_GRID_MATH_BEGIN
fn weather_mul48(a_lo: u32, a_hi: u32, b_lo: u32, b_hi: u32) -> vec2<u32> {
    let a0 = a_lo & 0xffffu;
    let a1 = a_lo >> 16u;
    let b0 = b_lo & 0xffffu;
    let b1 = b_lo >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 16u) + (p01 & 0xffffu) + (p10 & 0xffffu);
    let lo = (p00 & 0xffffu) | ((mid & 0xffffu) << 16u);
    let hi = (mid >> 16u) + (p01 >> 16u) + (p10 >> 16u) + p11 + a_lo * b_hi + a_hi * b_lo;
    return vec2<u32>(lo, hi & 0xffffu);
}

// Exact vanilla `(rain_speed, rain_tick_offset)` for world column `(x, z)` using
// `WeatherEffectRenderer`'s `column_seed` and `LegacyRandom`'s 48-bit LCG.
fn weather_rain_params(x: i32, z: i32) -> vec2<f32> {
    let xu = bitcast<u32>(x);
    let zu = bitcast<u32>(z);
    let ax = xu * xu * 3121u + xu * 45238971u;
    let bz = zu * zu * 418711u + zu * 13761u;
    let seed_u = ax ^ bz;
    let seed_hi = select(0u, 0xffffu, (seed_u & 0x80000000u) != 0u);
    let mult_lo = 0xdeece66du;
    let mult_hi = 0x0005u;
    let s_lo = seed_u ^ mult_lo;
    let s_hi = (seed_hi ^ mult_hi) & 0xffffu;
    let p = weather_mul48(s_lo, s_hi, mult_lo, mult_hi);
    let n_lo = p.x + 11u;
    let carry = select(0u, 1u, n_lo < p.x);
    let n_hi = (p.y + carry) & 0xffffu;
    let bits24 = (n_lo >> 24u) | (n_hi << 8u);
    let speed = 3.0 + f32(bits24) * (1.0 / 16777216.0);
    let tick_offset = f32((ax + bz) & 255u);
    return vec2<f32>(speed, tick_offset);
}
// WEATHER_GRID_MATH_END

struct WeatherGridUniform {
    // [ticks & 131071, ticks & 511, partial, 0.0]
    time: vec4<f32>,
    // xyz: [0.5 - frac_x, -frac_y, 0.5 - frac_z]; w: intensity
    origin_offset_intensity: vec4<f32>,
    // [u0, v0, width, height] for rain
    rain_rect: vec4<f32>,
    // [u0, v0, width, height] for snow
    snow_rect: vec4<f32>,
    // xyz: [cx, cy, cz]; w: radius (0..=15)
    origin_block_radius: vec4<i32>,
    // x: span (2*radius + 1), y: stride (span*span), z: first_kind (1 or 2), w: 0
    dispatch: vec4<u32>,
}

struct WeatherSnowParam {
    u_lo: u32,
    u_hi: u32,
    v_lo: u32,
    v_hi: u32,
    drift_u: f32,
    drift_v: f32,
}

@group(1) @binding(3) var<uniform> weather_grid_u: WeatherGridUniform;
@group(1) @binding(4) var<storage, read> weather_grid_cells: array<u32>;
@group(1) @binding(5) var<storage, read> weather_grid_snow: array<WeatherSnowParam>;
@group(1) @binding(6) var<uniform> weather_grid_sizes: array<vec4<f32>, 512>;

const WEATHER_QUAD_CORNERS = array<u32, 6>(0u, 1u, 2u, 0u, 2u, 3u);

fn weather_empty_out() -> Out {
    var out: Out;
    out.clip = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    out.uv = vec2<f32>(0.0);
    out.color = vec4<f32>(0.0);
    out.fog_distance = vec2<f32>(0.0);
    out.overlay_color = vec4<f32>(1.0);
    out.overlay = 0u;
    out.wrap = vec2<f32>(0.0);
    out.proj = vec4<f32>(0.0);
    out.back_color = vec4<f32>(0.0);
    out.light_color = vec4<f32>(1.0);
    out.weather_rect = vec4<f32>(0.0);
    out.glint_uv = vec2<f32>(0.0);
    out.cull = 0u;
    out.tier = 0u;
    return out;
}

@vertex fn vs_weather_grid(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> Out {
    let span = weather_grid_u.dispatch.x;
    let stride = weather_grid_u.dispatch.y;
    let second_pass = iid >= stride;
    let pass_kind = weather_grid_u.dispatch.z + select(0u, 1u, second_pass);
    let local_idx = select(iid, iid - stride, second_pass);
    let radius = weather_grid_u.origin_block_radius.w;
    let dx = i32(local_idx % span) - radius;
    let dz = i32(local_idx / span) - radius;
    if dx == 0 && dz == 0 {
        return weather_empty_out();
    }
    let grid_idx = u32((dz + 16) * 32 + (dx + 16));
    let cell = weather_grid_cells[grid_idx];
    let kind = (cell >> 18u) & 3u;
    if kind != pass_kind {
        return weather_empty_out();
    }

    let is_snow = kind == 2u;
    let bottom_rel = i32(cell & 31u) - 16;
    let top_rel = i32((cell >> 5u) & 31u) - 16;
    let raw_light = (cell >> 10u) & 255u;
    let snow_idx = (cell >> 20u) & 1023u;

    let origin = weather_grid_u.origin_block_radius.xyz;
    let wx = origin.x + dx;
    let wz = origin.z + dz;
    let bottom_y = origin.y + bottom_rel;
    let top_y = origin.y + top_rel;

    let off = weather_grid_u.origin_offset_intensity;
    let rel_x = f32(dx) + off.x;
    let rel_z = f32(dz) + off.z;
    let y0 = f32(bottom_rel) + off.y;
    let y1 = f32(top_rel) + off.y;

    let size_pair = weather_grid_sizes[grid_idx >> 1u];
    let half = select(size_pair.xy, size_pair.zw, (grid_idx & 1u) != 0u);
    let x0 = rel_x - half.x;
    let x1 = rel_x + half.x;
    let z0 = rel_z - half.y;
    let z1 = rel_z + half.y;

    let corner = WEATHER_QUAD_CORNERS[vid];
    let use_right = corner == 1u || corner == 2u;
    let use_bottom = corner == 2u || corner == 3u;
    let pos = vec3<f32>(
        select(x0, x1, use_right),
        select(y1, y0, use_bottom),
        select(z0, z1, use_right),
    );
    let base_uv = vec2<f32>(
        select(0.0, 1.0, use_right),
        f32(select(bottom_y, top_y, use_bottom)) * 0.25,
    );

    let radius_f = f32(radius);
    let dist_sq = rel_x * rel_x + rel_z * rel_z;
    let t = min(dist_sq / (radius_f * radius_f), 1.0);
    let max_alpha = select(1.0, 0.8, is_snow);
    let alpha = (max_alpha + t * (0.5 - max_alpha)) * off.w;
    let alpha_u8 = u32(i32(floor(alpha * 255.0))) & 255u;
    let color = vec4<f32>(1.0, 1.0, 1.0, f32(alpha_u8) / 255.0);

    let raw_block = raw_light & 15u;
    let raw_sky = (raw_light >> 4u) & 15u;
    let block_lvl = select(raw_block, (raw_block * 3u + 15u) / 4u, is_snow);
    let sky_lvl = select(raw_sky, (raw_sky * 3u + 15u) / 4u, is_snow);
    let light = vec4<u32>(sky_lvl * 16u, block_lvl * 16u, 0u, 0u);

    var phase: vec2<f32>;
    if !is_snow {
        let rp = weather_rain_params(wx, wz);
        phase = weather_phase(vec4<f32>(rp.x, rp.y, 0.0, 0.0), vec4<u32>(0u), 0u, weather_grid_u.time);
    } else {
        let sp = weather_grid_snow[snow_idx];
        phase = weather_phase(
            vec4<f32>(0.0, 0.0, sp.drift_u, sp.drift_v),
            vec4<u32>(sp.u_lo, sp.u_hi, sp.v_lo, sp.v_hi),
            1u,
            weather_grid_u.time,
        );
    }

    var out = entity_vertex(pos, base_uv + phase, 0u, color, light, vec4<f32>(0.0));
    out.weather_rect = select(weather_grid_u.rain_rect, weather_grid_u.snow_rect, is_snow);
    return out;
}
