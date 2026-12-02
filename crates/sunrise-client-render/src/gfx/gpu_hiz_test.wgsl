// Compute Hi-Z AABB occlusion test for GPU culling (gfx/gpu_culling.rs).
//
// Replaces 36-vertex bounding-box rasterization (`gpu_occlusion.wgsl` /
// `@early_depth_test(force)`), running identically on Vulkan, Adreno, DX12,
// and Metal via indirect compute dispatch. Each thread tests one queued
// section's padded AABB against Phase 1's conservative reversed-Z min-depth
// Hi-Z pyramid (4 f32 reads) and stamps `runs[id * RUN_WORDS + SEEN_WORD]`
// whenever any point of the AABB could pass the depth test.

struct Params {
    ids: u32,
    updates: u32,
    pages: u32,
    regions: u32,
    signs: u32,
    near: i32,
    cam_x: i32,
    cam_z: i32,
    first: vec4<i32>,
    cells: vec4<u32>,
    w: array<vec4<i32>, 2>,
    reach: vec4<i32>,
    reach_height: i32,
    tree: u32,
    flags: u32,
    eyes: u32,
    occl: vec4<u32>,
    view_proj: mat4x4<f32>,
}

struct Section {
    key: vec4<i32>,
    a: vec4<u32>,
    ends: array<u32, 6>,
    keys: array<u32, 6>,
}

struct HizParams {
    src_info: vec4<u32>,
    tile_info: vec4<u32>,
    mips: array<vec4<u32>, 14>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> box_list: array<u32>;
@group(0) @binding(2) var<storage, read> box_origins: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read_write> box_runs: array<u32>;
@group(0) @binding(4) var<storage, read> box_sections: array<Section>;
@group(0) @binding(5) var<uniform> hiz_params: HizParams;
@group(0) @binding(6) var<storage, read> hiz_pyramid: array<f32>;

const ROW: u32 = 65535u;
const BLOCK: u32 = 64u;
const BOX_COUNT_WORD: u32 = 5u;
const RUN_WORDS: u32 = 11u;
const SEEN_WORD: u32 = 9u;
const UNBOUNDED: u32 = 0x80000000u;
const CODE_OFFSET: i32 = 8i;
const EPS: f32 = 0.015625;
const NEAR_DEPTH: f32 = 0.5;

fn hiz_aabb_visible(lo: vec3<f32>, hi: vec3<f32>, view_proj: mat4x4<f32>) -> bool {
    if all(lo <= vec3<f32>(1.0)) && all(hi >= vec3<f32>(-1.0)) {
        return true;
    }
    var min_ndc = vec2<f32>(1e30, 1e30);
    var max_ndc = vec2<f32>(-1e30, -1e30);
    var max_z: f32 = 0.0;
    for (var c = 0u; c < 8u; c++) {
        let corner = vec3<f32>(
            select(lo.x, hi.x, (c & 1u) != 0u),
            select(lo.y, hi.y, (c & 2u) != 0u),
            select(lo.z, hi.z, (c & 4u) != 0u),
        );
        let p = view_proj * vec4<f32>(corner, 1.0);
        if !(p.w > 1e-6) || !(p.z < NEAR_DEPTH * p.w) {
            return true;
        }
        let nx = p.x / p.w;
        let ny = p.y / p.w;
        let nz = p.z / p.w;
        if !(nx == nx) || !(ny == ny) || !(nz == nz) {
            return true;
        }
        min_ndc = min(min_ndc, vec2<f32>(nx, ny));
        max_ndc = max(max_ndc, vec2<f32>(nx, ny));
        max_z = max(max_z, nz);
    }
    if max_ndc.x < -1.0 || min_ndc.x > 1.0 || max_ndc.y < -1.0 || min_ndc.y > 1.0 {
        return false;
    }
    let wf = f32(hiz_params.src_info.x);
    let hf = f32(hiz_params.src_info.y);
    let px0 = u32(clamp(floor((min_ndc.x * 0.5 + 0.5) * wf) - 1.0, 0.0, wf - 1.0));
    let px1 = u32(clamp(ceil((max_ndc.x * 0.5 + 0.5) * wf), 0.0, wf - 1.0));
    let py0 = u32(clamp(floor((0.5 - max_ndc.y * 0.5) * hf) - 1.0, 0.0, hf - 1.0));
    let py1 = u32(clamp(ceil((0.5 - min_ndc.y * 0.5) * hf), 0.0, hf - 1.0));

    let span = max(px1 - px0 + 1u, py1 - py0 + 1u);
    let shift = select(1u, 32u - countLeadingZeros(span - 1u), span > 2u);
    let mip = min(shift - 1u, hiz_params.src_info.z - 1u);
    let actual_shift = mip + 1u;
    let info = hiz_params.mips[mip];
    let tx0 = min(px0 >> actual_shift, info.x - 1u);
    let tx1 = min(px1 >> actual_shift, info.x - 1u);
    let ty0 = min(py0 >> actual_shift, info.y - 1u);
    let ty1 = min(py1 >> actual_shift, info.y - 1u);
    let base = info.z;
    let d00 = hiz_pyramid[base + ty0 * info.x + tx0];
    let d10 = hiz_pyramid[base + ty0 * info.x + tx1];
    let d01 = hiz_pyramid[base + ty1 * info.x + tx0];
    let d11 = hiz_pyramid[base + ty1 * info.x + tx1];
    let hiz_min_z = min(min(d00, d10), min(d01, d11));
    return !(max_z < hiz_min_z);
}

@compute @workgroup_size(64)
fn hiz_test(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.y * (ROW * BLOCK) + gid.x;
    let num_boxes = box_list[BOX_COUNT_WORD];
    if idx >= num_boxes {
        return;
    }
    let id = box_list[params.occl.y + idx];
    let b = box_sections[id].a.z;
    var visible = true;
    if (b & UNBOUNDED) == 0u {
        let o = bitcast<vec3<f32>>(box_origins[id].xyz);
        let low = vec3<i32>(vec3<u32>(b, b >> 5u, b >> 10u) & vec3(31u)) - vec3(CODE_OFFSET);
        let high = vec3<i32>(vec3<u32>(b >> 15u, b >> 20u, b >> 25u) & vec3(31u)) - vec3(CODE_OFFSET);
        let lo = o + min(vec3<f32>(low), vec3(-1.0)) - vec3(EPS);
        let hi = o + max(vec3<f32>(high), vec3(17.0)) + vec3(EPS);
        visible = hiz_aabb_visible(lo, hi, params.view_proj);
    }
    if visible {
        box_runs[id * RUN_WORDS + SEEN_WORD] = params.occl.x;
    }
}
