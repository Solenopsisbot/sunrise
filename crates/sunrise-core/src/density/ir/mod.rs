//! `HYPERION` — Compiled flat topological SSA density IR & register-pooled
//! SIMD-SoA bytecode evaluator.
//!
//! Lowers one or more `DensityGraph` roots (such as a dimension's 6 climate
//! fields or full `NoiseRouter`) into a flat SSA instruction stream with:
//! - Static common-subexpression elimination (CSE) across subtrees and roots;
//! - Concrete, unboxed Perlin/SmearedPerlin octave tables + cross-noise octave
//!   deduplication + shared 1D wrapped-coordinate tables;
//! - Dual-plan specialization: a fast default-`WorldFields` plan (folding
//!   `BlendAlpha = 1.0`, `BlendOffset = 0.0`, `Beardifier = 0.0`,
//!   `BlendDensity = id` and pruning dead branches) plus a general plan that
//!   handles arbitrary active `WorldFields` and `DensityBlender` overrides;
//! - Static and dynamic per-volume interval dead-branch pruning + guard-driven
//!   demand masking for `Choice`, `Lerp`, `IntervalSelect`, and `Cache`;
//! - Domain preservation (`Scalar`, `PlaneXz`, `ColumnY`, `LineX`, `LineZ`,
//!   `Full3D`) avoiding `SliceSampler::spread` buffer inflation;
//! - Linear-scan liveness analysis with in-place coalescing and per-domain
//!   register-buffer pooling to keep intermediate working sets in L1/L2 cache;
//! - Strict IEEE-754 non-FMA arithmetic matching the tree `sample_volume`
//!   evaluator bit-for-bit (`to_bits()`).

pub(crate) mod lower;
pub(crate) mod vm;

#[cfg(test)]
mod tests;

use super::{
    BinaryOp, DensitySampler, DistanceMetric, EndIslandSampler, FindTopSurfaceSampler,
    GradientSampler, RoundMode, SampleError, SamplerContext, UnaryOp, WorldField,
    graph::{CompileError, DensityCompiler, FunctionId},
};
use crate::noise::{
    DensityError, DensityVolume, Noise,
    flat::{FlatPerlinOctave, OctaveEvalKey},
};
use std::sync::Arc;

/// SSA register index in a [`CompiledPlan`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Reg(pub(crate) u32);

/// Guard flag index controlling branch/cache-miss skipping and optional Y masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct GuardId(pub(crate) u32);

/// Compact storage domain of an SSA register over an evaluation volume.
/// Keeps 0D/1D/2D subgraphs in their minimal shape instead of spreading them
/// into full 3D volume buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum ValueDomain {
    /// Single constant scalar (1 float; stored inline in `scalar_regs`, no heap buffer).
    Scalar = 0,
    /// Depends on X and Z only (`sx * sz` floats).
    PlaneXz = 1,
    /// Depends on Y only (`sy` floats).
    ColumnY = 2,
    /// Depends on X only (`sx` floats).
    LineX = 3,
    /// Depends on Z only (`sz` floats).
    LineZ = 4,
    /// Full 3D volume (`sx * sy * sz` floats, Z-X-Y layout).
    Full3D = 5,
}

impl ValueDomain {
    pub(crate) const COUNT: usize = 6;

    /// Returns the number of `f32` elements required for this domain on `volume`.
    #[inline]
    pub(crate) fn len(self, volume: DensityVolume) -> usize {
        let [sx, sy, sz] = volume.sizes();
        match self {
            Self::Scalar => 1,
            Self::PlaneXz => sx * sz,
            Self::ColumnY => sy,
            Self::LineX => sx,
            Self::LineZ => sz,
            Self::Full3D => volume.size(),
        }
    }

    /// Axis dependency bitmask (`X=1, Y=2, Z=4`).
    #[inline]
    pub(crate) fn axes_mask(self) -> u8 {
        match self {
            Self::Scalar => 0,
            Self::PlaneXz => 5,
            Self::ColumnY => 2,
            Self::LineX => 1,
            Self::LineZ => 4,
            Self::Full3D => 7,
        }
    }

    /// Smallest domain covering the union of `axes` (`X=1, Y=2, Z=4`).
    #[inline]
    pub(crate) fn from_axes(axes: u8) -> Self {
        match axes & 7 {
            0 => Self::Scalar,
            1 => Self::LineX,
            2 => Self::ColumnY,
            4 => Self::LineZ,
            5 => Self::PlaneXz,
            _ => Self::Full3D,
        }
    }

    /// Union of two domains.
    #[inline]
    pub(crate) fn join(self, other: Self) -> Self {
        Self::from_axes(self.axes_mask() | other.axes_mask())
    }
}

/// Conservative finite interval bounds proven sound for dead-branch pruning.
/// `Unknown` is always used whenever `NaN`, infinity, or an active `WorldField`
/// / `DensityBlender` override could invalidate bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SoundBounds {
    Finite { lo: f32, hi: f32 },
    Unknown,
}

impl SoundBounds {
    #[inline]
    pub(crate) fn exact(v: f32) -> Self {
        if v.is_finite() {
            Self::Finite { lo: v, hi: v }
        } else {
            Self::Unknown
        }
    }

    #[inline]
    pub(crate) fn new(lo: f32, hi: f32) -> Self {
        if lo.is_finite() && hi.is_finite() && lo <= hi {
            Self::Finite { lo, hi }
        } else {
            Self::Unknown
        }
    }

    #[inline]
    pub(crate) fn from_interval(interval: super::Interval) -> Self {
        if interval.is_nai() {
            Self::Unknown
        } else {
            Self::new(interval.min(), interval.max())
        }
    }

    #[inline]
    pub(crate) fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Finite { lo: a0, hi: a1 }, Self::Finite { lo: b0, hi: b1 }) => Self::Finite {
                lo: super::arithmetic::java_min(a0, b0),
                hi: super::arithmetic::java_max(a1, b1),
            },
            _ => Self::Unknown,
        }
    }
}

/// Concrete noise payload in a compiled plan's noise table.
#[derive(Clone, Debug)]
pub(crate) enum CompiledNoise {
    /// Flattened unboxed Perlin / SmearedPerlin octaves (no vtables).
    Flat(Box<[FlatPerlinOctave]>),
    /// Dynamic fallback for `SimplexNoise` or custom `dyn Noise` implementations.
    Dynamic(Arc<dyn Noise>),
}

/// Flattened representation of `BlendedNoise` (`16 min_limit + 16 max_limit + 8 main`).
#[derive(Clone, Debug)]
pub(crate) struct CompiledBlendedNoise {
    pub(crate) min_limit: Box<[FlatPerlinOctave]>,
    pub(crate) max_limit: Box<[FlatPerlinOctave]>,
    pub(crate) main: Box<[FlatPerlinOctave]>,
    pub(crate) xz_scale: f64,
    pub(crate) y_scale: f64,
    pub(crate) main_xz_scale: f64,
    pub(crate) main_y_scale: f64,
}

/// One octave step inside a `FlatNoise` instruction: either compute an octave
/// directly or accumulate a deduplicated shared-octave SSA register.
#[derive(Clone, Debug)]
pub(crate) enum NoiseOctaveStep {
    /// Evaluate `FlatPerlinOctave` at `(eff_xz_scale, eff_y_scale)` with `eff_amplitude`.
    Inline {
        octave_idx: u32,
        eff_xz_scale: f64,
        eff_y_scale: f64,
        eff_amplitude: f32,
    },
    /// Accumulate a previously computed shared raw octave register:
    /// `dst[i] += eff_amplitude * raw[i]`.
    Shared { raw_reg: Reg, eff_amplitude: f32 },
}

/// Flattened contiguous `CubicSpline` table (no `Arc` pointer chasing).
#[derive(Clone, Debug)]
pub(crate) enum FlatSplineValue {
    Constant(f32),
    Node(u32),
}

#[derive(Clone, Debug)]
pub(crate) struct FlatSplinePoint {
    pub(crate) location: f32,
    pub(crate) derivative: f32,
    pub(crate) value: FlatSplineValue,
}

#[derive(Clone, Debug)]
pub(crate) struct FlatSplineNode {
    pub(crate) coord_slot: u16,
    pub(crate) points_start: u32,
    pub(crate) points_len: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct FlatSpline {
    pub(crate) root: FlatSplineValue,
    pub(crate) nodes: Box<[FlatSplineNode]>,
    pub(crate) points: Box<[FlatSplinePoint]>,
}

/// Bytecode instruction in a flat topological SSA [`CompiledPlan`].
#[derive(Clone, Debug)]
pub(crate) enum IrOp {
    Constant(f32),
    Gradient(GradientSampler),
    DistanceToPoint {
        point: [i32; 3],
        metric: DistanceMetric,
    },
    EndIslands(Arc<EndIslandSampler>),
    /// Evaluate a single raw unscaled Perlin/SmearedPerlin octave shared by
    /// two or more `FlatNoise` instructions.
    SharedOctave {
        octave_idx: u32,
        eff_xz_scale: f64,
        eff_y_scale: f64,
        transposed_xz: bool,
    },
    /// Unshifted concrete Perlin/SmearedPerlin noise (or `OffsetNoise`).
    FlatNoise {
        steps: Box<[NoiseOctaveStep]>,
        transposed_xz: bool,
    },
    /// Unshifted dynamic `Noise` fallback.
    DynamicNoise {
        noise: Arc<dyn Noise>,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
        transposed_xz: bool,
    },
    /// Shifted noise (`ShiftedNoiseSampler`) using flattened SoA Perlin octaves
    /// or dynamic fallback.
    ShiftedNoise {
        noise_idx: u32,
        xz_scale: f64,
        y_scale: f64,
        shift_x: Reg,
        shift_y: Option<Reg>,
        shift_z: Reg,
    },
    /// Fused `BlendedNoise` (`main` -> `alpha` + dual-accumulator `min`/`max` + lerp).
    BlendedNoise(Arc<CompiledBlendedNoise>),
    Unary {
        op: UnaryOp,
        input: Reg,
    },
    /// Exact `x / c` when `c` was constant-folded from a non-literal (preserving
    /// division rounding instead of `UnaryOp::Multiply(1.0 / c)`).
    DivideByConst {
        input: Reg,
        divisor: f32,
    },
    Binary {
        op: BinaryOp,
        left: Reg,
        right: Reg,
    },
    Round {
        mode: RoundMode,
        input: Reg,
        multiple: Option<Reg>,
    },
    Power {
        base: Reg,
        exponent: Reg,
    },
    /// Evaluate `Choice` guards (branch-active flags + optional Y-needed masks)
    /// right after `input` is computed, before guarded branch instructions run.
    EvalChoiceGuards {
        input: Reg,
        min: f32,
        max: f32,
        inside_guard: Option<GuardId>,
        outside_guard: Option<GuardId>,
    },
    Choice {
        input: Reg,
        min: f32,
        max: f32,
        inside: Reg,
        outside: Reg,
        inside_guard: Option<GuardId>,
        outside_guard: Option<GuardId>,
    },
    EvalLerpGuards {
        alpha: Reg,
        first_guard: Option<GuardId>,
        second_guard: Option<GuardId>,
    },
    Lerp {
        alpha: Reg,
        first: Reg,
        second: Reg,
        first_guard: Option<GuardId>,
        second_guard: Option<GuardId>,
    },
    EvalIntervalGuards {
        input: Reg,
        thresholds: Arc<[f32]>,
        branch_guards: Box<[Option<GuardId>]>,
    },
    IntervalSelect {
        input: Reg,
        thresholds: Arc<[f32]>,
        branches: Box<[Reg]>,
        branch_guards: Box<[Option<GuardId>]>,
    },
    Spline {
        spline: Arc<FlatSpline>,
        coord_regs: Box<[Reg]>,
    },
    Interpolated {
        input_program: Arc<CompiledDensityProgram>,
        cell_size: [i32; 3],
        inverse: [f32; 3],
        pointwise_input: bool,
        identity: Option<(u64, usize)>,
    },
    Surface {
        search: Arc<FindTopSurfaceSampler>,
        upper: Reg,
    },
    WorldField(WorldField),
    BlendDensity {
        input: Reg,
    },
    /// Probe `context.caches[cache_id]` on `eff_volume`. If hit, fills this
    /// register directly and sets `miss_guard = false` to skip the producer.
    CacheProbe {
        cache_id: usize,
        miss_guard: GuardId,
    },
    /// Store `input` into `context.caches[cache_id]` (when `miss_guard` was true)
    /// and alias/copy into `dst` (or read from `probe_reg` on hit).
    CacheCommit {
        cache_id: usize,
        probe_reg: Reg,
        input: Reg,
        miss_guard: GuardId,
    },
    /// Opaque bound sampler fallback.
    Bound(Arc<dyn DensitySampler>),
}

/// One scheduled SSA instruction with domain, slice, register-pool slot,
/// static interval bounds, and optional guard predicate.
#[derive(Clone, Debug)]
pub(crate) struct IrInstr {
    pub(crate) op: IrOp,
    pub(crate) domain: ValueDomain,
    pub(crate) slice: [Option<i32>; 3],
    /// Pool slot index within `domain`'s buffer pool (for `Scalar`, index into `scalar_regs`).
    pub(crate) slot: u32,
    pub(crate) bounds: SoundBounds,
    /// When `Some(g)`, skipped if `!guard_active[g]`.
    pub(crate) guard: Option<GuardId>,
    /// True if `guard_mask[g]` may safely skip unrequested Ys in this op.
    pub(crate) allow_y_mask: bool,
    /// True if this instruction (and its inputs) cannot return `Err` or observe
    /// opaque side effects.
    pub(crate) infallible: bool,
}

/// A compiled single-specialization SSA execution plan (`fast` or `general`).
#[derive(Clone, Debug)]
pub(crate) struct CompiledPlan {
    pub(crate) instrs: Box<[IrInstr]>,
    /// Output register for each root in `roots`.
    pub(crate) outputs: Box<[Reg]>,
    /// Number of physical buffer slots required per [`ValueDomain`].
    pub(crate) pool_counts: [usize; ValueDomain::COUNT],
    /// For each `Full3D` slot `s`, `Some(out_idx)` when `s` is backed directly
    /// by caller slice `outputs[out_idx]` (zero heap allocation, zero final copy).
    pub(crate) full3d_slot_to_output: Box<[Option<usize>]>,
    /// Number of guard flags allocated in this plan.
    pub(crate) guard_count: usize,
    /// Shared noise table indexed by `ShiftedNoise::noise_idx`.
    pub(crate) noises: Box<[CompiledNoise]>,
    /// Flat octave pool indexed by `SharedOctave` / `NoiseOctaveStep::Inline`.
    pub(crate) octaves: Box<[FlatPerlinOctave]>,
    /// True when the plan contains both `Gradient` and conditional branch ops
    /// so dynamic per-volume interval pruning can prune dead subtrees.
    pub(crate) has_dynamic_pruning_candidates: bool,
    /// True when every instruction is free of opaque user-bound samplers and
    /// safe to execute on the flat VM for exact-sized buffers.
    pub(crate) eligible: bool,
    /// Compilation metrics for diagnostics & verification tests.
    pub(crate) stats: PlanStats,
}

/// Compilation diagnostics for one specialized plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlanStats {
    pub instruction_count: usize,
    pub cse_hits: usize,
    pub pruned_branches: usize,
    pub deduped_octaves: usize,
    pub guard_count: usize,
    pub pool_slots: [usize; ValueDomain::COUNT],
}

/// Compilation diagnostics for a [`CompiledDensityProgram`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProgramStats {
    pub outputs: usize,
    pub fast: PlanStats,
    pub general: PlanStats,
}

/// Compiled flat topological SSA density program supporting both single-output
/// and fused multi-output evaluation (e.g. all 6 climate fields or router roots).
#[derive(Debug)]
pub struct CompiledDensityProgram {
    pub(crate) fast_plan: CompiledPlan,
    pub(crate) general_plan: CompiledPlan,
    pub(crate) fallback_trees: Box<[Arc<dyn DensitySampler>]>,
}

impl CompiledDensityProgram {
    /// Number of root outputs compiled into this program.
    pub fn output_count(&self) -> usize {
        self.fallback_trees.len()
    }

    /// Compilation statistics (instruction counts, CSE hits, pruned branches,
    /// deduplicated octaves, and per-domain register-pool slot counts).
    pub fn stats(&self) -> ProgramStats {
        ProgramStats {
            outputs: self.fallback_trees.len(),
            fast: self.fast_plan.stats,
            general: self.general_plan.stats,
        }
    }

    /// Evaluate all compiled outputs over `volume` in one fused pass.
    /// Each slice in `outputs` must have length `volume.size()`.
    pub fn eval_volume(
        &self,
        context: &mut SamplerContext,
        volume: DensityVolume,
        outputs: &mut [&mut [f32]],
    ) -> Result<(), SampleError> {
        if outputs.len() != self.fallback_trees.len() {
            return Err(SampleError::ExactBufferSizeRequired);
        }
        let expected = volume.size();
        for buf in outputs.iter() {
            if buf.len() < expected {
                return Err(DensityError::BufferTooShort.into());
            }
            if buf.len() != expected {
                return Err(SampleError::ExactBufferSizeRequired);
            }
        }
        let plan = self.select_plan(context);
        if !plan.eligible {
            for (tree, out) in self.fallback_trees.iter().zip(outputs.iter_mut()) {
                tree.sample_volume(context, out, volume)?;
            }
            return Ok(());
        }
        vm::execute_plan(plan, context, volume, outputs, None)
    }

    /// Convenience wrapper for single-output programs.
    pub fn eval_single(
        &self,
        context: &mut SamplerContext,
        volume: DensityVolume,
        output: &mut [f32],
    ) -> Result<(), SampleError> {
        debug_assert_eq!(self.fallback_trees.len(), 1);
        if output.len() != volume.size() {
            return self.fallback_trees[0].sample_volume(context, output, volume);
        }
        let plan = self.select_plan(context);
        if !plan.eligible {
            return self.fallback_trees[0].sample_volume(context, output, volume);
        }
        let mut outs = [output];
        vm::execute_plan(plan, context, volume, &mut outs, None)
    }

    /// Convenience wrapper for single-output programs with a caller `needed` Y mask.
    pub fn eval_single_needed(
        &self,
        context: &mut SamplerContext,
        volume: DensityVolume,
        output: &mut [f32],
        needed: &[u64],
    ) -> Result<(), SampleError> {
        debug_assert_eq!(self.fallback_trees.len(), 1);
        if output.len() != volume.size() {
            return self.fallback_trees[0].sample_needed(context, output, volume, needed);
        }
        let plan = self.select_plan(context);
        if !plan.eligible {
            return self.fallback_trees[0].sample_needed(context, output, volume, needed);
        }
        let mask = super::usable_mask(needed, volume);
        let mut outs = [output];
        vm::execute_plan(plan, context, volume, &mut outs, mask)
    }

    /// Evaluate a single scalar point for output `output_index`.
    pub fn sample_value(
        &self,
        output_index: usize,
        context: &mut SamplerContext,
        position: [i32; 3],
    ) -> Result<f32, SampleError> {
        self.fallback_trees[output_index].sample_value(context, position)
    }

    #[inline]
    fn select_plan(&self, context: &SamplerContext) -> &CompiledPlan {
        if context.fields.is_default_static() {
            &self.fast_plan
        } else {
            &self.general_plan
        }
    }
}

/// A [`DensitySampler`] backed by a compiled single-output
/// [`CompiledDensityProgram`] for volume evaluation and the validated tree
/// sampler for scalar queries and non-exact tail buffers.
#[derive(Debug)]
pub struct CompiledDensitySampler {
    program: Arc<CompiledDensityProgram>,
    tree: Arc<dyn DensitySampler>,
}

impl CompiledDensitySampler {
    pub fn new(program: Arc<CompiledDensityProgram>) -> Self {
        let tree = Arc::clone(&program.fallback_trees[0]);
        Self { program, tree }
    }

    pub fn program(&self) -> &Arc<CompiledDensityProgram> {
        &self.program
    }

    pub fn tree(&self) -> &Arc<dyn DensitySampler> {
        &self.tree
    }
}

impl DensitySampler for CompiledDensitySampler {
    fn pointwise_inputs(&self) -> Option<Vec<&Arc<dyn DensitySampler>>> {
        Some(vec![&self.tree])
    }

    fn sample_value(
        &self,
        context: &mut SamplerContext,
        position: [i32; 3],
    ) -> Result<f32, SampleError> {
        self.tree.sample_value(context, position)
    }

    fn sample_volume(
        &self,
        context: &mut SamplerContext,
        buffer: &mut [f32],
        volume: DensityVolume,
    ) -> Result<(), SampleError> {
        self.program.eval_single(context, volume, buffer)
    }

    fn sample_needed(
        &self,
        context: &mut SamplerContext,
        buffer: &mut [f32],
        volume: DensityVolume,
        needed: &[u64],
    ) -> Result<(), SampleError> {
        self.program
            .eval_single_needed(context, volume, buffer, needed)
    }
}

/// Entry point invoked by [`DensityCompiler::compile_program`].
pub(crate) fn compile_program(
    compiler: &mut DensityCompiler,
    roots: &[FunctionId],
) -> Result<Arc<CompiledDensityProgram>, CompileError> {
    lower::compile_program(compiler, roots).map(Arc::new)
}

/// Key for deduplicating identical raw octave computations across `FlatNoise` ops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SharedOctaveKey {
    pub(crate) eval: OctaveEvalKey,
    pub(crate) transposed_xz: bool,
    pub(crate) slice: [Option<i32>; 3],
}
