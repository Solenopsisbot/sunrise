// Portable non-subgroup compute Hi-Z depth pyramid builder (gfx/hiz.rs).
//
// Produces bit-exact identical output to `hiz_spd.wgsl` without requiring
// `wgpu::Features::SUBGROUP`, reducing 6 mip levels per dispatch using
// separate per-level workgroup LDS arrays (4 barriers per 6 mips):
//   - `downsample_src`: reads `src_depth` and writes Mips 0..5 (1 workgroup per 64x64 tile).
//   - `downsample_mip6`: reads Mip 5 from `pyramid` and writes Mips 6..11.
//   - `downsample_mip12`: reads Mip 11 from `pyramid` and writes Mips 12..13 (for > 4096px).
//
// Two dispatches build up to 12 mip levels (4096x4096); three build up to 14 (16384x16384).

struct HizParams {
    // x: src_w, y: src_h, z: mip_count, w: flags (bit 0 = single_pass).
    src_info: vec4<u32>,
    // x: tiles_x, y: tiles_y, z: total_tiles, w: reserved.
    tile_info: vec4<u32>,
    // Per mip m in 0..14: x = width, y = height, z = base offset in `pyramid`, w = 0.
    mips: array<vec4<u32>, 14>,
}

@group(0) @binding(0) var<uniform> params: HizParams;
@group(0) @binding(1) var src_depth: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> pyramid: array<f32>;

var<workgroup> lds256: array<f32, 256>;
var<workgroup> lds64: array<f32, 64>;
var<workgroup> lds16: array<f32, 16>;
var<workgroup> lds4: array<f32, 4>;

fn load_src_depth(x: u32, y: u32) -> f32 {
    if x < params.src_info.x && y < params.src_info.y {
        return textureLoad(src_depth, vec2<u32>(x, y), 0).r;
    }
    return 1.0;
}

fn load_mip_depth(mip: u32, x: u32, y: u32) -> f32 {
    let info = params.mips[mip];
    if x < info.x && y < info.y {
        return pyramid[info.z + y * info.x + x];
    }
    return 1.0;
}

fn write_mip(mip: u32, x: u32, y: u32, val: f32) {
    if mip < params.src_info.z {
        let info = params.mips[mip];
        if x < info.x && y < info.y {
            pyramid[info.z + y * info.x + x] = val;
        }
    }
}

fn quad_min_src_fast(bx: u32, by: u32) -> f32 {
    let d00 = textureLoad(src_depth, vec2<u32>(bx, by), 0).r;
    let d10 = textureLoad(src_depth, vec2<u32>(bx + 1u, by), 0).r;
    let d01 = textureLoad(src_depth, vec2<u32>(bx, by + 1u), 0).r;
    let d11 = textureLoad(src_depth, vec2<u32>(bx + 1u, by + 1u), 0).r;
    return min(min(d00, d10), min(d01, d11));
}

fn quad_min_src(bx: u32, by: u32) -> f32 {
    let d00 = load_src_depth(bx, by);
    let d10 = load_src_depth(bx + 1u, by);
    let d01 = load_src_depth(bx, by + 1u);
    let d11 = load_src_depth(bx + 1u, by + 1u);
    return min(min(d00, d10), min(d01, d11));
}

fn quad_min_mip(src_mip: u32, bx: u32, by: u32) -> f32 {
    let d00 = load_mip_depth(src_mip, bx, by);
    let d10 = load_mip_depth(src_mip, bx + 1u, by);
    let d01 = load_mip_depth(src_mip, bx, by + 1u);
    let d11 = load_mip_depth(src_mip, bx + 1u, by + 1u);
    return min(min(d00, d10), min(d01, d11));
}

fn reduce_tile_lds(base_mip: u32, gx: u32, gy: u32, lx: u32, ly: u32, m1: f32) {
    write_mip(base_mip + 1u, gx * 16u + lx, gy * 16u + ly, m1);
    lds256[ly * 16u + lx] = m1;
    workgroupBarrier();

    // Level base_mip + 2 (8x8).
    if lx < 8u && ly < 8u {
        let a = lds256[(ly * 2u) * 16u + (lx * 2u)];
        let b = lds256[(ly * 2u) * 16u + (lx * 2u + 1u)];
        let c = lds256[(ly * 2u + 1u) * 16u + (lx * 2u)];
        let d = lds256[(ly * 2u + 1u) * 16u + (lx * 2u + 1u)];
        let m2 = min(min(a, b), min(c, d));
        write_mip(base_mip + 2u, gx * 8u + lx, gy * 8u + ly, m2);
        lds64[ly * 8u + lx] = m2;
    }
    workgroupBarrier();

    // Level base_mip + 3 (4x4).
    if lx < 4u && ly < 4u {
        let a = lds64[(ly * 2u) * 8u + (lx * 2u)];
        let b = lds64[(ly * 2u) * 8u + (lx * 2u + 1u)];
        let c = lds64[(ly * 2u + 1u) * 8u + (lx * 2u)];
        let d = lds64[(ly * 2u + 1u) * 8u + (lx * 2u + 1u)];
        let m3 = min(min(a, b), min(c, d));
        write_mip(base_mip + 3u, gx * 4u + lx, gy * 4u + ly, m3);
        lds16[ly * 4u + lx] = m3;
    }
    workgroupBarrier();

    // Level base_mip + 4 (2x2).
    if lx < 2u && ly < 2u {
        let a = lds16[(ly * 2u) * 4u + (lx * 2u)];
        let b = lds16[(ly * 2u) * 4u + (lx * 2u + 1u)];
        let c = lds16[(ly * 2u + 1u) * 4u + (lx * 2u)];
        let d = lds16[(ly * 2u + 1u) * 4u + (lx * 2u + 1u)];
        let m4 = min(min(a, b), min(c, d));
        write_mip(base_mip + 4u, gx * 2u + lx, gy * 2u + ly, m4);
        lds4[ly * 2u + lx] = m4;
    }
    workgroupBarrier();

    // Level base_mip + 5 (1x1).
    if lx == 0u && ly == 0u {
        let m5 = min(min(lds4[0], lds4[1]), min(lds4[2], lds4[3]));
        write_mip(base_mip + 5u, gx, gy, m5);
    }
}

@compute @workgroup_size(16, 16, 1)
fn downsample_src(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let gx = group.x;
    let gy = group.y;
    let lx = local.x;
    let ly = local.y;

    let sx = gx * 64u + lx * 4u;
    let sy = gy * 64u + ly * 4u;
    let m0x = gx * 32u + lx * 2u;
    let m0y = gy * 32u + ly * 2u;
    var v00: f32;
    var v10: f32;
    var v01: f32;
    var v11: f32;
    if sx + 3u < params.src_info.x && sy + 3u < params.src_info.y {
        v00 = quad_min_src_fast(sx, sy);
        v10 = quad_min_src_fast(sx + 2u, sy);
        v01 = quad_min_src_fast(sx, sy + 2u);
        v11 = quad_min_src_fast(sx + 2u, sy + 2u);
        let info0 = params.mips[0];
        let row0 = info0.z + m0y * info0.x + m0x;
        let row1 = row0 + info0.x;
        pyramid[row0] = v00;
        pyramid[row0 + 1u] = v10;
        pyramid[row1] = v01;
        pyramid[row1 + 1u] = v11;
    } else {
        v00 = quad_min_src(sx, sy);
        v10 = quad_min_src(sx + 2u, sy);
        v01 = quad_min_src(sx, sy + 2u);
        v11 = quad_min_src(sx + 2u, sy + 2u);
        write_mip(0u, m0x, m0y, v00);
        write_mip(0u, m0x + 1u, m0y, v10);
        write_mip(0u, m0x, m0y + 1u, v01);
        write_mip(0u, m0x + 1u, m0y + 1u, v11);
    }

    let m1 = min(min(v00, v10), min(v01, v11));
    reduce_tile_lds(0u, gx, gy, lx, ly, m1);
}

fn downsample_from_mip(
    base_mip: u32,
    group: vec3<u32>,
    local: vec3<u32>,
) {
    let src_mip = base_mip - 1u;
    let gx = group.x;
    let gy = group.y;
    let lx = local.x;
    let ly = local.y;

    let sx = gx * 64u + lx * 4u;
    let sy = gy * 64u + ly * 4u;
    let v00 = quad_min_mip(src_mip, sx, sy);
    let v10 = quad_min_mip(src_mip, sx + 2u, sy);
    let v01 = quad_min_mip(src_mip, sx, sy + 2u);
    let v11 = quad_min_mip(src_mip, sx + 2u, sy + 2u);

    let mx = gx * 32u + lx * 2u;
    let my = gy * 32u + ly * 2u;
    write_mip(base_mip, mx, my, v00);
    write_mip(base_mip, mx + 1u, my, v10);
    write_mip(base_mip, mx, my + 1u, v01);
    write_mip(base_mip, mx + 1u, my + 1u, v11);

    let m1 = min(min(v00, v10), min(v01, v11));
    reduce_tile_lds(base_mip, gx, gy, lx, ly, m1);
}

// Reduces Mip 5 -> Mips 6..11 (covers up to 4096x4096 in 2 total dispatches).
@compute @workgroup_size(16, 16, 1)
fn downsample_mip6(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    downsample_from_mip(6u, group, local);
}

// Reduces Mip 11 -> Mips 12..13 (covers up to 16384x16384 in 3 total dispatches).
@compute @workgroup_size(16, 16, 1)
fn downsample_mip12(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    downsample_from_mip(12u, group, local);
}
