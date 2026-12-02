// Compute Hi-Z conservative AABB occlusion test for section draws (gfx/cull.rs).
//
// Replaces 36-vertex bounding-box rasterization (`Early` / `InShader`) across Vulkan,
// Adreno, DX12, and Metal without requiring `@early_depth_test(force)` or an extra
// depth-read render pass. Each thread tests one section's padded AABB against Phase 1's
// conservative reversed-Z min-depth Hi-Z pyramid (at most 4 f32 reads) and stamps its
// result and phase-2 indirect draw instance counts whenever the box could pass.

struct Params {
    // This frame's test: a test that sees its box stores the number.
    stamp: u32,
    // Unused by Hi-Z (kept for layout compatibility with cull.wgsl).
    big: f32,
    // Number of queued section tests in `tests`.
    test_count: u32,
    pad: u32,
}

// The leading member of terrain.wgsl's Globals.
struct Globals {
    view_proj: mat4x4<f32>,
}

struct Test {
    data: vec4<u32>,
    low: vec4<f32>,
    high: vec4<f32>,
}

struct HizParams {
    src_info: vec4<u32>,
    tile_info: vec4<u32>,
    mips: array<vec4<u32>, 14>,
}

@group(0) @binding(0) var<storage, read> tests: array<Test>;
@group(0) @binding(1) var<storage, read_write> results: array<u32>;
@group(0) @binding(2) var<storage, read_write> phase2: array<u32>;
@group(0) @binding(3) var<storage, read> origins: array<vec4<f32>>;
@group(0) @binding(4) var<uniform> globals: Globals;
@group(0) @binding(5) var<uniform> params: Params;

@group(1) @binding(0) var<uniform> hiz_params: HizParams;
@group(1) @binding(1) var<storage, read> hiz_pyramid: array<f32>;

const NEAR_DEPTH: f32 = 0.5;
const ROW: u32 = 65535u;
const BLOCK: u32 = 64u;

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
fn cull_hiz(@builtin(global_invocation_id) gid: vec3<u32>) {
    let t = gid.y * (ROW * BLOCK) + gid.x;
    if t >= params.test_count {
        return;
    }
    let test = tests[t];
    let origin = origins[test.data.x].xyz;
    let lo = origin + test.low.xyz;
    let hi = origin + test.high.xyz;
    if hiz_aabb_visible(lo, hi, globals.view_proj) {
        results[t] = params.stamp;
        let data = test.data;
        for (var k = 0u; k < (data.z & 0xffffu); k++) {
            phase2[(data.y + k) * 5u + 1u] = 1u;
        }
        for (var k = 0u; k < (data.z >> 16u); k++) {
            phase2[(data.w + k) * 5u + 1u] = 1u;
        }
        if test.high.w != 0.0 {
            phase2[u32(test.low.w) * 5u + 1u] = 1u;
        }
    }
}
