// Portable (non-subgroup) scan and depth-bucketed scatter entry points,
// appended to `gpu_culling.wgsl`.

var<workgroup> partial: array<u32, 256>;
var<workgroup> bucket_scan: array<u32, 16>;
var<workgroup> held: array<u32, 64>;

fn scan_bucket_phase(page: u32, bucket: u32, lane: u32, phase: u32) {
    let blocks = (params.ids + BLOCK - 1u) / BLOCK;
    let stretch = (blocks + 255u) / 256u;
    let first = min(lane * stretch, blocks);
    let last = min(first + stretch, blocks);
    var sum = 0u;
    for (var b = first; b < last; b++) {
        sum += atomicLoad(&counts[block_bucket_count(b, page, bucket, phase)]);
    }
    partial[lane] = sum;
    workgroupBarrier();
    for (var step = 1u; step < 256u; step <<= 1u) {
        var before = 0u;
        if lane >= step {
            before = partial[lane - step];
        }
        workgroupBarrier();
        partial[lane] += before;
        workgroupBarrier();
    }
    var start = 0u;
    if lane > 0u {
        start = partial[lane - 1u];
    }
    for (var b = first; b < last; b++) {
        let count = atomicLoad(&counts[block_bucket_count(b, page, bucket, phase)]);
        atomicStore(&counts[block_bucket_count(b, page, bucket, phase)], start);
        start += count;
    }
    if lane == 255u {
        atomicStore(&counts[bucket_base(page, bucket, phase)], partial[255]);
    }
}

fn scan_page_buckets(page: u32, bucket: u32, phase: u32) {
    let cnt = atomicLoad(&counts[bucket_base(page, bucket, phase)]);
    bucket_scan[bucket] = cnt;
    workgroupBarrier();
    for (var step = 1u; step < 16u; step <<= 1u) {
        var before = 0u;
        if bucket >= step {
            before = bucket_scan[bucket - step];
        }
        workgroupBarrier();
        bucket_scan[bucket] += before;
        workgroupBarrier();
    }
    var base = 0u;
    if bucket > 0u {
        base = bucket_scan[bucket - 1u];
    }
    atomicStore(&counts[bucket_base(page, bucket, phase)], base);
    if bucket == 15u {
        let total = min(bucket_scan[15], region(page).y);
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

fn scatter_block(block: u32, lane: u32, phase: u32) {
    let id = block * BLOCK + lane;
    let mine = drawn_in(id, phase);
    held[lane] = mine;
    workgroupBarrier();
    let n = mine & 7u;
    if n == 0u {
        return;
    }
    let my_key = mine >> BUCKET_SHIFT;
    let page = mine >> PAGE_SHIFT;
    let bucket = (mine >> BUCKET_SHIFT) & BUCKET_MASK;
    var slot = atomicLoad(&counts[bucket_base(page, bucket, phase)])
        + atomicLoad(&counts[block_bucket_count(block, page, bucket, phase)]);
    for (var other = 0u; other < lane; other++) {
        if (held[other] >> BUCKET_SHIFT) == my_key {
            slot += held[other] & 7u;
        }
    }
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
fn scan_buckets(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    scan_bucket_phase(group.x, group.y, lane, 0u);
}

@compute @workgroup_size(16)
fn scan_pages(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) bucket: u32) {
    scan_page_buckets(group.x, bucket, 0u);
}

@compute @workgroup_size(64)
fn scatter(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    scatter_block(group.y * ROW + group.x, lane, 0u);
}

@compute @workgroup_size(256)
fn scan_buckets2(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    scan_bucket_phase(group.x, group.y, lane, 1u);
}

@compute @workgroup_size(16)
fn scan_pages2(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) bucket: u32) {
    scan_page_buckets(group.x, bucket, 1u);
}

@compute @workgroup_size(64)
fn scatter2(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    scatter_block(group.y * ROW + group.x, lane, 1u);
}
