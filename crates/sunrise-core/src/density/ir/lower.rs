//! Multi-root SSA IR lowering, static CSE, constant/interval dead-branch
//! pruning, cross-noise octave deduplication, branch/cache guard placement,
//! and linear-scan liveness register-pool allocation.

use super::{
    CompiledBlendedNoise, CompiledDensityProgram, CompiledNoise, CompiledPlan, FlatSpline,
    FlatSplineNode, FlatSplinePoint, FlatSplineValue, GuardId, IrInstr, IrOp, NoiseOctaveStep,
    PlanStats, Reg, SharedOctaveKey, SoundBounds, ValueDomain,
};
use crate::{
    density::{
        BinaryOp, BlendedNoise, CubicSpline, DensitySampler, DistanceMetric, EndIslandSampler,
        FindTopSurfaceSampler, GradientSampler, Interval, RoundMode, ShiftNoiseKind, TilingMode,
        UnaryOp, WorldField,
        graph::{CompileError, Definition, DensityCompiler, FunctionId, GraphBinary, GraphNode},
    },
    geometry::Axis,
    noise::{
        Noise,
        flat::{FlatPerlinOctave, flatten_noise},
    },
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Compile one or more graph roots into a dual-plan [`CompiledDensityProgram`].
pub(crate) fn compile_program(
    compiler: &mut DensityCompiler,
    roots: &[FunctionId],
) -> Result<CompiledDensityProgram, CompileError> {
    let mut optimized = Vec::with_capacity(roots.len());
    let mut trees = Vec::with_capacity(roots.len());
    for &root in roots {
        let opt = compiler.optimize_root(root)?;
        let tree = compiler.compile_raw(opt)?;
        optimized.push(opt);
        trees.push(tree);
    }
    compile_from_optimized(compiler, &optimized, trees)
}

/// Compile already-optimized root IDs and their validated fallback tree samplers.
pub(crate) fn compile_from_optimized(
    compiler: &mut DensityCompiler,
    optimized_roots: &[FunctionId],
    fallback_trees: Vec<Arc<dyn DensitySampler>>,
) -> Result<CompiledDensityProgram, CompileError> {
    let fast_plan = build_plan(compiler, optimized_roots, true)?;
    let general_plan = build_plan(compiler, optimized_roots, false)?;
    Ok(CompiledDensityProgram {
        fast_plan,
        general_plan,
        fallback_trees: fallback_trees.into_boxed_slice(),
    })
}

/// Intermediate operation before octave deduplication and guard expansion.
#[derive(Clone, Debug)]
enum RawOp {
    Constant {
        value: f32,
        /// True when originating from a literal `GraphNode::Constant` so
        /// `Divide(x, literal)` retains vanilla's `Multiply(1.0 / c)`.
        literal: bool,
    },
    Gradient(GradientSampler),
    DistanceToPoint {
        point: [i32; 3],
        metric: DistanceMetric,
    },
    EndIslands(Arc<EndIslandSampler>),
    FlatNoise {
        octaves: Vec<RawOctave>,
        transposed_xz: bool,
    },
    DynamicNoise {
        noise: Arc<dyn Noise>,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
        transposed_xz: bool,
    },
    ShiftedNoise {
        noise_idx: u32,
        xz_scale: f64,
        y_scale: f64,
        shift_x: Reg,
        shift_y: Option<Reg>,
        shift_z: Reg,
    },
    BlendedNoise(Arc<CompiledBlendedNoise>),
    Unary {
        op: UnaryOp,
        input: Reg,
    },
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
    Choice {
        input: Reg,
        min: f32,
        max: f32,
        inside: Reg,
        outside: Reg,
    },
    Lerp {
        alpha: Reg,
        first: Reg,
        second: Reg,
    },
    IntervalSelect {
        input: Reg,
        thresholds: Arc<[f32]>,
        branches: Box<[Reg]>,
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
    Cache {
        cache_id: usize,
        input: Reg,
    },
    Bound(Arc<dyn DensitySampler>),
}

#[derive(Clone, Debug)]
struct RawOctave {
    octave: FlatPerlinOctave,
    eff_xz_scale: f64,
    eff_y_scale: f64,
    eff_amplitude: f32,
}

#[derive(Clone, Debug)]
struct RawInstr {
    op: RawOp,
    domain: ValueDomain,
    slice: [Option<i32>; 3],
    bounds: SoundBounds,
    infallible: bool,
    has_opaque_bound: bool,
}

impl RawOp {
    fn for_each_input(&self, mut f: impl FnMut(Reg)) {
        match self {
            Self::Constant { .. }
            | Self::Gradient(_)
            | Self::DistanceToPoint { .. }
            | Self::EndIslands(_)
            | Self::FlatNoise { .. }
            | Self::DynamicNoise { .. }
            | Self::BlendedNoise(_)
            | Self::Interpolated { .. }
            | Self::WorldField(_)
            | Self::Bound(_) => {}
            Self::ShiftedNoise {
                shift_x,
                shift_y,
                shift_z,
                ..
            } => {
                f(*shift_x);
                if let Some(y) = *shift_y {
                    f(y);
                }
                f(*shift_z);
            }
            Self::Unary { input, .. }
            | Self::DivideByConst { input, .. }
            | Self::Surface { upper: input, .. }
            | Self::BlendDensity { input }
            | Self::Cache { input, .. } => f(*input),
            Self::Binary { left, right, .. } => {
                f(*left);
                f(*right);
            }
            Self::Round {
                input, multiple, ..
            } => {
                f(*input);
                if let Some(m) = *multiple {
                    f(m);
                }
            }
            Self::Power { base, exponent } => {
                f(*base);
                f(*exponent);
            }
            Self::Choice {
                input,
                inside,
                outside,
                ..
            } => {
                f(*input);
                f(*inside);
                f(*outside);
            }
            Self::Lerp {
                alpha,
                first,
                second,
            } => {
                f(*alpha);
                f(*first);
                f(*second);
            }
            Self::IntervalSelect {
                input, branches, ..
            } => {
                f(*input);
                for &b in branches.iter() {
                    f(b);
                }
            }
            Self::Spline { coord_regs, .. } => {
                for &c in coord_regs.iter() {
                    f(c);
                }
            }
        }
    }

    fn remap_inputs(&mut self, map: &[Reg]) {
        let m = |r: &mut Reg| *r = map[r.0 as usize];
        match self {
            Self::Constant { .. }
            | Self::Gradient(_)
            | Self::DistanceToPoint { .. }
            | Self::EndIslands(_)
            | Self::FlatNoise { .. }
            | Self::DynamicNoise { .. }
            | Self::BlendedNoise(_)
            | Self::Interpolated { .. }
            | Self::WorldField(_)
            | Self::Bound(_) => {}
            Self::ShiftedNoise {
                shift_x,
                shift_y,
                shift_z,
                ..
            } => {
                m(shift_x);
                if let Some(y) = shift_y {
                    m(y);
                }
                m(shift_z);
            }
            Self::Unary { input, .. }
            | Self::DivideByConst { input, .. }
            | Self::Surface { upper: input, .. }
            | Self::BlendDensity { input }
            | Self::Cache { input, .. } => m(input),
            Self::Binary { left, right, .. } => {
                m(left);
                m(right);
            }
            Self::Round {
                input, multiple, ..
            } => {
                m(input);
                if let Some(mul) = multiple {
                    m(mul);
                }
            }
            Self::Power { base, exponent } => {
                m(base);
                m(exponent);
            }
            Self::Choice {
                input,
                inside,
                outside,
                ..
            } => {
                m(input);
                m(inside);
                m(outside);
            }
            Self::Lerp {
                alpha,
                first,
                second,
            } => {
                m(alpha);
                m(first);
                m(second);
            }
            Self::IntervalSelect {
                input, branches, ..
            } => {
                m(input);
                for b in branches.iter_mut() {
                    m(b);
                }
            }
            Self::Spline { coord_regs, .. } => {
                for c in coord_regs.iter_mut() {
                    m(c);
                }
            }
        }
    }
}

/// Structural CSE key preserving IEEE-754 float bits (`-0.0` != `+0.0`, NaN canonicalized).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CseKey {
    tag: u8,
    slice: [Option<i32>; 3],
    data: Vec<u64>,
}

struct Lowerer<'a> {
    compiler: &'a mut DensityCompiler,
    specialize_default_fields: bool,
    instrs: Vec<RawInstr>,
    memo: HashMap<(FunctionId, [Option<i32>; 3]), Reg>,
    cse: HashMap<CseKey, Reg>,
    noises: Vec<CompiledNoise>,
    noise_id_map: HashMap<usize, u32>,
    blended_cache: HashMap<[u64; 5], Arc<CompiledBlendedNoise>>,
    end_islands: Option<Arc<EndIslandSampler>>,
    cse_hits: usize,
    pruned_branches: usize,
    has_opaque_bound: bool,
    has_zero_period_gradient: bool,
}

impl<'a> Lowerer<'a> {
    fn new(compiler: &'a mut DensityCompiler, specialize_default_fields: bool) -> Self {
        Self {
            compiler,
            specialize_default_fields,
            instrs: Vec::new(),
            memo: HashMap::new(),
            cse: HashMap::new(),
            noises: Vec::new(),
            noise_id_map: HashMap::new(),
            blended_cache: HashMap::new(),
            end_islands: None,
            cse_hits: 0,
            pruned_branches: 0,
            has_opaque_bound: false,
            has_zero_period_gradient: false,
        }
    }

    fn emit(&mut self, key: Option<CseKey>, instr: RawInstr) -> Reg {
        if let Some(ref k) = key
            && let Some(&existing) = self.cse.get(k)
        {
            self.cse_hits += 1;
            return existing;
        }
        let reg = Reg(self.instrs.len() as u32);
        self.instrs.push(instr);
        if let Some(k) = key {
            self.cse.insert(k, reg);
        }
        reg
    }

    fn emit_const(&mut self, value: f32, literal: bool) -> Reg {
        let key = CseKey {
            tag: 1,
            slice: [None; 3],
            data: vec![u64::from(value.to_bits()), u64::from(literal)],
        };
        self.emit(
            Some(key),
            RawInstr {
                op: RawOp::Constant { value, literal },
                domain: ValueDomain::Scalar,
                slice: [None; 3],
                bounds: SoundBounds::exact(value),
                infallible: true,
                has_opaque_bound: false,
            },
        )
    }

    fn const_value(&self, reg: Reg) -> Option<(f32, bool)> {
        match self.instrs[reg.0 as usize].op {
            RawOp::Constant { value, literal } => Some((value, literal)),
            _ => None,
        }
    }

    fn intern_noise(
        &mut self,
        noise_id: crate::density::graph::NoiseId,
    ) -> Result<u32, CompileError> {
        let idx = crate::density::graph::DensityGraph::noise_index(noise_id);
        if let Some(&slot) = self.noise_id_map.get(&idx) {
            return Ok(slot);
        }
        let sampler = self.compiler.get_noise_sampler(noise_id)?;
        let compiled = match flatten_noise(&*sampler) {
            Some(flat) => CompiledNoise::Flat(flat),
            None => CompiledNoise::Dynamic(sampler),
        };
        let slot = self.noises.len() as u32;
        self.noises.push(compiled);
        self.noise_id_map.insert(idx, slot);
        Ok(slot)
    }

    fn get_blended(
        &mut self,
        def: BlendedNoise,
    ) -> Result<Arc<CompiledBlendedNoise>, CompileError> {
        let key = [
            def.xz_scale.to_bits(),
            def.y_scale.to_bits(),
            def.xz_factor.to_bits(),
            def.y_factor.to_bits(),
            def.smear_scale_multiplier.to_bits(),
        ];
        if let Some(existing) = self.blended_cache.get(&key) {
            return Ok(Arc::clone(existing));
        }
        let fbm = self.compiler.blended_fbm(def)?;
        let min_limit = fbm
            .min_limit
            .flat_octaves()
            .expect("create_blended_fbm produces smeared Perlin octaves")
            .to_vec()
            .into_boxed_slice();
        let max_limit = fbm
            .max_limit
            .flat_octaves()
            .expect("create_blended_fbm produces smeared Perlin octaves")
            .to_vec()
            .into_boxed_slice();
        let main = fbm
            .main
            .flat_octaves()
            .expect("create_blended_fbm produces smeared Perlin octaves")
            .to_vec()
            .into_boxed_slice();
        let xz_scale = 684.412 * def.xz_scale;
        let y_scale = 684.412 * def.y_scale;
        let compiled = Arc::new(CompiledBlendedNoise {
            min_limit,
            max_limit,
            main,
            xz_scale,
            y_scale,
            main_xz_scale: xz_scale / def.xz_factor,
            main_y_scale: y_scale / def.y_factor,
        });
        self.blended_cache.insert(key, Arc::clone(&compiled));
        Ok(compiled)
    }

    fn get_end_islands(&mut self) -> Result<Arc<EndIslandSampler>, CompileError> {
        if let Some(existing) = &self.end_islands {
            return Ok(Arc::clone(existing));
        }
        let sampler = self.compiler.end_islands_sampler()?;
        self.end_islands = Some(Arc::clone(&sampler));
        Ok(sampler)
    }

    fn lower(&mut self, id: FunctionId, slice: [Option<i32>; 3]) -> Result<Reg, CompileError> {
        if let Some(&reg) = self.memo.get(&(id, slice)) {
            self.cse_hits += 1;
            return Ok(reg);
        }
        let def = self.compiler.graph().definition(id)?.clone();
        let reg = match def {
            Definition::Bound {
                sampler,
                range,
                axes,
            } => {
                if let Some((cache_id, inner_id)) = self.compiler.prepared_cache(id) {
                    let inner_reg = self.lower(inner_id, slice)?;
                    let inner = &self.instrs[inner_reg.0 as usize];
                    let domain = cache_domain(slice, inner.domain);
                    let bounds = inner.bounds;
                    let infallible = inner.infallible;
                    let has_opaque = inner.has_opaque_bound;
                    let key = CseKey {
                        tag: 20,
                        slice,
                        data: vec![cache_id as u64, u64::from(inner_reg.0)],
                    };
                    self.emit(
                        Some(key),
                        RawInstr {
                            op: RawOp::Cache {
                                cache_id,
                                input: inner_reg,
                            },
                            domain,
                            slice,
                            bounds,
                            infallible,
                            has_opaque_bound: has_opaque,
                        },
                    )
                } else {
                    self.has_opaque_bound = true;
                    let unfixed = unfixed_axes(slice);
                    let domain = ValueDomain::from_axes(axes & unfixed);
                    self.emit(
                        None,
                        RawInstr {
                            op: RawOp::Bound(sampler),
                            domain,
                            slice,
                            bounds: SoundBounds::from_interval(range),
                            infallible: false,
                            has_opaque_bound: true,
                        },
                    )
                }
            }
            Definition::Node(node) => self.lower_node(id, node, slice)?,
        };
        self.memo.insert((id, slice), reg);
        Ok(reg)
    }

    fn lower_node(
        &mut self,
        id: FunctionId,
        node: GraphNode,
        slice: [Option<i32>; 3],
    ) -> Result<Reg, CompileError> {
        match node {
            GraphNode::Reference { input, .. } => self.lower(input, slice),
            GraphNode::Constant(value) => Ok(self.emit_const(value, true)),
            GraphNode::WorldField(field) => {
                if self.specialize_default_fields {
                    Ok(self.emit_const(field.fallback(), false))
                } else {
                    let axes = field.domain_axes() & unfixed_axes(slice);
                    let domain = ValueDomain::from_axes(axes);
                    let key = CseKey {
                        tag: 21,
                        slice,
                        data: vec![field as u64],
                    };
                    Ok(self.emit(
                        Some(key),
                        RawInstr {
                            op: RawOp::WorldField(field),
                            domain,
                            slice,
                            // An arbitrary sampler may be bound via `WorldFields::with_field`.
                            bounds: SoundBounds::Unknown,
                            infallible: false,
                            has_opaque_bound: false,
                        },
                    ))
                }
            }
            GraphNode::BlendDensity(input) => {
                let inner = self.lower(input, slice)?;
                if self.specialize_default_fields {
                    Ok(inner)
                } else {
                    let domain = ValueDomain::from_axes(unfixed_axes(slice));
                    let key = CseKey {
                        tag: 22,
                        slice,
                        data: vec![u64::from(inner.0)],
                    };
                    Ok(self.emit(
                        Some(key),
                        RawInstr {
                            op: RawOp::BlendDensity { input: inner },
                            domain,
                            slice,
                            bounds: SoundBounds::Unknown,
                            infallible: self.instrs[inner.0 as usize].infallible,
                            has_opaque_bound: self.instrs[inner.0 as usize].has_opaque_bound,
                        },
                    ))
                }
            }
            GraphNode::Slice {
                axis,
                coordinate,
                input,
            } => {
                let mut child_slice = slice;
                child_slice[axis as usize] = Some(coordinate);
                self.lower(input, child_slice)
            }
            GraphNode::Cache(_) => Err(CompileError::UnpreparedCache),
            GraphNode::Gradient {
                axis,
                tiling,
                from,
                to,
                low,
                high,
            } => {
                let grad = GradientSampler::new(axis, tiling, from, to, low, high);
                if tiling != TilingMode::ClampToEdge && from == to {
                    self.has_zero_period_gradient = true;
                }
                if let Some(fixed_coord) = slice[axis as usize]
                    && let Ok(v) = grad.compute(fixed_coord)
                {
                    return Ok(self.emit_const(v, false));
                }
                let domain = match axis {
                    Axis::X => ValueDomain::LineX,
                    Axis::Y => ValueDomain::ColumnY,
                    Axis::Z => ValueDomain::LineZ,
                };
                let infallible = tiling == TilingMode::ClampToEdge || from != to;
                let bounds = if infallible && low.is_finite() && high.is_finite() {
                    SoundBounds::from_interval(Interval::encapsulating_values(low, high))
                } else {
                    SoundBounds::Unknown
                };
                let key = CseKey {
                    tag: 2,
                    slice: [
                        if axis == Axis::X { slice[0] } else { None },
                        if axis == Axis::Y { slice[1] } else { None },
                        if axis == Axis::Z { slice[2] } else { None },
                    ],
                    data: vec![
                        axis as u64,
                        tiling as u64,
                        u64::from(from as u32),
                        u64::from(to as u32),
                        u64::from(low.to_bits()),
                        u64::from(high.to_bits()),
                    ],
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::Gradient(grad),
                        domain,
                        slice: [None; 3],
                        bounds,
                        infallible,
                        has_opaque_bound: false,
                    },
                ))
            }
            GraphNode::DistanceToPoint { point, metric } => {
                let domain = ValueDomain::from_axes(unfixed_axes(slice));
                let key = CseKey {
                    tag: 3,
                    slice,
                    data: vec![
                        u64::from(point[0] as u32),
                        u64::from(point[1] as u32),
                        u64::from(point[2] as u32),
                        metric as u64,
                    ],
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::DistanceToPoint { point, metric },
                        domain,
                        slice,
                        bounds: SoundBounds::Unknown,
                        infallible: true,
                        has_opaque_bound: false,
                    },
                ))
            }
            GraphNode::EndIslands => {
                let sampler = self.get_end_islands()?;
                let eff_slice = [slice[0], Some(0), slice[2]];
                let domain = ValueDomain::from_axes(5 & unfixed_axes(eff_slice));
                let key = CseKey {
                    tag: 4,
                    slice: eff_slice,
                    data: vec![],
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::EndIslands(sampler),
                        domain,
                        slice: eff_slice,
                        bounds: SoundBounds::new(-0.84375, 0.5625),
                        infallible: true,
                        has_opaque_bound: false,
                    },
                ))
            }
            GraphNode::Noise {
                noise,
                xz_scale,
                y_scale,
                shift_x,
                shift_y,
                shift_z,
            } => {
                let (zero_x, zero_y, zero_z) = {
                    let is_lit_pos_zero = |fid: FunctionId| {
                        matches!(
                            self.compiler.graph().definition(fid),
                            Ok(Definition::Node(GraphNode::Constant(v))) if v.to_bits() == 0
                        )
                    };
                    (
                        is_lit_pos_zero(shift_x),
                        is_lit_pos_zero(shift_y),
                        is_lit_pos_zero(shift_z),
                    )
                };
                let [min_r, max_r] = self.compiler.graph().noise_definition(noise)?.range();
                let bounds = if xz_scale.is_finite() && y_scale.is_finite() {
                    SoundBounds::new(min_r, max_r)
                } else {
                    SoundBounds::Unknown
                };
                if zero_x && zero_y && zero_z {
                    let mut axes = 0u8;
                    if xz_scale != 0.0 {
                        axes |= 5;
                    }
                    if y_scale != 0.0 {
                        axes |= 2;
                    }
                    let eff_slice = canonical_slice(slice, axes);
                    let domain = ValueDomain::from_axes(axes & unfixed_axes(eff_slice));
                    self.emit_unshifted_noise(
                        noise, xz_scale, y_scale, 1.0, false, domain, eff_slice, bounds,
                    )
                } else {
                    let sx = self.lower(shift_x, slice)?;
                    let sz = self.lower(shift_z, slice)?;
                    let sy = if zero_y {
                        None
                    } else {
                        Some(self.lower(shift_y, slice)?)
                    };
                    let noise_idx = self.intern_noise(noise)?;
                    let mut axes = if xz_scale == 0.0 { 0u8 } else { 5u8 };
                    if y_scale != 0.0 {
                        axes |= 2;
                    }
                    axes |= self.instrs[sx.0 as usize].domain.axes_mask();
                    axes |= self.instrs[sz.0 as usize].domain.axes_mask();
                    if let Some(yr) = sy {
                        axes |= self.instrs[yr.0 as usize].domain.axes_mask();
                    }
                    let eff_slice = canonical_slice(slice, axes);
                    let domain = ValueDomain::from_axes(axes & unfixed_axes(eff_slice));
                    let mut infallible = self.instrs[sx.0 as usize].infallible
                        && self.instrs[sz.0 as usize].infallible;
                    let mut has_opaque = self.instrs[sx.0 as usize].has_opaque_bound
                        || self.instrs[sz.0 as usize].has_opaque_bound;
                    if let Some(yr) = sy {
                        infallible &= self.instrs[yr.0 as usize].infallible;
                        has_opaque |= self.instrs[yr.0 as usize].has_opaque_bound;
                    }
                    let key = CseKey {
                        tag: 6,
                        slice: eff_slice,
                        data: vec![
                            u64::from(noise_idx),
                            xz_scale.to_bits(),
                            y_scale.to_bits(),
                            u64::from(sx.0),
                            sy.map_or(u64::MAX, |r| u64::from(r.0)),
                            u64::from(sz.0),
                        ],
                    };
                    Ok(self.emit(
                        Some(key),
                        RawInstr {
                            op: RawOp::ShiftedNoise {
                                noise_idx,
                                xz_scale,
                                y_scale,
                                shift_x: sx,
                                shift_y: sy,
                                shift_z: sz,
                            },
                            domain,
                            slice: eff_slice,
                            bounds,
                            infallible,
                            has_opaque_bound: has_opaque,
                        },
                    ))
                }
            }
            GraphNode::OffsetNoise { noise, kind } => {
                let [min_r, max_r] = self.compiler.graph().noise_definition(noise)?.range();
                let raw_bounds = SoundBounds::new(min_r, max_r);
                let scaled_bounds = SoundBounds::from_interval(
                    Interval::new(min_r, max_r)
                        .ok()
                        .map_or(Interval::NAI, |iv| {
                            iv.multiply_range(Interval::exact(4.0).unwrap())
                        }),
                );
                match kind {
                    ShiftNoiseKind::ShiftB => {
                        let eff_slice = canonical_slice(slice, 5);
                        let domain = ValueDomain::from_axes(5 & unfixed_axes(eff_slice));
                        self.emit_unshifted_noise(
                            noise,
                            0.25,
                            0.25,
                            4.0,
                            true,
                            domain,
                            eff_slice,
                            scaled_bounds,
                        )
                    }
                    ShiftNoiseKind::ShiftA => {
                        let eff_slice = canonical_slice(slice, 5);
                        let domain = ValueDomain::from_axes(5 & unfixed_axes(eff_slice));
                        let base = self.emit_unshifted_noise(
                            noise, 0.25, 0.0, 1.0, false, domain, eff_slice, raw_bounds,
                        )?;
                        Ok(self.emit_unary(UnaryOp::Multiply(4.0), base))
                    }
                    ShiftNoiseKind::Shift => {
                        let domain = ValueDomain::from_axes(unfixed_axes(slice));
                        let base = self.emit_unshifted_noise(
                            noise, 0.25, 0.25, 1.0, false, domain, slice, raw_bounds,
                        )?;
                        Ok(self.emit_unary(UnaryOp::Multiply(4.0), base))
                    }
                }
            }
            GraphNode::BlendedNoise(def) => {
                let compiled = self.get_blended(def)?;
                let domain = ValueDomain::from_axes(unfixed_axes(slice));
                let bounds = def
                    .range()
                    .ok()
                    .map_or(SoundBounds::Unknown, SoundBounds::from_interval);
                let key = CseKey {
                    tag: 7,
                    slice,
                    data: vec![
                        def.xz_scale.to_bits(),
                        def.y_scale.to_bits(),
                        def.xz_factor.to_bits(),
                        def.y_factor.to_bits(),
                        def.smear_scale_multiplier.to_bits(),
                    ],
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::BlendedNoise(compiled),
                        domain,
                        slice,
                        bounds,
                        infallible: true,
                        has_opaque_bound: false,
                    },
                ))
            }
            GraphNode::Unary { kind, input } => {
                let inp = self.lower(input, slice)?;
                Ok(self.emit_unary(kind.operation(), inp))
            }
            GraphNode::Clamp { input, min, max } => {
                let inp = self.lower(input, slice)?;
                Ok(self.emit_unary(UnaryOp::Clamp { min, max }, inp))
            }
            GraphNode::Binary { kind, left, right } => self.lower_binary(kind, left, right, slice),
            GraphNode::Round {
                mode,
                input,
                multiple,
            } => {
                let inp = self.lower(input, slice)?;
                let is_lit_one = matches!(
                    self.compiler.graph().definition(multiple),
                    Ok(Definition::Node(GraphNode::Constant(v))) if *v == 1.0
                );
                let mult = if is_lit_one {
                    None
                } else {
                    Some(self.lower(multiple, slice)?)
                };
                if let Some((v, _)) = self.const_value(inp) {
                    match mult {
                        None => return Ok(self.emit_const(mode.integer(v), false)),
                        Some(m_reg) => {
                            if let Some((m_val, _)) = self.const_value(m_reg) {
                                return Ok(self.emit_const(mode.apply(v, m_val), false));
                            }
                        }
                    }
                }
                let inp_i = &self.instrs[inp.0 as usize];
                let (domain, infallible, has_opaque) = match mult {
                    None => (inp_i.domain, inp_i.infallible, inp_i.has_opaque_bound),
                    Some(m_reg) => {
                        let mi = &self.instrs[m_reg.0 as usize];
                        (
                            inp_i.domain.join(mi.domain),
                            inp_i.infallible && mi.infallible,
                            inp_i.has_opaque_bound || mi.has_opaque_bound,
                        )
                    }
                };
                let key = CseKey {
                    tag: 10,
                    slice,
                    data: vec![
                        mode as u64,
                        u64::from(inp.0),
                        mult.map_or(u64::MAX, |r| u64::from(r.0)),
                    ],
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::Round {
                            mode,
                            input: inp,
                            multiple: mult,
                        },
                        domain,
                        slice,
                        bounds: SoundBounds::Unknown,
                        infallible,
                        has_opaque_bound: has_opaque,
                    },
                ))
            }
            GraphNode::Power { base, exponent } => {
                let lit_base = match self.compiler.graph().definition(base)? {
                    Definition::Node(GraphNode::Constant(v)) => Some(*v),
                    _ => None,
                };
                let lit_exp = match self.compiler.graph().definition(exponent)? {
                    Definition::Node(GraphNode::Constant(v)) => Some(*v),
                    _ => None,
                };
                if let Some(b_val) = lit_base {
                    let exp_reg = self.lower(exponent, slice)?;
                    return Ok(self.emit_unary(UnaryOp::PowerBase(f64::from(b_val)), exp_reg));
                }
                if let Some(e_val) = lit_exp {
                    let base_reg = self.lower(base, slice)?;
                    let pos = match e_val.abs() {
                        0.5 => self.emit_unary(UnaryOp::Sqrt, base_reg),
                        1.0 => base_reg,
                        2.0 => self.emit_unary(UnaryOp::Square, base_reg),
                        3.0 => self.emit_unary(UnaryOp::Cube, base_reg),
                        _ => {
                            return Ok(
                                self.emit_unary(UnaryOp::PowerExponent(f64::from(e_val)), base_reg)
                            );
                        }
                    };
                    return Ok(if e_val < 0.0 {
                        self.emit_unary(UnaryOp::Reciprocal, pos)
                    } else {
                        pos
                    });
                }
                let b_reg = self.lower(base, slice)?;
                let e_reg = self.lower(exponent, slice)?;
                let bi = &self.instrs[b_reg.0 as usize];
                let ei = &self.instrs[e_reg.0 as usize];
                if let (Some((bv, _)), Some((ev, _))) =
                    (self.const_value(b_reg), self.const_value(e_reg))
                {
                    let res =
                        crate::density::arithmetic::java_power(f64::from(bv), f64::from(ev)) as f32;
                    return Ok(self.emit_const(res, false));
                }
                let domain = bi.domain.join(ei.domain);
                let infallible = bi.infallible && ei.infallible;
                let has_opaque = bi.has_opaque_bound || ei.has_opaque_bound;
                let key = CseKey {
                    tag: 11,
                    slice,
                    data: vec![u64::from(b_reg.0), u64::from(e_reg.0)],
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::Power {
                            base: b_reg,
                            exponent: e_reg,
                        },
                        domain,
                        slice,
                        bounds: SoundBounds::Unknown,
                        infallible,
                        has_opaque_bound: has_opaque,
                    },
                ))
            }
            GraphNode::Choice {
                input,
                min,
                max,
                inside,
                outside,
            } => {
                // Lower selector first so guard placement sees selector < branches!
                let inp = self.lower(input, slice)?;
                let inp_bounds = self.instrs[inp.0 as usize].bounds;
                let inp_infallible = self.instrs[inp.0 as usize].infallible;
                let inp_opaque = self.instrs[inp.0 as usize].has_opaque_bound;

                // Static interval dead-branch pruning!
                if let SoundBounds::Finite { lo, hi } = inp_bounds
                    && min.is_finite()
                    && max.is_finite()
                    && inp_infallible
                    && !inp_opaque
                {
                    if lo >= min && hi < max {
                        let ins = self.lower(inside, slice)?;
                        self.pruned_branches += 1;
                        return Ok(ins);
                    }
                    if hi < min || lo >= max {
                        let out = self.lower(outside, slice)?;
                        self.pruned_branches += 1;
                        return Ok(out);
                    }
                }
                let ins = self.lower(inside, slice)?;
                let out = self.lower(outside, slice)?;
                if ins == out && inp_infallible && !inp_opaque {
                    self.pruned_branches += 1;
                    return Ok(ins);
                }
                if let (Some((a, _)), Some((b, _))) = (self.const_value(ins), self.const_value(out))
                {
                    return Ok(self.emit_unary(
                        UnaryOp::ConstantRangeChoice {
                            min_inclusive: min,
                            max_exclusive: max,
                            inside: a,
                            outside: b,
                        },
                        inp,
                    ));
                }
                let ii = &self.instrs[inp.0 as usize];
                let ti = &self.instrs[ins.0 as usize];
                let fi = &self.instrs[out.0 as usize];
                let domain = ii.domain.join(ti.domain).join(fi.domain);
                let bounds = eval_choice_bounds(ii.bounds, min, max, ti.bounds, fi.bounds);
                let infallible = ii.infallible && ti.infallible && fi.infallible;
                let has_opaque = ii.has_opaque_bound || ti.has_opaque_bound || fi.has_opaque_bound;
                let key = CseKey {
                    tag: 12,
                    slice,
                    data: vec![
                        u64::from(inp.0),
                        u64::from(min.to_bits()),
                        u64::from(max.to_bits()),
                        u64::from(ins.0),
                        u64::from(out.0),
                    ],
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::Choice {
                            input: inp,
                            min,
                            max,
                            inside: ins,
                            outside: out,
                        },
                        domain,
                        slice,
                        bounds,
                        infallible,
                        has_opaque_bound: has_opaque,
                    },
                ))
            }
            GraphNode::Lerp {
                alpha,
                first,
                second,
            } => {
                // Lower alpha first so guards and dead-branch pruning fire immediately!
                let a = self.lower(alpha, slice)?;
                let a_info = &self.instrs[a.0 as usize];
                let a_bounds = a_info.bounds;
                let a_infallible = a_info.infallible;
                let a_opaque = a_info.has_opaque_bound;
                if let SoundBounds::Finite { lo, hi } = a_bounds
                    && a_infallible
                    && !a_opaque
                {
                    if lo == 0.0 && hi == 0.0 {
                        let f_reg = self.lower(first, slice)?;
                        self.pruned_branches += 1;
                        return Ok(f_reg);
                    }
                    if lo == 1.0 && hi == 1.0 {
                        let s_reg = self.lower(second, slice)?;
                        self.pruned_branches += 1;
                        return Ok(s_reg);
                    }
                }
                let f_reg = self.lower(first, slice)?;
                let s_reg = self.lower(second, slice)?;
                if let (Some((av, _)), Some((fv, _)), Some((sv, _))) = (
                    self.const_value(a),
                    self.const_value(f_reg),
                    self.const_value(s_reg),
                ) {
                    let v = if av == 0.0 {
                        fv
                    } else if av == 1.0 {
                        sv
                    } else {
                        fv + av * (sv - fv)
                    };
                    return Ok(self.emit_const(v, false));
                }
                let ai = &self.instrs[a.0 as usize];
                let fi = &self.instrs[f_reg.0 as usize];
                let si = &self.instrs[s_reg.0 as usize];
                let domain = ai.domain.join(fi.domain).join(si.domain);
                let bounds = eval_lerp_bounds(ai.bounds, fi.bounds, si.bounds);
                let infallible = ai.infallible && fi.infallible && si.infallible;
                let has_opaque = ai.has_opaque_bound || fi.has_opaque_bound || si.has_opaque_bound;
                let key = CseKey {
                    tag: 13,
                    slice,
                    data: vec![u64::from(a.0), u64::from(f_reg.0), u64::from(s_reg.0)],
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::Lerp {
                            alpha: a,
                            first: f_reg,
                            second: s_reg,
                        },
                        domain,
                        slice,
                        bounds,
                        infallible,
                        has_opaque_bound: has_opaque,
                    },
                ))
            }
            GraphNode::IntervalSelect {
                input,
                thresholds,
                branches,
            } => {
                let inp = self.lower(input, slice)?;
                let inp_bounds = self.instrs[inp.0 as usize].bounds;
                let inp_infallible = self.instrs[inp.0 as usize].infallible;
                let inp_opaque = self.instrs[inp.0 as usize].has_opaque_bound;
                if inp_infallible
                    && !inp_opaque
                    && let Some(idx) = unique_interval_branch(inp_bounds, &thresholds)
                {
                    let branch_reg = self.lower(branches[idx], slice)?;
                    self.pruned_branches += branches.len() - 1;
                    return Ok(branch_reg);
                }
                let mut branch_regs = Vec::with_capacity(branches.len());
                let mut domain = self.instrs[inp.0 as usize].domain;
                let mut infallible = inp_infallible;
                let mut has_opaque = inp_opaque;
                let mut bounds: Option<SoundBounds> = None;
                for &b_id in &branches {
                    let br = self.lower(b_id, slice)?;
                    let bi = &self.instrs[br.0 as usize];
                    domain = domain.join(bi.domain);
                    infallible &= bi.infallible;
                    has_opaque |= bi.has_opaque_bound;
                    bounds = Some(match bounds {
                        None => bi.bounds,
                        Some(acc) => acc.join(bi.bounds),
                    });
                    branch_regs.push(br);
                }
                let mut key_data = Vec::with_capacity(2 + thresholds.len() + branch_regs.len());
                key_data.push(u64::from(inp.0));
                key_data.push(thresholds.len() as u64);
                key_data.extend(thresholds.iter().map(|v| u64::from(v.to_bits())));
                key_data.extend(branch_regs.iter().map(|r| u64::from(r.0)));
                let key = CseKey {
                    tag: 14,
                    slice,
                    data: key_data,
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::IntervalSelect {
                            input: inp,
                            thresholds,
                            branches: branch_regs.into_boxed_slice(),
                        },
                        domain,
                        slice,
                        bounds: bounds.unwrap_or(SoundBounds::Unknown),
                        infallible,
                        has_opaque_bound: has_opaque,
                    },
                ))
            }
            GraphNode::Spline(spline) => {
                if let CubicSpline::Constant(v) = spline {
                    return Ok(self.emit_const(v, false));
                }
                let mut coord_map: HashMap<Reg, u16> = HashMap::new();
                let mut coord_regs: Vec<Reg> = Vec::new();
                let mut nodes: Vec<FlatSplineNode> = Vec::new();
                let mut points: Vec<FlatSplinePoint> = Vec::new();
                let root = self.flatten_spline(
                    &spline,
                    slice,
                    &mut coord_map,
                    &mut coord_regs,
                    &mut nodes,
                    &mut points,
                )?;
                let mut domain = ValueDomain::Scalar;
                let mut infallible = true;
                let mut has_opaque = false;
                for &cr in &coord_regs {
                    let ci = &self.instrs[cr.0 as usize];
                    domain = domain.join(ci.domain);
                    infallible &= ci.infallible;
                    has_opaque |= ci.has_opaque_bound;
                }
                let flat = Arc::new(FlatSpline {
                    root,
                    nodes: nodes.into_boxed_slice(),
                    points: points.into_boxed_slice(),
                });
                let bounds = if coord_regs
                    .iter()
                    .all(|r| matches!(self.instrs[r.0 as usize].bounds, SoundBounds::Finite { .. }))
                {
                    spline
                        .try_range(&mut |fid| self.compiler.graph().range(fid))
                        .ok()
                        .map_or(SoundBounds::Unknown, SoundBounds::from_interval)
                } else {
                    SoundBounds::Unknown
                };
                let mut key_data =
                    vec![crate::density::graph::DensityGraph::function_index(id) as u64];
                key_data.extend(coord_regs.iter().map(|r| u64::from(r.0)));
                let key = CseKey {
                    tag: 15,
                    slice,
                    data: key_data,
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::Spline {
                            spline: flat,
                            coord_regs: coord_regs.into_boxed_slice(),
                        },
                        domain,
                        slice,
                        bounds,
                        infallible,
                        has_opaque_bound: has_opaque,
                    },
                ))
            }
            GraphNode::Interpolated { input, xz, y } => {
                let tree_input = self.compiler.compile_raw(input)?;
                let pointwise_input = crate::density::is_pointwise(&tree_input);
                let input_program = Arc::new(compile_from_optimized(
                    self.compiler,
                    &[input],
                    vec![tree_input],
                )?);
                let cell_size = [xz, y, xz];
                let inverse = cell_size.map(|s| 1.0 / s as f32);
                let identity = Some((
                    self.compiler.instance_id(),
                    crate::density::graph::DensityGraph::function_index(id),
                ));
                let domain = ValueDomain::from_axes(unfixed_axes(slice));
                let inner_plan = if self.specialize_default_fields {
                    &input_program.fast_plan
                } else {
                    &input_program.general_plan
                };
                let inner_out = &inner_plan.instrs[inner_plan.outputs[0].0 as usize];
                let infallible = inner_plan.eligible && inner_out.infallible;
                let has_opaque = !inner_plan.eligible;
                // Trilinear interpolation is a convex combination up to tiny rounding;
                // keep static bounds conservative unless inner output is exact constant.
                let bounds = match inner_out.bounds {
                    SoundBounds::Finite { lo, hi } if lo == hi => inner_out.bounds,
                    _ => SoundBounds::Unknown,
                };
                let key = CseKey {
                    tag: 16,
                    slice,
                    data: vec![
                        crate::density::graph::DensityGraph::function_index(input) as u64,
                        u64::from(xz as u32),
                        u64::from(y as u32),
                    ],
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::Interpolated {
                            input_program,
                            cell_size,
                            inverse,
                            pointwise_input,
                            identity,
                        },
                        domain,
                        slice,
                        bounds,
                        infallible,
                        has_opaque_bound: has_opaque,
                    },
                ))
            }
            GraphNode::Surface {
                density,
                upper,
                lower,
                height,
            } => {
                let mut upper_slice = slice;
                upper_slice[1] = Some(0);
                let upper_reg = self.lower(upper, upper_slice)?;
                let density_sampler = self.compiler.compile_raw(density)?;
                let upper_sampler = self.compiler.compile_raw(upper)?;
                let search = Arc::new(FindTopSurfaceSampler::new(
                    density_sampler,
                    upper_sampler,
                    lower,
                    height,
                )?);
                let eff_slice = [slice[0], Some(0), slice[2]];
                let domain = ValueDomain::from_axes(5 & unfixed_axes(eff_slice));
                let key = CseKey {
                    tag: 17,
                    slice: eff_slice,
                    data: vec![
                        crate::density::graph::DensityGraph::function_index(density) as u64,
                        u64::from(upper_reg.0),
                        u64::from(lower as u32),
                        u64::from(height as u32),
                    ],
                };
                Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::Surface {
                            search,
                            upper: upper_reg,
                        },
                        domain,
                        slice: eff_slice,
                        bounds: SoundBounds::Unknown,
                        infallible: false,
                        has_opaque_bound: self.instrs[upper_reg.0 as usize].has_opaque_bound,
                    },
                ))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_unshifted_noise(
        &mut self,
        noise_id: crate::density::graph::NoiseId,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
        transposed_xz: bool,
        domain: ValueDomain,
        slice: [Option<i32>; 3],
        bounds: SoundBounds,
    ) -> Result<Reg, CompileError> {
        let sampler = self.compiler.get_noise_sampler(noise_id)?;
        let n_idx = crate::density::graph::DensityGraph::noise_index(noise_id);
        let key = CseKey {
            tag: 5,
            slice,
            data: vec![
                n_idx as u64,
                xz_scale.to_bits(),
                y_scale.to_bits(),
                u64::from(amplitude.to_bits()),
                u64::from(transposed_xz),
            ],
        };
        if let Some(&existing) = self.cse.get(&key) {
            self.cse_hits += 1;
            return Ok(existing);
        }
        let op = match flatten_noise(&*sampler) {
            Some(flat) => {
                let octaves = flat
                    .into_vec()
                    .into_iter()
                    .map(|oct| {
                        let eff_xz_scale = xz_scale * oct.frequency;
                        let eff_y_scale = y_scale * oct.frequency;
                        let eff_amplitude = amplitude * oct.amplitude;
                        RawOctave {
                            octave: oct,
                            eff_xz_scale,
                            eff_y_scale,
                            eff_amplitude,
                        }
                    })
                    .collect();
                RawOp::FlatNoise {
                    octaves,
                    transposed_xz,
                }
            }
            None => RawOp::DynamicNoise {
                noise: sampler,
                xz_scale,
                y_scale,
                amplitude,
                transposed_xz,
            },
        };
        Ok(self.emit(
            Some(key),
            RawInstr {
                op,
                domain,
                slice,
                bounds,
                infallible: true,
                has_opaque_bound: false,
            },
        ))
    }

    fn emit_unary(&mut self, op: UnaryOp, input: Reg) -> Reg {
        let inp = &self.instrs[input.0 as usize];
        let domain = inp.domain;
        let slice = inp.slice;
        let inp_bounds = inp.bounds;
        let infallible = inp.infallible;
        let has_opaque = inp.has_opaque_bound;

        if let Some((v, _)) = self.const_value(input) {
            return self.emit_const(op.apply(v, true), false);
        }
        // Sound interval-driven simplifications (bit-exact!).
        if let SoundBounds::Finite { lo, hi } = inp_bounds {
            match op {
                UnaryOp::Clamp { min, max } if min.is_finite() && max.is_finite() && min <= max => {
                    if lo >= max {
                        self.pruned_branches += 1;
                        return self.emit_const(max, false);
                    }
                    if hi <= min {
                        self.pruned_branches += 1;
                        return self.emit_const(min, false);
                    }
                    if lo > min && hi < max {
                        return input;
                    }
                }
                UnaryOp::LeakyRelu(factor) if factor.is_finite() => {
                    if lo > 0.0 {
                        return input;
                    }
                    if hi <= 0.0 {
                        return self.emit_unary(UnaryOp::Multiply(factor), input);
                    }
                }
                UnaryOp::Abs if lo > 0.0 => return input,
                UnaryOp::Add(c) if c == 0.0 && (lo > 0.0 || hi < 0.0) => return input,
                UnaryOp::Multiply(1.0) => return input,
                UnaryOp::ConstantRangeChoice {
                    min_inclusive,
                    max_exclusive,
                    inside,
                    outside,
                } if min_inclusive.is_finite() && max_exclusive.is_finite() => {
                    if lo >= min_inclusive && hi < max_exclusive {
                        self.pruned_branches += 1;
                        return self.emit_const(inside, false);
                    }
                    if hi < min_inclusive || lo >= max_exclusive {
                        self.pruned_branches += 1;
                        return self.emit_const(outside, false);
                    }
                }
                _ => {}
            }
        }
        let bounds = eval_unary_bounds(op, inp_bounds);
        let key = CseKey {
            tag: 8,
            slice,
            data: unary_key(op, input),
        };
        self.emit(
            Some(key),
            RawInstr {
                op: RawOp::Unary { op, input },
                domain,
                slice,
                bounds,
                infallible,
                has_opaque_bound: has_opaque,
            },
        )
    }

    fn lower_binary(
        &mut self,
        kind: GraphBinary,
        left_id: FunctionId,
        right_id: FunctionId,
        slice: [Option<i32>; 3],
    ) -> Result<Reg, CompileError> {
        let left = self.lower(left_id, slice)?;
        let right = self.lower(right_id, slice)?;
        let li = &self.instrs[left.0 as usize];
        let ri = &self.instrs[right.0 as usize];
        let l_bounds = li.bounds;
        let r_bounds = ri.bounds;
        let l_inf = li.infallible;
        let r_inf = ri.infallible;
        let l_op = li.has_opaque_bound;
        let r_op = ri.has_opaque_bound;

        // Vanilla range elimination for Minimum / Maximum (strict inequality).
        if matches!(kind, GraphBinary::Minimum | GraphBinary::Maximum) {
            let a = self.compiler.graph().range(left_id)?;
            let b = self.compiler.graph().range(right_id)?;
            if (kind == GraphBinary::Minimum && a.max() < b.min())
                || (kind == GraphBinary::Maximum && a.min() > b.max())
            {
                self.pruned_branches += 1;
                return Ok(left);
            }
            if (kind == GraphBinary::Minimum && b.max() < a.min())
                || (kind == GraphBinary::Maximum && b.min() > a.max())
            {
                self.pruned_branches += 1;
                return Ok(right);
            }
            if let (
                SoundBounds::Finite { lo: a0, hi: a1 },
                SoundBounds::Finite { lo: b0, hi: b1 },
            ) = (l_bounds, r_bounds)
            {
                if l_inf
                    && r_inf
                    && !l_op
                    && !r_op
                    && ((kind == GraphBinary::Minimum && a1 < b0)
                        || (kind == GraphBinary::Maximum && a0 > b1))
                {
                    self.pruned_branches += 1;
                    return Ok(left);
                }
                if l_inf
                    && r_inf
                    && !l_op
                    && !r_op
                    && ((kind == GraphBinary::Minimum && b1 < a0)
                        || (kind == GraphBinary::Maximum && b0 > a1))
                {
                    self.pruned_branches += 1;
                    return Ok(right);
                }
            }
        }

        // Constant left / constant right specializations (preserving literal
        // reciprocal multiplication from `DensityCompiler::compile_binary`).
        if let Some((lv, _)) = self.const_value(left) {
            let uop = match kind {
                GraphBinary::Add => UnaryOp::Add(lv),
                GraphBinary::Subtract => UnaryOp::SubtractFrom(lv),
                GraphBinary::Multiply => UnaryOp::Multiply(lv),
                GraphBinary::Divide => UnaryOp::DivideInto(lv),
                GraphBinary::Minimum => UnaryOp::Minimum(lv),
                GraphBinary::Maximum => UnaryOp::Maximum(lv),
            };
            return Ok(self.emit_unary(uop, right));
        }
        if let Some((rv, r_literal)) = self.const_value(right) {
            if kind == GraphBinary::Divide && !r_literal && rv != 1.0 && rv != -1.0 {
                // Non-literal folded divisor: keep exact IEEE-754 `x / rv`.
                let bounds = eval_binary_bounds(BinaryOp::Divide, l_bounds, r_bounds);
                let domain = self.instrs[left.0 as usize].domain;
                let key = CseKey {
                    tag: 18,
                    slice,
                    data: vec![u64::from(left.0), u64::from(rv.to_bits())],
                };
                return Ok(self.emit(
                    Some(key),
                    RawInstr {
                        op: RawOp::DivideByConst {
                            input: left,
                            divisor: rv,
                        },
                        domain,
                        slice,
                        bounds,
                        infallible: l_inf,
                        has_opaque_bound: l_op,
                    },
                ));
            }
            let uop = match kind {
                GraphBinary::Add => UnaryOp::Add(rv),
                GraphBinary::Subtract => UnaryOp::Add(-rv),
                GraphBinary::Multiply => UnaryOp::Multiply(rv),
                GraphBinary::Divide => UnaryOp::Multiply(1.0 / rv),
                GraphBinary::Minimum => UnaryOp::Minimum(rv),
                GraphBinary::Maximum => UnaryOp::Maximum(rv),
            };
            return Ok(self.emit_unary(uop, left));
        }

        let op = match kind {
            GraphBinary::Add => BinaryOp::Add,
            GraphBinary::Subtract => BinaryOp::Subtract,
            GraphBinary::Multiply => BinaryOp::Multiply,
            GraphBinary::Divide => BinaryOp::Divide,
            GraphBinary::Minimum => BinaryOp::Minimum {
                right_min: self.compiler.graph().range(right_id)?.min(),
            },
            GraphBinary::Maximum => BinaryOp::Maximum {
                right_max: self.compiler.graph().range(right_id)?.max(),
            },
        };
        let domain = self.instrs[left.0 as usize]
            .domain
            .join(self.instrs[right.0 as usize].domain);
        let bounds = eval_binary_bounds(op, l_bounds, r_bounds);
        let key = CseKey {
            tag: 9,
            slice,
            data: vec![kind as u64, u64::from(left.0), u64::from(right.0)],
        };
        Ok(self.emit(
            Some(key),
            RawInstr {
                op: RawOp::Binary { op, left, right },
                domain,
                slice,
                bounds,
                infallible: l_inf && r_inf,
                has_opaque_bound: l_op || r_op,
            },
        ))
    }

    fn flatten_spline(
        &mut self,
        spline: &CubicSpline<FunctionId>,
        slice: [Option<i32>; 3],
        coord_map: &mut HashMap<Reg, u16>,
        coord_regs: &mut Vec<Reg>,
        nodes: &mut Vec<FlatSplineNode>,
        points: &mut Vec<FlatSplinePoint>,
    ) -> Result<FlatSplineValue, CompileError> {
        match spline {
            CubicSpline::Constant(v) => Ok(FlatSplineValue::Constant(*v)),
            CubicSpline::Multipoint(mp) => {
                let reg = self.lower(mp.coordinate, slice)?;
                let coord_slot = match coord_map.get(&reg) {
                    Some(&slot) => slot,
                    None => {
                        let slot = coord_regs.len() as u16;
                        coord_regs.push(reg);
                        coord_map.insert(reg, slot);
                        slot
                    }
                };
                // Flatten child point values first so `points` slice for this node is contiguous.
                let mut local_points = Vec::with_capacity(mp.points.len());
                for pt in &mp.points {
                    let val = self
                        .flatten_spline(&pt.value, slice, coord_map, coord_regs, nodes, points)?;
                    local_points.push(FlatSplinePoint {
                        location: pt.location,
                        derivative: pt.derivative,
                        value: val,
                    });
                }
                let points_start = points.len() as u32;
                let points_len = local_points.len() as u32;
                points.extend(local_points);
                let node_idx = nodes.len() as u32;
                nodes.push(FlatSplineNode {
                    coord_slot,
                    points_start,
                    points_len,
                });
                Ok(FlatSplineValue::Node(node_idx))
            }
        }
    }
}

/// Complete 6-pass compiler pipeline producing one [`CompiledPlan`].
fn build_plan(
    compiler: &mut DensityCompiler,
    optimized_roots: &[FunctionId],
    specialize_default_fields: bool,
) -> Result<CompiledPlan, CompileError> {
    // Pass 1: Multi-root topological lowering + CSE + static constant/interval folding.
    let mut lowerer = Lowerer::new(compiler, specialize_default_fields);
    let mut raw_outputs = Vec::with_capacity(optimized_roots.len());
    for &root in optimized_roots {
        raw_outputs.push(lowerer.lower(root, [None; 3])?);
    }
    let cse_hits = lowerer.cse_hits;
    let pruned_branches = lowerer.pruned_branches;
    let eligible = !lowerer.has_opaque_bound && !lowerer.has_zero_period_gradient;
    let noises = lowerer.noises.into_boxed_slice();

    // Pass 2: Dead code elimination (keep only instructions reachable from outputs).
    let (live_instrs, live_outputs) = compact_dead_code(lowerer.instrs, raw_outputs);

    // Pass 3: Cross-noise octave deduplication.
    let (oct_instrs, oct_outputs, octaves, deduped_octaves) =
        deduplicate_octaves(live_instrs, live_outputs);

    // Pass 4: Branch/Cache guard analysis + expansion into concrete `IrInstr`s.
    let (guarded_instrs, guarded_outputs, guard_count) =
        expand_guards_and_caches(oct_instrs, oct_outputs);

    // Pass 4.5: Sethi-Ullman register-pressure scheduling (evaluates heavier
    //           `Full3D` subtrees first while preserving data, guard, and
    //           effectful/fallible ordering).
    let (mut guarded_instrs, final_outputs) =
        schedule_min_register_pressure(guarded_instrs, guarded_outputs, guard_count);

    // Pass 5: Linear-scan liveness analysis + per-domain register-pool allocation
    //         with bidirectional in-place coalescing.
    let pool_counts = allocate_register_pool(&mut guarded_instrs, &final_outputs);

    // Pass 6: Direct-to-output aliasing for `Full3D` output slots (zero-copy,
    //         zero intermediate Full3D scratch allocation!).
    let mut full3d_slot_to_output = vec![None; pool_counts[ValueDomain::Full3D as usize]];
    for (out_idx, &root_reg) in final_outputs.iter().enumerate() {
        let info = &guarded_instrs[root_reg.0 as usize];
        if info.domain == ValueDomain::Full3D {
            let slot = info.slot as usize;
            if full3d_slot_to_output[slot].is_none() {
                full3d_slot_to_output[slot] = Some(out_idx);
            }
        }
    }

    let has_gradient = guarded_instrs
        .iter()
        .any(|i| matches!(i.op, IrOp::Gradient(_)));
    let has_branch = guarded_instrs.iter().any(|i| {
        matches!(
            i.op,
            IrOp::Choice { .. } | IrOp::Lerp { .. } | IrOp::IntervalSelect { .. }
        )
    });

    let stats = PlanStats {
        instruction_count: guarded_instrs.len(),
        cse_hits,
        pruned_branches,
        deduped_octaves,
        guard_count,
        pool_slots: pool_counts,
    };

    Ok(CompiledPlan {
        instrs: guarded_instrs.into_boxed_slice(),
        outputs: final_outputs.into_boxed_slice(),
        pool_counts,
        full3d_slot_to_output: full3d_slot_to_output.into_boxed_slice(),
        guard_count,
        noises,
        octaves: octaves.into_boxed_slice(),
        has_dynamic_pruning_candidates: has_gradient && has_branch,
        eligible,
        stats,
    })
}

/// Pass 2: backward reachability DCE + topological compaction.
fn compact_dead_code(instrs: Vec<RawInstr>, outputs: Vec<Reg>) -> (Vec<RawInstr>, Vec<Reg>) {
    let n = instrs.len();
    let mut live = vec![false; n];
    for &r in &outputs {
        live[r.0 as usize] = true;
    }
    for i in (0..n).rev() {
        if live[i] {
            instrs[i].op.for_each_input(|r| live[r.0 as usize] = true);
        }
    }
    let mut remap = vec![Reg(0); n];
    let mut compacted = Vec::with_capacity(n);
    for (i, mut instr) in instrs.into_iter().enumerate() {
        if !live[i] {
            continue;
        }
        let new_reg = Reg(compacted.len() as u32);
        remap[i] = new_reg;
        instr.op.remap_inputs(&remap);
        compacted.push(instr);
    }
    let new_outputs = outputs.into_iter().map(|r| remap[r.0 as usize]).collect();
    (compacted, new_outputs)
}

/// Mid-IR after octave deduplication (before guard/cache expansion).
#[derive(Clone, Debug)]
struct OctInstr {
    op: OctOp,
    domain: ValueDomain,
    slice: [Option<i32>; 3],
    bounds: SoundBounds,
    infallible: bool,
    has_opaque_bound: bool,
}

#[derive(Clone, Debug)]
enum OctOp {
    SharedOctave {
        octave_idx: u32,
        eff_xz_scale: f64,
        eff_y_scale: f64,
        transposed_xz: bool,
    },
    FlatNoise {
        steps: Box<[NoiseOctaveStep]>,
        transposed_xz: bool,
    },
    Cache {
        cache_id: usize,
        input: Reg,
    },
    Direct(IrOp),
}

impl OctOp {
    fn for_each_input(&self, mut f: impl FnMut(Reg)) {
        match self {
            Self::SharedOctave { .. } => {}
            Self::FlatNoise { steps, .. } => {
                for step in steps.iter() {
                    if let NoiseOctaveStep::Shared { raw_reg, .. } = *step {
                        f(raw_reg);
                    }
                }
            }
            Self::Cache { input, .. } => f(*input),
            Self::Direct(op) => for_each_ir_input(op, f),
        }
    }
}

/// Pass 3: Deduplicate identical concrete `(GradientTable, eff_xz, eff_y,
/// fudge_y_scale, transposed_xz, slice)` octaves across all live `FlatNoise`
/// instructions.
fn deduplicate_octaves(
    instrs: Vec<RawInstr>,
    outputs: Vec<Reg>,
) -> (Vec<OctInstr>, Vec<Reg>, Vec<FlatPerlinOctave>, usize) {
    // 1. Count occurrences of each concrete octave key across live `FlatNoise` ops.
    let mut counts: HashMap<SharedOctaveKey, Vec<(FlatPerlinOctave, usize)>> = HashMap::new();
    for instr in &instrs {
        if instr.domain == ValueDomain::Full3D
            && (instr.slice[0].is_some() || instr.slice[2].is_some())
        {
            continue;
        }
        if let RawOp::FlatNoise {
            octaves,
            transposed_xz,
        } = &instr.op
        {
            for ro in octaves {
                let key = SharedOctaveKey {
                    eval: ro.octave.eval_key(ro.eff_xz_scale, ro.eff_y_scale),
                    transposed_xz: *transposed_xz,
                    slice: instr.slice,
                };
                let bucket = counts.entry(key).or_default();
                if let Some((_, c)) = bucket.iter_mut().find(|(o, _)| o.same_table(&ro.octave)) {
                    *c += 1;
                } else {
                    bucket.push((ro.octave.clone(), 1));
                }
            }
        }
    }

    let mut flat_octaves: Vec<FlatPerlinOctave> = Vec::new();
    let mut shared_emitted: HashMap<SharedOctaveKey, Vec<(FlatPerlinOctave, Reg)>> = HashMap::new();
    let mut deduped_octaves = 0usize;
    let mut out_instrs: Vec<OctInstr> = Vec::with_capacity(instrs.len());
    let mut remap = vec![Reg(0); instrs.len()];

    for (old_idx, instr) in instrs.into_iter().enumerate() {
        let domain = instr.domain;
        let slice = instr.slice;
        let bounds = instr.bounds;
        let infallible = instr.infallible;
        let has_opaque_bound = instr.has_opaque_bound;

        let op = match instr.op {
            RawOp::FlatNoise {
                octaves,
                transposed_xz,
            } => {
                let mut steps = Vec::with_capacity(octaves.len());
                let allow_dedup =
                    !(domain == ValueDomain::Full3D && (slice[0].is_some() || slice[2].is_some()));
                for ro in octaves {
                    let key = SharedOctaveKey {
                        eval: ro.octave.eval_key(ro.eff_xz_scale, ro.eff_y_scale),
                        transposed_xz,
                        slice,
                    };
                    let use_count = if allow_dedup {
                        counts
                            .get(&key)
                            .and_then(|b| b.iter().find(|(o, _)| o.same_table(&ro.octave)))
                            .map_or(1, |(_, c)| *c)
                    } else {
                        1
                    };
                    if use_count >= 2 {
                        let bucket = shared_emitted.entry(key).or_default();
                        let raw_reg = if let Some((_, reg)) =
                            bucket.iter().find(|(o, _)| o.same_table(&ro.octave))
                        {
                            deduped_octaves += 1;
                            *reg
                        } else {
                            let octave_idx = flat_octaves.len() as u32;
                            flat_octaves.push(ro.octave.clone());
                            let reg = Reg(out_instrs.len() as u32);
                            out_instrs.push(OctInstr {
                                op: OctOp::SharedOctave {
                                    octave_idx,
                                    eff_xz_scale: ro.eff_xz_scale,
                                    eff_y_scale: ro.eff_y_scale,
                                    transposed_xz,
                                },
                                domain,
                                slice,
                                bounds: SoundBounds::Unknown,
                                infallible: true,
                                has_opaque_bound: false,
                            });
                            bucket.push((ro.octave, reg));
                            reg
                        };
                        steps.push(NoiseOctaveStep::Shared {
                            raw_reg,
                            eff_amplitude: ro.eff_amplitude,
                        });
                    } else {
                        let octave_idx = flat_octaves.len() as u32;
                        flat_octaves.push(ro.octave);
                        steps.push(NoiseOctaveStep::Inline {
                            octave_idx,
                            eff_xz_scale: ro.eff_xz_scale,
                            eff_y_scale: ro.eff_y_scale,
                            eff_amplitude: ro.eff_amplitude,
                        });
                    }
                }
                OctOp::FlatNoise {
                    steps: steps.into_boxed_slice(),
                    transposed_xz,
                }
            }
            RawOp::Cache { cache_id, input } => OctOp::Cache {
                cache_id,
                input: remap[input.0 as usize],
            },
            other => {
                let mut ir_op = raw_to_direct_ir(other);
                remap_ir_inputs(&mut ir_op, &remap);
                OctOp::Direct(ir_op)
            }
        };
        let new_reg = Reg(out_instrs.len() as u32);
        remap[old_idx] = new_reg;
        out_instrs.push(OctInstr {
            op,
            domain,
            slice,
            bounds,
            infallible,
            has_opaque_bound,
        });
    }

    let new_outputs = outputs.into_iter().map(|r| remap[r.0 as usize]).collect();
    (out_instrs, new_outputs, flat_octaves, deduped_octaves)
}

fn raw_to_direct_ir(op: RawOp) -> IrOp {
    match op {
        RawOp::Constant { value, .. } => IrOp::Constant(value),
        RawOp::Gradient(g) => IrOp::Gradient(g),
        RawOp::DistanceToPoint { point, metric } => IrOp::DistanceToPoint { point, metric },
        RawOp::EndIslands(e) => IrOp::EndIslands(e),
        RawOp::DynamicNoise {
            noise,
            xz_scale,
            y_scale,
            amplitude,
            transposed_xz,
        } => IrOp::DynamicNoise {
            noise,
            xz_scale,
            y_scale,
            amplitude,
            transposed_xz,
        },
        RawOp::ShiftedNoise {
            noise_idx,
            xz_scale,
            y_scale,
            shift_x,
            shift_y,
            shift_z,
        } => IrOp::ShiftedNoise {
            noise_idx,
            xz_scale,
            y_scale,
            shift_x,
            shift_y,
            shift_z,
        },
        RawOp::BlendedNoise(b) => IrOp::BlendedNoise(b),
        RawOp::Unary { op, input } => IrOp::Unary { op, input },
        RawOp::DivideByConst { input, divisor } => IrOp::DivideByConst { input, divisor },
        RawOp::Binary { op, left, right } => IrOp::Binary { op, left, right },
        RawOp::Round {
            mode,
            input,
            multiple,
        } => IrOp::Round {
            mode,
            input,
            multiple,
        },
        RawOp::Power { base, exponent } => IrOp::Power { base, exponent },
        RawOp::Choice {
            input,
            min,
            max,
            inside,
            outside,
        } => IrOp::Choice {
            input,
            min,
            max,
            inside,
            outside,
            inside_guard: None,
            outside_guard: None,
        },
        RawOp::Lerp {
            alpha,
            first,
            second,
        } => IrOp::Lerp {
            alpha,
            first,
            second,
            first_guard: None,
            second_guard: None,
        },
        RawOp::IntervalSelect {
            input,
            thresholds,
            branches,
        } => {
            let len = branches.len();
            IrOp::IntervalSelect {
                input,
                thresholds,
                branches,
                branch_guards: vec![None; len].into_boxed_slice(),
            }
        }
        RawOp::Spline { spline, coord_regs } => IrOp::Spline { spline, coord_regs },
        RawOp::Interpolated {
            input_program,
            cell_size,
            inverse,
            pointwise_input,
            identity,
        } => IrOp::Interpolated {
            input_program,
            cell_size,
            inverse,
            pointwise_input,
            identity,
        },
        RawOp::Surface { search, upper } => IrOp::Surface { search, upper },
        RawOp::WorldField(f) => IrOp::WorldField(f),
        RawOp::BlendDensity { input } => IrOp::BlendDensity { input },
        RawOp::Bound(s) => IrOp::Bound(s),
        RawOp::FlatNoise { .. } | RawOp::Cache { .. } => unreachable!("handled before direct map"),
    }
}

/// Pass 4: Expand `Cache` into `CacheProbe`/`CacheCommit` with miss guards, and
/// attach branch guards to exclusively-dominated `Choice`, `Lerp`, and
/// `IntervalSelect` subgraphs so dead branches are skipped in O(1) at runtime
/// and pointwise `FlatNoise`/`BlendedNoise` receive Y-needed demand masks.
fn expand_guards_and_caches(
    instrs: Vec<OctInstr>,
    outputs: Vec<Reg>,
) -> (Vec<IrInstr>, Vec<Reg>, usize) {
    let n = instrs.len();
    let is_output: Vec<bool> = {
        let mut flags = vec![false; n];
        for &r in &outputs {
            flags[r.0 as usize] = true;
        }
        flags
    };

    // Consumer list per instruction.
    let mut consumers: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (idx, instr) in instrs.iter().enumerate() {
        instr
            .op
            .for_each_input(|r| consumers[r.0 as usize].push(idx));
    }

    let mut guard_of: Vec<Option<GuardId>> = vec![None; n];
    let mut allow_y_mask: Vec<bool> = vec![false; n];
    let mut next_guard: u32 = 0;

    // Extra instructions to insert BEFORE index `k` (e.g., `CacheProbe`) or
    // AFTER index `k` (e.g., `EvalChoiceGuards`, `EvalLerpGuards`).
    #[derive(Clone)]
    struct PendingProbe {
        cache_idx: usize,
        cache_id: usize,
        miss_guard: GuardId,
        domain: ValueDomain,
        slice: [Option<i32>; 3],
        outer_guard: Option<GuardId>,
    }
    #[derive(Clone)]
    enum PendingEvalGuard {
        Choice {
            input_old: usize,
            min: f32,
            max: f32,
            inside_guard: Option<GuardId>,
            outside_guard: Option<GuardId>,
            parent_guard: Option<GuardId>,
        },
        Lerp {
            alpha_old: usize,
            first_guard: Option<GuardId>,
            second_guard: Option<GuardId>,
            parent_guard: Option<GuardId>,
        },
        Interval {
            input_old: usize,
            thresholds: Arc<[f32]>,
            branch_guards: Box<[Option<GuardId>]>,
            parent_guard: Option<GuardId>,
        },
    }

    let mut insert_before: Vec<Vec<PendingProbe>> = vec![Vec::new(); n];
    let mut insert_after: Vec<Vec<PendingEvalGuard>> = vec![Vec::new(); n];

    // Choice/Lerp/Interval guard metadata recorded per original instruction index.
    let mut choice_guards: HashMap<usize, (Option<GuardId>, Option<GuardId>)> = HashMap::new();
    let mut lerp_guards: HashMap<usize, (Option<GuardId>, Option<GuardId>)> = HashMap::new();
    let mut interval_guards: HashMap<usize, Box<[Option<GuardId>]>> = HashMap::new();
    let mut cache_guards: HashMap<usize, GuardId> = HashMap::new();

    // Helper: find instructions `u > barrier` whose ALL consumers are exclusively
    // inside `branch_root`'s subgraph terminating at `owner` (not shared with
    // outputs or other branches/inputs of `owner`).
    let find_exclusive = |owner: usize,
                          branch_root: usize,
                          barrier: usize,
                          disallowed: &[usize],
                          parent_guard: Option<GuardId>,
                          guard_of: &[Option<GuardId>]|
     -> Vec<usize> {
        if branch_root <= barrier
            || is_output[branch_root]
            || disallowed.contains(&branch_root)
            || guard_of[branch_root] != parent_guard
            || !instrs[branch_root].infallible
            || instrs[branch_root].has_opaque_bound
        {
            return Vec::new();
        }
        // Reject if `branch_root` is consumed by anything other than `owner` or
        // consumed multiple times by `owner` (e.g. both `input` and `inside`).
        if consumers[branch_root].len() != 1 || consumers[branch_root][0] != owner {
            return Vec::new();
        }
        let mut set: HashSet<usize> = HashSet::new();
        let mut work = vec![branch_root];
        set.insert(branch_root);
        // Fixed-point backward walk: add predecessors whose EVERY consumer is in `set`.
        while let Some(u) = work.pop() {
            let mut preds = Vec::new();
            instrs[u].op.for_each_input(|r| preds.push(r.0 as usize));
            for p in preds {
                if p <= barrier
                    || is_output[p]
                    || disallowed.contains(&p)
                    || set.contains(&p)
                    || guard_of[p] != parent_guard
                    || !instrs[p].infallible
                    || instrs[p].has_opaque_bound
                {
                    continue;
                }
                if consumers[p].iter().all(|c| set.contains(c)) {
                    set.insert(p);
                    work.push(p);
                }
            }
        }
        let mut result: Vec<usize> = set.into_iter().collect();
        result.sort_unstable();
        result
    };

    // Walk in reverse topological order (outermost selectors first) so outer
    // guards win cleanly over nested inner selectors.
    for idx in (0..n).rev() {
        let parent_guard = guard_of[idx];
        match &instrs[idx].op {
            OctOp::Direct(IrOp::Choice {
                input,
                min,
                max,
                inside,
                outside,
                ..
            }) => {
                if !instrs[idx].infallible || instrs[idx].has_opaque_bound {
                    continue;
                }
                let inp = input.0 as usize;
                let ins = inside.0 as usize;
                let out = outside.0 as usize;
                let ins_excl = find_exclusive(idx, ins, inp, &[inp, out], parent_guard, &guard_of);
                let out_excl = find_exclusive(idx, out, inp, &[inp, ins], parent_guard, &guard_of);
                let g_in = if !ins_excl.is_empty() && has_non_trivial_work(&instrs, &ins_excl) {
                    let g = GuardId(next_guard);
                    next_guard += 1;
                    let can_mask = is_y_mask_safe(&instrs, &ins_excl);
                    for &u in &ins_excl {
                        guard_of[u] = Some(g);
                        allow_y_mask[u] = can_mask;
                    }
                    Some(g)
                } else {
                    None
                };
                let g_out = if !out_excl.is_empty() && has_non_trivial_work(&instrs, &out_excl) {
                    let g = GuardId(next_guard);
                    next_guard += 1;
                    let can_mask = is_y_mask_safe(&instrs, &out_excl);
                    for &u in &out_excl {
                        guard_of[u] = Some(g);
                        allow_y_mask[u] = can_mask;
                    }
                    Some(g)
                } else {
                    None
                };
                if g_in.is_some() || g_out.is_some() {
                    choice_guards.insert(idx, (g_in, g_out));
                    insert_after[inp].push(PendingEvalGuard::Choice {
                        input_old: inp,
                        min: *min,
                        max: *max,
                        inside_guard: g_in,
                        outside_guard: g_out,
                        parent_guard,
                    });
                }
            }
            OctOp::Direct(IrOp::Lerp {
                alpha,
                first,
                second,
                ..
            }) => {
                if !instrs[idx].infallible || instrs[idx].has_opaque_bound {
                    continue;
                }
                let a = alpha.0 as usize;
                let f = first.0 as usize;
                let s = second.0 as usize;
                let f_excl = find_exclusive(idx, f, a, &[a, s], parent_guard, &guard_of);
                let s_excl = find_exclusive(idx, s, a, &[a, f], parent_guard, &guard_of);
                let g_first = if !f_excl.is_empty() && has_non_trivial_work(&instrs, &f_excl) {
                    let g = GuardId(next_guard);
                    next_guard += 1;
                    let can_mask = is_y_mask_safe(&instrs, &f_excl);
                    for &u in &f_excl {
                        guard_of[u] = Some(g);
                        allow_y_mask[u] = can_mask;
                    }
                    Some(g)
                } else {
                    None
                };
                let g_second = if !s_excl.is_empty() && has_non_trivial_work(&instrs, &s_excl) {
                    let g = GuardId(next_guard);
                    next_guard += 1;
                    let can_mask = is_y_mask_safe(&instrs, &s_excl);
                    for &u in &s_excl {
                        guard_of[u] = Some(g);
                        allow_y_mask[u] = can_mask;
                    }
                    Some(g)
                } else {
                    None
                };
                if g_first.is_some() || g_second.is_some() {
                    lerp_guards.insert(idx, (g_first, g_second));
                    insert_after[a].push(PendingEvalGuard::Lerp {
                        alpha_old: a,
                        first_guard: g_first,
                        second_guard: g_second,
                        parent_guard,
                    });
                }
            }
            OctOp::Direct(IrOp::IntervalSelect {
                input,
                thresholds,
                branches,
                ..
            }) => {
                if !instrs[idx].infallible || instrs[idx].has_opaque_bound {
                    continue;
                }
                let inp = input.0 as usize;
                let mut guards = vec![None; branches.len()];
                let mut any = false;
                for (bi, &b_reg) in branches.iter().enumerate() {
                    let b = b_reg.0 as usize;
                    let mut dis: Vec<usize> = vec![inp];
                    for (oj, &ob) in branches.iter().enumerate() {
                        if oj != bi {
                            dis.push(ob.0 as usize);
                        }
                    }
                    let excl = find_exclusive(idx, b, inp, &dis, parent_guard, &guard_of);
                    if !excl.is_empty() && has_non_trivial_work(&instrs, &excl) {
                        let g = GuardId(next_guard);
                        next_guard += 1;
                        let can_mask = is_y_mask_safe(&instrs, &excl);
                        for &u in &excl {
                            guard_of[u] = Some(g);
                            allow_y_mask[u] = can_mask;
                        }
                        guards[bi] = Some(g);
                        any = true;
                    }
                }
                if any {
                    let boxed = guards.into_boxed_slice();
                    interval_guards.insert(idx, boxed.clone());
                    insert_after[inp].push(PendingEvalGuard::Interval {
                        input_old: inp,
                        thresholds: Arc::clone(thresholds),
                        branch_guards: boxed,
                        parent_guard,
                    });
                }
            }
            OctOp::Cache { cache_id, input } => {
                let g = GuardId(next_guard);
                next_guard += 1;
                cache_guards.insert(idx, g);
                let inner = input.0 as usize;
                // Only guard inner producer instructions that aren't already under
                // another guard and are exclusively used by this cache.
                let excl = if guard_of[idx].is_none() {
                    find_exclusive_cache(idx, inner, &instrs, &consumers, &is_output, &guard_of)
                } else {
                    Vec::new()
                };
                let probe_pos = excl.first().copied().unwrap_or(idx);
                for &u in &excl {
                    guard_of[u] = Some(g);
                    allow_y_mask[u] = false;
                }
                insert_before[probe_pos].push(PendingProbe {
                    cache_idx: idx,
                    cache_id: *cache_id,
                    miss_guard: g,
                    domain: instrs[idx].domain,
                    slice: instrs[idx].slice,
                    outer_guard: parent_guard,
                });
            }
            _ => {}
        }
    }

    // Emit final concrete `IrInstr` sequence in topological order.
    let mut final_instrs: Vec<IrInstr> = Vec::with_capacity(n + next_guard as usize);
    let mut remap: Vec<Reg> = vec![Reg(0); n];
    let mut probe_reg_of: HashMap<usize, Reg> = HashMap::new();

    for (old_idx, instr) in instrs.into_iter().enumerate() {
        for probe in &insert_before[old_idx] {
            let preg = Reg(final_instrs.len() as u32);
            probe_reg_of.insert(probe.cache_idx, preg);
            final_instrs.push(IrInstr {
                op: IrOp::CacheProbe {
                    cache_id: probe.cache_id,
                    miss_guard: probe.miss_guard,
                },
                domain: probe.domain,
                slice: probe.slice,
                slot: 0,
                bounds: SoundBounds::Unknown,
                guard: probe.outer_guard,
                allow_y_mask: false,
                infallible: true,
            });
        }

        let op = match instr.op {
            OctOp::SharedOctave {
                octave_idx,
                eff_xz_scale,
                eff_y_scale,
                transposed_xz,
            } => IrOp::SharedOctave {
                octave_idx,
                eff_xz_scale,
                eff_y_scale,
                transposed_xz,
            },
            OctOp::FlatNoise {
                mut steps,
                transposed_xz,
            } => {
                for step in steps.iter_mut() {
                    if let NoiseOctaveStep::Shared { raw_reg, .. } = step {
                        *raw_reg = remap[raw_reg.0 as usize];
                    }
                }
                IrOp::FlatNoise {
                    steps,
                    transposed_xz,
                }
            }
            OctOp::Cache { cache_id, input } => {
                let miss_guard = cache_guards[&old_idx];
                let probe_reg = probe_reg_of[&old_idx];
                IrOp::CacheCommit {
                    cache_id,
                    probe_reg,
                    input: remap[input.0 as usize],
                    miss_guard,
                }
            }
            OctOp::Direct(mut direct) => {
                remap_ir_inputs(&mut direct, &remap);
                match &mut direct {
                    IrOp::Choice {
                        inside_guard,
                        outside_guard,
                        ..
                    } => {
                        if let Some(&(g_in, g_out)) = choice_guards.get(&old_idx) {
                            *inside_guard = g_in;
                            *outside_guard = g_out;
                        }
                    }
                    IrOp::Lerp {
                        first_guard,
                        second_guard,
                        ..
                    } => {
                        if let Some(&(g_f, g_s)) = lerp_guards.get(&old_idx) {
                            *first_guard = g_f;
                            *second_guard = g_s;
                        }
                    }
                    IrOp::IntervalSelect { branch_guards, .. } => {
                        if let Some(gs) = interval_guards.get(&old_idx) {
                            *branch_guards = gs.clone();
                        }
                    }
                    _ => {}
                }
                direct
            }
        };

        let new_reg = Reg(final_instrs.len() as u32);
        remap[old_idx] = new_reg;
        final_instrs.push(IrInstr {
            op,
            domain: instr.domain,
            slice: instr.slice,
            slot: 0,
            bounds: instr.bounds,
            guard: guard_of[old_idx],
            allow_y_mask: allow_y_mask[old_idx],
            infallible: instr.infallible,
        });

        for eval_g in &insert_after[old_idx] {
            let (op, parent_guard) = match eval_g {
                PendingEvalGuard::Choice {
                    input_old,
                    min,
                    max,
                    inside_guard,
                    outside_guard,
                    parent_guard,
                } => (
                    IrOp::EvalChoiceGuards {
                        input: remap[*input_old],
                        min: *min,
                        max: *max,
                        inside_guard: *inside_guard,
                        outside_guard: *outside_guard,
                    },
                    *parent_guard,
                ),
                PendingEvalGuard::Lerp {
                    alpha_old,
                    first_guard,
                    second_guard,
                    parent_guard,
                } => (
                    IrOp::EvalLerpGuards {
                        alpha: remap[*alpha_old],
                        first_guard: *first_guard,
                        second_guard: *second_guard,
                    },
                    *parent_guard,
                ),
                PendingEvalGuard::Interval {
                    input_old,
                    thresholds,
                    branch_guards,
                    parent_guard,
                } => (
                    IrOp::EvalIntervalGuards {
                        input: remap[*input_old],
                        thresholds: Arc::clone(thresholds),
                        branch_guards: branch_guards.clone(),
                    },
                    *parent_guard,
                ),
            };
            final_instrs.push(IrInstr {
                op,
                domain: ValueDomain::Scalar,
                slice: [None; 3],
                slot: 0,
                bounds: SoundBounds::Unknown,
                guard: parent_guard,
                allow_y_mask: false,
                infallible: true,
            });
        }
    }

    let final_outputs = outputs.into_iter().map(|r| remap[r.0 as usize]).collect();
    (final_instrs, final_outputs, next_guard as usize)
}

fn find_exclusive_cache(
    owner: usize,
    inner: usize,
    instrs: &[OctInstr],
    consumers: &[Vec<usize>],
    is_output: &[bool],
    guard_of: &[Option<GuardId>],
) -> Vec<usize> {
    if is_output[inner] || guard_of[inner].is_some() || consumers[inner] != [owner] {
        return Vec::new();
    }
    let mut set: HashSet<usize> = HashSet::new();
    let mut work = vec![inner];
    set.insert(inner);
    while let Some(u) = work.pop() {
        let mut preds = Vec::new();
        instrs[u].op.for_each_input(|r| preds.push(r.0 as usize));
        for p in preds {
            if is_output[p] || set.contains(&p) || guard_of[p].is_some() {
                continue;
            }
            if consumers[p].iter().all(|c| set.contains(c)) {
                set.insert(p);
                work.push(p);
            }
        }
    }
    let mut result: Vec<usize> = set.into_iter().collect();
    result.sort_unstable();
    result
}

fn has_non_trivial_work(instrs: &[OctInstr], group: &[usize]) -> bool {
    group.iter().any(|&u| {
        !matches!(
            instrs[u].op,
            OctOp::Direct(IrOp::Constant(_) | IrOp::Gradient(_))
        )
    })
}

/// True when every instruction in `group` is strictly pointwise in Y (no
/// `Cache`, `Interpolated`, `Surface`, or non-Full3D slice boundary) so per-Y
/// demand masks can safely skip unrequested Ys.
fn is_y_mask_safe(instrs: &[OctInstr], group: &[usize]) -> bool {
    group.iter().all(|&u| {
        !matches!(
            instrs[u].op,
            OctOp::Cache { .. } | OctOp::Direct(IrOp::Interpolated { .. } | IrOp::Surface { .. })
        )
    })
}

/// Pass 4.5: Sethi-Ullman top-down post-order DFS scheduler minimizing peak
/// live `Full3D` register count. Every edge `u -> v` satisfies `u < v` in the
/// input topological order, so the dependency graph is strictly acyclic and
/// preserves all data dependencies, guard producer ordering, and exact relative
/// ordering of effectful/fallible instructions.
fn schedule_min_register_pressure(
    instrs: Vec<IrInstr>,
    outputs: Vec<Reg>,
    guard_count: usize,
) -> (Vec<IrInstr>, Vec<Reg>) {
    let n = instrs.len();
    if n <= 2 {
        return (instrs, outputs);
    }

    let mut guard_producer = vec![None::<usize>; guard_count];
    for (i, instr) in instrs.iter().enumerate() {
        match &instr.op {
            IrOp::EvalChoiceGuards {
                inside_guard,
                outside_guard,
                ..
            } => {
                if let Some(g) = *inside_guard {
                    guard_producer[g.0 as usize] = Some(i);
                }
                if let Some(g) = *outside_guard {
                    guard_producer[g.0 as usize] = Some(i);
                }
            }
            IrOp::EvalLerpGuards {
                first_guard,
                second_guard,
                ..
            } => {
                if let Some(g) = *first_guard {
                    guard_producer[g.0 as usize] = Some(i);
                }
                if let Some(g) = *second_guard {
                    guard_producer[g.0 as usize] = Some(i);
                }
            }
            IrOp::EvalIntervalGuards { branch_guards, .. } => {
                for g in branch_guards.iter().flatten() {
                    guard_producer[g.0 as usize] = Some(i);
                }
            }
            IrOp::CacheProbe { miss_guard, .. } => {
                guard_producer[miss_guard.0 as usize] = Some(i);
            }
            _ => {}
        }
    }

    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut use_count = vec![0usize; n];
    let mut prev_effectful: Option<usize> = None;

    for (i, instr) in instrs.iter().enumerate() {
        for_each_ir_input(&instr.op, |r| {
            let u = r.0 as usize;
            if !preds[i].contains(&u) {
                preds[i].push(u);
                use_count[u] += 1;
            }
        });
        if let Some(g) = instr.guard
            && let Some(prod) = guard_producer[g.0 as usize]
            && prod < i
            && !preds[i].contains(&prod)
        {
            preds[i].push(prod);
        }
        match &instr.op {
            IrOp::Choice {
                inside_guard,
                outside_guard,
                ..
            } => {
                for g in [inside_guard, outside_guard].into_iter().flatten() {
                    if let Some(prod) = guard_producer[g.0 as usize]
                        && prod < i
                        && !preds[i].contains(&prod)
                    {
                        preds[i].push(prod);
                    }
                }
            }
            IrOp::Lerp {
                first_guard,
                second_guard,
                ..
            } => {
                for g in [first_guard, second_guard].into_iter().flatten() {
                    if let Some(prod) = guard_producer[g.0 as usize]
                        && prod < i
                        && !preds[i].contains(&prod)
                    {
                        preds[i].push(prod);
                    }
                }
            }
            IrOp::IntervalSelect { branch_guards, .. } => {
                for g in branch_guards.iter().flatten() {
                    if let Some(prod) = guard_producer[g.0 as usize]
                        && prod < i
                        && !preds[i].contains(&prod)
                    {
                        preds[i].push(prod);
                    }
                }
            }
            IrOp::CacheCommit { miss_guard, .. } => {
                if let Some(prod) = guard_producer[miss_guard.0 as usize]
                    && prod < i
                    && !preds[i].contains(&prod)
                {
                    preds[i].push(prod);
                }
            }
            _ => {}
        }
        if is_effectful_ir(&instr.op) {
            if let Some(prev) = prev_effectful
                && !preds[i].contains(&prev)
            {
                preds[i].push(prev);
            }
            prev_effectful = Some(i);
        }
    }

    // Bottom-up Sethi-Ullman register demand for `Full3D` values.
    let mut su = vec![0usize; n];
    let mut child_weights = Vec::new();
    for i in 0..n {
        child_weights.clear();
        for_each_ir_input(&instrs[i].op, |r| {
            let w = su[r.0 as usize];
            if w > 0 {
                child_weights.push(w);
            }
        });
        child_weights.sort_unstable_by(|a, b| b.cmp(a));
        let mut need = 0usize;
        for (k, &w) in child_weights.iter().enumerate() {
            need = need.max(w + k);
        }
        let self_reg = usize::from(instrs[i].domain == ValueDomain::Full3D);
        su[i] = need.max(self_reg);
    }

    // Order each node's predecessors so heavier `Full3D` subtrees (and shared
    // multi-use values on tie) are visited first, minimizing concurrent live
    // `Full3D` buffers. Guard producers stay first because guarded children
    // already depend on them.
    for p in &mut preds {
        p.sort_unstable_by(|&a, &b| {
            su[b]
                .cmp(&su[a])
                .then_with(|| (use_count[b] > 1).cmp(&(use_count[a] > 1)))
                .then_with(|| a.cmp(&b))
        });
    }

    let mut visited = vec![false; n];
    let mut order = Vec::with_capacity(n);
    fn dfs(u: usize, preds: &[Vec<usize>], visited: &mut [bool], order: &mut Vec<usize>) {
        if visited[u] {
            return;
        }
        visited[u] = true;
        for &p in &preds[u] {
            dfs(p, preds, visited, order);
        }
        order.push(u);
    }
    for &r in &outputs {
        dfs(r.0 as usize, &preds, &mut visited, &mut order);
    }
    for i in 0..n {
        dfs(i, &preds, &mut visited, &mut order);
    }

    let mut old_to_new = vec![Reg(0); n];
    for (new_idx, &old_idx) in order.iter().enumerate() {
        old_to_new[old_idx] = Reg(new_idx as u32);
    }

    let mut slots: Vec<Option<IrInstr>> = instrs.into_iter().map(Some).collect();
    let mut new_instrs = Vec::with_capacity(n);
    for &old_idx in &order {
        let mut instr = slots[old_idx].take().unwrap();
        remap_ir_inputs(&mut instr.op, &old_to_new);
        new_instrs.push(instr);
    }
    let new_outputs = outputs
        .into_iter()
        .map(|r| old_to_new[r.0 as usize])
        .collect();
    (new_instrs, new_outputs)
}

fn is_effectful_ir(op: &IrOp) -> bool {
    matches!(
        op,
        IrOp::WorldField(_)
            | IrOp::BlendDensity { .. }
            | IrOp::Interpolated { .. }
            | IrOp::Surface { .. }
            | IrOp::DynamicNoise { .. }
            | IrOp::CacheProbe { .. }
            | IrOp::CacheCommit { .. }
            | IrOp::Round { .. }
            | IrOp::Power { .. }
            | IrOp::EndIslands(_)
    )
}

/// Pass 5: Linear-scan liveness analysis and per-domain register-pool slot
/// assignment with bidirectional in-place coalescing.
fn allocate_register_pool(instrs: &mut [IrInstr], outputs: &[Reg]) -> [usize; ValueDomain::COUNT] {
    let n = instrs.len();
    let mut last_use = vec![0usize; n];
    for (i, instr) in instrs.iter().enumerate() {
        for_each_ir_input(&instr.op, |r| {
            let u = r.0 as usize;
            if i > last_use[u] {
                last_use[u] = i;
            }
        });
    }
    for &r in outputs {
        last_use[r.0 as usize] = n;
    }

    let mut free_slots: [Vec<u32>; ValueDomain::COUNT] = std::array::from_fn(|_| Vec::new());
    let mut next_slot = [0usize; ValueDomain::COUNT];

    for i in 0..n {
        let domain = instrs[i].domain;
        let d_idx = domain as usize;

        // Guard-evaluation instructions produce no value.
        if matches!(
            instrs[i].op,
            IrOp::EvalChoiceGuards { .. }
                | IrOp::EvalLerpGuards { .. }
                | IrOp::EvalIntervalGuards { .. }
        ) {
            instrs[i].slot = 0;
            release_dead_inputs(i, instrs, &last_use, &mut free_slots, None);
            continue;
        }

        // `Scalar` registers get flat indices in `scalar_regs` (no buffer pooling needed).
        if domain == ValueDomain::Scalar {
            let slot = next_slot[d_idx] as u32;
            next_slot[d_idx] += 1;
            instrs[i].slot = slot;
            release_dead_inputs(i, instrs, &last_use, &mut free_slots, None);
            continue;
        }

        // Try in-place coalescing with a dying operand of the same domain.
        let coalesced_input = coalesce_candidates(&instrs[i].op)
            .into_iter()
            .flatten()
            .find(|&cand| {
                let c = cand.0 as usize;
                last_use[c] == i && instrs[c].domain == domain
            });

        let slot = if let Some(cand) = coalesced_input {
            instrs[cand.0 as usize].slot
        } else if let Some(reused) = free_slots[d_idx].pop() {
            reused
        } else {
            let s = next_slot[d_idx] as u32;
            next_slot[d_idx] += 1;
            s
        };
        instrs[i].slot = slot;

        release_dead_inputs(i, instrs, &last_use, &mut free_slots, coalesced_input);

        // If this instruction's result is never read (e.g., unused probe), free immediately.
        if last_use[i] == 0 && !outputs.contains(&Reg(i as u32)) {
            free_slots[d_idx].push(slot);
        }
    }

    next_slot
}

fn coalesce_candidates(op: &IrOp) -> [Option<Reg>; 2] {
    match *op {
        IrOp::Unary { input, .. }
        | IrOp::DivideByConst { input, .. }
        | IrOp::BlendDensity { input }
        | IrOp::Round { input, .. } => [Some(input), None],
        IrOp::Binary { left, right, .. } => [Some(left), Some(right)],
        IrOp::Power { base, .. } => [Some(base), None],
        IrOp::Choice {
            inside, outside, ..
        } => [Some(inside), Some(outside)],
        IrOp::CacheCommit { probe_reg, .. } => [Some(probe_reg), None],
        _ => [None, None],
    }
}

fn release_dead_inputs(
    i: usize,
    instrs: &[IrInstr],
    last_use: &[usize],
    free_slots: &mut [Vec<u32>; ValueDomain::COUNT],
    coalesced: Option<Reg>,
) {
    let mut released: Vec<usize> = Vec::new();
    for_each_ir_input(&instrs[i].op, |r| {
        let u = r.0 as usize;
        if last_use[u] == i && coalesced != Some(r) && !released.contains(&u) {
            let d = instrs[u].domain;
            if d != ValueDomain::Scalar {
                free_slots[d as usize].push(instrs[u].slot);
            }
            released.push(u);
        }
    });
}

pub(crate) fn for_each_ir_input(op: &IrOp, mut f: impl FnMut(Reg)) {
    match op {
        IrOp::Constant(_)
        | IrOp::Gradient(_)
        | IrOp::DistanceToPoint { .. }
        | IrOp::EndIslands(_)
        | IrOp::SharedOctave { .. }
        | IrOp::DynamicNoise { .. }
        | IrOp::BlendedNoise(_)
        | IrOp::Interpolated { .. }
        | IrOp::WorldField(_)
        | IrOp::CacheProbe { .. }
        | IrOp::Bound(_) => {}
        IrOp::FlatNoise { steps, .. } => {
            for step in steps.iter() {
                if let NoiseOctaveStep::Shared { raw_reg, .. } = *step {
                    f(raw_reg);
                }
            }
        }
        IrOp::ShiftedNoise {
            shift_x,
            shift_y,
            shift_z,
            ..
        } => {
            f(*shift_x);
            if let Some(y) = *shift_y {
                f(y);
            }
            f(*shift_z);
        }
        IrOp::Unary { input, .. }
        | IrOp::DivideByConst { input, .. }
        | IrOp::Surface { upper: input, .. }
        | IrOp::BlendDensity { input }
        | IrOp::EvalChoiceGuards { input, .. }
        | IrOp::EvalLerpGuards { alpha: input, .. }
        | IrOp::EvalIntervalGuards { input, .. } => f(*input),
        IrOp::Binary { left, right, .. } => {
            f(*left);
            f(*right);
        }
        IrOp::Round {
            input, multiple, ..
        } => {
            f(*input);
            if let Some(m) = *multiple {
                f(m);
            }
        }
        IrOp::Power { base, exponent } => {
            f(*base);
            f(*exponent);
        }
        IrOp::Choice {
            input,
            inside,
            outside,
            ..
        } => {
            f(*input);
            f(*inside);
            f(*outside);
        }
        IrOp::Lerp {
            alpha,
            first,
            second,
            ..
        } => {
            f(*alpha);
            f(*first);
            f(*second);
        }
        IrOp::IntervalSelect {
            input, branches, ..
        } => {
            f(*input);
            for &b in branches.iter() {
                f(b);
            }
        }
        IrOp::Spline { coord_regs, .. } => {
            for &c in coord_regs.iter() {
                f(c);
            }
        }
        IrOp::CacheCommit {
            probe_reg, input, ..
        } => {
            f(*probe_reg);
            f(*input);
        }
    }
}

fn remap_ir_inputs(op: &mut IrOp, map: &[Reg]) {
    let m = |r: &mut Reg| *r = map[r.0 as usize];
    match op {
        IrOp::Constant(_)
        | IrOp::Gradient(_)
        | IrOp::DistanceToPoint { .. }
        | IrOp::EndIslands(_)
        | IrOp::SharedOctave { .. }
        | IrOp::DynamicNoise { .. }
        | IrOp::BlendedNoise(_)
        | IrOp::Interpolated { .. }
        | IrOp::WorldField(_)
        | IrOp::CacheProbe { .. }
        | IrOp::Bound(_) => {}
        IrOp::FlatNoise { steps, .. } => {
            for step in steps.iter_mut() {
                if let NoiseOctaveStep::Shared { raw_reg, .. } = step {
                    m(raw_reg);
                }
            }
        }
        IrOp::ShiftedNoise {
            shift_x,
            shift_y,
            shift_z,
            ..
        } => {
            m(shift_x);
            if let Some(y) = shift_y {
                m(y);
            }
            m(shift_z);
        }
        IrOp::Unary { input, .. }
        | IrOp::DivideByConst { input, .. }
        | IrOp::Surface { upper: input, .. }
        | IrOp::BlendDensity { input }
        | IrOp::EvalChoiceGuards { input, .. }
        | IrOp::EvalLerpGuards { alpha: input, .. }
        | IrOp::EvalIntervalGuards { input, .. } => m(input),
        IrOp::Binary { left, right, .. } => {
            m(left);
            m(right);
        }
        IrOp::Round {
            input, multiple, ..
        } => {
            m(input);
            if let Some(mul) = multiple {
                m(mul);
            }
        }
        IrOp::Power { base, exponent } => {
            m(base);
            m(exponent);
        }
        IrOp::Choice {
            input,
            inside,
            outside,
            ..
        } => {
            m(input);
            m(inside);
            m(outside);
        }
        IrOp::Lerp {
            alpha,
            first,
            second,
            ..
        } => {
            m(alpha);
            m(first);
            m(second);
        }
        IrOp::IntervalSelect {
            input, branches, ..
        } => {
            m(input);
            for b in branches.iter_mut() {
                m(b);
            }
        }
        IrOp::Spline { coord_regs, .. } => {
            for c in coord_regs.iter_mut() {
                m(c);
            }
        }
        IrOp::CacheCommit {
            probe_reg, input, ..
        } => {
            m(probe_reg);
            m(input);
        }
    }
}

#[inline]
fn unfixed_axes(slice: [Option<i32>; 3]) -> u8 {
    let mut axes = 0u8;
    if slice[0].is_none() {
        axes |= 1;
    }
    if slice[1].is_none() {
        axes |= 2;
    }
    if slice[2].is_none() {
        axes |= 4;
    }
    axes
}

#[inline]
fn canonical_slice(slice: [Option<i32>; 3], axes: u8) -> [Option<i32>; 3] {
    [
        if axes & 1 == 0 { Some(0) } else { slice[0] },
        if axes & 2 == 0 { Some(0) } else { slice[1] },
        if axes & 4 == 0 { Some(0) } else { slice[2] },
    ]
}

#[inline]
fn cache_domain(slice: [Option<i32>; 3], _inner_domain: ValueDomain) -> ValueDomain {
    ValueDomain::from_axes(unfixed_axes(slice))
}

fn unary_key(op: UnaryOp, input: Reg) -> Vec<u64> {
    let f = |v: f32| u64::from(v.to_bits());
    let d = |v: f64| v.to_bits();
    let r = u64::from(input.0);
    match op {
        UnaryOp::Abs => vec![0, r],
        UnaryOp::Negate => vec![1, r],
        UnaryOp::Square => vec![2, r],
        UnaryOp::Cube => vec![3, r],
        UnaryOp::Sqrt => vec![4, r],
        UnaryOp::Log => vec![5, r],
        UnaryOp::PowerBase(v) => vec![6, r, d(v)],
        UnaryOp::PowerExponent(v) => vec![7, r, d(v)],
        UnaryOp::Reciprocal => vec![8, r],
        UnaryOp::Sign => vec![9, r],
        UnaryOp::Squeeze => vec![10, r],
        UnaryOp::LeakyRelu(v) => vec![11, r, f(v)],
        UnaryOp::Add(v) => vec![12, r, f(v)],
        UnaryOp::SubtractFrom(v) => vec![13, r, f(v)],
        UnaryOp::Multiply(v) => vec![14, r, f(v)],
        UnaryOp::DivideInto(v) => vec![15, r, f(v)],
        UnaryOp::Minimum(v) => vec![16, r, f(v)],
        UnaryOp::Maximum(v) => vec![17, r, f(v)],
        UnaryOp::ConstantRangeChoice {
            min_inclusive,
            max_exclusive,
            inside,
            outside,
        } => vec![
            18,
            r,
            f(min_inclusive),
            f(max_exclusive),
            f(inside),
            f(outside),
        ],
        UnaryOp::Clamp { min, max } => vec![19, r, f(min), f(max)],
    }
}

/// Shared sound finite interval arithmetic for both static lowering (`lower.rs`)
/// and dynamic per-volume pruning (`vm.rs`).
pub(crate) fn eval_unary_bounds(op: UnaryOp, input: SoundBounds) -> SoundBounds {
    let SoundBounds::Finite { lo, hi } = input else {
        return SoundBounds::Unknown;
    };
    let Ok(iv) = Interval::new(lo, hi) else {
        return SoundBounds::Unknown;
    };
    match op {
        UnaryOp::Abs => SoundBounds::from_interval(iv.abs()),
        UnaryOp::Negate => SoundBounds::new(-hi, -lo),
        UnaryOp::Square => SoundBounds::from_interval(iv.square()),
        UnaryOp::Cube => SoundBounds::new(lo * lo * lo, hi * hi * hi),
        UnaryOp::Sqrt => {
            if lo >= 0.0 {
                SoundBounds::new((lo as f64).sqrt() as f32, (hi as f64).sqrt() as f32)
            } else {
                SoundBounds::Unknown
            }
        }
        UnaryOp::Log => {
            if lo > 0.0 {
                SoundBounds::new(
                    crate::jmath::log(lo as f64) as f32,
                    crate::jmath::log(hi as f64) as f32,
                )
            } else {
                SoundBounds::Unknown
            }
        }
        UnaryOp::Reciprocal => {
            if lo > 0.0 || hi < 0.0 {
                SoundBounds::new(1.0 / hi, 1.0 / lo)
            } else {
                SoundBounds::Unknown
            }
        }
        UnaryOp::Sign => SoundBounds::from_interval(iv.sign()),
        UnaryOp::Squeeze => iv
            .map_monotonic(|v| op.apply(v, true))
            .ok()
            .map_or(SoundBounds::Unknown, SoundBounds::from_interval),
        UnaryOp::LeakyRelu(factor) if factor.is_finite() => {
            let a = op.apply(lo, true);
            let b = op.apply(hi, true);
            let mut out = SoundBounds::exact(a).join(SoundBounds::exact(b));
            if iv.contains(0.0) {
                out = out.join(SoundBounds::exact(0.0));
            }
            out
        }
        UnaryOp::Add(c) if c.is_finite() => {
            SoundBounds::from_interval(iv.add_range(Interval::exact(c).unwrap()))
        }
        UnaryOp::SubtractFrom(c) if c.is_finite() => {
            SoundBounds::from_interval(Interval::exact(c).unwrap().subtract_range(iv))
        }
        UnaryOp::Multiply(c) if c.is_finite() => {
            SoundBounds::from_interval(iv.multiply_range(Interval::exact(c).unwrap()))
        }
        UnaryOp::DivideInto(c) if c.is_finite() && (lo > 0.0 || hi < 0.0) => {
            SoundBounds::from_interval(Interval::exact(c).unwrap().divide_range(iv))
        }
        UnaryOp::Minimum(c) if c.is_finite() => {
            SoundBounds::from_interval(iv.minimum(Interval::exact(c).unwrap()))
        }
        UnaryOp::Maximum(c) if c.is_finite() => {
            SoundBounds::from_interval(iv.maximum(Interval::exact(c).unwrap()))
        }
        UnaryOp::Clamp { min, max } if min.is_finite() && max.is_finite() && min <= max => iv
            .clamp(min, max)
            .ok()
            .map_or(SoundBounds::Unknown, SoundBounds::from_interval),
        UnaryOp::ConstantRangeChoice {
            min_inclusive,
            max_exclusive,
            inside,
            outside,
        } if min_inclusive.is_finite() && max_exclusive.is_finite() => {
            if lo >= min_inclusive && hi < max_exclusive {
                SoundBounds::exact(inside)
            } else if hi < min_inclusive || lo >= max_exclusive {
                SoundBounds::exact(outside)
            } else {
                SoundBounds::exact(inside).join(SoundBounds::exact(outside))
            }
        }
        _ => SoundBounds::Unknown,
    }
}

pub(crate) fn eval_binary_bounds(
    op: BinaryOp,
    left: SoundBounds,
    right: SoundBounds,
) -> SoundBounds {
    let (SoundBounds::Finite { lo: a0, hi: a1 }, SoundBounds::Finite { lo: b0, hi: b1 }) =
        (left, right)
    else {
        return SoundBounds::Unknown;
    };
    let (Ok(a), Ok(b)) = (Interval::new(a0, a1), Interval::new(b0, b1)) else {
        return SoundBounds::Unknown;
    };
    match op {
        BinaryOp::Add => SoundBounds::from_interval(a.add_range(b)),
        BinaryOp::Subtract => SoundBounds::from_interval(a.subtract_range(b)),
        BinaryOp::Multiply => SoundBounds::from_interval(a.multiply_range(b)),
        BinaryOp::Divide => {
            if b0 > 0.0 || b1 < 0.0 {
                SoundBounds::from_interval(a.divide_range(b))
            } else {
                SoundBounds::Unknown
            }
        }
        BinaryOp::Minimum { .. } => SoundBounds::from_interval(a.minimum(b)),
        BinaryOp::Maximum { .. } => SoundBounds::from_interval(a.maximum(b)),
    }
}

pub(crate) fn eval_choice_bounds(
    input: SoundBounds,
    min: f32,
    max: f32,
    inside: SoundBounds,
    outside: SoundBounds,
) -> SoundBounds {
    if let SoundBounds::Finite { lo, hi } = input
        && min.is_finite()
        && max.is_finite()
    {
        if lo >= min && hi < max {
            return inside;
        }
        if hi < min || lo >= max {
            return outside;
        }
    }
    inside.join(outside)
}

pub(crate) fn eval_lerp_bounds(
    alpha: SoundBounds,
    first: SoundBounds,
    second: SoundBounds,
) -> SoundBounds {
    if let SoundBounds::Finite { lo, hi } = alpha {
        if lo == 0.0 && hi == 0.0 {
            return first;
        }
        if lo == 1.0 && hi == 1.0 {
            return second;
        }
        if let (SoundBounds::Finite { lo: f0, hi: f1 }, SoundBounds::Finite { lo: s0, hi: s1 }) =
            (first, second)
            && let (Ok(a), Ok(f), Ok(s)) = (
                Interval::new(lo, hi),
                Interval::new(f0, f1),
                Interval::new(s0, s1),
            )
        {
            return SoundBounds::from_interval(a.lerp_ranges(f, s));
        }
    }
    SoundBounds::Unknown
}

/// If `input` bounds guarantee a single branch of `IntervalSelect`, return its index.
pub(crate) fn unique_interval_branch(input: SoundBounds, thresholds: &[f32]) -> Option<usize> {
    let SoundBounds::Finite { lo, hi } = input else {
        return None;
    };
    if thresholds.iter().any(|t| !t.is_finite()) {
        return None;
    }
    for (k, &t) in thresholds.iter().enumerate() {
        if hi < t {
            // Confirm `lo >= thresholds[j]` for every earlier threshold `j < k`.
            if thresholds[..k].iter().all(|&prev| lo >= prev) {
                return Some(k);
            }
            return None;
        }
    }
    if thresholds.iter().all(|&t| lo >= t) {
        Some(thresholds.len())
    } else {
        None
    }
}
