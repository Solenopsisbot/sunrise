//! Register-pooled SIMD-SoA bytecode VM for [`CompiledPlan`].
//!
//! Executes flat topological SSA instructions with:
//! - Dynamic per-volume interval dead-branch pruning (narrowing `Gradient`s to
//!   the active volume's coordinate range);
//! - Runtime branch/cache guard skipping and arbitrary-height column Y-needed
//!   bitmask propagation into `FlatNoise` and `BlendedNoise`;
//! - Direct-to-output aliasing for `Full3D` output slots (zero intermediate
//!   full-chunk scratch allocation and zero final copy);
//! - On-the-fly mixed-domain broadcasting (`Scalar`, `PlaneXz`, `ColumnY`,
//!   `LineX`, `LineZ`, `Full3D`) with zero `SliceSampler::spread` inflation;
//! - Strictly non-FMA IEEE-754 arithmetic matching the tree evaluator
//!   bit-for-bit (`to_bits()`).

use super::{
    CompiledBlendedNoise, CompiledNoise, CompiledPlan, FlatSpline, FlatSplineValue, GuardId,
    IrInstr, IrOp, NoiseOctaveStep, Reg, SoundBounds, ValueDomain,
    lower::{
        eval_binary_bounds, eval_choice_bounds, eval_lerp_bounds, eval_unary_bounds,
        for_each_ir_input, unique_interval_branch,
    },
};
use crate::{
    density::{
        BinaryOp, DensitySampler, GradientSampler, InterpolatedSampler, LatticeSamples, RoundMode,
        SampleError, SamplerContext, TilingMode, arithmetic::clamp,
    },
    noise::{
        DensityVolume,
        flat::{
            AxisWrapCache, eval_shifted_2d_soa, eval_shifted_3d_soa,
            eval_shifted_column_hoisted_soa,
        },
    },
};
use std::ops::{Deref, DerefMut};

/// Worker-local reusable VM scratch frames owned by [`SamplerContext`].
/// Frames are popped on entry and pushed back on exit so nested `Interpolated`
/// or `WorldField` evaluations never alias outer register pools.
#[derive(Debug, Default)]
pub(crate) struct VmScratch {
    frames: Vec<VmFrame>,
}

impl VmScratch {
    pub(crate) fn clear(&mut self) {
        self.frames.clear();
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        self.frames.iter().map(VmFrame::retained_bytes).sum()
    }

    fn pop_frame(&mut self) -> VmFrame {
        self.frames.pop().unwrap_or_default()
    }

    fn push_frame(&mut self, frame: VmFrame) {
        self.frames.push(frame);
    }
}

#[derive(Debug, Default)]
struct VmFrame {
    scalars: Vec<f32>,
    /// Five non-scalar pools: `[PlaneXz, ColumnY, LineX, LineZ, Full3D]`.
    pools: [Vec<Vec<f32>>; 5],
    guard_active: Vec<bool>,
    guard_mask_valid: Vec<bool>,
    guard_mask_bufs: Vec<Vec<u64>>,
    guard_needed: Vec<bool>,
    parent_mask_scratch: Vec<u64>,
    tmp_active_branches: Vec<bool>,
    dyn_bounds: Vec<SoundBounds>,
    forced_branch: Vec<Option<Reg>>,
    live: Vec<bool>,
    axis_cache: AxisWrapCache,
    blended_min: Vec<f32>,
    blended_max: Vec<f32>,
    blended_need_min: Vec<u64>,
    blended_need_max: Vec<u64>,
    temp_reduced: Vec<f32>,
}

impl VmFrame {
    fn retained_bytes(&self) -> usize {
        let mut bytes = self.scalars.capacity() * size_of::<f32>();
        for pool in &self.pools {
            for buf in pool {
                bytes += buf.capacity() * size_of::<f32>();
            }
        }
        bytes += self.blended_min.capacity() * size_of::<f32>();
        bytes += self.blended_max.capacity() * size_of::<f32>();
        bytes += self.blended_need_min.capacity() * size_of::<u64>();
        bytes += self.blended_need_max.capacity() * size_of::<u64>();
        bytes += self.temp_reduced.capacity() * size_of::<f32>();
        bytes += self.axis_cache.retained_bytes();
        bytes += self.parent_mask_scratch.capacity() * size_of::<u64>();
        for m in &self.guard_mask_bufs {
            bytes += m.capacity() * size_of::<u64>();
        }
        bytes
    }

    fn prepare(&mut self, plan: &CompiledPlan, volume: DensityVolume) {
        self.scalars
            .resize(plan.pool_counts[ValueDomain::Scalar as usize], 0.0);
        for d_idx in 1..ValueDomain::COUNT {
            let needed_slots = plan.pool_counts[d_idx];
            let pool = &mut self.pools[d_idx - 1];
            if pool.len() < needed_slots {
                pool.resize_with(needed_slots, Vec::new);
            }
        }
        self.guard_active.clear();
        self.guard_active.resize(plan.guard_count, true);
        self.guard_mask_valid.clear();
        self.guard_mask_valid.resize(plan.guard_count, false);
        if self.guard_mask_bufs.len() < plan.guard_count {
            self.guard_mask_bufs.resize_with(plan.guard_count, Vec::new);
        }
        self.axis_cache.reset(volume);
    }

    #[inline]
    fn copy_guard_mask(&mut self, guard: GuardId, src: &[u64]) {
        let g = guard.0 as usize;
        let dst = &mut self.guard_mask_bufs[g];
        dst.clear();
        dst.extend_from_slice(src);
        self.guard_mask_valid[g] = true;
    }

    #[inline]
    fn clear_guard_mask(&mut self, guard: GuardId) {
        self.guard_mask_valid[guard.0 as usize] = false;
    }

    #[inline]
    fn prepare_guard_mask(&mut self, guard: GuardId, len: usize) -> Vec<u64> {
        let mut buf = std::mem::take(&mut self.guard_mask_bufs[guard.0 as usize]);
        buf.clear();
        buf.resize(len, 0);
        buf
    }

    #[inline]
    fn finish_guard_mask(&mut self, guard: GuardId, buf: Vec<u64>, valid: bool) {
        let g = guard.0 as usize;
        self.guard_mask_bufs[g] = buf;
        self.guard_mask_valid[g] = valid;
    }

    #[inline]
    fn load_parent_mask(&mut self, parent_guard: Option<GuardId>) -> bool {
        if let Some(pg) = parent_guard {
            let idx = pg.0 as usize;
            if self.guard_mask_valid[idx] {
                self.parent_mask_scratch.clear();
                self.parent_mask_scratch
                    .extend_from_slice(&self.guard_mask_bufs[idx]);
                return true;
            }
        }
        false
    }

    #[inline]
    fn take_pool_vec(&mut self, domain: ValueDomain, slot: u32, len: usize) -> Vec<f32> {
        let mut v = std::mem::take(&mut self.pools[domain as usize - 1][slot as usize]);
        v.resize(len, 0.0);
        v
    }

    #[inline]
    fn put_pool_vec(&mut self, domain: ValueDomain, slot: u32, v: Vec<f32>) {
        self.pools[domain as usize - 1][slot as usize] = v;
    }
}

/// Destination buffer handle: either an owned pool `Vec<f32>` or a direct
/// borrow of caller slice `outputs[out_idx]` (zero allocation, zero copy).
enum DstBuf<'b> {
    Owned(Vec<f32>),
    Direct(usize, &'b mut [f32]),
}

impl Deref for DstBuf<'_> {
    type Target = [f32];
    #[inline]
    fn deref(&self) -> &[f32] {
        match self {
            Self::Owned(v) => v,
            Self::Direct(_, s) => s,
        }
    }
}

impl DerefMut for DstBuf<'_> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [f32] {
        match self {
            Self::Owned(v) => v,
            Self::Direct(_, s) => s,
        }
    }
}

/// Execution state unifying pooled scratch slots and direct-to-output `Full3D`
/// aliases without `unsafe`.
struct ExecState<'a, 'b> {
    frame: &'a mut VmFrame,
    outputs: &'a mut [&'b mut [f32]],
    full3d_map: &'a [Option<usize>],
}

impl<'a, 'b> ExecState<'a, 'b> {
    #[inline]
    fn take_dst(&mut self, domain: ValueDomain, slot: u32, len: usize) -> DstBuf<'b> {
        if domain == ValueDomain::Full3D
            && let Some(out_idx) = self.full3d_map[slot as usize]
        {
            return DstBuf::Direct(out_idx, std::mem::take(&mut self.outputs[out_idx]));
        }
        DstBuf::Owned(self.frame.take_pool_vec(domain, slot, len))
    }

    #[inline]
    fn put_dst(&mut self, domain: ValueDomain, slot: u32, buf: DstBuf<'b>) {
        match buf {
            DstBuf::Owned(v) => self.frame.put_pool_vec(domain, slot, v),
            DstBuf::Direct(out_idx, s) => self.outputs[out_idx] = s,
        }
    }

    #[inline]
    fn pool_buf(&self, domain: ValueDomain, slot: u32) -> &[f32] {
        if domain == ValueDomain::Full3D
            && let Some(out_idx) = self.full3d_map[slot as usize]
        {
            return self.outputs[out_idx];
        }
        &self.frame.pools[domain as usize - 1][slot as usize]
    }

    #[inline]
    fn pool_buf_mut(&mut self, domain: ValueDomain, slot: u32) -> &mut [f32] {
        if domain == ValueDomain::Full3D
            && let Some(out_idx) = self.full3d_map[slot as usize]
        {
            return self.outputs[out_idx];
        }
        &mut self.frame.pools[domain as usize - 1][slot as usize]
    }

    #[inline]
    fn read_reg(&self, instrs: &[IrInstr], reg: Reg) -> RegView<'_> {
        let info = &instrs[reg.0 as usize];
        match info.domain {
            ValueDomain::Scalar => RegView::Scalar(self.frame.scalars[info.slot as usize]),
            d => RegView::Slice(d, self.pool_buf(d, info.slot)),
        }
    }
}

#[derive(Clone, Copy)]
enum RegView<'a> {
    Scalar(f32),
    Slice(ValueDomain, &'a [f32]),
}

impl<'a> RegView<'a> {
    #[inline]
    fn at(self, x: usize, y: usize, z: usize, sx: usize, sy: usize) -> f32 {
        match self {
            Self::Scalar(v) => v,
            Self::Slice(ValueDomain::PlaneXz, s) => s[x + z * sx],
            Self::Slice(ValueDomain::ColumnY, s) => s[y],
            Self::Slice(ValueDomain::LineX, s) => s[x],
            Self::Slice(ValueDomain::LineZ, s) => s[z],
            Self::Slice(ValueDomain::Full3D, s) => s[(x + z * sx) * sy + y],
            Self::Slice(ValueDomain::Scalar, s) => s[0],
        }
    }
}

/// Execute `plan` on `volume`, writing each compiled root into `outputs`.
pub(crate) fn execute_plan(
    plan: &CompiledPlan,
    context: &mut SamplerContext,
    volume: DensityVolume,
    outputs: &mut [&mut [f32]],
    outer_needed: Option<&[u64]>,
) -> Result<(), SampleError> {
    let mut frame = context.hyperion.pop_frame();
    let result = execute_plan_with_frame(plan, context, volume, outputs, outer_needed, &mut frame);
    if result.is_err()
        && let Some(caches) = &mut context.caches
    {
        for cell in caches.iter_mut() {
            cell.active = false;
        }
    }
    context.hyperion.push_frame(frame);
    result
}

fn execute_plan_with_frame(
    plan: &CompiledPlan,
    context: &mut SamplerContext,
    volume: DensityVolume,
    outputs: &mut [&mut [f32]],
    outer_needed: Option<&[u64]>,
    frame: &mut VmFrame,
) -> Result<(), SampleError> {
    frame.prepare(plan, volume);
    let instrs = &plan.instrs;
    let n = instrs.len();
    let [sx, sy, _sz] = volume.sizes();
    let wpc = sy.div_ceil(64).max(1);

    let use_dynamic_liveness = if plan.has_dynamic_pruning_candidates && !volume_wraps(volume) {
        compute_dynamic_liveness(plan, volume, frame)
    } else {
        false
    };

    let mut state = ExecState {
        frame,
        outputs,
        full3d_map: &plan.full3d_slot_to_output,
    };

    for i in 0..n {
        if use_dynamic_liveness && !state.frame.live[i] {
            continue;
        }
        let instr = &instrs[i];
        let guard_inactive = instr
            .guard
            .is_some_and(|g| !state.frame.guard_active[g.0 as usize]);
        if guard_inactive {
            match &instr.op {
                IrOp::EvalChoiceGuards {
                    inside_guard,
                    outside_guard,
                    ..
                } => {
                    if let Some(g) = *inside_guard {
                        state.frame.guard_active[g.0 as usize] = false;
                    }
                    if let Some(g) = *outside_guard {
                        state.frame.guard_active[g.0 as usize] = false;
                    }
                }
                IrOp::EvalLerpGuards {
                    first_guard,
                    second_guard,
                    ..
                } => {
                    if let Some(g) = *first_guard {
                        state.frame.guard_active[g.0 as usize] = false;
                    }
                    if let Some(g) = *second_guard {
                        state.frame.guard_active[g.0 as usize] = false;
                    }
                }
                IrOp::EvalIntervalGuards { branch_guards, .. } => {
                    for g in branch_guards.iter().flatten() {
                        state.frame.guard_active[g.0 as usize] = false;
                    }
                }
                IrOp::CacheProbe { miss_guard, .. } => {
                    state.frame.guard_active[miss_guard.0 as usize] = false;
                }
                _ => {}
            }
            continue;
        }

        if use_dynamic_liveness && let Some(forced) = state.frame.forced_branch[i] {
            copy_or_broadcast_reg(instrs, &mut state, forced, instr.domain, instr.slot, volume);
            continue;
        }

        match &instr.op {
            IrOp::Constant(value) => {
                state.frame.scalars[instr.slot as usize] = *value;
            }
            IrOp::Gradient(grad) => {
                eval_gradient(grad, instr.domain, instr.slot, volume, &mut state)?;
            }
            IrOp::DistanceToPoint { point, metric } => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                if instr.domain == ValueDomain::Scalar {
                    let p = eff_vol.minimum();
                    let d: [f32; 3] = std::array::from_fn(|k| point[k].wrapping_sub(p[k]) as f32);
                    state.frame.scalars[instr.slot as usize] = metric.compute3(d[0], d[1], d[2]);
                } else {
                    let len = instr.domain.len(volume);
                    let mut dst = state.take_dst(instr.domain, instr.slot, len);
                    let needs_spread = needs_xz_spread(instr.domain, instr.slice);
                    let target = if needs_spread {
                        state.frame.temp_reduced.resize(eff_vol.size(), 0.0);
                        &mut state.frame.temp_reduced[..eff_vol.size()]
                    } else {
                        &mut dst[..eff_vol.size()]
                    };
                    let [rsx, rsy, rsz] = eff_vol.sizes();
                    let mut idx = 0;
                    for z in 0..rsz {
                        let dz = point[2].wrapping_sub(eff_vol.coordinate(2, z)) as f32;
                        for x in 0..rsx {
                            let dx = point[0].wrapping_sub(eff_vol.coordinate(0, x)) as f32;
                            for y in 0..rsy {
                                let dy = point[1].wrapping_sub(eff_vol.coordinate(1, y)) as f32;
                                target[idx] = metric.compute3(dx, dy, dz);
                                idx += 1;
                            }
                        }
                    }
                    if needs_spread {
                        spread_reduced(
                            instr.slice,
                            volume,
                            eff_vol,
                            &state.frame.temp_reduced,
                            &mut dst,
                        );
                    }
                    state.put_dst(instr.domain, instr.slot, dst);
                }
            }
            IrOp::EndIslands(sampler) => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                if instr.domain == ValueDomain::Scalar {
                    let v = sampler.sample_value(context, eff_vol.minimum())?;
                    state.frame.scalars[instr.slot as usize] = v;
                } else {
                    let len = instr.domain.len(volume);
                    let mut dst = state.take_dst(instr.domain, instr.slot, len);
                    sampler.sample_plane(&mut dst[..eff_vol.size()], eff_vol);
                    state.put_dst(instr.domain, instr.slot, dst);
                }
            }
            IrOp::SharedOctave {
                octave_idx,
                eff_xz_scale,
                eff_y_scale,
                transposed_xz,
            } => {
                let oct = &plan.octaves[*octave_idx as usize];
                let eff_vol = reduced_volume(volume, instr.slice)?;
                let eval_vol = if *transposed_xz {
                    transposed_plane_volume(eff_vol)?
                } else {
                    eff_vol
                };
                if instr.domain == ValueDomain::Scalar {
                    let mut one = [0.0_f32; 1];
                    oct.sample_raw_volume_fast(
                        &mut one,
                        eval_vol,
                        *eff_xz_scale,
                        *eff_y_scale,
                        None,
                        None,
                    )?;
                    state.frame.scalars[instr.slot as usize] = one[0];
                } else {
                    let len = instr.domain.len(volume);
                    let mut dst = state.take_dst(instr.domain, instr.slot, len);
                    let needs_spread =
                        !*transposed_xz && needs_xz_spread(instr.domain, instr.slice);
                    let cache = if !*transposed_xz && eval_vol == volume {
                        Some(&mut state.frame.axis_cache)
                    } else {
                        None
                    };
                    let res = if needs_spread {
                        state.frame.temp_reduced.resize(eval_vol.size(), 0.0);
                        let r = oct.sample_raw_volume_fast(
                            &mut state.frame.temp_reduced[..eval_vol.size()],
                            eval_vol,
                            *eff_xz_scale,
                            *eff_y_scale,
                            None,
                            cache,
                        );
                        if r.is_ok() {
                            spread_reduced(
                                instr.slice,
                                volume,
                                eff_vol,
                                &state.frame.temp_reduced,
                                &mut dst,
                            );
                        }
                        r
                    } else {
                        oct.sample_raw_volume_fast(
                            &mut dst[..eval_vol.size()],
                            eval_vol,
                            *eff_xz_scale,
                            *eff_y_scale,
                            None,
                            cache,
                        )
                    };
                    state.put_dst(instr.domain, instr.slot, dst);
                    res?;
                }
            }
            IrOp::FlatNoise {
                steps,
                transposed_xz,
            } => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                let eval_vol = if *transposed_xz {
                    transposed_plane_volume(eff_vol)?
                } else {
                    eff_vol
                };
                let mask_opt = take_active_y_mask(
                    instr,
                    state.frame,
                    outer_needed,
                    volume,
                    wpc,
                    *transposed_xz,
                );
                if instr.domain == ValueDomain::Scalar {
                    let mut acc = [0.0_f32; 1];
                    let mut res = Ok(());
                    for step in steps.iter() {
                        match *step {
                            NoiseOctaveStep::Inline {
                                octave_idx,
                                eff_xz_scale,
                                eff_y_scale,
                                eff_amplitude,
                            } => {
                                if let Err(e) = plan.octaves[octave_idx as usize]
                                    .add_to_volume_fast(
                                        &mut acc,
                                        eval_vol,
                                        eff_xz_scale,
                                        eff_y_scale,
                                        eff_amplitude,
                                        None,
                                        None,
                                    )
                                {
                                    res = Err(e);
                                    break;
                                }
                            }
                            NoiseOctaveStep::Shared {
                                raw_reg,
                                eff_amplitude,
                            } => {
                                let raw = match state.read_reg(instrs, raw_reg) {
                                    RegView::Scalar(v) => v,
                                    RegView::Slice(_, s) => s[0],
                                };
                                acc[0] += eff_amplitude * raw;
                            }
                        }
                    }
                    put_active_y_mask(state.frame, mask_opt);
                    res?;
                    state.frame.scalars[instr.slot as usize] = acc[0];
                } else {
                    let len = instr.domain.len(volume);
                    let mut dst = state.take_dst(instr.domain, instr.slot, len);
                    let needs_spread =
                        !*transposed_xz && needs_xz_spread(instr.domain, instr.slice);
                    let use_axis_cache = !*transposed_xz && eval_vol == volume;
                    let mut res = Ok(());
                    if needs_spread {
                        let rlen = eval_vol.size();
                        let mut tmp = std::mem::take(&mut state.frame.temp_reduced);
                        tmp.resize(rlen, 0.0);
                        tmp[..rlen].fill(0.0);
                        for step in steps.iter() {
                            match *step {
                                NoiseOctaveStep::Inline {
                                    octave_idx,
                                    eff_xz_scale,
                                    eff_y_scale,
                                    eff_amplitude,
                                } => {
                                    if let Err(e) = plan.octaves[octave_idx as usize]
                                        .add_to_volume_fast(
                                            &mut tmp[..rlen],
                                            eval_vol,
                                            eff_xz_scale,
                                            eff_y_scale,
                                            eff_amplitude,
                                            None,
                                            None,
                                        )
                                    {
                                        res = Err(e);
                                        break;
                                    }
                                }
                                NoiseOctaveStep::Shared {
                                    raw_reg,
                                    eff_amplitude,
                                } => {
                                    let raw_info = &instrs[raw_reg.0 as usize];
                                    let raw = state.pool_buf(raw_info.domain, raw_info.slot);
                                    for (d, &r) in tmp[..rlen].iter_mut().zip(raw) {
                                        *d += eff_amplitude * r;
                                    }
                                }
                            }
                        }
                        if res.is_ok() {
                            spread_reduced(instr.slice, volume, eff_vol, &tmp, &mut dst);
                        }
                        state.frame.temp_reduced = tmp;
                    } else {
                        let target = &mut dst[..eval_vol.size()];
                        target.fill(0.0);
                        let mask_ref = mask_opt.as_ref();
                        for step in steps.iter() {
                            match *step {
                                NoiseOctaveStep::Inline {
                                    octave_idx,
                                    eff_xz_scale,
                                    eff_y_scale,
                                    eff_amplitude,
                                } => {
                                    let cache =
                                        use_axis_cache.then_some(&mut state.frame.axis_cache);
                                    if let Err(e) = plan.octaves[octave_idx as usize]
                                        .add_to_volume_fast(
                                            target,
                                            eval_vol,
                                            eff_xz_scale,
                                            eff_y_scale,
                                            eff_amplitude,
                                            mask_ref,
                                            cache,
                                        )
                                    {
                                        res = Err(e);
                                        break;
                                    }
                                }
                                NoiseOctaveStep::Shared {
                                    raw_reg,
                                    eff_amplitude,
                                } => {
                                    let raw_info = &instrs[raw_reg.0 as usize];
                                    let raw = state.pool_buf(raw_info.domain, raw_info.slot);
                                    for (d, &r) in target.iter_mut().zip(raw) {
                                        *d += eff_amplitude * r;
                                    }
                                }
                            }
                        }
                    }
                    put_active_y_mask(state.frame, mask_opt);
                    state.put_dst(instr.domain, instr.slot, dst);
                    res?;
                }
            }
            IrOp::DynamicNoise {
                noise,
                xz_scale,
                y_scale,
                amplitude,
                transposed_xz,
            } => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                let eval_vol = if *transposed_xz {
                    transposed_plane_volume(eff_vol)?
                } else {
                    eff_vol
                };
                if instr.domain == ValueDomain::Scalar {
                    let mut one = [0.0_f32; 1];
                    noise.add_to_volume(&mut one, eval_vol, *xz_scale, *y_scale, *amplitude)?;
                    state.frame.scalars[instr.slot as usize] = one[0];
                } else {
                    let len = instr.domain.len(volume);
                    let mut dst = state.take_dst(instr.domain, instr.slot, len);
                    let needs_spread =
                        !*transposed_xz && needs_xz_spread(instr.domain, instr.slice);
                    let res = if needs_spread {
                        let rlen = eval_vol.size();
                        state.frame.temp_reduced.resize(rlen, 0.0);
                        state.frame.temp_reduced[..rlen].fill(0.0);
                        let r = noise.add_to_volume(
                            &mut state.frame.temp_reduced[..rlen],
                            eval_vol,
                            *xz_scale,
                            *y_scale,
                            *amplitude,
                        );
                        if r.is_ok() {
                            spread_reduced(
                                instr.slice,
                                volume,
                                eff_vol,
                                &state.frame.temp_reduced,
                                &mut dst,
                            );
                        }
                        r
                    } else {
                        let target = &mut dst[..eval_vol.size()];
                        target.fill(0.0);
                        noise.add_to_volume(target, eval_vol, *xz_scale, *y_scale, *amplitude)
                    };
                    state.put_dst(instr.domain, instr.slot, dst);
                    res?;
                }
            }
            IrOp::ShiftedNoise {
                noise_idx,
                xz_scale,
                y_scale,
                shift_x,
                shift_y,
                shift_z,
            } => {
                eval_shifted_noise(
                    &plan.noises[*noise_idx as usize],
                    instr,
                    instrs,
                    *xz_scale,
                    *y_scale,
                    *shift_x,
                    *shift_y,
                    *shift_z,
                    volume,
                    &mut state,
                )?;
            }
            IrOp::BlendedNoise(blended) => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                let mask_opt =
                    take_active_y_mask(instr, state.frame, outer_needed, volume, wpc, false);
                if instr.domain == ValueDomain::Scalar {
                    let mut one = [0.0_f32; 1];
                    let res =
                        eval_blended_noise_fused(blended, &mut one, eff_vol, None, state.frame);
                    put_active_y_mask(state.frame, mask_opt);
                    res?;
                    state.frame.scalars[instr.slot as usize] = one[0];
                } else {
                    let len = instr.domain.len(volume);
                    let mut dst = state.take_dst(instr.domain, instr.slot, len);
                    let needs_spread = needs_xz_spread(instr.domain, instr.slice);
                    let res = if needs_spread {
                        let rlen = eff_vol.size();
                        let mut tmp = std::mem::take(&mut state.frame.temp_reduced);
                        tmp.resize(rlen, 0.0);
                        let r = eval_blended_noise_fused(
                            blended,
                            &mut tmp[..rlen],
                            eff_vol,
                            None,
                            state.frame,
                        );
                        if r.is_ok() {
                            spread_reduced(instr.slice, volume, eff_vol, &tmp, &mut dst);
                        }
                        state.frame.temp_reduced = tmp;
                        r
                    } else {
                        eval_blended_noise_fused(
                            blended,
                            &mut dst[..eff_vol.size()],
                            eff_vol,
                            mask_opt.as_ref(),
                            state.frame,
                        )
                    };
                    put_active_y_mask(state.frame, mask_opt);
                    state.put_dst(instr.domain, instr.slot, dst);
                    res?;
                }
            }
            IrOp::Unary { op, input } => {
                let inp_info = &instrs[input.0 as usize];
                if instr.domain == ValueDomain::Scalar {
                    let v = state.frame.scalars[inp_info.slot as usize];
                    state.frame.scalars[instr.slot as usize] = op.apply(v, true);
                } else {
                    let len = instr.domain.len(volume);
                    if inp_info.domain == instr.domain && inp_info.slot == instr.slot {
                        let dst = &mut state.pool_buf_mut(instr.domain, instr.slot)[..len];
                        op.apply_bulk(dst);
                    } else {
                        let mut dst = state.take_dst(instr.domain, instr.slot, len);
                        copy_or_broadcast_into(
                            instrs,
                            &state,
                            *input,
                            instr.domain,
                            &mut dst,
                            volume,
                        );
                        op.apply_bulk(&mut dst[..len]);
                        state.put_dst(instr.domain, instr.slot, dst);
                    }
                }
            }
            IrOp::DivideByConst { input, divisor } => {
                let inp_info = &instrs[input.0 as usize];
                if instr.domain == ValueDomain::Scalar {
                    let v = state.frame.scalars[inp_info.slot as usize];
                    state.frame.scalars[instr.slot as usize] = v / *divisor;
                } else {
                    let len = instr.domain.len(volume);
                    let d = *divisor;
                    if inp_info.domain == instr.domain && inp_info.slot == instr.slot {
                        let dst = &mut state.pool_buf_mut(instr.domain, instr.slot)[..len];
                        for v in dst {
                            *v /= d;
                        }
                    } else {
                        let mut dst = state.take_dst(instr.domain, instr.slot, len);
                        copy_or_broadcast_into(
                            instrs,
                            &state,
                            *input,
                            instr.domain,
                            &mut dst,
                            volume,
                        );
                        for v in &mut dst[..len] {
                            *v /= d;
                        }
                        state.put_dst(instr.domain, instr.slot, dst);
                    }
                }
            }
            IrOp::Binary { op, left, right } => {
                eval_binary(
                    *op,
                    *left,
                    *right,
                    instr.domain,
                    instr.slot,
                    instrs,
                    volume,
                    &mut state,
                );
            }
            IrOp::Round {
                mode,
                input,
                multiple,
            } => {
                eval_round(
                    *mode,
                    *input,
                    *multiple,
                    instr.domain,
                    instr.slot,
                    instrs,
                    volume,
                    &mut state,
                );
            }
            IrOp::Power { base, exponent } => {
                eval_power(
                    *base,
                    *exponent,
                    instr.domain,
                    instr.slot,
                    instrs,
                    volume,
                    &mut state,
                );
            }
            IrOp::EvalChoiceGuards {
                input,
                min,
                max,
                inside_guard,
                outside_guard,
            } => {
                eval_choice_guards(
                    *input,
                    *min,
                    *max,
                    *inside_guard,
                    *outside_guard,
                    instr.guard,
                    instrs,
                    volume,
                    wpc,
                    &mut state,
                );
            }
            IrOp::Choice {
                input,
                min,
                max,
                inside,
                outside,
                inside_guard,
                outside_guard,
            } => {
                let in_active = inside_guard.is_none_or(|g| state.frame.guard_active[g.0 as usize]);
                let out_active =
                    outside_guard.is_none_or(|g| state.frame.guard_active[g.0 as usize]);
                if !in_active {
                    copy_or_broadcast_reg(
                        instrs,
                        &mut state,
                        *outside,
                        instr.domain,
                        instr.slot,
                        volume,
                    );
                } else if !out_active {
                    copy_or_broadcast_reg(
                        instrs,
                        &mut state,
                        *inside,
                        instr.domain,
                        instr.slot,
                        volume,
                    );
                } else {
                    eval_choice(
                        *input,
                        *min,
                        *max,
                        *inside,
                        *outside,
                        instr.domain,
                        instr.slot,
                        instrs,
                        volume,
                        &mut state,
                    );
                }
            }
            IrOp::EvalLerpGuards {
                alpha,
                first_guard,
                second_guard,
            } => {
                eval_lerp_guards(
                    *alpha,
                    *first_guard,
                    *second_guard,
                    instr.guard,
                    instrs,
                    volume,
                    wpc,
                    &mut state,
                );
            }
            IrOp::Lerp {
                alpha,
                first,
                second,
                first_guard,
                second_guard,
            } => {
                let f_active = first_guard.is_none_or(|g| state.frame.guard_active[g.0 as usize]);
                let s_active = second_guard.is_none_or(|g| state.frame.guard_active[g.0 as usize]);
                if !f_active {
                    copy_or_broadcast_reg(
                        instrs,
                        &mut state,
                        *second,
                        instr.domain,
                        instr.slot,
                        volume,
                    );
                } else if !s_active {
                    copy_or_broadcast_reg(
                        instrs,
                        &mut state,
                        *first,
                        instr.domain,
                        instr.slot,
                        volume,
                    );
                } else {
                    eval_lerp(
                        *alpha,
                        *first,
                        *second,
                        instr.domain,
                        instr.slot,
                        instrs,
                        volume,
                        &mut state,
                    );
                }
            }
            IrOp::EvalIntervalGuards {
                input,
                thresholds,
                branch_guards,
            } => {
                eval_interval_guards(
                    *input,
                    thresholds,
                    branch_guards,
                    instr.guard,
                    instrs,
                    volume,
                    wpc,
                    &mut state,
                );
            }
            IrOp::IntervalSelect {
                input,
                thresholds,
                branches,
                branch_guards,
            } => {
                let mut single_active: Option<usize> = None;
                let mut active_count = 0usize;
                for (bi, g) in branch_guards.iter().enumerate() {
                    if g.is_none_or(|g| state.frame.guard_active[g.0 as usize]) {
                        single_active = Some(bi);
                        active_count += 1;
                    }
                }
                if active_count == 1 {
                    let chosen = branches[single_active.unwrap()];
                    copy_or_broadcast_reg(
                        instrs,
                        &mut state,
                        chosen,
                        instr.domain,
                        instr.slot,
                        volume,
                    );
                } else {
                    eval_interval_select(
                        *input,
                        thresholds,
                        branches,
                        instr.domain,
                        instr.slot,
                        instrs,
                        volume,
                        &mut state,
                    );
                }
            }
            IrOp::Spline { spline, coord_regs } => {
                eval_spline(
                    spline,
                    coord_regs,
                    instr.domain,
                    instr.slot,
                    instrs,
                    volume,
                    &mut state,
                );
            }
            IrOp::Interpolated {
                input_program,
                cell_size,
                inverse,
                pointwise_input,
                identity,
            } => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                if instr.domain == ValueDomain::Scalar {
                    let mut one = [0.0_f32; 1];
                    eval_interpolated(
                        input_program,
                        *cell_size,
                        *inverse,
                        *pointwise_input,
                        *identity,
                        context,
                        &mut one,
                        eff_vol,
                    )?;
                    state.frame.scalars[instr.slot as usize] = one[0];
                } else {
                    let len = instr.domain.len(volume);
                    let mut dst = state.take_dst(instr.domain, instr.slot, len);
                    let needs_spread = needs_xz_spread(instr.domain, instr.slice);
                    let res = if needs_spread {
                        let rlen = eff_vol.size();
                        let mut tmp = std::mem::take(&mut state.frame.temp_reduced);
                        tmp.resize(rlen, 0.0);
                        let r = eval_interpolated(
                            input_program,
                            *cell_size,
                            *inverse,
                            *pointwise_input,
                            *identity,
                            context,
                            &mut tmp[..rlen],
                            eff_vol,
                        );
                        if r.is_ok() {
                            spread_reduced(instr.slice, volume, eff_vol, &tmp, &mut dst);
                        }
                        state.frame.temp_reduced = tmp;
                        r
                    } else {
                        eval_interpolated(
                            input_program,
                            *cell_size,
                            *inverse,
                            *pointwise_input,
                            *identity,
                            context,
                            &mut dst[..eff_vol.size()],
                            eff_vol,
                        )
                    };
                    state.put_dst(instr.domain, instr.slot, dst);
                    res?;
                }
            }
            IrOp::Surface { search, upper } => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                let [rsx, _, rsz] = eff_vol.sizes();
                if instr.domain == ValueDomain::Scalar {
                    let up = state.read_reg(instrs, *upper).at(0, 0, 0, sx, sy);
                    let p = eff_vol.minimum();
                    let found = search.find_surface_from(context, p[0], p[2], up)?;
                    state.frame.scalars[instr.slot as usize] = found as f32;
                } else {
                    let len = instr.domain.len(volume);
                    let mut dst = state.take_dst(instr.domain, instr.slot, len);
                    let mut idx = 0;
                    let mut res = Ok(());
                    'outer: for z in 0..rsz {
                        let bz = eff_vol.coordinate(2, z);
                        for x in 0..rsx {
                            let bx = eff_vol.coordinate(0, x);
                            let up = state.read_reg(instrs, *upper).at(x, 0, z, sx, sy);
                            match search.find_surface_from(context, bx, bz, up) {
                                Ok(y) => dst[idx] = y as f32,
                                Err(e) => {
                                    res = Err(e);
                                    break 'outer;
                                }
                            }
                            idx += 1;
                        }
                    }
                    state.put_dst(instr.domain, instr.slot, dst);
                    res?;
                }
            }
            IrOp::WorldField(field) => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                if let Some(sampler) = context.fields.field_sampler(*field).cloned() {
                    if instr.domain == ValueDomain::Scalar {
                        let mut one = [0.0_f32; 1];
                        sampler.sample_volume(context, &mut one, eff_vol)?;
                        state.frame.scalars[instr.slot as usize] = one[0];
                    } else {
                        let len = instr.domain.len(volume);
                        let mut dst = state.take_dst(instr.domain, instr.slot, len);
                        let needs_spread = needs_xz_spread(instr.domain, instr.slice);
                        let res = if needs_spread {
                            let rlen = eff_vol.size();
                            let mut tmp = std::mem::take(&mut state.frame.temp_reduced);
                            tmp.resize(rlen, 0.0);
                            let r = sampler.sample_volume(context, &mut tmp[..rlen], eff_vol);
                            if r.is_ok() {
                                spread_reduced(instr.slice, volume, eff_vol, &tmp, &mut dst);
                            }
                            state.frame.temp_reduced = tmp;
                            r
                        } else {
                            sampler.sample_volume(context, &mut dst[..eff_vol.size()], eff_vol)
                        };
                        state.put_dst(instr.domain, instr.slot, dst);
                        res?;
                    }
                } else {
                    let fallback = field.fallback();
                    if instr.domain == ValueDomain::Scalar {
                        state.frame.scalars[instr.slot as usize] = fallback;
                    } else {
                        let len = instr.domain.len(volume);
                        let mut dst = state.take_dst(instr.domain, instr.slot, len);
                        dst[..len].fill(fallback);
                        state.put_dst(instr.domain, instr.slot, dst);
                    }
                }
            }
            IrOp::BlendDensity { input } => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                let blender = context.fields.blender().cloned();
                if instr.domain == ValueDomain::Scalar {
                    let inp_val = state.read_reg(instrs, *input).at(0, 0, 0, sx, sy);
                    let out = match blender {
                        Some(b) if !b.is_empty() => b.blend_density(eff_vol.minimum(), inp_val),
                        _ => inp_val,
                    };
                    state.frame.scalars[instr.slot as usize] = out;
                } else {
                    let len = instr.domain.len(volume);
                    let inp_info = &instrs[input.0 as usize];
                    let in_place = inp_info.domain == instr.domain && inp_info.slot == instr.slot;
                    let mut dst = state.take_dst(instr.domain, instr.slot, len);
                    if !in_place {
                        copy_or_broadcast_into(
                            instrs,
                            &state,
                            *input,
                            instr.domain,
                            &mut dst,
                            volume,
                        );
                    }
                    if let Some(b) = blender
                        && !b.is_empty()
                    {
                        let needs_spread = needs_xz_spread(instr.domain, instr.slice);
                        if needs_spread {
                            let [rsx, rsy, rsz] = eff_vol.sizes();
                            let rlen = eff_vol.size();
                            state.frame.temp_reduced.resize(rlen, 0.0);
                            let mut idx = 0;
                            for z in 0..rsz {
                                let bz = eff_vol.coordinate(2, z);
                                let dst_z = if instr.slice[2].is_some() { 0 } else { z };
                                for x in 0..rsx {
                                    let bx = eff_vol.coordinate(0, x);
                                    let dst_x = if instr.slice[0].is_some() { 0 } else { x };
                                    for y in 0..rsy {
                                        let by = eff_vol.coordinate(1, y);
                                        let dst_y = if instr.slice[1].is_some() { 0 } else { y };
                                        let val = dst[(dst_x + dst_z * sx) * sy + dst_y];
                                        state.frame.temp_reduced[idx] =
                                            b.blend_density([bx, by, bz], val);
                                        idx += 1;
                                    }
                                }
                            }
                            spread_reduced(
                                instr.slice,
                                volume,
                                eff_vol,
                                &state.frame.temp_reduced,
                                &mut dst,
                            );
                        } else {
                            let [rsx, rsy, rsz] = eff_vol.sizes();
                            let mut idx = 0;
                            for z in 0..rsz {
                                let bz = eff_vol.coordinate(2, z);
                                for x in 0..rsx {
                                    let bx = eff_vol.coordinate(0, x);
                                    for y in 0..rsy {
                                        let by = eff_vol.coordinate(1, y);
                                        dst[idx] = b.blend_density([bx, by, bz], dst[idx]);
                                        idx += 1;
                                    }
                                }
                            }
                        }
                    }
                    state.put_dst(instr.domain, instr.slot, dst);
                }
            }
            IrOp::CacheProbe {
                cache_id,
                miss_guard,
            } => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                if context.prepare_cache(*cache_id)? {
                    let cell = &context.caches.as_ref().unwrap()[*cache_id];
                    if cell.volume == Some(eff_vol) {
                        state.frame.guard_active[miss_guard.0 as usize] = false;
                        if instr.domain == ValueDomain::Scalar {
                            state.frame.scalars[instr.slot as usize] = cell.buffer[0];
                        } else {
                            let len = instr.domain.len(volume);
                            let mut dst = state.take_dst(instr.domain, instr.slot, len);
                            if needs_xz_spread(instr.domain, instr.slice) {
                                spread_reduced(
                                    instr.slice,
                                    volume,
                                    eff_vol,
                                    &cell.buffer,
                                    &mut dst,
                                );
                            } else {
                                dst[..eff_vol.size()]
                                    .copy_from_slice(&cell.buffer[..eff_vol.size()]);
                            }
                            state.put_dst(instr.domain, instr.slot, dst);
                        }
                    } else {
                        state.frame.guard_active[miss_guard.0 as usize] = true;
                        context.caches.as_mut().unwrap()[*cache_id].active = true;
                    }
                } else {
                    state.frame.guard_active[miss_guard.0 as usize] = true;
                }
            }
            IrOp::CacheCommit {
                cache_id,
                probe_reg,
                input,
                miss_guard,
            } => {
                let missed = state.frame.guard_active[miss_guard.0 as usize];
                if !missed {
                    copy_or_broadcast_reg(
                        instrs,
                        &mut state,
                        *probe_reg,
                        instr.domain,
                        instr.slot,
                        volume,
                    );
                } else {
                    let eff_vol = reduced_volume(volume, instr.slice)?;
                    if let Some(caches) = &mut context.caches
                        && *cache_id < caches.len()
                    {
                        let cell = &mut caches[*cache_id];
                        cell.active = false;
                        let rlen = eff_vol.size();
                        cell.buffer.resize(rlen, 0.0);
                        cell.volume = Some(eff_vol);
                        if instr.domain == ValueDomain::Scalar {
                            let val = state.read_reg(instrs, *input).at(0, 0, 0, sx, sy);
                            cell.buffer[0] = val;
                            state.frame.scalars[instr.slot as usize] = val;
                        } else if needs_xz_spread(instr.domain, instr.slice) {
                            let [rsx, rsy, rsz] = eff_vol.sizes();
                            let view = state.read_reg(instrs, *input);
                            let mut idx = 0;
                            for z in 0..rsz {
                                let vz = if instr.slice[2].is_some() { 0 } else { z };
                                for x in 0..rsx {
                                    let vx = if instr.slice[0].is_some() { 0 } else { x };
                                    for y in 0..rsy {
                                        let vy = if instr.slice[1].is_some() { 0 } else { y };
                                        cell.buffer[idx] = view.at(vx, vy, vz, sx, sy);
                                        idx += 1;
                                    }
                                }
                            }
                            copy_or_broadcast_reg(
                                instrs,
                                &mut state,
                                *input,
                                instr.domain,
                                instr.slot,
                                volume,
                            );
                        } else {
                            let len = instr.domain.len(volume);
                            let inp_info = &instrs[input.0 as usize];
                            if inp_info.domain == instr.domain && inp_info.slot == instr.slot {
                                let src = &state.pool_buf(instr.domain, instr.slot)[..rlen];
                                cell.buffer[..rlen].copy_from_slice(src);
                            } else {
                                let mut dst = state.take_dst(instr.domain, instr.slot, len);
                                copy_or_broadcast_into(
                                    instrs,
                                    &state,
                                    *input,
                                    instr.domain,
                                    &mut dst,
                                    volume,
                                );
                                cell.buffer[..rlen].copy_from_slice(&dst[..rlen]);
                                state.put_dst(instr.domain, instr.slot, dst);
                            }
                        }
                    } else {
                        copy_or_broadcast_reg(
                            instrs,
                            &mut state,
                            *input,
                            instr.domain,
                            instr.slot,
                            volume,
                        );
                    }
                }
            }
            IrOp::Bound(sampler) => {
                let eff_vol = reduced_volume(volume, instr.slice)?;
                if instr.domain == ValueDomain::Scalar {
                    let mut one = [0.0_f32; 1];
                    sampler.sample_volume(context, &mut one, eff_vol)?;
                    state.frame.scalars[instr.slot as usize] = one[0];
                } else {
                    let len = instr.domain.len(volume);
                    let mut dst = state.take_dst(instr.domain, instr.slot, len);
                    let needs_spread = needs_xz_spread(instr.domain, instr.slice);
                    let res = if needs_spread {
                        let rlen = eff_vol.size();
                        let mut tmp = std::mem::take(&mut state.frame.temp_reduced);
                        tmp.resize(rlen, 0.0);
                        let r = sampler.sample_volume(context, &mut tmp[..rlen], eff_vol);
                        if r.is_ok() {
                            spread_reduced(instr.slice, volume, eff_vol, &tmp, &mut dst);
                        }
                        state.frame.temp_reduced = tmp;
                        r
                    } else {
                        sampler.sample_volume(context, &mut dst[..eff_vol.size()], eff_vol)
                    };
                    state.put_dst(instr.domain, instr.slot, dst);
                    res?;
                }
            }
        }
    }

    // Write final outputs (skipping any `Full3D` root already computed directly
    // into `outputs[out_idx]`!).
    for (out_idx, &root_reg) in plan.outputs.iter().enumerate() {
        let info = &instrs[root_reg.0 as usize];
        if info.domain == ValueDomain::Full3D
            && plan.full3d_slot_to_output[info.slot as usize] == Some(out_idx)
        {
            continue;
        }
        let out_slice = std::mem::take(&mut state.outputs[out_idx]);
        copy_or_broadcast_into(
            instrs,
            &state,
            root_reg,
            ValueDomain::Full3D,
            out_slice,
            volume,
        );
        state.outputs[out_idx] = out_slice;
    }
    Ok(())
}

/// Dynamic per-volume interval dead-branch pruning: narrows `Gradient`s to the
/// concrete volume's coordinate range, propagates sound finite bounds forward,
/// and marks unreachable dead-branch subtrees inactive.
fn compute_dynamic_liveness(
    plan: &CompiledPlan,
    volume: DensityVolume,
    frame: &mut VmFrame,
) -> bool {
    let instrs = &plan.instrs;
    let n = instrs.len();
    frame.dyn_bounds.clear();
    frame.dyn_bounds.resize(n, SoundBounds::Unknown);
    frame.forced_branch.clear();
    frame.forced_branch.resize(n, None);

    let mut any_pruned = false;
    for i in 0..n {
        let instr = &instrs[i];
        let b = match &instr.op {
            IrOp::Constant(v) => SoundBounds::exact(*v),
            IrOp::Gradient(grad) => gradient_volume_bounds(grad, volume),
            IrOp::Unary { op, input } => eval_unary_bounds(*op, frame.dyn_bounds[input.0 as usize]),
            IrOp::DivideByConst { input, divisor } => eval_binary_bounds(
                BinaryOp::Divide,
                frame.dyn_bounds[input.0 as usize],
                SoundBounds::exact(*divisor),
            ),
            IrOp::Binary { op, left, right } => eval_binary_bounds(
                *op,
                frame.dyn_bounds[left.0 as usize],
                frame.dyn_bounds[right.0 as usize],
            ),
            IrOp::Choice {
                input,
                min,
                max,
                inside,
                outside,
                ..
            } => {
                let ib = frame.dyn_bounds[input.0 as usize];
                if instr.infallible
                    && let SoundBounds::Finite { lo, hi } = ib
                    && min.is_finite()
                    && max.is_finite()
                {
                    if lo >= *min && hi < *max {
                        frame.forced_branch[i] = Some(*inside);
                        any_pruned = true;
                        frame.dyn_bounds[inside.0 as usize]
                    } else if hi < *min || lo >= *max {
                        frame.forced_branch[i] = Some(*outside);
                        any_pruned = true;
                        frame.dyn_bounds[outside.0 as usize]
                    } else {
                        eval_choice_bounds(
                            ib,
                            *min,
                            *max,
                            frame.dyn_bounds[inside.0 as usize],
                            frame.dyn_bounds[outside.0 as usize],
                        )
                    }
                } else {
                    eval_choice_bounds(
                        ib,
                        *min,
                        *max,
                        frame.dyn_bounds[inside.0 as usize],
                        frame.dyn_bounds[outside.0 as usize],
                    )
                }
            }
            IrOp::Lerp {
                alpha,
                first,
                second,
                ..
            } => {
                let ab = frame.dyn_bounds[alpha.0 as usize];
                if instr.infallible
                    && let SoundBounds::Finite { lo, hi } = ab
                {
                    if lo == 0.0 && hi == 0.0 {
                        frame.forced_branch[i] = Some(*first);
                        any_pruned = true;
                        frame.dyn_bounds[first.0 as usize]
                    } else if lo == 1.0 && hi == 1.0 {
                        frame.forced_branch[i] = Some(*second);
                        any_pruned = true;
                        frame.dyn_bounds[second.0 as usize]
                    } else {
                        eval_lerp_bounds(
                            ab,
                            frame.dyn_bounds[first.0 as usize],
                            frame.dyn_bounds[second.0 as usize],
                        )
                    }
                } else {
                    eval_lerp_bounds(
                        ab,
                        frame.dyn_bounds[first.0 as usize],
                        frame.dyn_bounds[second.0 as usize],
                    )
                }
            }
            IrOp::IntervalSelect {
                input,
                thresholds,
                branches,
                ..
            } => {
                let ib = frame.dyn_bounds[input.0 as usize];
                if instr.infallible
                    && let Some(idx) = unique_interval_branch(ib, thresholds)
                {
                    let chosen = branches[idx];
                    frame.forced_branch[i] = Some(chosen);
                    any_pruned = true;
                    frame.dyn_bounds[chosen.0 as usize]
                } else {
                    let mut acc = frame.dyn_bounds[branches[0].0 as usize];
                    for &br in &branches[1..] {
                        acc = acc.join(frame.dyn_bounds[br.0 as usize]);
                    }
                    acc
                }
            }
            IrOp::CacheCommit { input, .. } => frame.dyn_bounds[input.0 as usize],
            _ => instr.bounds,
        };
        frame.dyn_bounds[i] = b;
    }

    if !any_pruned {
        return false;
    }

    frame.live.clear();
    frame.live.resize(n, false);
    for &r in plan.outputs.iter() {
        frame.live[r.0 as usize] = true;
    }
    frame.guard_needed.clear();
    frame.guard_needed.resize(plan.guard_count, false);
    for i in (0..n).rev() {
        if !frame.live[i] {
            let emits_needed_guard = match &instrs[i].op {
                IrOp::EvalChoiceGuards {
                    inside_guard,
                    outside_guard,
                    ..
                } => {
                    inside_guard.is_some_and(|g| frame.guard_needed[g.0 as usize])
                        || outside_guard.is_some_and(|g| frame.guard_needed[g.0 as usize])
                }
                IrOp::EvalLerpGuards {
                    first_guard,
                    second_guard,
                    ..
                } => {
                    first_guard.is_some_and(|g| frame.guard_needed[g.0 as usize])
                        || second_guard.is_some_and(|g| frame.guard_needed[g.0 as usize])
                }
                IrOp::EvalIntervalGuards { branch_guards, .. } => branch_guards
                    .iter()
                    .flatten()
                    .any(|g| frame.guard_needed[g.0 as usize]),
                IrOp::CacheProbe { miss_guard, .. } => frame.guard_needed[miss_guard.0 as usize],
                _ => false,
            };
            if emits_needed_guard {
                frame.live[i] = true;
            } else {
                continue;
            }
        }
        if let Some(g) = instrs[i].guard {
            frame.guard_needed[g.0 as usize] = true;
        }
        if let Some(forced) = frame.forced_branch[i] {
            frame.live[forced.0 as usize] = true;
        } else {
            for_each_ir_input(&instrs[i].op, |r| frame.live[r.0 as usize] = true);
            match &instrs[i].op {
                IrOp::Choice {
                    inside_guard,
                    outside_guard,
                    ..
                } => {
                    if let Some(g) = *inside_guard {
                        frame.guard_needed[g.0 as usize] = true;
                    }
                    if let Some(g) = *outside_guard {
                        frame.guard_needed[g.0 as usize] = true;
                    }
                }
                IrOp::Lerp {
                    first_guard,
                    second_guard,
                    ..
                } => {
                    if let Some(g) = *first_guard {
                        frame.guard_needed[g.0 as usize] = true;
                    }
                    if let Some(g) = *second_guard {
                        frame.guard_needed[g.0 as usize] = true;
                    }
                }
                IrOp::IntervalSelect { branch_guards, .. } => {
                    for g in branch_guards.iter().flatten() {
                        frame.guard_needed[g.0 as usize] = true;
                    }
                }
                IrOp::CacheCommit { miss_guard, .. } => {
                    frame.guard_needed[miss_guard.0 as usize] = true;
                }
                _ => {}
            }
        }
    }
    true
}

fn volume_wraps(volume: DensityVolume) -> bool {
    let min = volume.minimum();
    let sizes = volume.sizes();
    let steps = volume.steps();
    (0..3).any(|a| {
        let end = i64::from(min[a]) + (sizes[a] - 1) as i64 * i64::from(steps[a]);
        i32::try_from(end).is_err()
    })
}

fn gradient_volume_bounds(grad: &GradientSampler, volume: DensityVolume) -> SoundBounds {
    let axis = grad.axis() as usize;
    let size = volume.sizes()[axis];
    if size == 0 {
        return SoundBounds::Unknown;
    }
    if grad.tiling() == TilingMode::ClampToEdge {
        let lo_c = volume.coordinate(axis, 0);
        let hi_c = volume.coordinate(axis, size - 1);
        if let (Ok(a), Ok(b)) = (grad.compute(lo_c), grad.compute(hi_c)) {
            return SoundBounds::exact(a).join(SoundBounds::exact(b));
        }
        return SoundBounds::Unknown;
    }
    if size <= 16 {
        let mut acc: Option<SoundBounds> = None;
        for idx in 0..size {
            let Ok(v) = grad.compute(volume.coordinate(axis, idx)) else {
                return SoundBounds::Unknown;
            };
            let sb = SoundBounds::exact(v);
            acc = Some(match acc {
                None => sb,
                Some(prev) => prev.join(sb),
            });
        }
        return acc.unwrap_or(SoundBounds::Unknown);
    }
    SoundBounds::Unknown
}

enum ActiveMask<'a> {
    None,
    Guard(usize, Vec<u64>, usize),
    Outer(&'a [u64]),
}

impl<'a> ActiveMask<'a> {
    #[inline]
    fn as_ref(&self) -> Option<(&[u64], usize)> {
        match self {
            Self::None => None,
            Self::Guard(_, buf, wpc) => Some((buf.as_slice(), *wpc)),
            Self::Outer(slice) => Some((slice, 1)),
        }
    }
}

fn take_active_y_mask<'a>(
    instr: &IrInstr,
    frame: &mut VmFrame,
    outer_needed: Option<&'a [u64]>,
    volume: DensityVolume,
    wpc: usize,
    transposed_xz: bool,
) -> ActiveMask<'a> {
    if transposed_xz || instr.domain != ValueDomain::Full3D || instr.slice != [None; 3] {
        return ActiveMask::None;
    }
    if instr.allow_y_mask
        && let Some(g) = instr.guard
    {
        let idx = g.0 as usize;
        if frame.guard_mask_valid[idx] {
            let buf = std::mem::take(&mut frame.guard_mask_bufs[idx]);
            return ActiveMask::Guard(idx, buf, wpc);
        }
    }
    if instr.allow_y_mask
        && let Some(outer) = outer_needed
        && volume.sizes()[1] <= 64
    {
        return ActiveMask::Outer(outer);
    }
    ActiveMask::None
}

#[inline]
fn put_active_y_mask(frame: &mut VmFrame, mask: ActiveMask<'_>) {
    if let ActiveMask::Guard(idx, buf, _) = mask {
        frame.guard_mask_bufs[idx] = buf;
    }
}

fn eval_gradient(
    grad: &GradientSampler,
    domain: ValueDomain,
    slot: u32,
    volume: DensityVolume,
    state: &mut ExecState<'_, '_>,
) -> Result<(), SampleError> {
    let axis = grad.axis() as usize;
    let len = volume.sizes()[axis];
    if domain == ValueDomain::Scalar {
        state.frame.scalars[slot as usize] = grad.compute(volume.coordinate(axis, 0))?;
        return Ok(());
    }
    let mut dst = state.take_dst(domain, slot, len);
    let mut res = Ok(());
    for idx in 0..len {
        match grad.compute(volume.coordinate(axis, idx)) {
            Ok(v) => dst[idx] = v,
            Err(e) => {
                res = Err(e);
                break;
            }
        }
    }
    state.put_dst(domain, slot, dst);
    res
}

#[allow(clippy::too_many_arguments)]
fn eval_shifted_noise(
    noise: &CompiledNoise,
    instr: &IrInstr,
    instrs: &[IrInstr],
    xz_scale: f64,
    y_scale: f64,
    shift_x: Reg,
    shift_y: Option<Reg>,
    shift_z: Reg,
    volume: DensityVolume,
    state: &mut ExecState<'_, '_>,
) -> Result<(), SampleError> {
    let [sx, sy, _sz] = volume.sizes();
    let eff_vol = reduced_volume(volume, instr.slice)?;
    if instr.domain == ValueDomain::Scalar {
        let p = eff_vol.minimum();
        let vx = state.read_reg(instrs, shift_x).at(0, 0, 0, sx, sy);
        let vz = state.read_reg(instrs, shift_z).at(0, 0, 0, sx, sy);
        let x = f64::from(p[0]) * xz_scale + f64::from(vx);
        let mut y = f64::from(p[1]) * y_scale;
        if let Some(yr) = shift_y {
            y += f64::from(state.read_reg(instrs, yr).at(0, 0, 0, sx, sy));
        }
        let z = f64::from(p[2]) * xz_scale + f64::from(vz);
        let val = match noise {
            CompiledNoise::Flat(octs) => {
                let mut acc = 0.0_f32;
                for oct in octs.iter() {
                    acc += oct.amplitude
                        * oct.sample_point_get3(
                            x * oct.frequency,
                            y * oct.frequency,
                            z * oct.frequency,
                        );
                }
                acc
            }
            CompiledNoise::Dynamic(n) => n.get3(x, y, z),
        };
        state.frame.scalars[instr.slot as usize] = val;
        return Ok(());
    }

    let len = instr.domain.len(volume);
    let mut dst = state.take_dst(instr.domain, instr.slot, len);
    let mut temp_buf = std::mem::take(&mut state.frame.temp_reduced);
    let needs_spread = needs_xz_spread(instr.domain, instr.slice);
    let target_len = eff_vol.size();

    match noise {
        CompiledNoise::Flat(octs) => {
            let sx_info = &instrs[shift_x.0 as usize];
            let sz_info = &instrs[shift_z.0 as usize];
            let sx_2d = matches!(sx_info.domain, ValueDomain::Scalar | ValueDomain::PlaneXz);
            let sz_2d = matches!(sz_info.domain, ValueDomain::Scalar | ValueDomain::PlaneXz);
            if !needs_spread
                && instr.slice[0].is_none()
                && instr.slice[2].is_none()
                && shift_y.is_none()
                && sx_2d
                && sz_2d
                && (eff_vol.sizes()[1] == 1
                    || (y_scale == 0.0
                        && octs.iter().all(|o| {
                            !o.offsets[1].is_sign_negative() && o.fudge_y_scale.is_none()
                        })))
            {
                let sx_is_scalar = sx_info.domain == ValueDomain::Scalar;
                let sz_is_scalar = sz_info.domain == ValueDomain::Scalar;
                let sx_scalar_arr = [if sx_is_scalar {
                    state.frame.scalars[sx_info.slot as usize]
                } else {
                    0.0
                }];
                let sz_scalar_arr = [if sz_is_scalar {
                    state.frame.scalars[sz_info.slot as usize]
                } else {
                    0.0
                }];
                let sx_slice: &[f32] = if sx_is_scalar {
                    &sx_scalar_arr
                } else {
                    state.pool_buf(sx_info.domain, sx_info.slot)
                };
                let sz_slice: &[f32] = if sz_is_scalar {
                    &sz_scalar_arr
                } else {
                    state.pool_buf(sz_info.domain, sz_info.slot)
                };
                let y_coord = f64::from(eff_vol.coordinate(1, 0)) * y_scale;
                if eff_vol.sizes()[1] == 1 {
                    eval_shifted_2d_soa(
                        octs,
                        &mut dst[..target_len],
                        eff_vol,
                        xz_scale,
                        y_coord,
                        sx_slice,
                        sx_is_scalar,
                        sz_slice,
                        sz_is_scalar,
                    );
                } else {
                    let cols = eff_vol.sizes()[0] * eff_vol.sizes()[2];
                    temp_buf.resize(cols, 0.0);
                    eval_shifted_2d_soa(
                        octs,
                        &mut temp_buf[..cols],
                        eff_vol,
                        xz_scale,
                        y_coord,
                        sx_slice,
                        sx_is_scalar,
                        sz_slice,
                        sz_is_scalar,
                    );
                    let rsy = eff_vol.sizes()[1];
                    for c in 0..cols {
                        dst[c * rsy..(c + 1) * rsy].fill(temp_buf[c]);
                    }
                }
            } else if !needs_spread
                && instr.slice[0].is_none()
                && instr.slice[2].is_none()
                && shift_y.is_none()
                && sx_2d
                && sz_2d
            {
                let sx_is_scalar = sx_info.domain == ValueDomain::Scalar;
                let sz_is_scalar = sz_info.domain == ValueDomain::Scalar;
                let sx_scalar_arr = [if sx_is_scalar {
                    state.frame.scalars[sx_info.slot as usize]
                } else {
                    0.0
                }];
                let sz_scalar_arr = [if sz_is_scalar {
                    state.frame.scalars[sz_info.slot as usize]
                } else {
                    0.0
                }];
                let sx_slice: &[f32] = if sx_is_scalar {
                    &sx_scalar_arr
                } else {
                    state.pool_buf(sx_info.domain, sx_info.slot)
                };
                let sz_slice: &[f32] = if sz_is_scalar {
                    &sz_scalar_arr
                } else {
                    state.pool_buf(sz_info.domain, sz_info.slot)
                };
                eval_shifted_column_hoisted_soa(
                    octs,
                    &mut dst[..target_len],
                    eff_vol,
                    xz_scale,
                    y_scale,
                    sx_slice,
                    sx_is_scalar,
                    sz_slice,
                    sz_is_scalar,
                );
            } else {
                let sx_view = state.read_reg(instrs, shift_x);
                let sy_view = shift_y.map(|yr| state.read_reg(instrs, yr));
                let sz_view = state.read_reg(instrs, shift_z);
                if needs_spread {
                    temp_buf.resize(target_len, 0.0);
                }
                let out_slice = if needs_spread {
                    &mut temp_buf[..target_len]
                } else {
                    &mut dst[..target_len]
                };
                let sy_closure = sy_view.map(|v| move |x, y, z, _i| v.at(x, y, z, sx, sy));
                let sy_dyn: Option<&dyn Fn(usize, usize, usize, usize) -> f32> =
                    sy_closure.as_ref().map(|c| c as &dyn Fn(_, _, _, _) -> f32);
                eval_shifted_3d_soa(
                    octs,
                    out_slice,
                    eff_vol,
                    xz_scale,
                    y_scale,
                    |x, y, z, _| sx_view.at(x, y, z, sx, sy),
                    sy_dyn,
                    |x, y, z, _| sz_view.at(x, y, z, sx, sy),
                );
                if needs_spread {
                    spread_reduced(instr.slice, volume, eff_vol, &temp_buf, &mut dst);
                }
            }
        }
        CompiledNoise::Dynamic(dyn_noise) => {
            let sx_view = state.read_reg(instrs, shift_x);
            let sy_view = shift_y.map(|yr| state.read_reg(instrs, yr));
            let sz_view = state.read_reg(instrs, shift_z);
            let [rsx, rsy, rsz] = eff_vol.sizes();
            if needs_spread {
                temp_buf.resize(target_len, 0.0);
            }
            let out_slice = if needs_spread {
                &mut temp_buf[..target_len]
            } else {
                &mut dst[..target_len]
            };
            let mut idx = 0;
            for z in 0..rsz {
                let bz = f64::from(eff_vol.coordinate(2, z)) * xz_scale;
                for x in 0..rsx {
                    let bx = f64::from(eff_vol.coordinate(0, x)) * xz_scale;
                    for y in 0..rsy {
                        let px = bx + f64::from(sx_view.at(x, y, z, sx, sy));
                        let mut py = f64::from(eff_vol.coordinate(1, y)) * y_scale;
                        if let Some(syv) = sy_view {
                            py += f64::from(syv.at(x, y, z, sx, sy));
                        }
                        let pz = bz + f64::from(sz_view.at(x, y, z, sx, sy));
                        out_slice[idx] = dyn_noise.get3(px, py, pz);
                        idx += 1;
                    }
                }
            }
            if needs_spread {
                spread_reduced(instr.slice, volume, eff_vol, &temp_buf, &mut dst);
            }
        }
    }

    state.frame.temp_reduced = temp_buf;
    state.put_dst(instr.domain, instr.slot, dst);
    Ok(())
}

/// Fused `BlendedNoise` kernel sharing 1D wrapped coordinate tables across
/// `min_limit` and `max_limit` octaves and skipping dead 16-octave stacks.
fn eval_blended_noise_fused(
    blended: &CompiledBlendedNoise,
    dst: &mut [f32],
    volume: DensityVolume,
    outer_needed: Option<(&[u64], usize)>,
    frame: &mut VmFrame,
) -> Result<(), SampleError> {
    let [sx, sy, sz] = volume.sizes();
    let total = volume.size();
    let cols = sx * sz;
    let wpc = sy.div_ceil(64).max(1);

    dst[..total].fill(0.0);
    frame.axis_cache.reset(volume);
    for oct in blended.main.iter() {
        let xz_s = blended.main_xz_scale * oct.frequency;
        let y_s = blended.main_y_scale * oct.frequency;
        oct.add_to_volume_fast(
            &mut dst[..total],
            volume,
            xz_s,
            y_s,
            oct.amplitude,
            outer_needed,
            Some(&mut frame.axis_cache),
        )?;
    }

    let mask_words = cols * wpc;
    frame.blended_need_min.resize(mask_words, 0);
    frame.blended_need_max.resize(mask_words, 0);
    frame.blended_need_min[..mask_words].fill(0);
    frame.blended_need_max[..mask_words].fill(0);

    let mut any_min = false;
    let mut any_max = false;
    for c in 0..cols {
        let col_slice = &mut dst[c * sy..(c + 1) * sy];
        let min_words = &mut frame.blended_need_min[c * wpc..(c + 1) * wpc];
        let max_words = &mut frame.blended_need_max[c * wpc..(c + 1) * wpc];
        let outer_col = outer_needed.map(|(words, owpc)| &words[c * owpc..(c + 1) * owpc]);
        for (y, slot) in col_slice.iter_mut().enumerate() {
            let alpha = clamp(*slot + 0.5, 0.0, 1.0);
            *slot = alpha;
            let outer_bit = outer_col.is_none_or(|ow| {
                let wi = y >> 6;
                wi < ow.len() && ((ow[wi] >> (y & 63)) & 1) == 1
            });
            if outer_bit {
                if alpha != 1.0 {
                    min_words[y >> 6] |= 1u64 << (y & 63);
                    any_min = true;
                }
                if alpha != 0.0 {
                    max_words[y >> 6] |= 1u64 << (y & 63);
                    any_max = true;
                }
            }
        }
    }

    if !any_min && !any_max {
        return Ok(());
    }

    if any_min {
        frame.blended_min.resize(total, 0.0);
        frame.blended_min[..total].fill(0.0);
    }
    if any_max {
        frame.blended_max.resize(total, 0.0);
        frame.blended_max[..total].fill(0.0);
    }

    if any_min && any_max {
        for (min_oct, max_oct) in blended.min_limit.iter().zip(blended.max_limit.iter()) {
            let xz_s = blended.xz_scale * min_oct.frequency;
            let y_s = blended.y_scale * min_oct.frequency;
            min_oct.add_to_volume_fast(
                &mut frame.blended_min[..total],
                volume,
                xz_s,
                y_s,
                min_oct.amplitude,
                Some((&frame.blended_need_min[..mask_words], wpc)),
                Some(&mut frame.axis_cache),
            )?;
            max_oct.add_to_volume_fast(
                &mut frame.blended_max[..total],
                volume,
                xz_s,
                y_s,
                max_oct.amplitude,
                Some((&frame.blended_need_max[..mask_words], wpc)),
                Some(&mut frame.axis_cache),
            )?;
        }
        for ((alpha_slot, &min_v), &max_v) in dst[..total]
            .iter_mut()
            .zip(&frame.blended_min[..total])
            .zip(&frame.blended_max[..total])
        {
            *alpha_slot = branchless_lerp(*alpha_slot, min_v, max_v);
        }
    } else if any_min {
        for min_oct in blended.min_limit.iter() {
            let xz_s = blended.xz_scale * min_oct.frequency;
            let y_s = blended.y_scale * min_oct.frequency;
            min_oct.add_to_volume_fast(
                &mut frame.blended_min[..total],
                volume,
                xz_s,
                y_s,
                min_oct.amplitude,
                Some((&frame.blended_need_min[..mask_words], wpc)),
                Some(&mut frame.axis_cache),
            )?;
        }
        dst[..total].copy_from_slice(&frame.blended_min[..total]);
    } else {
        for max_oct in blended.max_limit.iter() {
            let xz_s = blended.xz_scale * max_oct.frequency;
            let y_s = blended.y_scale * max_oct.frequency;
            max_oct.add_to_volume_fast(
                &mut frame.blended_max[..total],
                volume,
                xz_s,
                y_s,
                max_oct.amplitude,
                Some((&frame.blended_need_max[..mask_words], wpc)),
                Some(&mut frame.axis_cache),
            )?;
        }
        dst[..total].copy_from_slice(&frame.blended_max[..total]);
    }

    Ok(())
}

#[inline]
fn branchless_lerp(alpha: f32, first: f32, second: f32) -> f32 {
    let interp = first + alpha * (second - first);
    let is_zero = u32::from(alpha == 0.0).wrapping_neg();
    let is_one = u32::from(alpha == 1.0).wrapping_neg();
    let other = !(is_zero | is_one);
    f32::from_bits(
        (first.to_bits() & is_zero) | (second.to_bits() & is_one) | (interp.to_bits() & other),
    )
}

#[allow(clippy::too_many_arguments)]
fn eval_binary(
    op: BinaryOp,
    left: Reg,
    right: Reg,
    domain: ValueDomain,
    slot: u32,
    instrs: &[IrInstr],
    volume: DensityVolume,
    state: &mut ExecState<'_, '_>,
) {
    let l_info = &instrs[left.0 as usize];
    let r_info = &instrs[right.0 as usize];
    if domain == ValueDomain::Scalar {
        let lv = state.frame.scalars[l_info.slot as usize];
        let rv = state.frame.scalars[r_info.slot as usize];
        state.frame.scalars[slot as usize] = op.apply(lv, rv, true);
        return;
    }

    let [sx, sy, sz] = volume.sizes();
    let len = domain.len(volume);
    let in_place_left = l_info.domain == domain && l_info.slot == slot;
    let in_place_right = r_info.domain == domain && r_info.slot == slot;

    if l_info.domain == domain && r_info.domain == domain {
        if in_place_left && in_place_right {
            let buf = &mut state.pool_buf_mut(domain, slot)[..len];
            for v in buf {
                *v = op.apply(*v, *v, true);
            }
        } else if in_place_left {
            let mut dst = state.take_dst(domain, slot, len);
            let r_slice = &state.pool_buf(domain, r_info.slot)[..len];
            op.apply_bulk(&mut dst[..len], r_slice);
            state.put_dst(domain, slot, dst);
        } else if in_place_right {
            let mut dst = state.take_dst(domain, slot, len);
            let l_slice = &state.pool_buf(domain, l_info.slot)[..len];
            apply_binary_right_inplace(op, l_slice, &mut dst[..len]);
            state.put_dst(domain, slot, dst);
        } else {
            let mut dst = state.take_dst(domain, slot, len);
            let l_slice = &state.pool_buf(domain, l_info.slot)[..len];
            let r_slice = &state.pool_buf(domain, r_info.slot)[..len];
            apply_binary_out(op, &mut dst[..len], l_slice, r_slice);
            state.put_dst(domain, slot, dst);
        }
        return;
    }

    let mut dst = state.take_dst(domain, slot, len);

    if domain == ValueDomain::Full3D {
        let cols = sx * sz;
        match (l_info.domain, r_info.domain) {
            (ValueDomain::Full3D, ValueDomain::PlaneXz) => {
                let r_plane = &state.pool_buf(ValueDomain::PlaneXz, r_info.slot)[..cols];
                if in_place_left {
                    apply_binary_3d_plane_inplace(op, &mut dst[..len], r_plane, sy);
                } else {
                    let l_buf = &state.pool_buf(ValueDomain::Full3D, l_info.slot)[..len];
                    apply_binary_3d_plane(op, &mut dst[..len], l_buf, r_plane, sy);
                }
                state.put_dst(domain, slot, dst);
                return;
            }
            (ValueDomain::PlaneXz, ValueDomain::Full3D) => {
                let l_plane = &state.pool_buf(ValueDomain::PlaneXz, l_info.slot)[..cols];
                if in_place_right {
                    apply_binary_plane_3d_inplace(op, l_plane, &mut dst[..len], sy);
                } else {
                    let r_buf = &state.pool_buf(ValueDomain::Full3D, r_info.slot)[..len];
                    apply_binary_plane_3d(op, &mut dst[..len], l_plane, r_buf, sy);
                }
                state.put_dst(domain, slot, dst);
                return;
            }
            (ValueDomain::Full3D, ValueDomain::ColumnY) => {
                let r_col = &state.pool_buf(ValueDomain::ColumnY, r_info.slot)[..sy];
                if in_place_left {
                    for c in 0..cols {
                        op.apply_bulk(&mut dst[c * sy..(c + 1) * sy], r_col);
                    }
                } else {
                    let l_buf = &state.pool_buf(ValueDomain::Full3D, l_info.slot)[..len];
                    for c in 0..cols {
                        apply_binary_out(
                            op,
                            &mut dst[c * sy..(c + 1) * sy],
                            &l_buf[c * sy..(c + 1) * sy],
                            r_col,
                        );
                    }
                }
                state.put_dst(domain, slot, dst);
                return;
            }
            (ValueDomain::ColumnY, ValueDomain::Full3D) => {
                let l_col = &state.pool_buf(ValueDomain::ColumnY, l_info.slot)[..sy];
                if in_place_right {
                    for c in 0..cols {
                        apply_binary_right_inplace(op, l_col, &mut dst[c * sy..(c + 1) * sy]);
                    }
                } else {
                    let r_buf = &state.pool_buf(ValueDomain::Full3D, r_info.slot)[..len];
                    for c in 0..cols {
                        apply_binary_out(
                            op,
                            &mut dst[c * sy..(c + 1) * sy],
                            l_col,
                            &r_buf[c * sy..(c + 1) * sy],
                        );
                    }
                }
                state.put_dst(domain, slot, dst);
                return;
            }
            (ValueDomain::ColumnY, ValueDomain::PlaneXz) => {
                let l_col = &state.pool_buf(ValueDomain::ColumnY, l_info.slot)[..sy];
                let r_plane = &state.pool_buf(ValueDomain::PlaneXz, r_info.slot)[..cols];
                apply_binary_col_plane(op, &mut dst[..len], l_col, r_plane, sy);
                state.put_dst(domain, slot, dst);
                return;
            }
            (ValueDomain::PlaneXz, ValueDomain::ColumnY) => {
                let l_plane = &state.pool_buf(ValueDomain::PlaneXz, l_info.slot)[..cols];
                let r_col = &state.pool_buf(ValueDomain::ColumnY, r_info.slot)[..sy];
                apply_binary_plane_col(op, &mut dst[..len], l_plane, r_col, sy);
                state.put_dst(domain, slot, dst);
                return;
            }
            _ => {}
        }
    }

    if in_place_left {
        let rv = state.read_reg(instrs, right);
        match domain {
            ValueDomain::PlaneXz => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        dst[idx] = op.apply(dst[idx], rv.at(x, 0, z, sx, sy), true);
                        idx += 1;
                    }
                }
            }
            ValueDomain::Full3D => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        for y in 0..sy {
                            dst[idx] = op.apply(dst[idx], rv.at(x, y, z, sx, sy), true);
                            idx += 1;
                        }
                    }
                }
            }
            ValueDomain::ColumnY => {
                for y in 0..sy {
                    dst[y] = op.apply(dst[y], rv.at(0, y, 0, sx, sy), true);
                }
            }
            ValueDomain::LineX => {
                for x in 0..sx {
                    dst[x] = op.apply(dst[x], rv.at(x, 0, 0, sx, sy), true);
                }
            }
            ValueDomain::LineZ => {
                for z in 0..sz {
                    dst[z] = op.apply(dst[z], rv.at(0, 0, z, sx, sy), true);
                }
            }
            ValueDomain::Scalar => unreachable!(),
        }
    } else if in_place_right {
        let lv = state.read_reg(instrs, left);
        match domain {
            ValueDomain::PlaneXz => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        dst[idx] = op.apply(lv.at(x, 0, z, sx, sy), dst[idx], true);
                        idx += 1;
                    }
                }
            }
            ValueDomain::Full3D => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        for y in 0..sy {
                            dst[idx] = op.apply(lv.at(x, y, z, sx, sy), dst[idx], true);
                            idx += 1;
                        }
                    }
                }
            }
            ValueDomain::ColumnY => {
                for y in 0..sy {
                    dst[y] = op.apply(lv.at(0, y, 0, sx, sy), dst[y], true);
                }
            }
            ValueDomain::LineX => {
                for x in 0..sx {
                    dst[x] = op.apply(lv.at(x, 0, 0, sx, sy), dst[x], true);
                }
            }
            ValueDomain::LineZ => {
                for z in 0..sz {
                    dst[z] = op.apply(lv.at(0, 0, z, sx, sy), dst[z], true);
                }
            }
            ValueDomain::Scalar => unreachable!(),
        }
    } else {
        let lv = state.read_reg(instrs, left);
        let rv = state.read_reg(instrs, right);
        match domain {
            ValueDomain::PlaneXz => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        dst[idx] = op.apply(lv.at(x, 0, z, sx, sy), rv.at(x, 0, z, sx, sy), true);
                        idx += 1;
                    }
                }
            }
            ValueDomain::Full3D => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        for y in 0..sy {
                            dst[idx] =
                                op.apply(lv.at(x, y, z, sx, sy), rv.at(x, y, z, sx, sy), true);
                            idx += 1;
                        }
                    }
                }
            }
            ValueDomain::ColumnY => {
                for y in 0..sy {
                    dst[y] = op.apply(lv.at(0, y, 0, sx, sy), rv.at(0, y, 0, sx, sy), true);
                }
            }
            ValueDomain::LineX => {
                for x in 0..sx {
                    dst[x] = op.apply(lv.at(x, 0, 0, sx, sy), rv.at(x, 0, 0, sx, sy), true);
                }
            }
            ValueDomain::LineZ => {
                for z in 0..sz {
                    dst[z] = op.apply(lv.at(0, 0, z, sx, sy), rv.at(0, 0, z, sx, sy), true);
                }
            }
            ValueDomain::Scalar => unreachable!(),
        }
    }
    state.put_dst(domain, slot, dst);
}

macro_rules! dispatch_bin_out {
    ($op:expr, $dst:expr, $l:expr, $r:expr, $body:expr) => {
        match $op {
            BinaryOp::Add => ($body)(|a, b| a + b),
            BinaryOp::Subtract => ($body)(|a, b| a - b),
            BinaryOp::Multiply => ($body)(|a, b| a * b),
            BinaryOp::Divide => ($body)(|a, b| a / b),
            BinaryOp::Minimum { .. } => ($body)(|a, b| if b < a { b } else { a }),
            BinaryOp::Maximum { .. } => ($body)(|a, b| if b > a { b } else { a }),
        }
    };
}

fn apply_binary_out(op: BinaryOp, dst: &mut [f32], left: &[f32], right: &[f32]) {
    dispatch_bin_out!(op, dst, left, right, |f: fn(f32, f32) -> f32| {
        for ((d, &a), &b) in dst.iter_mut().zip(left).zip(right) {
            *d = f(a, b);
        }
    });
}

fn apply_binary_right_inplace(op: BinaryOp, left: &[f32], dst_right: &mut [f32]) {
    dispatch_bin_out!(op, dst_right, left, dst_right, |f: fn(f32, f32) -> f32| {
        for (d, &a) in dst_right.iter_mut().zip(left) {
            *d = f(a, *d);
        }
    });
}

fn apply_binary_3d_plane_inplace(op: BinaryOp, dst: &mut [f32], plane: &[f32], sy: usize) {
    dispatch_bin_out!(op, dst, plane, plane, |f: fn(f32, f32) -> f32| {
        for (col, &p) in dst.chunks_exact_mut(sy).zip(plane) {
            for v in col {
                *v = f(*v, p);
            }
        }
    });
}

fn apply_binary_plane_3d_inplace(op: BinaryOp, plane: &[f32], dst: &mut [f32], sy: usize) {
    dispatch_bin_out!(op, dst, plane, dst, |f: fn(f32, f32) -> f32| {
        for (col, &p) in dst.chunks_exact_mut(sy).zip(plane) {
            for v in col {
                *v = f(p, *v);
            }
        }
    });
}

fn apply_binary_3d_plane(op: BinaryOp, dst: &mut [f32], left: &[f32], plane: &[f32], sy: usize) {
    dispatch_bin_out!(op, dst, left, plane, |f: fn(f32, f32) -> f32| {
        for ((dcol, lcol), &p) in dst
            .chunks_exact_mut(sy)
            .zip(left.chunks_exact(sy))
            .zip(plane)
        {
            for (d, &a) in dcol.iter_mut().zip(lcol) {
                *d = f(a, p);
            }
        }
    });
}

fn apply_binary_plane_3d(op: BinaryOp, dst: &mut [f32], plane: &[f32], right: &[f32], sy: usize) {
    dispatch_bin_out!(op, dst, plane, right, |f: fn(f32, f32) -> f32| {
        for ((dcol, &p), rcol) in dst
            .chunks_exact_mut(sy)
            .zip(plane)
            .zip(right.chunks_exact(sy))
        {
            for (d, &b) in dcol.iter_mut().zip(rcol) {
                *d = f(p, b);
            }
        }
    });
}

fn apply_binary_col_plane(op: BinaryOp, dst: &mut [f32], col_y: &[f32], plane: &[f32], sy: usize) {
    dispatch_bin_out!(op, dst, col_y, plane, |f: fn(f32, f32) -> f32| {
        for (dcol, &p) in dst.chunks_exact_mut(sy).zip(plane) {
            for (d, &y) in dcol.iter_mut().zip(col_y) {
                *d = f(y, p);
            }
        }
    });
}

fn apply_binary_plane_col(op: BinaryOp, dst: &mut [f32], plane: &[f32], col_y: &[f32], sy: usize) {
    dispatch_bin_out!(op, dst, plane, col_y, |f: fn(f32, f32) -> f32| {
        for (dcol, &p) in dst.chunks_exact_mut(sy).zip(plane) {
            for (d, &y) in dcol.iter_mut().zip(col_y) {
                *d = f(p, y);
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn eval_round(
    mode: RoundMode,
    input: Reg,
    multiple: Option<Reg>,
    domain: ValueDomain,
    slot: u32,
    instrs: &[IrInstr],
    volume: DensityVolume,
    state: &mut ExecState<'_, '_>,
) {
    let [sx, sy, sz] = volume.sizes();
    if domain == ValueDomain::Scalar {
        let v = state.read_reg(instrs, input).at(0, 0, 0, sx, sy);
        state.frame.scalars[slot as usize] = match multiple {
            None => mode.integer(v),
            Some(m) => mode.apply(v, state.read_reg(instrs, m).at(0, 0, 0, sx, sy)),
        };
        return;
    }
    let len = domain.len(volume);
    let inp_info = &instrs[input.0 as usize];
    let in_place = inp_info.domain == domain && inp_info.slot == slot;
    let mut dst = state.take_dst(domain, slot, len);
    if !in_place {
        copy_or_broadcast_into(instrs, state, input, domain, &mut dst, volume);
    }
    match multiple {
        None => {
            for v in &mut dst[..len] {
                *v = mode.integer(*v);
            }
        }
        Some(m_reg) => {
            let mv = state.read_reg(instrs, m_reg);
            match domain {
                ValueDomain::Full3D => {
                    let mut idx = 0;
                    for z in 0..sz {
                        for x in 0..sx {
                            for y in 0..sy {
                                dst[idx] = mode.apply(dst[idx], mv.at(x, y, z, sx, sy));
                                idx += 1;
                            }
                        }
                    }
                }
                ValueDomain::PlaneXz => {
                    let mut idx = 0;
                    for z in 0..sz {
                        for x in 0..sx {
                            dst[idx] = mode.apply(dst[idx], mv.at(x, 0, z, sx, sy));
                            idx += 1;
                        }
                    }
                }
                ValueDomain::ColumnY => {
                    for y in 0..sy {
                        dst[y] = mode.apply(dst[y], mv.at(0, y, 0, sx, sy));
                    }
                }
                ValueDomain::LineX => {
                    for x in 0..sx {
                        dst[x] = mode.apply(dst[x], mv.at(x, 0, 0, sx, sy));
                    }
                }
                ValueDomain::LineZ => {
                    for z in 0..sz {
                        dst[z] = mode.apply(dst[z], mv.at(0, 0, z, sx, sy));
                    }
                }
                ValueDomain::Scalar => unreachable!(),
            }
        }
    }
    state.put_dst(domain, slot, dst);
}

#[allow(clippy::too_many_arguments)]
fn eval_power(
    base: Reg,
    exponent: Reg,
    domain: ValueDomain,
    slot: u32,
    instrs: &[IrInstr],
    volume: DensityVolume,
    state: &mut ExecState<'_, '_>,
) {
    let [sx, sy, sz] = volume.sizes();
    if domain == ValueDomain::Scalar {
        let b = state.read_reg(instrs, base).at(0, 0, 0, sx, sy);
        let e = state.read_reg(instrs, exponent).at(0, 0, 0, sx, sy);
        state.frame.scalars[slot as usize] =
            crate::density::arithmetic::java_power(f64::from(b), f64::from(e)) as f32;
        return;
    }
    let len = domain.len(volume);
    let b_info = &instrs[base.0 as usize];
    let in_place = b_info.domain == domain && b_info.slot == slot;
    let mut dst = state.take_dst(domain, slot, len);
    if !in_place {
        copy_or_broadcast_into(instrs, state, base, domain, &mut dst, volume);
    }
    let ev = state.read_reg(instrs, exponent);
    match domain {
        ValueDomain::Full3D => {
            let mut idx = 0;
            for z in 0..sz {
                for x in 0..sx {
                    for y in 0..sy {
                        let e = ev.at(x, y, z, sx, sy);
                        dst[idx] = crate::density::arithmetic::java_power(
                            f64::from(dst[idx]),
                            f64::from(e),
                        ) as f32;
                        idx += 1;
                    }
                }
            }
        }
        ValueDomain::PlaneXz => {
            let mut idx = 0;
            for z in 0..sz {
                for x in 0..sx {
                    let e = ev.at(x, 0, z, sx, sy);
                    dst[idx] =
                        crate::density::arithmetic::java_power(f64::from(dst[idx]), f64::from(e))
                            as f32;
                    idx += 1;
                }
            }
        }
        ValueDomain::ColumnY => {
            for y in 0..sy {
                let e = ev.at(0, y, 0, sx, sy);
                dst[y] =
                    crate::density::arithmetic::java_power(f64::from(dst[y]), f64::from(e)) as f32;
            }
        }
        ValueDomain::LineX => {
            for x in 0..sx {
                let e = ev.at(x, 0, 0, sx, sy);
                dst[x] =
                    crate::density::arithmetic::java_power(f64::from(dst[x]), f64::from(e)) as f32;
            }
        }
        ValueDomain::LineZ => {
            for z in 0..sz {
                let e = ev.at(0, 0, z, sx, sy);
                dst[z] =
                    crate::density::arithmetic::java_power(f64::from(dst[z]), f64::from(e)) as f32;
            }
        }
        ValueDomain::Scalar => unreachable!(),
    }
    state.put_dst(domain, slot, dst);
}

#[allow(clippy::too_many_arguments)]
fn eval_choice_guards(
    input: Reg,
    min: f32,
    max: f32,
    inside_guard: Option<GuardId>,
    outside_guard: Option<GuardId>,
    parent_guard: Option<GuardId>,
    instrs: &[IrInstr],
    volume: DensityVolume,
    wpc: usize,
    state: &mut ExecState<'_, '_>,
) {
    let [sx, sy, sz] = volume.sizes();
    let cols = sx * sz;
    let inp_info = &instrs[input.0 as usize];
    let has_parent = state.frame.load_parent_mask(parent_guard);

    match inp_info.domain {
        ValueDomain::Scalar => {
            let v = state.frame.scalars[inp_info.slot as usize];
            let inside = v >= min && v < max;
            let parent_buf = std::mem::take(&mut state.frame.parent_mask_scratch);
            if let Some(g) = inside_guard {
                state.frame.guard_active[g.0 as usize] = inside;
                if inside && has_parent {
                    state.frame.copy_guard_mask(g, &parent_buf);
                } else {
                    state.frame.clear_guard_mask(g);
                }
            }
            if let Some(g) = outside_guard {
                state.frame.guard_active[g.0 as usize] = !inside;
                if !inside && has_parent {
                    state.frame.copy_guard_mask(g, &parent_buf);
                } else {
                    state.frame.clear_guard_mask(g);
                }
            }
            state.frame.parent_mask_scratch = parent_buf;
        }
        ValueDomain::ColumnY => {
            let mut in_stack = [0u64; 16];
            let mut out_stack = [0u64; 16];
            let mut in_heap = Vec::new();
            let mut out_heap = Vec::new();
            let (in_words, out_words): (&mut [u64], &mut [u64]) = if wpc <= 16 {
                (&mut in_stack[..wpc], &mut out_stack[..wpc])
            } else {
                in_heap.resize(wpc, 0);
                out_heap.resize(wpc, 0);
                (&mut in_heap[..], &mut out_heap[..])
            };
            let mut any_in = false;
            let mut any_out = false;
            {
                let col = &state.pool_buf(ValueDomain::ColumnY, inp_info.slot)[..sy];
                for (y, &v) in col.iter().enumerate() {
                    if v >= min && v < max {
                        in_words[y >> 6] |= 1u64 << (y & 63);
                        any_in = true;
                    } else {
                        out_words[y >> 6] |= 1u64 << (y & 63);
                        any_out = true;
                    }
                }
            }
            let parent_buf = std::mem::take(&mut state.frame.parent_mask_scratch);
            let parent_ref = has_parent.then_some(parent_buf.as_slice());
            if let Some(g) = inside_guard {
                expand_y_words_into_guard(state.frame, g, any_in, in_words, cols, wpc, parent_ref);
            }
            if let Some(g) = outside_guard {
                expand_y_words_into_guard(
                    state.frame,
                    g,
                    any_out,
                    out_words,
                    cols,
                    wpc,
                    parent_ref,
                );
            }
            state.frame.parent_mask_scratch = parent_buf;
        }
        ValueDomain::Full3D => {
            let mask_len = cols * wpc;
            let mut in_mask = inside_guard.map(|g| state.frame.prepare_guard_mask(g, mask_len));
            let mut out_mask = outside_guard.map(|g| state.frame.prepare_guard_mask(g, mask_len));
            let parent_buf = std::mem::take(&mut state.frame.parent_mask_scratch);
            let parent_ref = has_parent.then_some(parent_buf.as_slice());
            let mut any_in = false;
            let mut any_out = false;
            {
                let buf = &state.pool_buf(ValueDomain::Full3D, inp_info.slot)[..volume.size()];
                for c in 0..cols {
                    let col = &buf[c * sy..(c + 1) * sy];
                    for (y, &v) in col.iter().enumerate() {
                        let word_idx = c * wpc + (y >> 6);
                        if let Some(pm) = parent_ref
                            && (pm[word_idx] >> (y & 63)) & 1 == 0
                        {
                            continue;
                        }
                        let bit = 1u64 << (y & 63);
                        if v >= min && v < max {
                            any_in = true;
                            if let Some(m) = in_mask.as_mut() {
                                m[word_idx] |= bit;
                            }
                        } else {
                            any_out = true;
                            if let Some(m) = out_mask.as_mut() {
                                m[word_idx] |= bit;
                            }
                        }
                    }
                }
            }
            state.frame.parent_mask_scratch = parent_buf;
            if let Some(g) = inside_guard {
                state.frame.guard_active[g.0 as usize] = any_in;
                state.frame.finish_guard_mask(g, in_mask.unwrap(), any_in);
            }
            if let Some(g) = outside_guard {
                state.frame.guard_active[g.0 as usize] = any_out;
                state.frame.finish_guard_mask(g, out_mask.unwrap(), any_out);
            }
        }
        d => {
            let len = d.len(volume);
            let mut any_in = false;
            let mut any_out = false;
            {
                let slice = &state.pool_buf(d, inp_info.slot)[..len];
                for &v in slice {
                    if v >= min && v < max {
                        any_in = true;
                    } else {
                        any_out = true;
                    }
                    if any_in && any_out {
                        break;
                    }
                }
            }
            let parent_buf = std::mem::take(&mut state.frame.parent_mask_scratch);
            if let Some(g) = inside_guard {
                state.frame.guard_active[g.0 as usize] = any_in;
                if any_in && has_parent {
                    state.frame.copy_guard_mask(g, &parent_buf);
                } else {
                    state.frame.clear_guard_mask(g);
                }
            }
            if let Some(g) = outside_guard {
                state.frame.guard_active[g.0 as usize] = any_out;
                if any_out && has_parent {
                    state.frame.copy_guard_mask(g, &parent_buf);
                } else {
                    state.frame.clear_guard_mask(g);
                }
            }
            state.frame.parent_mask_scratch = parent_buf;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_lerp_guards(
    alpha: Reg,
    first_guard: Option<GuardId>,
    second_guard: Option<GuardId>,
    parent_guard: Option<GuardId>,
    instrs: &[IrInstr],
    volume: DensityVolume,
    wpc: usize,
    state: &mut ExecState<'_, '_>,
) {
    let [sx, sy, sz] = volume.sizes();
    let cols = sx * sz;
    let a_info = &instrs[alpha.0 as usize];
    let has_parent = state.frame.load_parent_mask(parent_guard);

    match a_info.domain {
        ValueDomain::Scalar => {
            let v = state.frame.scalars[a_info.slot as usize];
            let need_f = v != 1.0;
            let need_s = v != 0.0;
            let parent_buf = std::mem::take(&mut state.frame.parent_mask_scratch);
            if let Some(g) = first_guard {
                state.frame.guard_active[g.0 as usize] = need_f;
                if need_f && has_parent {
                    state.frame.copy_guard_mask(g, &parent_buf);
                } else {
                    state.frame.clear_guard_mask(g);
                }
            }
            if let Some(g) = second_guard {
                state.frame.guard_active[g.0 as usize] = need_s;
                if need_s && has_parent {
                    state.frame.copy_guard_mask(g, &parent_buf);
                } else {
                    state.frame.clear_guard_mask(g);
                }
            }
            state.frame.parent_mask_scratch = parent_buf;
        }
        ValueDomain::Full3D => {
            let mask_len = cols * wpc;
            let mut f_mask = first_guard.map(|g| state.frame.prepare_guard_mask(g, mask_len));
            let mut s_mask = second_guard.map(|g| state.frame.prepare_guard_mask(g, mask_len));
            let parent_buf = std::mem::take(&mut state.frame.parent_mask_scratch);
            let parent_ref = has_parent.then_some(parent_buf.as_slice());
            let mut any_f = false;
            let mut any_s = false;
            {
                let buf = &state.pool_buf(ValueDomain::Full3D, a_info.slot)[..volume.size()];
                for c in 0..cols {
                    let col = &buf[c * sy..(c + 1) * sy];
                    for (y, &v) in col.iter().enumerate() {
                        let word_idx = c * wpc + (y >> 6);
                        if let Some(pm) = parent_ref
                            && (pm[word_idx] >> (y & 63)) & 1 == 0
                        {
                            continue;
                        }
                        let bit = 1u64 << (y & 63);
                        if v != 1.0 {
                            any_f = true;
                            if let Some(m) = f_mask.as_mut() {
                                m[word_idx] |= bit;
                            }
                        }
                        if v != 0.0 {
                            any_s = true;
                            if let Some(m) = s_mask.as_mut() {
                                m[word_idx] |= bit;
                            }
                        }
                    }
                }
            }
            state.frame.parent_mask_scratch = parent_buf;
            if let Some(g) = first_guard {
                state.frame.guard_active[g.0 as usize] = any_f;
                state.frame.finish_guard_mask(g, f_mask.unwrap(), any_f);
            }
            if let Some(g) = second_guard {
                state.frame.guard_active[g.0 as usize] = any_s;
                state.frame.finish_guard_mask(g, s_mask.unwrap(), any_s);
            }
        }
        d => {
            let len = d.len(volume);
            let mut any_f = false;
            let mut any_s = false;
            {
                let slice = &state.pool_buf(d, a_info.slot)[..len];
                for &v in slice {
                    if v != 1.0 {
                        any_f = true;
                    }
                    if v != 0.0 {
                        any_s = true;
                    }
                    if any_f && any_s {
                        break;
                    }
                }
            }
            let parent_buf = std::mem::take(&mut state.frame.parent_mask_scratch);
            if let Some(g) = first_guard {
                state.frame.guard_active[g.0 as usize] = any_f;
                if any_f && has_parent {
                    state.frame.copy_guard_mask(g, &parent_buf);
                } else {
                    state.frame.clear_guard_mask(g);
                }
            }
            if let Some(g) = second_guard {
                state.frame.guard_active[g.0 as usize] = any_s;
                if any_s && has_parent {
                    state.frame.copy_guard_mask(g, &parent_buf);
                } else {
                    state.frame.clear_guard_mask(g);
                }
            }
            state.frame.parent_mask_scratch = parent_buf;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_interval_guards(
    input: Reg,
    thresholds: &[f32],
    branch_guards: &[Option<GuardId>],
    parent_guard: Option<GuardId>,
    instrs: &[IrInstr],
    volume: DensityVolume,
    wpc: usize,
    state: &mut ExecState<'_, '_>,
) {
    let [sx, sy, sz] = volume.sizes();
    let cols = sx * sz;
    let inp_info = &instrs[input.0 as usize];
    let num_branches = branch_guards.len();
    let has_parent = state.frame.load_parent_mask(parent_guard);
    let select = |v: f32| -> usize {
        thresholds
            .iter()
            .position(|&t| v < t)
            .unwrap_or(num_branches - 1)
    };

    if inp_info.domain == ValueDomain::Scalar {
        let chosen = select(state.frame.scalars[inp_info.slot as usize]);
        let parent_buf = std::mem::take(&mut state.frame.parent_mask_scratch);
        for (bi, g) in branch_guards.iter().enumerate() {
            if let Some(g) = *g {
                state.frame.guard_active[g.0 as usize] = bi == chosen;
                if bi == chosen && has_parent {
                    state.frame.copy_guard_mask(g, &parent_buf);
                } else {
                    state.frame.clear_guard_mask(g);
                }
            }
        }
        state.frame.parent_mask_scratch = parent_buf;
        return;
    }

    let mut active = std::mem::take(&mut state.frame.tmp_active_branches);
    active.clear();
    active.resize(num_branches, false);

    if inp_info.domain == ValueDomain::Full3D {
        let mask_len = cols * wpc;
        let mut masks: Vec<Option<Vec<u64>>> = branch_guards
            .iter()
            .map(|g| g.map(|gid| state.frame.prepare_guard_mask(gid, mask_len)))
            .collect();
        let parent_buf = std::mem::take(&mut state.frame.parent_mask_scratch);
        let parent_ref = has_parent.then_some(parent_buf.as_slice());
        {
            let buf = &state.pool_buf(ValueDomain::Full3D, inp_info.slot)[..volume.size()];
            for c in 0..cols {
                let col = &buf[c * sy..(c + 1) * sy];
                for (y, &v) in col.iter().enumerate() {
                    let word_idx = c * wpc + (y >> 6);
                    if let Some(pm) = parent_ref
                        && (pm[word_idx] >> (y & 63)) & 1 == 0
                    {
                        continue;
                    }
                    let bi = select(v);
                    active[bi] = true;
                    if let Some(m) = masks[bi].as_mut() {
                        m[word_idx] |= 1u64 << (y & 63);
                    }
                }
            }
        }
        state.frame.parent_mask_scratch = parent_buf;
        for (bi, g) in branch_guards.iter().enumerate() {
            if let Some(g) = *g {
                state.frame.guard_active[g.0 as usize] = active[bi];
                state
                    .frame
                    .finish_guard_mask(g, masks[bi].take().unwrap(), active[bi]);
            }
        }
        state.frame.tmp_active_branches = active;
        return;
    }

    let len = inp_info.domain.len(volume);
    {
        let slice = &state.pool_buf(inp_info.domain, inp_info.slot)[..len];
        for &v in slice {
            active[select(v)] = true;
        }
    }
    let parent_buf = std::mem::take(&mut state.frame.parent_mask_scratch);
    for (bi, g) in branch_guards.iter().enumerate() {
        if let Some(g) = *g {
            state.frame.guard_active[g.0 as usize] = active[bi];
            if active[bi] && has_parent {
                state.frame.copy_guard_mask(g, &parent_buf);
            } else {
                state.frame.clear_guard_mask(g);
            }
        }
    }
    state.frame.parent_mask_scratch = parent_buf;
    state.frame.tmp_active_branches = active;
}

fn expand_y_words_into_guard(
    frame: &mut VmFrame,
    guard: GuardId,
    any: bool,
    y_words: &[u64],
    cols: usize,
    wpc: usize,
    parent: Option<&[u64]>,
) {
    if !any {
        frame.guard_active[guard.0 as usize] = false;
        frame.clear_guard_mask(guard);
        return;
    }
    let mut mask = frame.prepare_guard_mask(guard, cols * wpc);
    let mut any_after = false;
    match parent {
        Some(pm) => {
            for c in 0..cols {
                for w in 0..wpc {
                    let v = y_words[w] & pm[c * wpc + w];
                    mask[c * wpc + w] = v;
                    if v != 0 {
                        any_after = true;
                    }
                }
            }
        }
        None => {
            for c in 0..cols {
                mask[c * wpc..(c + 1) * wpc].copy_from_slice(y_words);
            }
            any_after = true;
        }
    }
    frame.guard_active[guard.0 as usize] = any_after;
    frame.finish_guard_mask(guard, mask, any_after);
}

#[allow(clippy::too_many_arguments)]
fn eval_choice(
    input: Reg,
    min: f32,
    max: f32,
    inside: Reg,
    outside: Reg,
    domain: ValueDomain,
    slot: u32,
    instrs: &[IrInstr],
    volume: DensityVolume,
    state: &mut ExecState<'_, '_>,
) {
    let [sx, sy, sz] = volume.sizes();
    if domain == ValueDomain::Scalar {
        let inp = state.read_reg(instrs, input).at(0, 0, 0, sx, sy);
        let chosen = if inp >= min && inp < max {
            state.read_reg(instrs, inside).at(0, 0, 0, sx, sy)
        } else {
            state.read_reg(instrs, outside).at(0, 0, 0, sx, sy)
        };
        state.frame.scalars[slot as usize] = chosen;
        return;
    }

    let len = domain.len(volume);
    let inp_info = &instrs[input.0 as usize];
    let in_info = &instrs[inside.0 as usize];
    let out_info = &instrs[outside.0 as usize];
    let in_place_in = in_info.domain == domain && in_info.slot == slot;
    let in_place_out = out_info.domain == domain && out_info.slot == slot;
    let mut dst = state.take_dst(domain, slot, len);

    if inp_info.domain == domain && in_info.domain == domain && out_info.domain == domain {
        let inp = &state.pool_buf(domain, inp_info.slot)[..len];
        if in_place_in && in_place_out {
            // Both branches occupy `dst`; result is already in `dst`.
        } else if in_place_in {
            let out = &state.pool_buf(domain, out_info.slot)[..len];
            for ((v, &i_v), &o_v) in dst[..len].iter_mut().zip(inp).zip(out) {
                let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                *v = f32::from_bits((v.to_bits() & keep) | (o_v.to_bits() & !keep));
            }
        } else if in_place_out {
            let ins = &state.pool_buf(domain, in_info.slot)[..len];
            for ((v, &i_v), &t_v) in dst[..len].iter_mut().zip(inp).zip(ins) {
                let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                *v = f32::from_bits((t_v.to_bits() & keep) | (v.to_bits() & !keep));
            }
        } else {
            let ins = &state.pool_buf(domain, in_info.slot)[..len];
            let out = &state.pool_buf(domain, out_info.slot)[..len];
            for (((d, &i_v), &t_v), &o_v) in dst[..len].iter_mut().zip(inp).zip(ins).zip(out) {
                let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                *d = f32::from_bits((t_v.to_bits() & keep) | (o_v.to_bits() & !keep));
            }
        }
        state.put_dst(domain, slot, dst);
        return;
    }

    if domain == ValueDomain::Full3D && inp_info.domain == ValueDomain::ColumnY {
        let y_sel = &state.pool_buf(ValueDomain::ColumnY, inp_info.slot)[..sy];
        if in_place_in && in_place_out {
            // Both branches occupy `dst`; result is already in `dst`.
        } else if in_place_in {
            let out_v = state.read_reg(instrs, outside);
            for z in 0..sz {
                for x in 0..sx {
                    let base = (x + z * sx) * sy;
                    for y in 0..sy {
                        if !(y_sel[y] >= min && y_sel[y] < max) {
                            dst[base + y] = out_v.at(x, y, z, sx, sy);
                        }
                    }
                }
            }
        } else if in_place_out {
            let in_v = state.read_reg(instrs, inside);
            for z in 0..sz {
                for x in 0..sx {
                    let base = (x + z * sx) * sy;
                    for y in 0..sy {
                        if y_sel[y] >= min && y_sel[y] < max {
                            dst[base + y] = in_v.at(x, y, z, sx, sy);
                        }
                    }
                }
            }
        } else {
            let in_v = state.read_reg(instrs, inside);
            let out_v = state.read_reg(instrs, outside);
            for z in 0..sz {
                for x in 0..sx {
                    let base = (x + z * sx) * sy;
                    for y in 0..sy {
                        dst[base + y] = if y_sel[y] >= min && y_sel[y] < max {
                            in_v.at(x, y, z, sx, sy)
                        } else {
                            out_v.at(x, y, z, sx, sy)
                        };
                    }
                }
            }
        }
        state.put_dst(domain, slot, dst);
        return;
    }

    let inp_v = state.read_reg(instrs, input);
    if in_place_in && in_place_out {
        // Both branches occupy `dst`.
    } else if in_place_in {
        let out_v = state.read_reg(instrs, outside);
        match domain {
            ValueDomain::Full3D => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        for y in 0..sy {
                            let i_v = inp_v.at(x, y, z, sx, sy);
                            let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                            let o_v = out_v.at(x, y, z, sx, sy);
                            dst[idx] = f32::from_bits(
                                (dst[idx].to_bits() & keep) | (o_v.to_bits() & !keep),
                            );
                            idx += 1;
                        }
                    }
                }
            }
            ValueDomain::PlaneXz => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        let i_v = inp_v.at(x, 0, z, sx, sy);
                        let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                        let o_v = out_v.at(x, 0, z, sx, sy);
                        dst[idx] =
                            f32::from_bits((dst[idx].to_bits() & keep) | (o_v.to_bits() & !keep));
                        idx += 1;
                    }
                }
            }
            ValueDomain::ColumnY => {
                for y in 0..sy {
                    let i_v = inp_v.at(0, y, 0, sx, sy);
                    let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                    let o_v = out_v.at(0, y, 0, sx, sy);
                    dst[y] = f32::from_bits((dst[y].to_bits() & keep) | (o_v.to_bits() & !keep));
                }
            }
            ValueDomain::LineX => {
                for x in 0..sx {
                    let i_v = inp_v.at(x, 0, 0, sx, sy);
                    let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                    let o_v = out_v.at(x, 0, 0, sx, sy);
                    dst[x] = f32::from_bits((dst[x].to_bits() & keep) | (o_v.to_bits() & !keep));
                }
            }
            ValueDomain::LineZ => {
                for z in 0..sz {
                    let i_v = inp_v.at(0, 0, z, sx, sy);
                    let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                    let o_v = out_v.at(0, 0, z, sx, sy);
                    dst[z] = f32::from_bits((dst[z].to_bits() & keep) | (o_v.to_bits() & !keep));
                }
            }
            ValueDomain::Scalar => unreachable!(),
        }
    } else if in_place_out {
        let in_v = state.read_reg(instrs, inside);
        match domain {
            ValueDomain::Full3D => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        for y in 0..sy {
                            let i_v = inp_v.at(x, y, z, sx, sy);
                            let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                            let t_v = in_v.at(x, y, z, sx, sy);
                            dst[idx] = f32::from_bits(
                                (t_v.to_bits() & keep) | (dst[idx].to_bits() & !keep),
                            );
                            idx += 1;
                        }
                    }
                }
            }
            ValueDomain::PlaneXz => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        let i_v = inp_v.at(x, 0, z, sx, sy);
                        let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                        let t_v = in_v.at(x, 0, z, sx, sy);
                        dst[idx] =
                            f32::from_bits((t_v.to_bits() & keep) | (dst[idx].to_bits() & !keep));
                        idx += 1;
                    }
                }
            }
            ValueDomain::ColumnY => {
                for y in 0..sy {
                    let i_v = inp_v.at(0, y, 0, sx, sy);
                    let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                    let t_v = in_v.at(0, y, 0, sx, sy);
                    dst[y] = f32::from_bits((t_v.to_bits() & keep) | (dst[y].to_bits() & !keep));
                }
            }
            ValueDomain::LineX => {
                for x in 0..sx {
                    let i_v = inp_v.at(x, 0, 0, sx, sy);
                    let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                    let t_v = in_v.at(x, 0, 0, sx, sy);
                    dst[x] = f32::from_bits((t_v.to_bits() & keep) | (dst[x].to_bits() & !keep));
                }
            }
            ValueDomain::LineZ => {
                for z in 0..sz {
                    let i_v = inp_v.at(0, 0, z, sx, sy);
                    let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                    let t_v = in_v.at(0, 0, z, sx, sy);
                    dst[z] = f32::from_bits((t_v.to_bits() & keep) | (dst[z].to_bits() & !keep));
                }
            }
            ValueDomain::Scalar => unreachable!(),
        }
    } else {
        let in_v = state.read_reg(instrs, inside);
        let out_v = state.read_reg(instrs, outside);
        match domain {
            ValueDomain::Full3D => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        for y in 0..sy {
                            let i_v = inp_v.at(x, y, z, sx, sy);
                            let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                            let t_v = in_v.at(x, y, z, sx, sy);
                            let o_v = out_v.at(x, y, z, sx, sy);
                            dst[idx] =
                                f32::from_bits((t_v.to_bits() & keep) | (o_v.to_bits() & !keep));
                            idx += 1;
                        }
                    }
                }
            }
            ValueDomain::PlaneXz => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        let i_v = inp_v.at(x, 0, z, sx, sy);
                        let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                        let t_v = in_v.at(x, 0, z, sx, sy);
                        let o_v = out_v.at(x, 0, z, sx, sy);
                        dst[idx] = f32::from_bits((t_v.to_bits() & keep) | (o_v.to_bits() & !keep));
                        idx += 1;
                    }
                }
            }
            ValueDomain::ColumnY => {
                for y in 0..sy {
                    let i_v = inp_v.at(0, y, 0, sx, sy);
                    let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                    let t_v = in_v.at(0, y, 0, sx, sy);
                    let o_v = out_v.at(0, y, 0, sx, sy);
                    dst[y] = f32::from_bits((t_v.to_bits() & keep) | (o_v.to_bits() & !keep));
                }
            }
            ValueDomain::LineX => {
                for x in 0..sx {
                    let i_v = inp_v.at(x, 0, 0, sx, sy);
                    let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                    let t_v = in_v.at(x, 0, 0, sx, sy);
                    let o_v = out_v.at(x, 0, 0, sx, sy);
                    dst[x] = f32::from_bits((t_v.to_bits() & keep) | (o_v.to_bits() & !keep));
                }
            }
            ValueDomain::LineZ => {
                for z in 0..sz {
                    let i_v = inp_v.at(0, 0, z, sx, sy);
                    let keep = u32::from(i_v >= min && i_v < max).wrapping_neg();
                    let t_v = in_v.at(0, 0, z, sx, sy);
                    let o_v = out_v.at(0, 0, z, sx, sy);
                    dst[z] = f32::from_bits((t_v.to_bits() & keep) | (o_v.to_bits() & !keep));
                }
            }
            ValueDomain::Scalar => unreachable!(),
        }
    }
    state.put_dst(domain, slot, dst);
}

#[allow(clippy::too_many_arguments)]
fn eval_lerp(
    alpha: Reg,
    first: Reg,
    second: Reg,
    domain: ValueDomain,
    slot: u32,
    instrs: &[IrInstr],
    volume: DensityVolume,
    state: &mut ExecState<'_, '_>,
) {
    let [sx, sy, sz] = volume.sizes();
    if domain == ValueDomain::Scalar {
        let a = state.read_reg(instrs, alpha).at(0, 0, 0, sx, sy);
        let f = state.read_reg(instrs, first).at(0, 0, 0, sx, sy);
        let s = state.read_reg(instrs, second).at(0, 0, 0, sx, sy);
        state.frame.scalars[slot as usize] = branchless_lerp(a, f, s);
        return;
    }

    let len = domain.len(volume);
    let mut dst = state.take_dst(domain, slot, len);
    let a_info = &instrs[alpha.0 as usize];
    let f_info = &instrs[first.0 as usize];
    let s_info = &instrs[second.0 as usize];

    if a_info.domain == domain && f_info.domain == domain && s_info.domain == domain {
        let a_s = &state.pool_buf(domain, a_info.slot)[..len];
        let f_s = &state.pool_buf(domain, f_info.slot)[..len];
        let s_s = &state.pool_buf(domain, s_info.slot)[..len];
        for (((d, &a), &f), &s) in dst[..len].iter_mut().zip(a_s).zip(f_s).zip(s_s) {
            *d = branchless_lerp(a, f, s);
        }
        state.put_dst(domain, slot, dst);
        return;
    }

    let av = state.read_reg(instrs, alpha);
    let fv = state.read_reg(instrs, first);
    let sv = state.read_reg(instrs, second);
    match domain {
        ValueDomain::Full3D => {
            let mut idx = 0;
            for z in 0..sz {
                for x in 0..sx {
                    for y in 0..sy {
                        dst[idx] = branchless_lerp(
                            av.at(x, y, z, sx, sy),
                            fv.at(x, y, z, sx, sy),
                            sv.at(x, y, z, sx, sy),
                        );
                        idx += 1;
                    }
                }
            }
        }
        ValueDomain::PlaneXz => {
            let mut idx = 0;
            for z in 0..sz {
                for x in 0..sx {
                    dst[idx] = branchless_lerp(
                        av.at(x, 0, z, sx, sy),
                        fv.at(x, 0, z, sx, sy),
                        sv.at(x, 0, z, sx, sy),
                    );
                    idx += 1;
                }
            }
        }
        ValueDomain::ColumnY => {
            for y in 0..sy {
                dst[y] = branchless_lerp(
                    av.at(0, y, 0, sx, sy),
                    fv.at(0, y, 0, sx, sy),
                    sv.at(0, y, 0, sx, sy),
                );
            }
        }
        ValueDomain::LineX => {
            for x in 0..sx {
                dst[x] = branchless_lerp(
                    av.at(x, 0, 0, sx, sy),
                    fv.at(x, 0, 0, sx, sy),
                    sv.at(x, 0, 0, sx, sy),
                );
            }
        }
        ValueDomain::LineZ => {
            for z in 0..sz {
                dst[z] = branchless_lerp(
                    av.at(0, 0, z, sx, sy),
                    fv.at(0, 0, z, sx, sy),
                    sv.at(0, 0, z, sx, sy),
                );
            }
        }
        ValueDomain::Scalar => unreachable!(),
    }
    state.put_dst(domain, slot, dst);
}

#[allow(clippy::too_many_arguments)]
fn eval_interval_select(
    input: Reg,
    thresholds: &[f32],
    branches: &[Reg],
    domain: ValueDomain,
    slot: u32,
    instrs: &[IrInstr],
    volume: DensityVolume,
    state: &mut ExecState<'_, '_>,
) {
    let [sx, sy, sz] = volume.sizes();
    let select = |v: f32| -> usize {
        thresholds
            .iter()
            .position(|&t| v < t)
            .unwrap_or(branches.len() - 1)
    };
    if domain == ValueDomain::Scalar {
        let inp = state.read_reg(instrs, input).at(0, 0, 0, sx, sy);
        let chosen = branches[select(inp)];
        state.frame.scalars[slot as usize] = state.read_reg(instrs, chosen).at(0, 0, 0, sx, sy);
        return;
    }
    let len = domain.len(volume);
    let mut dst = state.take_dst(domain, slot, len);
    let inp_v = state.read_reg(instrs, input);
    let b_views: Vec<RegView<'_>> = branches
        .iter()
        .map(|&r| state.read_reg(instrs, r))
        .collect();
    match domain {
        ValueDomain::Full3D => {
            let mut idx = 0;
            for z in 0..sz {
                for x in 0..sx {
                    for y in 0..sy {
                        let bi = select(inp_v.at(x, y, z, sx, sy));
                        dst[idx] = b_views[bi].at(x, y, z, sx, sy);
                        idx += 1;
                    }
                }
            }
        }
        ValueDomain::PlaneXz => {
            let mut idx = 0;
            for z in 0..sz {
                for x in 0..sx {
                    let bi = select(inp_v.at(x, 0, z, sx, sy));
                    dst[idx] = b_views[bi].at(x, 0, z, sx, sy);
                    idx += 1;
                }
            }
        }
        ValueDomain::ColumnY => {
            for y in 0..sy {
                let bi = select(inp_v.at(0, y, 0, sx, sy));
                dst[y] = b_views[bi].at(0, y, 0, sx, sy);
            }
        }
        ValueDomain::LineX => {
            for x in 0..sx {
                let bi = select(inp_v.at(x, 0, 0, sx, sy));
                dst[x] = b_views[bi].at(x, 0, 0, sx, sy);
            }
        }
        ValueDomain::LineZ => {
            for z in 0..sz {
                let bi = select(inp_v.at(0, 0, z, sx, sy));
                dst[z] = b_views[bi].at(0, 0, z, sx, sy);
            }
        }
        ValueDomain::Scalar => unreachable!(),
    }
    state.put_dst(domain, slot, dst);
}

#[inline]
fn eval_flat_spline_at(spline: &FlatSpline, val: &FlatSplineValue, coords: &[f32]) -> f32 {
    let node_idx = match *val {
        FlatSplineValue::Constant(v) => return v,
        FlatSplineValue::Node(idx) => idx,
    };
    let node = &spline.nodes[node_idx as usize];
    let input = coords[node.coord_slot as usize];
    let start = node.points_start as usize;
    let pts = &spline.points[start..start + node.points_len as usize];
    let mut first = 0;
    let mut remaining = pts.len();
    while remaining != 0 {
        let half = remaining / 2;
        let middle = first + half;
        if input < pts[middle].location {
            remaining = half;
        } else {
            first = middle + 1;
            remaining -= half + 1;
        }
    }
    if first == 0 || first == pts.len() {
        let endpoint = if first == 0 { 0 } else { first - 1 };
        let point = &pts[endpoint];
        let value = eval_flat_spline_at(spline, &point.value, coords);
        return if point.derivative == 0.0 {
            value
        } else {
            value + point.derivative * (input - point.location)
        };
    }
    let left = &pts[first - 1];
    let right = &pts[first];
    let width = right.location - left.location;
    let alpha = (input - left.location) / width;
    let left_value = eval_flat_spline_at(spline, &left.value, coords);
    let right_value = eval_flat_spline_at(spline, &right.value, coords);
    let left_correction = left.derivative * width - (right_value - left_value);
    let right_correction = -right.derivative * width + (right_value - left_value);
    let linear = left_value + alpha * (right_value - left_value);
    let correction = left_correction + alpha * (right_correction - left_correction);
    linear + (alpha * (1.0 - alpha)) * correction
}

fn eval_spline(
    spline: &FlatSpline,
    coord_regs: &[Reg],
    domain: ValueDomain,
    slot: u32,
    instrs: &[IrInstr],
    volume: DensityVolume,
    state: &mut ExecState<'_, '_>,
) {
    let [sx, sy, sz] = volume.sizes();
    let k = coord_regs.len();
    let mut c_stack = [0.0_f32; 16];
    let mut c_heap = Vec::new();
    let coords: &mut [f32] = if k <= 16 {
        &mut c_stack[..k]
    } else {
        c_heap.resize(k, 0.0);
        &mut c_heap[..]
    };

    if domain == ValueDomain::Scalar {
        for (i, &r) in coord_regs.iter().enumerate() {
            coords[i] = state.read_reg(instrs, r).at(0, 0, 0, sx, sy);
        }
        state.frame.scalars[slot as usize] = eval_flat_spline_at(spline, &spline.root, coords);
        return;
    }

    let len = domain.len(volume);
    let mut dst = state.take_dst(domain, slot, len);
    let views: Vec<RegView<'_>> = coord_regs
        .iter()
        .map(|&r| state.read_reg(instrs, r))
        .collect();

    if views
        .iter()
        .all(|v| matches!(v, RegView::Slice(d, _) if *d == domain))
    {
        let slices: Vec<&[f32]> = views
            .iter()
            .map(|v| match *v {
                RegView::Slice(_, s) => s,
                _ => unreachable!(),
            })
            .collect();
        for (idx, out) in dst[..len].iter_mut().enumerate() {
            for (ci, s) in slices.iter().enumerate() {
                coords[ci] = s[idx];
            }
            *out = eval_flat_spline_at(spline, &spline.root, coords);
        }
        state.put_dst(domain, slot, dst);
        return;
    }

    match domain {
        ValueDomain::PlaneXz => {
            let mut idx = 0;
            for z in 0..sz {
                for x in 0..sx {
                    for (ci, v) in views.iter().enumerate() {
                        coords[ci] = v.at(x, 0, z, sx, sy);
                    }
                    dst[idx] = eval_flat_spline_at(spline, &spline.root, coords);
                    idx += 1;
                }
            }
        }
        ValueDomain::Full3D => {
            let mut idx = 0;
            for z in 0..sz {
                for x in 0..sx {
                    for y in 0..sy {
                        for (ci, v) in views.iter().enumerate() {
                            coords[ci] = v.at(x, y, z, sx, sy);
                        }
                        dst[idx] = eval_flat_spline_at(spline, &spline.root, coords);
                        idx += 1;
                    }
                }
            }
        }
        ValueDomain::ColumnY => {
            for y in 0..sy {
                for (ci, v) in views.iter().enumerate() {
                    coords[ci] = v.at(0, y, 0, sx, sy);
                }
                dst[y] = eval_flat_spline_at(spline, &spline.root, coords);
            }
        }
        ValueDomain::LineX => {
            for x in 0..sx {
                for (ci, v) in views.iter().enumerate() {
                    coords[ci] = v.at(x, 0, 0, sx, sy);
                }
                dst[x] = eval_flat_spline_at(spline, &spline.root, coords);
            }
        }
        ValueDomain::LineZ => {
            for z in 0..sz {
                for (ci, v) in views.iter().enumerate() {
                    coords[ci] = v.at(0, 0, z, sx, sy);
                }
                dst[z] = eval_flat_spline_at(spline, &spline.root, coords);
            }
        }
        ValueDomain::Scalar => unreachable!(),
    }
    state.put_dst(domain, slot, dst);
}

#[allow(clippy::too_many_arguments)]
fn eval_interpolated(
    input_program: &super::CompiledDensityProgram,
    cell_size: [i32; 3],
    inverse: [f32; 3],
    pointwise_input: bool,
    identity: Option<(u64, usize)>,
    context: &mut SamplerContext,
    output: &mut [f32],
    volume: DensityVolume,
) -> Result<(), SampleError> {
    if context.sparse {
        if (0..3).all(|i| {
            volume.steps()[i] % cell_size[i] == 0
                && volume.minimum()[i].rem_euclid(cell_size[i]) == 0
        }) {
            return input_program.eval_single(context, volume, output);
        }
        let interp = InterpolatedSampler::new(
            std::sync::Arc::clone(&input_program.fallback_trees[0]),
            cell_size[0],
            cell_size[1],
        )?;
        return crate::density::visit(volume, |index, position| {
            output[index] = interp.sample_value(context, position)?;
            Ok(())
        });
    }

    if (0..3).all(|i| {
        (volume.steps()[i] == cell_size[i] || volume.sizes()[i] == 1)
            && volume.minimum()[i].rem_euclid(cell_size[i]) == 0
    }) {
        input_program.eval_single(context, volume, output)?;
        if let (true, Some(key)) = (pointwise_input && volume.steps() == cell_size, identity)
            && let Some(capture) = &mut context.capture
            && !capture
                .iter()
                .any(|known| known.sampler == key && known.volume == volume)
        {
            capture.push(LatticeSamples {
                sampler: key,
                volume,
                values: output[..volume.size()].into(),
            });
        }
        return Ok(());
    }

    if volume.steps() == [1; 3] {
        return eval_interpolated_block_volume(
            input_program,
            cell_size,
            inverse,
            pointwise_input,
            identity,
            context,
            output,
            volume,
        );
    }

    let dense = DensityVolume::new(
        std::array::from_fn(|i| (volume.sizes()[i] as i32).wrapping_mul(volume.steps()[i])),
        volume.minimum(),
        [1; 3],
    )?;
    context.with_buffer(dense.size(), |context, samples| {
        eval_interpolated_block_volume(
            input_program,
            cell_size,
            inverse,
            pointwise_input,
            identity,
            context,
            samples,
            dense,
        )?;
        let [sx, sy, sz] = volume.sizes();
        for z in 0..sz {
            for x in 0..sx {
                for y in 0..sy {
                    let source = dense.index(std::array::from_fn(|i| {
                        [x, y, z][i] * volume.steps()[i] as usize
                    }));
                    output[(x + z * sx) * sy + y] = samples[source.unwrap()];
                }
            }
        }
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
fn eval_interpolated_block_volume(
    input_program: &super::CompiledDensityProgram,
    cell_size: [i32; 3],
    inverse: [f32; 3],
    pointwise_input: bool,
    identity: Option<(u64, usize)>,
    context: &mut SamplerContext,
    output: &mut [f32],
    volume: DensityVolume,
) -> Result<(), SampleError> {
    let minimum = volume.minimum();
    let maximum = volume.maximum();
    let first: [i32; 3] = std::array::from_fn(|i| minimum[i].div_euclid(cell_size[i]));
    let counts: [i32; 3] = std::array::from_fn(|i| {
        maximum[i]
            .div_euclid(cell_size[i])
            .wrapping_sub(first[i])
            .wrapping_add(1)
    });
    let sizes = std::array::from_fn(|i| {
        counts[i].wrapping_add(i32::from(maximum[i].rem_euclid(cell_size[i]) != 0))
    });
    let coarse = DensityVolume::new(
        sizes,
        std::array::from_fn(|i| first[i].wrapping_mul(cell_size[i])),
        cell_size,
    )?;
    context.with_buffer(coarse.size(), |context, samples| {
        let reused = InterpolatedSampler::fill_from_lattice_with(
            cell_size,
            identity,
            pointwise_input,
            context,
            samples,
            coarse,
            |ctx, buf, vol| input_program.eval_single(ctx, vol, buf),
        )?;
        if !reused {
            input_program.eval_single(context, coarse, samples)?;
        }
        InterpolatedSampler::interpolate_from_coarse(
            cell_size, inverse, output, volume, coarse, counts, samples,
        )
    })
}

fn copy_or_broadcast_reg(
    instrs: &[IrInstr],
    state: &mut ExecState<'_, '_>,
    src: Reg,
    dst_domain: ValueDomain,
    dst_slot: u32,
    volume: DensityVolume,
) {
    let src_info = &instrs[src.0 as usize];
    if dst_domain == ValueDomain::Scalar {
        let [sx, sy, _] = volume.sizes();
        state.frame.scalars[dst_slot as usize] = state.read_reg(instrs, src).at(0, 0, 0, sx, sy);
        return;
    }
    if src_info.domain == dst_domain && src_info.slot == dst_slot {
        return;
    }
    let len = dst_domain.len(volume);
    let mut dst = state.take_dst(dst_domain, dst_slot, len);
    copy_or_broadcast_into(instrs, state, src, dst_domain, &mut dst, volume);
    state.put_dst(dst_domain, dst_slot, dst);
}

fn copy_or_broadcast_into(
    instrs: &[IrInstr],
    state: &ExecState<'_, '_>,
    src: Reg,
    dst_domain: ValueDomain,
    dst: &mut [f32],
    volume: DensityVolume,
) {
    let [sx, sy, sz] = volume.sizes();
    let len = dst_domain.len(volume);
    match state.read_reg(instrs, src) {
        RegView::Scalar(v) => dst[..len].fill(v),
        RegView::Slice(src_d, s) if src_d == dst_domain => {
            dst[..len].copy_from_slice(&s[..len]);
        }
        RegView::Slice(ValueDomain::PlaneXz, plane) if dst_domain == ValueDomain::Full3D => {
            for (col, &v) in dst[..len].chunks_exact_mut(sy).zip(plane) {
                col.fill(v);
            }
        }
        RegView::Slice(ValueDomain::ColumnY, col_y) if dst_domain == ValueDomain::Full3D => {
            for col in dst[..len].chunks_exact_mut(sy) {
                col.copy_from_slice(&col_y[..sy]);
            }
        }
        other => match dst_domain {
            ValueDomain::Full3D => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        for y in 0..sy {
                            dst[idx] = other.at(x, y, z, sx, sy);
                            idx += 1;
                        }
                    }
                }
            }
            ValueDomain::PlaneXz => {
                let mut idx = 0;
                for z in 0..sz {
                    for x in 0..sx {
                        dst[idx] = other.at(x, 0, z, sx, sy);
                        idx += 1;
                    }
                }
            }
            ValueDomain::ColumnY => {
                for y in 0..sy {
                    dst[y] = other.at(0, y, 0, sx, sy);
                }
            }
            ValueDomain::LineX => {
                for x in 0..sx {
                    dst[x] = other.at(x, 0, 0, sx, sy);
                }
            }
            ValueDomain::LineZ => {
                for z in 0..sz {
                    dst[z] = other.at(0, 0, z, sx, sy);
                }
            }
            ValueDomain::Scalar => unreachable!(),
        },
    }
}

fn reduced_volume(
    volume: DensityVolume,
    slice: [Option<i32>; 3],
) -> Result<DensityVolume, SampleError> {
    if slice == [None; 3] {
        return Ok(volume);
    }
    let mut sizes = volume.sizes().map(|s| s as i32);
    let mut min = volume.minimum();
    for axis in 0..3 {
        if let Some(coord) = slice[axis] {
            sizes[axis] = 1;
            min[axis] = coord;
        }
    }
    Ok(DensityVolume::new(sizes, min, volume.steps())?)
}

fn transposed_plane_volume(volume: DensityVolume) -> Result<DensityVolume, SampleError> {
    let [sx, _, sz] = volume.sizes();
    let [mx, _, mz] = volume.minimum();
    let [dx, _, dz] = volume.steps();
    Ok(DensityVolume::new(
        [sz as i32, sx as i32, 1],
        [mz, mx, 0],
        [dz, dx, 1],
    )?)
}

#[inline]
fn needs_xz_spread(domain: ValueDomain, slice: [Option<i32>; 3]) -> bool {
    domain == ValueDomain::Full3D && (slice[0].is_some() || slice[2].is_some())
}

fn spread_reduced(
    fixed: [Option<i32>; 3],
    volume: DensityVolume,
    reduced: DensityVolume,
    samples: &[f32],
    dst: &mut [f32],
) {
    let [sx, sy, sz] = volume.sizes();
    let [rx, ry, _] = reduced.sizes();
    for z in 0..sz {
        let sz_i = if fixed[2].is_some() { 0 } else { z };
        for x in 0..sx {
            let sx_i = if fixed[0].is_some() { 0 } else { x };
            let src = (sx_i + sz_i * rx) * ry;
            let base = (x + z * sx) * sy;
            let col = &mut dst[base..base + sy];
            if fixed[1].is_some() {
                col.fill(samples[src]);
            } else {
                col.copy_from_slice(&samples[src..src + sy]);
            }
        }
    }
}
