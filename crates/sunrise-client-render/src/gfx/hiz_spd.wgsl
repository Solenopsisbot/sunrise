// Single-pass subgroup SPD (Single-Pass Downsampler) reversed-Z min-depth Hi-Z
// pyramid builder (gfx/hiz.rs). Requires `wgpu::Features::SUBGROUP`.
//
// Each 256-thread workgroup (`@workgroup_size(256)`, 1D for Naga subgroup builtins)
// maps lanes row-major (`lx = lane & 15`, `ly = lane >> 4`) over a 64x64 source tile
// so every 32-lane warp loads/stores contiguous 128-byte scanlines on Mip 0 and Mip 1:
//   - Mip 0 (32x32/tile): 2x2 per thread from a 4x4 block of `src_depth` (branchless interior fast path)
//   - Mip 1 (16x16/tile): 1 per thread in registers
//   - Mip 2 (8x8/tile): subgroupShuffleXor(..., 1) & (..., 16) on 32+-wide subgroups (zero LDS)
//   - Mip 3 (4x4/tile) & Mip 4 (2x2/tile): single LDS hop + 4x subgroupShuffleXor (zero barrier between 3 & 4)
//   - Mip 5 (1x1/tile): 4-float LDS reduce + coherent atomic handoff
//   - Global atomic counter selects the final workgroup to reduce Mip 5 -> Mips 6..11
//     (covering up to 4096x4096 in a single dispatch) and resets the counter to 0.
// On devices with `subgroup_size < 32`, `reduce_tile_from_mip1` takes the uniform LDS branch.

struct HizParams {
    // x: src_w, y: src_h, z: mip_count, w: flags (bit 0 = single_pass).
    src_info: vec4<u32>,
    // x: tiles_x (= w5), y: tiles_y (= h5), z: total_tiles, w: reserved.
    tile_info: vec4<u32>,
    // Per mip m in 0..14: x = width, y = height, z = base offset in `pyramid`, w = 0.
    mips: array<vec4<u32>, 14>,
}

@group(0) @binding(0) var<uniform> params: HizParams;
@group(0) @binding(1) var src_depth: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> pyramid: array<f32>;
// [0] = global atomic tile counter (auto-reset to 0 by the last workgroup);
// [1 + gy * tiles_x + gx] = bitcast<u32>(mip5[gx, gy]) for device-coherent handoff.
@group(0) @binding(3) var<storage, read_write> atomic_state: array<atomic<u32>>;

var<workgroup> lds256: array<f32, 256>;
var<workgroup> lds64: array<f32, 64>;
var<workgroup> lds16: array<f32, 16>;
var<workgroup> lds4: array<f32, 4>;
var<workgroup> is_last_wg: u32;

fn load_src_depth(x: u32, y: u32) -> f32 {
    if x < params.src_info.x && y < params.src_info.y {
        return textureLoad(src_depth, vec2<u32>(x, y), 0).r;
    }
    return 1.0;
}

fn load_mip5_atomic(x: u32, y: u32) -> f32 {
    let w5 = params.tile_info.x;
    let h5 = params.tile_info.y;
    if x < w5 && y < h5 {
        return bitcast<f32>(atomicLoad(&atomic_state[1u + y * w5 + x]));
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

fn quad_min_mip5(bx: u32, by: u32) -> f32 {
    let d00 = load_mip5_atomic(bx, by);
    let d10 = load_mip5_atomic(bx + 1u, by);
    let d01 = load_mip5_atomic(bx, by + 1u);
    let d11 = load_mip5_atomic(bx + 1u, by + 1u);
    return min(min(d00, d10), min(d01, d11));
}

// Reduce 6 mip levels (`base_mip .. base_mip + 5`) from 16x16 row-major per-thread `m1`
// values (`lx = lane & 15`, `ly = lane >> 4`), returning the tile's 1x1 value in lane 0.
fn reduce_tile_from_mip1(
    base_mip: u32,
    gx: u32,
    gy: u32,
    lane: u32,
    lx: u32,
    ly: u32,
    sg_size: u32,
    m1: f32,
) -> f32 {
    // Level base_mip + 1 (16x16 per tile).
    write_mip(base_mip + 1u, gx * 16u + lx, gy * 16u + ly, m1);

    var m5 = 1.0;
    if sg_size >= 32u {
        // Level base_mip + 2 (8x8 per tile): horizontal (lane ^ 1) and vertical (lane ^ 16)
        // stay within every 32+-lane subgroup — zero LDS, zero barrier.
        var m2 = min(m1, subgroupShuffleXor(m1, 1u));
        m2 = min(m2, subgroupShuffleXor(m2, 16u));
        if (lx & 1u) == 0u && (ly & 1u) == 0u {
            let x2 = lx >> 1u;
            let y2 = ly >> 1u;
            write_mip(base_mip + 2u, gx * 8u + x2, gy * 8u + y2, m2);
            lds64[y2 * 8u + x2] = m2;
        }
        workgroupBarrier();

        // Levels base_mip + 3 (4x4) and base_mip + 4 (2x2) in one subgroup cascade:
        // lanes 0..31 hold 8x8 rows 0..3, lanes 32..63 hold rows 4..7; all 4 XOR masks
        // (1, 8, 2, 16) stay strictly within each 32-lane subgroup.
        let v2 = lds64[lane & 63u];
        var m3 = min(v2, subgroupShuffleXor(v2, 1u));
        m3 = min(m3, subgroupShuffleXor(m3, 8u));
        if lane < 64u && (lane & 9u) == 0u {
            let x3 = (lane & 7u) >> 1u;
            let y3 = (lane >> 3u) >> 1u;
            write_mip(base_mip + 3u, gx * 4u + x3, gy * 4u + y3, m3);
        }
        var m4 = min(m3, subgroupShuffleXor(m3, 2u));
        m4 = min(m4, subgroupShuffleXor(m4, 16u));
        if lane < 64u && (lane & 27u) == 0u {
            let x4 = (lane >> 2u) & 1u;
            let y4 = (lane >> 5u) & 1u;
            write_mip(base_mip + 4u, gx * 2u + x4, gy * 2u + y4, m4);
            lds4[y4 * 2u + x4] = m4;
        }
        workgroupBarrier();

        if lane == 0u {
            m5 = min(min(lds4[0], lds4[1]), min(lds4[2], lds4[3]));
            write_mip(base_mip + 5u, gx, gy, m5);
        }
    } else {
        // Uniform LDS path for subgroups narrower than 32 lanes (e.g. SIMD8/SIMD16).
        lds256[lane] = m1;
        workgroupBarrier();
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
        if lane == 0u {
            m5 = min(min(lds4[0], lds4[1]), min(lds4[2], lds4[3]));
            write_mip(base_mip + 5u, gx, gy, m5);
        }
    }
    return m5;
}

@compute @workgroup_size(256)
fn spd_build(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
    @builtin(subgroup_size) sg_size: u32,
) {
    let gx = group.x;
    let gy = group.y;
    let lx = lane & 15u;
    let ly = lane >> 4u;

    // Mip 0 (32x32 per tile, 2x2 per thread from a 4x4 source depth block).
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
    let m5 = reduce_tile_from_mip1(0u, gx, gy, lane, lx, ly, sg_size, m1);

    let mip_count = params.src_info.z;
    let single_pass = (params.src_info.w & 1u) != 0u;
    if mip_count <= 6u || !single_pass {
        return;
    }

    if lane == 0u {
        let w5 = params.tile_info.x;
        atomicStore(&atomic_state[1u + gy * w5 + gx], bitcast<u32>(m5));
    }
    // Publish Mip 5 coherent atomic store device-wide before incrementing tile counter.
    storageBarrier();
    if lane == 0u {
        let prev = atomicAdd(&atomic_state[0], 1u);
        is_last_wg = select(0u, 1u, prev + 1u == params.tile_info.z);
    }
    workgroupBarrier();
    if is_last_wg == 0u {
        return;
    }
    // Acquire all other workgroups' Mip 5 atomic stores before reducing Mips 6..11.
    storageBarrier();

    // Reduce Mip 5 (<= 64x64) -> Mips 6..11 in this single final workgroup.
    let bx = lx * 4u;
    let by = ly * 4u;
    let t00 = quad_min_mip5(bx, by);
    let t10 = quad_min_mip5(bx + 2u, by);
    let t01 = quad_min_mip5(bx, by + 2u);
    let t11 = quad_min_mip5(bx + 2u, by + 2u);

    let m6x = lx * 2u;
    let m6y = ly * 2u;
    write_mip(6u, m6x, m6y, t00);
    write_mip(6u, m6x + 1u, m6y, t10);
    write_mip(6u, m6x, m6y + 1u, t01);
    write_mip(6u, m6x + 1u, m6y + 1u, t11);

    let m7 = min(min(t00, t10), min(t01, t11));
    let _m11 = reduce_tile_from_mip1(6u, 0u, 0u, lane, lx, ly, sg_size, m7);

    // Reset tile counter for the next frame without a CPU clear_buffer command.
    if lane == 0u {
        atomicStore(&atomic_state[0], 0u);
    }
}
