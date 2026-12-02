//! 2D binary bit-plane greedy meshing for uniform opaque full-cube terrain faces.
//!
//! Runs over the solid quads already bucketed by facing direction and opaque/cutout
//! pass (`mesher::sides`). For each of the six axis-aligned opaque buckets, faces on
//! each of the 17 integer section planes (`0..=16`) whose four corners share identical
//! colour (tint × shade × uniform AO + HDR emission nibble), light, sprite layer,
//! winding, and full-sprite `[0, 1] x [0, 1]` UV orientation are placed into a 16×16
//! bit-plane (`[u16; 16]`) and greedily merged into maximal axis-aligned rectangles via
//! bitwise run scans (`trailing_zeros`, `trailing_ones`, row mask `AND`).
//!
//! Non-uniform AO/light corners, off-grid or partial faces (slabs, stairs, fences,
//! paths, CTM quarter cuts), sub-rect UVs, cutout quads, and coplanar duplicate overlays
//! are never merged and keep their exact 1×1 `packed` or `FULL` representation and draw
//! order.
use super::{OPAQUE_LAYER, Sides, TerrainVertex, packed, sides};

/// Exact merge equivalence key for a uniform opaque full-cube face on a fixed `(axis, plane)`.
/// Two faces merge if and only if every field matches bit-for-bit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct MergeKey {
    /// Exact final RGBA8 vertex colour (tint × directional shade × uniform AO, plus HDR
    /// emission tier nibble or `separate_ao` alpha byte).
    color: u32,
    /// Low 16 bits: sprite array layer (with `OPAQUE_LAYER` set).
    /// High 16 bits: exact raw smooth light (`sky_u8 | block_u8 << 8`).
    layer_light: u32,
    /// Corner winding and UV orientation:
    /// `start:2 | dir:1 << 2 | uv_select:8 << 3 | uv_swapped:1 << 11`.
    uv_orient: u16,
}

/// Output metadata of [`pack_greedy_into`].
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct GreedyLayout {
    /// Bucket boundaries for the compacted (greedy-merged) solid quads.
    pub(super) sides: Sides,
    /// Logical quad count (`sides.quads()`).
    pub(super) quads: u32,
    /// Whether `out` contains at least one `packed::GREEDY` record.
    pub(super) greedy: bool,
}

/// Reusable per-thread scratch buffers for bit-plane greedy packing (#7429).
#[derive(Default)]
struct GreedyScratch {
    /// Per plane `0..=16`, per `w` row `0..16`, bit `u` set if ANY opaque grid face has
    /// already visited `(u, w)` on this plane (prevents merging across coplanar duplicates
    /// and preserves model draw order).
    cell_seen: [[u16; 16]; 17],
    /// Per plane `0..=16`, per `w` row `0..16`, bit `u` set if `(u, w)` holds an unconsumed
    /// mergeable uniform opaque face.
    merge_mask: [[u16; 16]; 17],
    /// Lazily allocated 17×256 key grid; only cells with their `merge_mask` bit set are read.
    plane_keys: Option<Box<[[MergeKey; 256]; 17]>>,
    plane_first: [MergeKey; 17],
    plane_uniform: [bool; 17],
    /// Indices into the input `quads` slice for opaque quads that could not enter a bit-plane.
    unmerged: Vec<usize>,
    /// Output records before final placement (`None` => `FULL` 4-vertex fallback).
    records: Vec<Option<[u32; 6]>>,
    /// Input quad index for each `None` entry in `records`, in emission order.
    full_indices: Vec<usize>,
}

thread_local! {
    static GREEDY_SCRATCH: std::cell::RefCell<GreedyScratch> =
        std::cell::RefCell::new(GreedyScratch::default());
}

/// Release this thread's greedy-meshing scratch buffers when a worker goes idle (#7429).
pub(super) fn release_greedy_scratch() {
    GREEDY_SCRATCH.with_borrow_mut(|scratch| *scratch = GreedyScratch::default());
}

#[inline(always)]
fn int_coord(x: f32) -> Option<u32> {
    if !(0.0..=16.0).contains(&x) {
        return None;
    }
    let i = x as u32;
    (i as f32 == x).then_some(i)
}

/// Encodes a merged `w × h` uniform opaque full-cube face at `(plane, lo_u, lo_w)` into a
/// 24-byte `packed::GREEDY` record (`[u32; 6]`).
#[inline]
fn make_greedy_record(
    axis: usize,
    plane: u32,
    lo_u: u32,
    lo_w: u32,
    w: u32,
    h: u32,
    key: MergeKey,
) -> [u32; 6] {
    let b_axis = plane.min(15);
    let side = plane - b_axis;
    let mut block = [0u32; 3];
    block[axis] = b_axis;
    block[(axis + 1) % 3] = lo_u;
    block[(axis + 2) % 3] = lo_w;
    let start = u32::from(key.uv_orient & 3);
    let dir = u32::from((key.uv_orient >> 2) & 1);
    let uv_select = u32::from((key.uv_orient >> 3) & 255);
    let uv_swapped = u32::from((key.uv_orient >> 11) & 1);
    let orient = block[0]
        | block[1] << 4
        | block[2] << 8
        | (axis as u32) << 12
        | side << 14
        | start << 15
        | dir << 17;
    [
        key.color,
        key.layer_light,
        (w - 1) | (h - 1) << 4 | uv_select << 8 | uv_swapped << 16,
        0,
        0,
        orient << 12 | packed::GREEDY,
    ]
}

/// Attempts to classify a quad known to lie in a bucket facing `axis` as a 1×1 integer grid
/// face and extract its `(plane, lo_u, lo_w)` plus optional [`MergeKey`].
///
/// Returns:
/// - `None` if the quad is NOT a 1×1 integer block-grid face (e.g. slab, stair, partial, off-grid).
/// - `Some((plane, lo_u, lo_w, None))` if it occupies grid cell `(plane, lo_u, lo_w)` (so
///   `cell_seen` must be marked) but is NOT mergeable (e.g. non-uniform AO/light, sub-rect UV).
/// - `Some((plane, lo_u, lo_w, Some(key)))` if it is a uniform opaque tileable grid face.
#[inline]
fn classify_opaque_grid_face(
    quad: &[TerrainVertex; 4],
    axis: usize,
) -> Option<(u32, u32, u32, Option<MergeKey>)> {
    let plane_f = quad[0].pos[axis];
    let plane = int_coord(plane_f)?;
    if quad[1].pos[axis] != plane_f || quad[2].pos[axis] != plane_f || quad[3].pos[axis] != plane_f
    {
        return None;
    }
    let u = (axis + 1) % 3;
    let w = (axis + 2) % 3;
    let pu = [
        int_coord(quad[0].pos[u])?,
        int_coord(quad[1].pos[u])?,
        int_coord(quad[2].pos[u])?,
        int_coord(quad[3].pos[u])?,
    ];
    let pw = [
        int_coord(quad[0].pos[w])?,
        int_coord(quad[1].pos[w])?,
        int_coord(quad[2].pos[w])?,
        int_coord(quad[3].pos[w])?,
    ];
    let lo_u = pu[0].min(pu[1]).min(pu[2]).min(pu[3]);
    let hi_u = pu[0].max(pu[1]).max(pu[2]).max(pu[3]);
    let lo_w = pw[0].min(pw[1]).min(pw[2]).min(pw[3]);
    let hi_w = pw[0].max(pw[1]).max(pw[2]).max(pw[3]);
    if lo_u > 15 || hi_u != lo_u + 1 || lo_w > 15 || hi_w != lo_w + 1 {
        return None;
    }

    // Must be opaque with identical layer, colour, and light across all four corners.
    let layer = quad[0].layer;
    let color = quad[0].color;
    let light = quad[0].light;
    if layer & OPAQUE_LAYER == 0
        || quad[1].layer != layer
        || quad[2].layer != layer
        || quad[3].layer != layer
        || quad[1].color != color
        || quad[2].color != color
        || quad[3].color != color
        || quad[1].light != light
        || quad[2].light != light
        || quad[3].light != light
    {
        return Some((plane, lo_u, lo_w, None));
    }

    // Corner winding around ROUND = [(0,0), (1,0), (1,1), (0,1)].
    let du = [pu[0] - lo_u, pu[1] - lo_u, pu[2] - lo_u, pu[3] - lo_u];
    let dw = [pw[0] - lo_w, pw[1] - lo_w, pw[2] - lo_w, pw[3] - lo_w];
    let s0 = (dw[0] << 1) | (du[0] ^ dw[0]);
    let s1 = (dw[1] << 1) | (du[1] ^ dw[1]);
    let s2 = (dw[2] << 1) | (du[2] ^ dw[2]);
    let s3 = (dw[3] << 1) | (du[3] ^ dw[3]);
    let start = s0;
    let dir = if s1 == ((start + 1) & 3) && s2 == ((start + 2) & 3) && s3 == ((start + 3) & 3) {
        0u32
    } else if s1 == ((start + 3) & 3) && s2 == ((start + 2) & 3) && s3 == ((start + 1) & 3) {
        1u32
    } else {
        return Some((plane, lo_u, lo_w, None));
    };

    // Full-sprite tileable UVs: every corner must be 0.0 (0) or 1.0 (32768 = 0x8000).
    if ((quad[0].uv[0]
        | quad[0].uv[1]
        | quad[1].uv[0]
        | quad[1].uv[1]
        | quad[2].uv[0]
        | quad[2].uv[1]
        | quad[3].uv[0]
        | quad[3].uv[1])
        & 0x7FFF)
        != 0
    {
        return Some((plane, lo_u, lo_w, None));
    }
    let us = [
        u32::from(quad[0].uv[0] >> 15),
        u32::from(quad[1].uv[0] >> 15),
        u32::from(quad[2].uv[0] >> 15),
        u32::from(quad[3].uv[0] >> 15),
    ];
    let vs = [
        u32::from(quad[0].uv[1] >> 15),
        u32::from(quad[1].uv[1] >> 15),
        u32::from(quad[2].uv[1] >> 15),
        u32::from(quad[3].uv[1] >> 15),
    ];
    // Axis-aligned bijection from {0, 1}^2 (du, dw) to {0, 1}^2 (us, vs):
    // either U follows du and V follows dw, or U follows dw and V follows du (90°/270° turn).
    let u_du = us[0] ^ du[0];
    let v_dw = vs[0] ^ dw[0];
    let same_u_du = (us[1] ^ du[1]) == u_du && (us[2] ^ du[2]) == u_du && (us[3] ^ du[3]) == u_du;
    let same_v_dw = (vs[1] ^ dw[1]) == v_dw && (vs[2] ^ dw[2]) == v_dw && (vs[3] ^ dw[3]) == v_dw;
    let uv_swapped = if same_u_du && same_v_dw {
        0u32
    } else {
        let u_dw = us[0] ^ dw[0];
        let v_du = vs[0] ^ du[0];
        let same_u_dw =
            (us[1] ^ dw[1]) == u_dw && (us[2] ^ dw[2]) == u_dw && (us[3] ^ dw[3]) == u_dw;
        let same_v_du =
            (vs[1] ^ du[1]) == v_du && (vs[2] ^ du[2]) == v_du && (vs[3] ^ du[3]) == v_du;
        if same_u_dw && same_v_du {
            1u32
        } else {
            return Some((plane, lo_u, lo_w, None));
        }
    };
    let uv_select = (us[0] | (vs[0] << 1))
        | ((us[1] | (vs[1] << 1)) << 2)
        | ((us[2] | (vs[2] << 1)) << 4)
        | ((us[3] | (vs[3] << 1)) << 6);

    Some((
        plane,
        lo_u,
        lo_w,
        Some(MergeKey {
            color,
            layer_light: u32::from(layer) | u32::from(light) << 16,
            uv_orient: (start | (dir << 2) | (uv_select << 3) | (uv_swapped << 11)) as u16,
        }),
    ))
}

/// Runs 2D binary greedy rectangle merging on a single 16×16 plane slice.
///
/// When `uniform` is true (all mergeable faces on this plane share `first_key`), uses pure
/// register-only bitmask ops without reading `plane_keys`.
#[inline]
fn merge_plane_slice(
    mask: &mut [u16; 16],
    plane_keys: &[MergeKey; 256],
    uniform: bool,
    first_key: MergeKey,
    axis: usize,
    plane: u32,
    records: &mut Vec<Option<[u32; 6]>>,
) {
    if uniform {
        for row in 0..16usize {
            let mut row_bits = mask[row];
            while row_bits != 0 {
                let c0 = row_bits.trailing_zeros() as usize;
                let w = (row_bits >> c0).trailing_ones() as usize;
                let span_mask = (((1u32 << w) - 1) << c0) as u16;
                let mut h = 1usize;
                while row + h < 16 && (mask[row + h] & span_mask) == span_mask {
                    h += 1;
                }
                for m in &mut mask[row..row + h] {
                    *m &= !span_mask;
                }
                row_bits &= !span_mask;
                records.push(Some(make_greedy_record(
                    axis, plane, c0 as u32, row as u32, w as u32, h as u32, first_key,
                )));
            }
        }
    } else {
        for row in 0..16usize {
            let mut row_bits = mask[row];
            while row_bits != 0 {
                let c0 = row_bits.trailing_zeros() as usize;
                let run_bits = (row_bits >> c0).trailing_ones() as usize;
                let row_base = row << 4;
                let key = plane_keys[row_base | c0];
                let mut w = 1usize;
                while w < run_bits && plane_keys[row_base | (c0 + w)] == key {
                    w += 1;
                }
                let span_mask = (((1u32 << w) - 1) << c0) as u16;
                let mut h = 1usize;
                'grow_h: while row + h < 16 {
                    if (mask[row + h] & span_mask) != span_mask {
                        break;
                    }
                    let next_base = ((row + h) << 4) | c0;
                    for dc in 0..w {
                        if plane_keys[next_base + dc] != key {
                            break 'grow_h;
                        }
                    }
                    h += 1;
                }
                for m in &mut mask[row..row + h] {
                    *m &= !span_mask;
                }
                row_bits &= !span_mask;
                records.push(Some(make_greedy_record(
                    axis, plane, c0 as u32, row as u32, w as u32, h as u32, key,
                )));
            }
        }
    }
}

/// Builds the compact greedy-merged solid layout for `solid` (already bucket-sorted into `sides`)
/// into `out`, reusing `out`'s allocation and thread-local scratch buffers.
///
/// Leaves `out` empty if the compact layout would not be smaller than `solid`.
pub(super) fn pack_greedy_into(
    solid: &[TerrainVertex],
    tints: &[u32],
    sides: &Sides,
    out: &mut Vec<[u32; 6]>,
) -> GreedyLayout {
    out.clear();
    let quads = solid.as_chunks::<4>().0;
    let total_in = quads.len();
    if total_in == 0 || tints.len() != total_in {
        return GreedyLayout {
            sides: *sides,
            quads: total_in as u32,
            greedy: false,
        };
    }
    let (in_ends, grouped, split, planes) = sides.raw_parts();
    if !split || in_ends[13] as usize != total_in {
        packed::layout_into(solid, tints, out);
        return GreedyLayout {
            sides: *sides,
            quads: total_in as u32,
            greedy: false,
        };
    }

    GREEDY_SCRATCH.with_borrow_mut(|scratch| {
        scratch.records.clear();
        scratch.full_indices.clear();
        let mut new_ends = [0u32; 14];
        let mut any_greedy = false;
        let mut start = 0usize;

        for (n, &end_u32) in in_ends.iter().enumerate() {
            let end = end_u32 as usize;
            if end == start {
                new_ends[n] = scratch.records.len() as u32;
                continue;
            }
            let (bucket, cutout) = sides::slot(grouped, n);
            if !cutout && let Some((axis, _positive)) = sides::BUCKET_AXES[bucket] {
                let keys = scratch
                    .plane_keys
                    .get_or_insert_with(|| Box::new([[MergeKey::default(); 256]; 17]));
                let mut touched_planes = 0u32;
                let mut active_planes = 0u32;
                scratch.unmerged.clear();

                for (local_i, quad) in quads[start..end].iter().enumerate() {
                    let q_idx = start + local_i;
                    match classify_opaque_grid_face(quad, axis) {
                        Some((plane, lo_u, lo_w, maybe_key)) => {
                            let p = plane as usize;
                            let bit = 1u16 << lo_u;
                            let seen_row = &mut scratch.cell_seen[p][lo_w as usize];
                            let collided = *seen_row & bit != 0;
                            *seen_row |= bit;
                            touched_planes |= 1u32 << p;
                            if !collided && let Some(key) = maybe_key {
                                if active_planes & (1u32 << p) == 0 {
                                    active_planes |= 1u32 << p;
                                    scratch.plane_first[p] = key;
                                    scratch.plane_uniform[p] = true;
                                } else if scratch.plane_uniform[p] && scratch.plane_first[p] != key
                                {
                                    scratch.plane_uniform[p] = false;
                                }
                                scratch.merge_mask[p][lo_w as usize] |= bit;
                                keys[p][((lo_w as usize) << 4) | (lo_u as usize)] = key;
                            } else {
                                scratch.unmerged.push(q_idx);
                            }
                        }
                        None => {
                            scratch.unmerged.push(q_idx);
                        }
                    }
                }

                // Emit greedy merged records first so any coplanar duplicates in `unmerged`
                // draw after their base face, preserving original model draw order.
                let mut rem_active = active_planes;
                while rem_active != 0 {
                    let p = rem_active.trailing_zeros() as usize;
                    rem_active &= rem_active - 1;
                    let before = scratch.records.len();
                    merge_plane_slice(
                        &mut scratch.merge_mask[p],
                        &keys[p],
                        scratch.plane_uniform[p],
                        scratch.plane_first[p],
                        axis,
                        p as u32,
                        &mut scratch.records,
                    );
                    if scratch.records.len() > before {
                        any_greedy = true;
                    }
                }

                // Clear only touched planes' seen masks (merge_mask was already cleared by merge).
                let mut rem_touched = touched_planes;
                while rem_touched != 0 {
                    let p = rem_touched.trailing_zeros() as usize;
                    rem_touched &= rem_touched - 1;
                    scratch.cell_seen[p] = [0; 16];
                }

                // Pack remaining unmerged quads in their original relative order.
                for &q_idx in &scratch.unmerged {
                    let rec = packed::pack_quad(&quads[q_idx], tints[q_idx]);
                    if rec.is_none() {
                        scratch.full_indices.push(q_idx);
                    }
                    scratch.records.push(rec);
                }
            } else {
                // Cutout parts and OTHER bucket keep exact 1x1 order and representation.
                for q_idx in start..end {
                    let rec = packed::pack_quad(&quads[q_idx], tints[q_idx]);
                    if rec.is_none() {
                        scratch.full_indices.push(q_idx);
                    }
                    scratch.records.push(rec);
                }
            }

            new_ends[n] = scratch.records.len() as u32;
            start = end;
        }

        let n = scratch.records.len();
        let full = scratch.full_indices.len();
        let pad = n.next_multiple_of(4) - n;
        if n + pad + 4 * full >= 4 * total_in {
            return GreedyLayout {
                sides: *sides,
                quads: total_in as u32,
                greedy: false,
            };
        }

        out.reserve(n + pad + 4 * full);
        let mut next = n + pad;
        for (i, record) in scratch.records.iter().enumerate() {
            out.push(record.unwrap_or_else(|| {
                let at = next;
                next += 4;
                [(at - i) as u32, 0, 0, 0, 0, packed::FULL]
            }));
        }
        out.resize(n + pad, [0; 6]);
        for &q_idx in &scratch.full_indices {
            out.extend(
                quads[q_idx]
                    .iter()
                    .map(|v| bytemuck::cast::<TerrainVertex, [u32; 6]>(*v)),
            );
        }

        GreedyLayout {
            sides: Sides::from_packed_parts(new_ends, grouped, split, planes),
            quads: n as u32,
            greedy: any_greedy,
        }
    })
}
