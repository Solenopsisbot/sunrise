// GPU culling core (gfx/gpu_culling.rs), composed with either
// `gpu_culling_scan_subgroup.wgsl` (when `wgpu::Features::SUBGROUP` is enabled) or
// `gpu_culling_scan_portable.wgsl`.
//
// `apply` writes the records that changed.
// `cull`: one invocation per section id keeps the sections whose column is
// within the render distance, that cave culling's graph reaches (occlusion.rs),
// and whose box is in the frustum; writes each one's origin, facing runs, and
// 4-bit logarithmic radial depth bucket (`0..16`, front-to-back); and counts
// its draws per `(block, page, depth_bucket)`.
// `scan_buckets` + `scan_pages`: turns block counts into per-`(page, bucket)`
// draw ranges ordered front-to-back across buckets and deterministically by
// `id` inside each bucket.
// `scatter`: writes every block's draws there in `(depth_bucket, id, run)` order.
//
// Frames that occlude (`OCCLUDE`, gpu_hiz_test.wgsl) draw in two phases, each
// front-to-back depth-bucketed: `cull` leaves to phase 2 the sections whose box
// the last Hi-Z test did not see and lists the boxes to test; after phase 1's
// depth is reduced by `hiz_spd.wgsl` / `hiz_fallback.wgsl`, `hiz_test` tests
// every queued AABB in compute (4 f32 reads per box); then `count2`,
// `scan_buckets2`, `scan_pages2`, and `scatter2` emit phase 2's newly visible
// draws into the same regions.

struct Params {
    // Ids to test, records `apply` writes, the arena pages the counts and
    // regions cover, and where the regions start in `tables`.
    ids: u32,
    updates: u32,
    pages: u32,
    regions: u32,
    // Bits 3j, 3j + 1 and 3j + 2: frustum plane j's x, y and z are at least 0.
    signs: u32,
    // The render distance in columns, and the camera's column.
    near: i32,
    cam_x: i32,
    cam_z: i32,
    // The tables' first cell: x, y, z, 0.
    first: vec4<i32>,
    // Their entries along x, y and z, and the f32 bits of the instances' UV step.
    cells: vec4<u32>,
    // Each frustum plane's w term, its margin in, then 0, 0.
    w: array<vec4<i32>, 2>,
    // Cave culling's graph (occlusion.rs `Reach`): from x, from z, radius, lowest
    // section y; its height in sections and outside-height octree branch word offset;
    // REACH, EYE, OCCLUDE, PROBE, TREE; where the eye's keys start in `tables`.
    reach: vec4<i32>,
    reach_height: i32,
    tree: u32,
    flags: u32,
    eyes: u32,
    // Occlusion (OCCLUDE): this frame's stamp (never 0), where the boxes to
    // test start in `counts`, 0, 0.
    occl: vec4<u32>,
    // The world pass's view projection, TAA's jitter included (gfx.rs
    // `globals.view_proj`).
    view_proj: mat4x4<f32>,
}

// gpu_culling.rs `Record`.
struct Section {
    // Section x, y (from the level's bottom), z, and its arena page (-1: a
    // free id).
    key: vec4<i32>,
    // The first vertex of its solid quads, its solid quads (where its last
    // bucket by facing side ends), its box (gpu_culling.rs `rounded_box`), then
    // its flags (`FADING`).
    a: vec4<u32>,
    // Where its first six buckets end (mesher/sides.rs `BUCKETS`): +X, +Z, the
    // other bucket, +Y, -Z, -X.
    ends: array<u32, 6>,
    // What its buckets facing +X, +Z, +Y, -Z, -X and -Y compare the eye's keys
    // with (gpu_culling.rs `Record::facing`).
    keys: array<u32, 6>,
}

// gpu_culling.rs `Update`: the record for id `id.x`.
struct Update {
    id: vec4<u32>,
    section: Section,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read_write> sections: array<Section>;
@group(0) @binding(2) var<storage, read> tables: array<u32>;
@group(0) @binding(3) var<storage, read> updates: array<Update>;
// Layout of `counts`:
//   [0..STATS): global stats + indirect dispatch args for `hiz_test`
//   [STATS .. STATS + 2*P): per-page draw counts (phase 0, phase 1)
//   [STATS + 2*P .. STATS + 2*P*(1 + DEPTH_BUCKETS)): per-(page, bucket) totals -> bases
//   [STATS + 2*P*(1 + DEPTH_BUCKETS) .. + 2*blocks*P*DEPTH_BUCKETS): per-(page, bucket, block)
//   [params.occl.y ..): queued section ids for `hiz_test`
@group(0) @binding(4) var<storage, read_write> counts: array<atomic<u32>>;
// DrawIndexedIndirectArgs, five words each.
@group(0) @binding(5) var<storage, read_write> draws: array<u32>;
// Per id the instance it is drawn with: origin and UV step, as f32 bits.
@group(0) @binding(6) var<storage, read_write> origins: array<vec4<u32>>;
// Per id `RUN_WORDS`: `(page << PAGE_SHIFT) | (bucket << BUCKET_SHIFT) | TESTED | PHASE2 | n`
// when drawn this frame, else 0; then each draw's first quad and quads; then
// the stamps of the frames whose test last saw its box and last tested it.
@group(0) @binding(7) var<storage, read_write> runs: array<u32>;
// occlusion.rs `Reach::bits`: whether the search reached each cell of its box.
@group(0) @binding(8) var<storage, read> reached_cells: array<u32>;

// Workgroups along x when the ids need more than one row of them.
const ROW: u32 = 65535u;
// Ids per block.
const BLOCK: u32 = 64u;
// Logarithmic front-to-back radial distance buckets per arena page.
const DEPTH_BUCKETS: u32 = 16u;
// Counts before the pages': sections kept, draws, quads, hidden_quads,
// box_reserved, num_boxes, hiz_dispatch_{x,y,z}, hidden, drawn2, spare.
const STATS: u32 = 12u;
const DRAWS: u32 = 1u;
const QUADS: u32 = 2u;
const HIDDEN_QUADS: u32 = 3u;
const BOX: u32 = 4u;
const HIZ_DISPATCH: u32 = 6u;
const HIDDEN: u32 = 9u;
const DRAWN2: u32 = 10u;
// gpu_culling.rs `rounded_box` for a box past what its codes hold: no plane rejects it.
const UNBOUNDED: u32 = 0x80000000u;
// Packed full 16x16x16 section box (`[0, 0, 0]..[16, 16, 16]` with `CODE_OFFSET = 8`).
const FULL_SECTION_BOX: u32 = 0x318C2108u;
// In `params.flags`: cave culling's graph is in `params.reach`.
const REACH: u32 = 1u;
// In a section's `a.w`: it fades in or out, and the CPU draws it with its fade.
const FADING: u32 = 1u;
// In `params.flags`: solid quads facing away from the eye are left out.
const EYE: u32 = 4u;
// Words per id in `runs`:
//   bits 0..3: draw count n (0..=4)
//   bit 3: PHASE2
//   bit 4: TESTED
//   bits 5..9: depth bucket (0..=15)
//   bits 9..32: arena page
const RUN_WORDS: u32 = 11u;
const BUCKET_SHIFT: u32 = 5u;
const BUCKET_MASK: u32 = 15u;
const PAGE_SHIFT: u32 = 9u;
// In its first word: its box is tested this frame; it waits for phase 2.
const TESTED: u32 = 16u;
const PHASE2: u32 = 8u;
// Its stamps: the frames whose test last saw its box, and last tested it.
const SEEN_WORD: u32 = 9u;
const TESTED_WORD: u32 = 10u;
// In `params.flags`: the frame occludes, and tests every box (cull.rs's probe).
const OCCLUDE: u32 = 8u;
const PROBE: u32 = 16u;
// In `params.flags`: outside-height octree branch decisions are in `tables` from `params.tree`.
const TREE: u32 = 32u;
// cull.rs `RETEST`.
const RETEST: u32 = 8u;
// gpu_culling.rs `CODE_OFFSET`: the rounded box's codes hold -8..=23.
const CODE_OFFSET: i32 = 8i;
// Past the box, for rounding: far past what f32 moves a camera-relative corner.
const EPS: f32 = 0.015625;
// Clip z / w at about twice the near plane's distance: reversed depth is 1 at
// the near plane and grows toward the eye; behind it, z > 0 >= w.
const NEAR_DEPTH: f32 = 0.5;

// `page`'s count draw in `phase` (0: the first world pass; 1: after Hi-Z test).
fn page_count(page: u32, phase: u32) -> u32 {
    return STATS + phase * params.pages + page;
}

// Per-(page, depth_bucket) total draw count (`scan_buckets`) turned into its
// exclusive base draw slot within `page` (`scan_pages`).
fn bucket_base(page: u32, bucket: u32, phase: u32) -> u32 {
    return STATS + 2u * params.pages
        + (phase * params.pages + page) * DEPTH_BUCKETS + bucket;
}

// Per-(page, depth_bucket, block) draw count (`cull`, `count2`) turned into its
// exclusive block start slot within `(page, bucket)` (`scan_buckets`).
// `block` is innermost so `scan_buckets` reads and writes stride-1 contiguously.
fn block_bucket_count(block: u32, page: u32, bucket: u32, phase: u32) -> u32 {
    let blocks = (params.ids + BLOCK - 1u) / BLOCK;
    let base = STATS + 2u * params.pages * (1u + DEPTH_BUCKETS);
    return base + ((phase * params.pages + page) * DEPTH_BUCKETS + bucket) * blocks + block;
}

// 4-bit logarithmic radial distance bucket `0..16` (front-to-back) from a
// section's camera-relative origin.
//   bucket 0: center distance < 16 blocks (dist_sq < 2^8)
//   bucket k: dist_sq in [2^(k+7), 2^(k+8))  (sqrt(2) radial shells)
//   bucket 15: center distance >= 2048 blocks (128+ chunks)
// Non-finite / < 1 squared distances safely map to bucket 0.
fn depth_bucket(origin: vec3<f32>) -> u32 {
    let c = origin + vec3<f32>(8.0);
    let d2 = dot(c, c);
    if !(d2 >= 1.0) {
        return 0u;
    }
    let d2_u = u32(min(d2, 4294967040.0));
    let msb = 31u - countLeadingZeros(max(d2_u, 1u));
    return min(max(msb, 7u) - 7u, DEPTH_BUCKETS - 1u);
}

// The id's first `runs` word, its flags cleared, if it draws in `phase` (in
// phase 2, only once this frame's Hi-Z test saw its box); else 0.
fn drawn_in(id: u32, phase: u32) -> u32 {
    if id >= params.ids {
        return 0u;
    }
    let w = runs[id * RUN_WORDS];
    if (w & 7u) == 0u || ((w & PHASE2) != 0u) != (phase == 1u) {
        return 0u;
    }
    if (w & PHASE2) != 0u && runs[id * RUN_WORDS + SEEN_WORD] != params.occl.x {
        return 0u;
    }
    return w & ~(PHASE2 | TESTED);
}

// `page`'s region of `draws`: its first draw and its size.
fn region(page: u32) -> vec2<u32> {
    let at = params.regions + 2u * page;
    return vec2<u32>(tables[at], tables[at + 1u]);
}

// streaming.rs `in_view_distance` around the camera's column.
fn near(x: i32, z: i32) -> bool {
    let r = params.near;
    let gx = max(abs(x - params.cam_x) - 1, 0);
    let gz = max(abs(z - params.cam_z) - 1, 0);
    if gx >= r || gz >= r {
        return false;
    }
    return gx * gx + gz * gz < r * r;
}

// occlusion.rs `Occlusion::contains` (`Reach::contains`).
fn reached(key: vec3<i32>) -> bool {
    if (params.flags & REACH) == 0u {
        return true;
    }
    let r = params.reach.z;
    let dx = key.x - params.reach.x;
    let dz = key.z - params.reach.y;
    let dy = key.y - params.reach.w;
    if dx < -r || dx > r || dz < -r || dz > r || dy < 0 || dy >= params.reach_height {
        return false;
    }
    let i = u32(((dz + r) * (2 * r + 1) + dx + r) * params.reach_height + dy);
    return ((reached_cells[i >> 5u] >> (i & 31u)) & 1u) != 0u;
}

fn term(at: u32) -> i32 {
    return bitcast<i32>(tables[at]);
}

// gfx.rs `Frustum::intersects` in integers (gpu_culling.rs `tables`).
fn in_frustum(c: vec3<u32>, b: u32) -> bool {
    if (b & UNBOUNDED) != 0u {
        return true;
    }
    let nx = params.cells.x;
    let ny = params.cells.y;
    let n = nx + ny + params.cells.z;
    for (var j = 0u; j < 6u; j++) {
        let s = params.signs >> (3u * j);
        let kx = (b >> select(0u, 15u, (s & 1u) != 0u)) & 31u;
        let ky = (b >> select(5u, 20u, (s & 2u) != 0u)) & 31u;
        let kz = (b >> select(10u, 25u, (s & 4u) != 0u)) & 31u;
        let origin_terms = n + j * n;
        let code_terms = 7u * n + 96u * j;
        let sum = params.w[j / 4u][j % 4u] + term(origin_terms + c.x)
            + term(origin_terms + nx + c.y) + term(origin_terms + nx + ny + c.z)
            + term(code_terms + kx) + term(code_terms + 32u + ky)
            + term(code_terms + 64u + kz);
        if sum < 0 {
            return false;
        }
    }
    return true;
}

fn bucket_end(id: u32, b: u32) -> u32 {
    if b == 6u {
        return sections[id].a.y;
    }
    return sections[id].ends[b];
}

fn seen(id: u32, b: u32, eye: vec3<u32>) -> bool {
    if b == 2u {
        return true;
    }
    let t = sections[id].keys[b - select(0u, 1u, b > 2u)];
    switch b {
        case 0u: { return eye.x > t; }
        case 1u: { return eye.z > t; }
        case 3u: { return eye.y > t; }
        case 4u: { return eye.z < t; }
        case 5u: { return eye.x < t; }
        default: { return eye.y < t; }
    }
}

// Camera-relative padded AABB low/high bounds for section at `o` with rounded box `b`
// (never UNBOUNDED here): the cell grown by a block, grown further to the section's
// own bounds where they reach past it, then by EPS.
fn box_bounds(o: vec3<f32>, b: u32) -> array<vec3<f32>, 2> {
    let low = vec3<i32>(vec3<u32>(b, b >> 5u, b >> 10u) & vec3(31u)) - vec3(CODE_OFFSET);
    let high = vec3<i32>(vec3<u32>(b >> 15u, b >> 20u, b >> 25u) & vec3(31u)) - vec3(CODE_OFFSET);
    let lo = o + min(vec3<f32>(low), vec3(-1.0)) - vec3(EPS);
    let hi = o + max(vec3<f32>(high), vec3(17.0)) + vec3(EPS);
    return array<vec3<f32>, 2>(lo, hi);
}

// Boxes that count as seen untested: camera inside or within 1 block of the padded
// AABB, or any corner within about twice the near plane's distance, behind the eye,
// or NaN. Unlike box rasterization, large on-screen boxes are cheap (4 Hi-Z reads)
// so they are still occlusion-tested.
fn near_box(o: vec3<f32>, b: u32) -> bool {
    let bounds = box_bounds(o, b);
    let lo = bounds[0];
    let hi = bounds[1];
    if all(lo <= vec3<f32>(1.0)) && all(hi >= vec3<f32>(-1.0)) {
        return true;
    }
    for (var c = 0u; c < 8u; c++) {
        let corner = vec3<f32>(
            select(lo.x, hi.x, (c & 1u) != 0u),
            select(lo.y, hi.y, (c & 2u) != 0u),
            select(lo.z, hi.z, (c & 4u) != 0u),
        );
        let p = params.view_proj * vec4<f32>(corner, 1.0);
        if !(p.w > 1e-6) || !(p.z < NEAR_DEPTH * p.w) {
            return true;
        }
    }
    return false;
}

// Two-phase occlusion classification (zero pop-in):
// - Seen in last test: drawn in phase 1, retested every RETEST frames (or PROBE).
// - Near/camera-inside/UNBOUNDED: stamped seen and drawn in phase 1 untested.
// - Unseen/new: queued for `hiz_test` and deferred to phase 2 (drawn same frame
//   if Hi-Z sees it against phase 1's depth!).
fn occlusion(id: u32, at: u32, o: vec3<f32>, b: u32) -> u32 {
    let stamp = params.occl.x;
    let last_seen = runs[at + SEEN_WORD];
    let passed = last_seen != 0u && last_seen == runs[at + TESTED_WORD];
    if passed && (params.flags & PROBE) == 0u && (id + stamp) % RETEST != 0u {
        return 0u;
    }
    if (b & UNBOUNDED) != 0u || near_box(o, b) {
        runs[at + SEEN_WORD] = stamp;
        runs[at + TESTED_WORD] = stamp;
        return 0u;
    }
    runs[at + TESTED_WORD] = stamp;
    let t = atomicAdd(&counts[BOX + 1u], 1u);
    atomicStore(&counts[params.occl.y + t], id);
    return TESTED | select(PHASE2, 0u, passed);
}

// One invocation per changed record; the CPU lists each id once.
@compute @workgroup_size(64)
fn apply(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x < params.updates {
        let u = updates[gid.x];
        sections[u.id.x] = u.section;
    }
}

@compute @workgroup_size(64)
fn cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = gid.y * (ROW * BLOCK) + gid.x;
    if id >= params.ids {
        return;
    }
    let at = id * RUN_WORDS;
    runs[at] = 0u;
    let s = sections[id];
    if s.key.w < 0 || s.a.y == 0u || (s.a.w & FADING) != 0u || !near(s.key.x, s.key.z)
        || !reached(s.key.xyz) {
        return;
    }
    let page = u32(s.key.w);
    let c = vec3<u32>(s.key.xyz - params.first.xyz);
    if page >= params.pages || any(c >= params.cells.xyz) {
        return;
    }
    var skip_frustum = false;
    var test_box = s.a.z;
    if (params.flags & TREE) != 0u {
        let col = c.z * params.cells.x + c.x;
        let state = (tables[params.tree + (col >> 4u)] >> ((col & 15u) * 2u)) & 3u;
        if state == 0u {
            return;
        }
        skip_frustum = state == 2u;
        test_box = FULL_SECTION_BOX;
    }
    if !skip_frustum && !in_frustum(c, test_box) {
        return;
    }
    // Kept, whether or not a quad of it can face the eye.
    atomicAdd(&counts[0], 1u);
    let nx = params.cells.x;
    let ny = params.cells.y;
    let origin = vec4<u32>(tables[c.x], tables[nx + c.y], tables[nx + ny + c.z], params.cells.w);
    origins[id] = origin;

    var n = 0u;
    if (params.flags & EYE) == 0u {
        runs[at + 1u] = 0u;
        runs[at + 2u] = s.a.y;
        n = 1u;
    } else {
        let e = params.eyes;
        let eye = vec3<u32>(tables[e + c.x], tables[e + nx + c.y], tables[e + nx + ny + c.z]);
        var start = 0u;
        var first = 0u;
        var open = false;
        for (var b = 0u; b < 7u; b++) {
            let end = bucket_end(id, b);
            if end == start {
                continue;
            }
            let shown = seen(id, b, eye);
            if shown && !open {
                open = true;
                first = start;
            } else if !shown && open {
                runs[at + 1u + 2u * n] = first;
                runs[at + 2u + 2u * n] = start - first;
                n += 1u;
                open = false;
            }
            start = end;
        }
        if open {
            runs[at + 1u + 2u * n] = first;
            runs[at + 2u + 2u * n] = start - first;
            n += 1u;
        }
    }
    if n == 0u {
        return;
    }
    let origin_f = bitcast<vec3<f32>>(origin.xyz);
    let bucket = depth_bucket(origin_f);
    var flags = 0u;
    if (params.flags & OCCLUDE) != 0u {
        flags = occlusion(id, at, origin_f, s.a.z);
    }
    runs[at] = (page << PAGE_SHIFT) | (bucket << BUCKET_SHIFT) | flags | n;
    if (flags & PHASE2) == 0u {
        atomicAdd(&counts[block_bucket_count(id / BLOCK, page, bucket, 0u)], n);
    }
}

var<workgroup> tally: array<atomic<u32>, 3>;

// After `hiz_test`, one workgroup per block of ids: tallies total & hidden
// quads and counts phase 2 draws per `(block, page, depth_bucket)`.
@compute @workgroup_size(64)
fn count2(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    if lane < 3u {
        atomicStore(&tally[lane], 0u);
    }
    workgroupBarrier();
    let block = group.y * ROW + group.x;
    let id = block * BLOCK + lane;
    if id < params.ids {
        let at = id * RUN_WORDS;
        let w = runs[at];
        let n = w & 7u;
        if n > 0u {
            var quads = 0u;
            for (var k = 0u; k < n; k++) {
                quads += runs[at + 2u + 2u * k];
            }
            atomicAdd(&tally[0], quads);
            let saw = runs[at + SEEN_WORD] == params.occl.x;
            if (w & TESTED) != 0u && !saw {
                atomicAdd(&tally[1], 1u);
                atomicAdd(&tally[2], quads);
            }
            if (w & PHASE2) != 0u && saw {
                let page = w >> PAGE_SHIFT;
                let bucket = (w >> BUCKET_SHIFT) & BUCKET_MASK;
                atomicAdd(&counts[block_bucket_count(block, page, bucket, 1u)], n);
            }
        }
    }
    workgroupBarrier();
    if lane == 0u {
        atomicAdd(&counts[QUADS], atomicLoad(&tally[0]));
        atomicAdd(&counts[HIDDEN], atomicLoad(&tally[1]));
        atomicAdd(&counts[HIDDEN_QUADS], atomicLoad(&tally[2]));
    }
}
