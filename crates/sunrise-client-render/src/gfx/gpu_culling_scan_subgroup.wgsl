// Subgroup-accelerated scan and depth-bucketed scatter entry points,
// appended to `gpu_culling.wgsl` when `wgpu::Features::SUBGROUP` is enabled.
//
// Replaces the 16-barrier Hillis-Steele scan with a single-barrier subgroup
// scan (`subgroupInclusiveAdd` + `subgroupAdd`) and replaces the O(64^2)
// serial `scatter_block` loop with O(unique_keys_per_subgroup) uniform
// subgroup compaction (`subgroupAny` / `subgroupMin` / `subgroupExclusiveAdd`),
// preserving exact `(depth_bucket, id, run)` ordering across every subgroup size.

var<workgroup> sg_sums: array<u32, 256>;
var<workgroup> sg_keys: array<u32, 64>;
var<workgroup> sg_totals: array<u32, 64>;
var<workgroup> sg_counts: array<u32, 64>;

fn scan_bucket_phase(
    page: u32,
    bucket: u32,
    lane: u32,
    sg: u32,
    sg_lane: u32,
    phase: u32,
) {
    let blocks = (params.ids + BLOCK - 1u) / BLOCK;
    let stretch = (blocks + 255u) / 256u;
    let first = min(lane * stretch, blocks);
    let last = min(first + stretch, blocks);
    var sum = 0u;
    for (var b = first; b < last; b++) {
        sum += atomicLoad(&counts[block_bucket_count(b, page, bucket, phase)]);
    }
    let sg_incl = subgroupInclusiveAdd(sum);
    let sg_total = subgroupAdd(sum);
    if sg_lane == 0u {
        sg_sums[sg] = sg_total;
    }
    workgroupBarrier();
    var sg_prefix = 0u;
    for (var s = 0u; s < sg; s++) {
        sg_prefix += sg_sums[s];
    }
    let inclusive = sg_prefix + sg_incl;
    var start = inclusive - sum;
    for (var b = first; b < last; b++) {
        let count = atomicLoad(&counts[block_bucket_count(b, page, bucket, phase)]);
        atomicStore(&counts[block_bucket_count(b, page, bucket, phase)], start);
        start += count;
    }
    if lane == 255u {
        atomicStore(&counts[bucket_base(page, bucket, phase)], inclusive);
    }
}

fn scan_page_buckets(
    page: u32,
    bucket: u32,
    sg: u32,
    sg_lane: u32,
    phase: u32,
) {
    let cnt = atomicLoad(&counts[bucket_base(page, bucket, phase)]);
    let sg_incl = subgroupInclusiveAdd(cnt);
    let sg_total = subgroupAdd(cnt);
    if sg_lane == 0u {
        sg_sums[sg] = sg_total;
    }
    workgroupBarrier();
    var sg_prefix = 0u;
    for (var s = 0u; s < sg; s++) {
        sg_prefix += sg_sums[s];
    }
    let inclusive = sg_prefix + sg_incl;
    let base = inclusive - cnt;
    atomicStore(&counts[bucket_base(page, bucket, phase)], base);
    if bucket == 15u {
        let total = min(inclusive, region(page).y);
        atomicStore(&counts[page_count(page, phase)], total);
        atomicAdd(&counts[DRAWS], total);
        if phase == 1u {
            atomicAdd(&counts[DRAWN2], total);
        }
    }
    if phase == 0u && page == 0u && bucket == 0u && (params.flags & OCCLUDE) != 0u {
        let num_boxes = atomicLoad(&counts[BOX + 1u]);
        let box_groups = (num_boxes + BLOCK - 1u) / BLOCK;
        atomicStore(&counts[HIZ_DISPATCH], min(box_groups, ROW));
        atomicStore(
            &counts[HIZ_DISPATCH + 1u],
            select(0u, (box_groups + ROW - 1u) / ROW, box_groups > 0u),
        );
        atomicStore(&counts[HIZ_DISPATCH + 2u], 1u);
    }
}

fn scatter_block(
    block: u32,
    lane: u32,
    sg: u32,
    sg_lane: u32,
    sg_size: u32,
    phase: u32,
) {
    let id = block * BLOCK + lane;
    let mine = drawn_in(id, phase);
    let n = mine & 7u;
    let my_key = mine >> BUCKET_SHIFT;

    // Subgroup-uniform compaction: all 64 lanes execute the loop and barrier.
    var my_sub_offset = 0u;
    var remaining = n > 0u;
    var k_idx = 0u;
    let sg_base = sg * sg_size;
    loop {
        if !subgroupAny(remaining) {
            break;
        }
        let target_key = subgroupMin(select(0xffffffffu, my_key, remaining));
        let matches = remaining && (my_key == target_key);
        let contrib = select(0u, n, matches);
        let prefix = subgroupExclusiveAdd(contrib);
        let total = subgroupAdd(contrib);
        if matches {
            my_sub_offset = prefix;
            remaining = false;
        }
        if sg_lane == 0u && (sg_base + k_idx) < BLOCK {
            sg_keys[sg_base + k_idx] = target_key;
            sg_totals[sg_base + k_idx] = total;
        }
        k_idx += 1u;
    }
    if sg_lane == 0u && sg < BLOCK {
        sg_counts[sg] = k_idx;
    }
    workgroupBarrier();

    if n == 0u {
        return;
    }
    var within = my_sub_offset;
    for (var prev_sg = 0u; prev_sg < sg; prev_sg++) {
        let pbase = prev_sg * sg_size;
        let cnt = sg_counts[prev_sg];
        for (var j = 0u; j < cnt; j++) {
            if sg_keys[pbase + j] == my_key {
                within += sg_totals[pbase + j];
                break;
            }
        }
    }

    let page = mine >> PAGE_SHIFT;
    let bucket = (mine >> BUCKET_SHIFT) & BUCKET_MASK;
    let slot = atomicLoad(&counts[bucket_base(page, bucket, phase)])
        + atomicLoad(&counts[block_bucket_count(block, page, bucket, phase)])
        + within;
    let r = region(page);
    let at = id * RUN_WORDS;
    let base = sections[id].a.x;
    for (var k = 0u; k < n; k++) {
        if slot + k >= r.y {
            return;
        }
        let d = (r.x + slot + k) * 5u;
        draws[d] = runs[at + 2u + 2u * k] * 6u;
        draws[d + 1u] = 1u;
        draws[d + 2u] = 0u;
        draws[d + 3u] = base + runs[at + 1u + 2u * k] * 4u;
        draws[d + 4u] = id;
    }
}

@compute @workgroup_size(256)
fn scan_buckets(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) sg_lane: u32,
) {
    scan_bucket_phase(group.x, group.y, lane, sg, sg_lane, 0u);
}

@compute @workgroup_size(16)
fn scan_pages(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) bucket: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) sg_lane: u32,
) {
    scan_page_buckets(group.x, bucket, sg, sg_lane, 0u);
}

@compute @workgroup_size(64)
fn scatter(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) sg_lane: u32,
    @builtin(subgroup_size) sg_size: u32,
) {
    scatter_block(group.y * ROW + group.x, lane, sg, sg_lane, sg_size, 0u);
}

@compute @workgroup_size(256)
fn scan_buckets2(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) sg_lane: u32,
) {
    scan_bucket_phase(group.x, group.y, lane, sg, sg_lane, 1u);
}

@compute @workgroup_size(16)
fn scan_pages2(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) bucket: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) sg_lane: u32,
) {
    scan_page_buckets(group.x, bucket, sg, sg_lane, 1u);
}

@compute @workgroup_size(64)
fn scatter2(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) sg_lane: u32,
    @builtin(subgroup_size) sg_size: u32,
) {
    scatter_block(group.y * ROW + group.x, lane, sg, sg_lane, sg_size, 1u);
}
