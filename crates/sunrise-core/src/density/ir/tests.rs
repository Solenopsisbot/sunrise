//! Exhaustive `to_bits()` parity and compiler-invariant tests for `HYPERION`.

use super::*;
use crate::{
    density::{
        Beardifier, BlendedNoise, CubicSpline, DensityBlender, DistanceMetric, EmptyBlender,
        JigsawJunction, KernelJunction, KernelPiece, RigidPiece, RoundMode, ShiftNoiseKind,
        SplinePoint, StructureBounds, TerrainAdjustment, TerrainKernel, TilingMode, WorldField,
        WorldFields,
        graph::{DensityCompiler, DensityGraph, FunctionId, GraphBinary, GraphNode, GraphUnary},
    },
    geometry::Axis,
    noise::{DensityVolume, NormalNoise},
};
use std::sync::{Arc, Mutex};

fn make_noise(base_octave: i32, amplitudes: &[f64]) -> NormalNoise {
    NormalNoise::create_parity(base_octave, amplitudes).unwrap()
}

/// Build an Overworld-like 8-root router graph exercising shared `Cache`s,
/// `ShiftA`/`ShiftB`, `ShiftedNoise` (2D & 3D), nested 3-level `CubicSpline`s,
/// `BlendedNoise`, Y-gated cave `RangeChoice`s, `Lerp`, `IntervalSelect`,
/// `WorldField::{BlendAlpha, BlendOffset, Beardifier}`, `BlendDensity`,
/// `Interpolated(4, 8)`, and `FindTopSurface`.
fn build_overworld_like_graph() -> (DensityGraph, [FunctionId; 8]) {
    let mut g = DensityGraph::new();
    let n_offset = g
        .register_noise(
            "minecraft:offset".into(),
            make_noise(-3, &[1.0, 1.0, 1.0, 0.0]),
        )
        .unwrap();
    let n_temp = g
        .register_noise(
            "minecraft:temperature".into(),
            make_noise(-10, &[1.5, 0.0, 1.0, 0.0, 0.0, 0.0]),
        )
        .unwrap();
    let n_veg = g
        .register_noise(
            "minecraft:vegetation".into(),
            make_noise(-8, &[1.0, 1.0, 0.0, 0.0, 0.0, 0.0]),
        )
        .unwrap();
    let n_cont = g
        .register_noise(
            "minecraft:continentalness".into(),
            make_noise(-9, &[1.0, 1.0, 2.0, 2.0, 2.0, 1.0, 1.0, 1.0, 1.0]),
        )
        .unwrap();
    let n_erosion = g
        .register_noise(
            "minecraft:erosion".into(),
            make_noise(-9, &[1.0, 1.0, 0.0, 1.0, 1.0]),
        )
        .unwrap();
    let n_ridge = g
        .register_noise(
            "minecraft:ridge".into(),
            make_noise(-7, &[1.0, 2.0, 1.0, 0.0, 0.0, 0.0]),
        )
        .unwrap();
    let n_cave_a = g
        .register_noise(
            "minecraft:spaghetti_3d_1".into(),
            make_noise(-6, &[1.0, 1.0]),
        )
        .unwrap();
    let n_cave_b = g
        .register_noise(
            "minecraft:spaghetti_3d_2".into(),
            make_noise(-6, &[1.0, 0.5]),
        )
        .unwrap();
    let n_noodle = g
        .register_noise("minecraft:noodle".into(), make_noise(-8, &[1.0]))
        .unwrap();

    let zero = g.insert(GraphNode::Constant(0.0)).unwrap();
    let one = g.insert(GraphNode::Constant(1.0)).unwrap();
    let half = g.insert(GraphNode::Constant(0.5)).unwrap();

    // Shared 2D shifts (cached, as in vanilla).
    let raw_sx = g
        .insert(GraphNode::OffsetNoise {
            noise: n_offset,
            kind: ShiftNoiseKind::ShiftA,
        })
        .unwrap();
    let raw_sz = g
        .insert(GraphNode::OffsetNoise {
            noise: n_offset,
            kind: ShiftNoiseKind::ShiftB,
        })
        .unwrap();
    let shift_x = g.insert(GraphNode::Cache(raw_sx)).unwrap();
    let shift_z = g.insert(GraphNode::Cache(raw_sz)).unwrap();

    let shifted_2d = |g: &mut DensityGraph, noise, xz_scale| {
        let n = g
            .insert(GraphNode::Noise {
                noise,
                xz_scale,
                y_scale: 0.0,
                shift_x,
                shift_y: zero,
                shift_z,
            })
            .unwrap();
        g.insert(GraphNode::Cache(n)).unwrap()
    };

    let temperature = shifted_2d(&mut g, n_temp, 0.25);
    let vegetation = shifted_2d(&mut g, n_veg, 0.25);
    let continents = shifted_2d(&mut g, n_cont, 0.25);
    let erosion = shifted_2d(&mut g, n_erosion, 0.25);
    let ridges = shifted_2d(&mut g, n_ridge, 0.25);

    // Nested 3-level terrain offset spline: continents -> erosion -> ridges.
    let ridge_spline = CubicSpline::multipoint(
        ridges,
        vec![
            SplinePoint {
                location: -1.0,
                value: CubicSpline::Constant(-0.3),
                derivative: 0.2,
            },
            SplinePoint {
                location: 0.0,
                value: CubicSpline::Constant(0.15),
                derivative: 0.4,
            },
            SplinePoint {
                location: 1.0,
                value: CubicSpline::Constant(0.6),
                derivative: 0.0,
            },
        ],
    )
    .unwrap();
    let erosion_spline = CubicSpline::multipoint(
        erosion,
        vec![
            SplinePoint {
                location: -0.75,
                value: ridge_spline.clone(),
                derivative: 0.1,
            },
            SplinePoint {
                location: 0.2,
                value: CubicSpline::Constant(0.05),
                derivative: -0.15,
            },
            SplinePoint {
                location: 0.85,
                value: CubicSpline::Constant(-0.2),
                derivative: 0.0,
            },
        ],
    )
    .unwrap();
    let offset_spline_raw = g
        .insert(GraphNode::Spline(
            CubicSpline::multipoint(
                continents,
                vec![
                    SplinePoint {
                        location: -0.6,
                        value: CubicSpline::Constant(-0.45),
                        derivative: 0.0,
                    },
                    SplinePoint {
                        location: -0.1,
                        value: erosion_spline,
                        derivative: 0.25,
                    },
                    SplinePoint {
                        location: 0.5,
                        value: ridge_spline,
                        derivative: 0.0,
                    },
                ],
            )
            .unwrap(),
        ))
        .unwrap();

    // Blend old-world offset via BlendAlpha/BlendOffset (folded away in fast plan!).
    let blend_alpha = g
        .insert(GraphNode::WorldField(WorldField::BlendAlpha))
        .unwrap();
    let blend_offset = g
        .insert(GraphNode::WorldField(WorldField::BlendOffset))
        .unwrap();
    let offset = g
        .insert(GraphNode::Lerp {
            alpha: blend_alpha,
            first: blend_offset,
            second: offset_spline_raw,
        })
        .unwrap();
    let offset_cached = g.insert(GraphNode::Cache(offset)).unwrap();

    // Depth = Y_gradient + offset (2D PlaneXz + 1D ColumnY -> Full3D!).
    let y_grad = g
        .insert(GraphNode::Gradient {
            axis: Axis::Y,
            tiling: TilingMode::ClampToEdge,
            from: -64,
            to: 320,
            low: 1.5,
            high: -1.5,
        })
        .unwrap();
    let depth = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: y_grad,
            right: offset_cached,
        })
        .unwrap();

    // Factor spline blended with 10.0 via BlendAlpha.
    let factor_spline = g
        .insert(GraphNode::Spline(
            CubicSpline::multipoint(
                erosion,
                vec![
                    SplinePoint {
                        location: -0.5,
                        value: CubicSpline::Constant(4.0),
                        derivative: -1.0,
                    },
                    SplinePoint {
                        location: 0.5,
                        value: CubicSpline::Constant(1.5),
                        derivative: 0.0,
                    },
                ],
            )
            .unwrap(),
        ))
        .unwrap();
    let ten = g.insert(GraphNode::Constant(10.0)).unwrap();
    let factor = g
        .insert(GraphNode::Lerp {
            alpha: blend_alpha,
            first: ten,
            second: factor_spline,
        })
        .unwrap();

    // Base 3D terrain: BlendedNoise + quarter_negative(depth * factor).
    let blended = g
        .insert(GraphNode::BlendedNoise(BlendedNoise {
            xz_scale: 0.25,
            y_scale: 0.125,
            xz_factor: 80.0,
            y_factor: 160.0,
            smear_scale_multiplier: 8.0,
        }))
        .unwrap();
    let df = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Multiply,
            left: depth,
            right: factor,
        })
        .unwrap();
    let qn = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::QuarterNegative,
            input: df,
        })
        .unwrap();
    let sloped_cheese_raw = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: blended,
            right: qn,
        })
        .unwrap();
    let sloped_cheese = g.insert(GraphNode::Cache(sloped_cheese_raw)).unwrap();

    // Y-gated cave spaghetti/noodle subgraph (pruned dynamically on sky sections!).
    let raw_y = g
        .insert(GraphNode::Gradient {
            axis: Axis::Y,
            tiling: TilingMode::ClampToEdge,
            from: -64,
            to: 320,
            low: -64.0,
            high: 320.0,
        })
        .unwrap();
    let cave_a = g
        .insert(GraphNode::Noise {
            noise: n_cave_a,
            xz_scale: 1.0,
            y_scale: 1.5,
            shift_x: zero,
            shift_y: zero,
            shift_z: zero,
        })
        .unwrap();
    let cave_b = g
        .insert(GraphNode::Noise {
            noise: n_cave_b,
            xz_scale: 1.0,
            y_scale: 1.0,
            shift_x,
            shift_y: zero,
            shift_z,
        })
        .unwrap();
    let abs_a = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::Abs,
            input: cave_a,
        })
        .unwrap();
    let abs_b = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::Abs,
            input: cave_b,
        })
        .unwrap();
    let spaghetti = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Maximum,
            left: abs_a,
            right: abs_b,
        })
        .unwrap();
    let noodle_raw = g
        .insert(GraphNode::Noise {
            noise: n_noodle,
            xz_scale: 1.0,
            y_scale: 1.0,
            shift_x: zero,
            shift_y: zero,
            shift_z: zero,
        })
        .unwrap();
    let noodle_choice = g
        .insert(GraphNode::Choice {
            input: raw_y,
            min: -60.0,
            max: 48.0,
            inside: noodle_raw,
            outside: one,
        })
        .unwrap();
    let cave_combined = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Minimum,
            left: spaghetti,
            right: noodle_choice,
        })
        .unwrap();
    let caves_gated = g
        .insert(GraphNode::Choice {
            input: raw_y,
            min: -64.0,
            max: 128.0,
            inside: cave_combined,
            outside: one,
        })
        .unwrap();
    let carved = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Minimum,
            left: sloped_cheese,
            right: caves_gated,
        })
        .unwrap();

    // Interpolated(4, 8) + Beardifier + BlendDensity + Squeeze.
    let interp = g
        .insert(GraphNode::Interpolated {
            input: carved,
            xz: 4,
            y: 8,
        })
        .unwrap();
    let beard = g
        .insert(GraphNode::WorldField(WorldField::Beardifier))
        .unwrap();
    let with_beard = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: interp,
            right: beard,
        })
        .unwrap();
    let blended_density = g.insert(GraphNode::BlendDensity(with_beard)).unwrap();
    let final_density = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::Squeeze,
            input: blended_density,
        })
        .unwrap();

    // Preliminary surface using FindTopSurface.
    let upper = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: offset_cached,
            right: half,
        })
        .unwrap();
    let scale_128 = g.insert(GraphNode::Constant(128.0)).unwrap();
    let upper_scaled = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Multiply,
            left: upper,
            right: scale_128,
        })
        .unwrap();
    let surface = g
        .insert(GraphNode::Surface {
            density: depth,
            upper: upper_scaled,
            lower: -64,
            height: 8,
        })
        .unwrap();

    (
        g,
        [
            temperature,
            vegetation,
            continents,
            erosion,
            depth,
            ridges,
            surface,
            final_density,
        ],
    )
}

fn assert_bits_eq(actual: &[f32], expected: &[f32], label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}: length mismatch");
    for (i, (a, e)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(
            a.to_bits(),
            e.to_bits(),
            "{label}: mismatch at index {i}: actual={a:?} ({:#010x}) expected={e:?} ({:#010x})",
            a.to_bits(),
            e.to_bits()
        );
    }
}

/// Evaluate `roots` through the pure tree evaluator (`compile_raw` after
/// `optimize_root`) and through both multi-output `CompiledDensityProgram` and
/// single-output `get_sampler`, asserting bit-for-bit (`to_bits()`) equality.
fn verify_roots_parity(
    graph: &DensityGraph,
    roots: &[FunctionId],
    seed: i64,
    legacy: bool,
    volumes: &[DensityVolume],
    fields: &WorldFields,
    cached: bool,
    label: &str,
) {
    let mut tree_compiler = DensityCompiler::new_seeded(graph.clone(), seed, legacy);
    let tree_samplers: Vec<Arc<dyn DensitySampler>> = roots
        .iter()
        .map(|&id| {
            let opt = tree_compiler.optimize_root(id).unwrap();
            tree_compiler.compile_raw(opt).unwrap()
        })
        .collect();

    let mut ir_compiler = DensityCompiler::new_seeded(graph.clone(), seed, legacy);
    let program = ir_compiler.compile_program(roots).unwrap();
    let single_samplers: Vec<Arc<dyn DensitySampler>> = roots
        .iter()
        .map(|&id| ir_compiler.get_sampler(id).unwrap())
        .collect();

    assert_eq!(
        ir_compiler.cache_count(),
        tree_compiler.cache_count(),
        "{label}: cache_count diverged"
    );

    let make_ctx = || {
        let ctx = if cached {
            SamplerContext::cached()
        } else {
            SamplerContext::default()
        };
        ctx.with_world_fields(fields.clone())
    };

    for &volume in volumes {
        let len = volume.size();
        // 1. Reference tree outputs.
        let mut tree_ctx = make_ctx();
        let mut expected: Vec<Vec<f32>> = vec![vec![0.0; len]; roots.len()];
        for (s, buf) in tree_samplers.iter().zip(&mut expected) {
            s.sample_volume(&mut tree_ctx, buf, volume).unwrap();
        }

        // 2. Multi-output HYPERION program.
        let mut ir_ctx = make_ctx();
        let mut multi_actual: Vec<Vec<f32>> = vec![vec![0.0; len]; roots.len()];
        {
            let mut slices: Vec<&mut [f32]> =
                multi_actual.iter_mut().map(|v| v.as_mut_slice()).collect();
            program
                .eval_volume(&mut ir_ctx, volume, &mut slices)
                .unwrap();
        }
        for (ri, (act, exp)) in multi_actual.iter().zip(&expected).enumerate() {
            assert_bits_eq(
                act,
                exp,
                &format!("{label} multi seed={seed} legacy={legacy} vol={volume:?} root={ri}"),
            );
        }

        // 3. Single-output `get_sampler` (CompiledDensitySampler).
        let mut single_ctx = make_ctx();
        for (ri, (s, exp)) in single_samplers.iter().zip(&expected).enumerate() {
            let mut buf = vec![0.0; len];
            s.sample_volume(&mut single_ctx, &mut buf, volume).unwrap();
            assert_bits_eq(
                &buf,
                exp,
                &format!("{label} single seed={seed} legacy={legacy} vol={volume:?} root={ri}"),
            );
        }
    }
}

#[test]
fn overworld_multi_output_router_matches_tree_bit_for_bit() {
    let (graph, roots) = build_overworld_like_graph();

    let mut compiler = DensityCompiler::new_seeded(graph.clone(), 42, false);
    let program = compiler.compile_program(&roots[..6]).unwrap();
    let stats = program.stats();
    assert!(stats.fast.cse_hits > 0, "expected CSE hits: {stats:?}");
    assert!(
        stats.fast.pruned_branches > 0,
        "expected default-WorldFields Lerp dead-branch pruning: {stats:?}"
    );
    assert!(
        stats.fast.pool_slots[ValueDomain::Full3D as usize] <= 2,
        "climate 2D fields should stay out of Full3D pool: {stats:?}"
    );

    let volumes = [
        // Quart climate volume.
        DensityVolume::new([4, 32, 4], [-32, -64, 48], [4, 4, 4]).unwrap(),
        // Coarse noise lattice.
        DensityVolume::new([5, 17, 5], [0, -64, 0], [4, 8, 4]).unwrap(),
        // Sky section (triggers dynamic Y-band interval dead-branch pruning of caves!).
        DensityVolume::new([8, 16, 8], [-16, 192, -32], [1, 1, 1]).unwrap(),
        // Underground cave section (straddles noodle + spaghetti ranges).
        DensityVolume::new([8, 16, 8], [16, -48, -16], [1, 1, 1]).unwrap(),
        // Non-aligned strided negative-coordinate volume.
        DensityVolume::new([3, 7, 5], [-19, -37, -11], [3, 5, 2]).unwrap(),
        // Near Perlin wrap boundary (2^24).
        DensityVolume::new([4, 8, 4], [16_777_200, 0, -16_777_216], [4, 8, 4]).unwrap(),
    ];

    for (seed, legacy) in [
        (0, false),
        (42, false),
        (-1, true),
        (0x0123_4567_89ab_cdef, false),
    ] {
        for cached in [false, true] {
            verify_roots_parity(
                &graph,
                &roots,
                seed,
                legacy,
                &volumes,
                &WorldFields::default(),
                cached,
                "overworld",
            );
        }
    }
}

#[derive(Debug)]
struct TracingSpatialBlender {
    scale: f32,
    calls: Mutex<Vec<Option<[i32; 3]>>>,
}

impl DensityBlender for TracingSpatialBlender {
    fn is_empty(&self) -> bool {
        self.calls.lock().unwrap().push(None);
        false
    }
    fn blend_density(&self, [x, y, z]: [i32; 3], input: f32) -> f32 {
        self.calls.lock().unwrap().push(Some([x, y, z]));
        input * self.scale + ((x & 7) - (y & 3) + (z & 7)) as f32 * 0.0625
    }
}

#[test]
fn world_fields_beardifier_and_blender_overrides_match_tree_bit_for_bit() {
    let (graph, roots) = build_overworld_like_graph();
    let volume = DensityVolume::new([8, 24, 8], [-8, -16, -8], [1, 1, 1]).unwrap();
    let coarse = DensityVolume::new([5, 9, 5], [-16, -32, -16], [4, 8, 4]).unwrap();

    // 1. Active Beardifier (RigidPiece + JigsawJunction + TerrainKernel).
    let kernel = Arc::new(TerrainKernel::new(12, 8, 1, -1));
    let beardifier = Arc::new(
        Beardifier::new(
            vec![
                RigidPiece {
                    bounds: StructureBounds::new([-4, -8, -4], [4, 8, 4]).unwrap(),
                    adjustment: TerrainAdjustment::BeardBox,
                    ground_level_delta: 0,
                },
                RigidPiece {
                    bounds: StructureBounds::new([-6, -12, -2], [2, 4, 6]).unwrap(),
                    adjustment: TerrainAdjustment::Bury,
                    ground_level_delta: 2,
                },
            ],
            vec![JigsawJunction {
                source_x: 0,
                source_ground_y: 0,
                source_z: 0,
            }],
            StructureBounds::new([-16, -24, -16], [16, 24, 16]),
        )
        .with_kernels(
            vec![KernelPiece {
                bounds: StructureBounds::new([-2, -4, -2], [2, 4, 2]).unwrap(),
                kernel: Arc::clone(&kernel),
            }],
            vec![KernelJunction {
                source: [1, -2, 3],
                kernel,
            }],
        ),
    );
    let fields_beard =
        WorldFields::default().with_field(WorldField::Beardifier, beardifier.clone());
    verify_roots_parity(
        &graph,
        &roots,
        1337,
        false,
        &[volume, coarse],
        &fields_beard,
        true,
        "beardifier",
    );

    // 2. Active BlendAlpha (values outside [0, 1]!), BlendOffset, Beardifier & DensityBlender.
    let alpha_sampler: Arc<dyn DensitySampler> = Arc::new(GradientSampler::new(
        Axis::X,
        TilingMode::ClampToEdge,
        -8,
        8,
        -0.25,
        1.5,
    ));
    let offset_sampler: Arc<dyn DensitySampler> = Arc::new(GradientSampler::new(
        Axis::Z,
        TilingMode::ClampToEdge,
        -8,
        8,
        -1.25,
        0.75,
    ));
    let blender = Arc::new(TracingSpatialBlender {
        scale: 0.75,
        calls: Mutex::new(Vec::new()),
    });
    let fields_all = WorldFields::default()
        .with_field(WorldField::BlendAlpha, alpha_sampler)
        .with_field(WorldField::BlendOffset, offset_sampler)
        .with_field(WorldField::Beardifier, beardifier)
        .with_blender(blender);
    verify_roots_parity(
        &graph,
        &roots,
        -99,
        false,
        &[volume, coarse],
        &fields_all,
        true,
        "all_world_fields_and_blender",
    );

    // 3. Active EmptyBlender (is_empty() == true).
    let fields_empty_blender = WorldFields::default().with_blender(Arc::new(EmptyBlender));
    verify_roots_parity(
        &graph,
        &roots,
        7,
        false,
        &[volume],
        &fields_empty_blender,
        false,
        "empty_blender",
    );
}

#[test]
fn nether_and_end_graphs_cover_all_opcodes_bit_for_bit() {
    let mut g = DensityGraph::new();
    let n_nether_temp = g
        .register_noise(
            "minecraft:nether/temperature".into(),
            make_noise(-7, &[1.0, 1.0]),
        )
        .unwrap();
    let n_nether_veg = g
        .register_noise(
            "minecraft:nether/vegetation".into(),
            make_noise(-7, &[1.0, 1.0]),
        )
        .unwrap();
    let zero = g.insert(GraphNode::Constant(0.0)).unwrap();
    let two = g.insert(GraphNode::Constant(2.0)).unwrap();
    let half = g.insert(GraphNode::Constant(0.5)).unwrap();
    let neg_two = g.insert(GraphNode::Constant(-2.0)).unwrap();
    let three = g.insert(GraphNode::Constant(3.0)).unwrap();

    let n_temp = g
        .insert(GraphNode::Noise {
            noise: n_nether_temp,
            xz_scale: 0.25,
            y_scale: 0.25,
            shift_x: zero,
            shift_y: zero,
            shift_z: zero,
        })
        .unwrap();
    let n_veg = g
        .insert(GraphNode::Noise {
            noise: n_nether_veg,
            xz_scale: 0.25,
            y_scale: 0.25,
            shift_x: n_temp,
            shift_y: n_temp,
            shift_z: zero,
        })
        .unwrap();
    let blended = g
        .insert(GraphNode::BlendedNoise(BlendedNoise {
            xz_scale: 0.25,
            y_scale: 0.375,
            xz_factor: 80.0,
            y_factor: 60.0,
            smear_scale_multiplier: 8.0,
        }))
        .unwrap();
    let end_islands = g.insert(GraphNode::EndIslands).unwrap();

    // Exercise DistanceToPoint metrics, Round modes, Power forms, Unary ops, IntervalSelect.
    let dist_euclid = g
        .insert(GraphNode::DistanceToPoint {
            point: [4, 64, -8],
            metric: DistanceMetric::Euclidean,
        })
        .unwrap();
    let dist_man = g
        .insert(GraphNode::DistanceToPoint {
            point: [0, 0, 0],
            metric: DistanceMetric::Manhattan,
        })
        .unwrap();
    let dist_cheb = g
        .insert(GraphNode::DistanceToPoint {
            point: [-4, 16, 4],
            metric: DistanceMetric::Chebyshev,
        })
        .unwrap();
    let pos_base = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::Abs,
            input: n_temp,
        })
        .unwrap();
    let pos_plus = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: pos_base,
            right: half,
        })
        .unwrap();
    let logged = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::Log,
            input: pos_plus,
        })
        .unwrap();
    let sqrted = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::Sqrt,
            input: pos_plus,
        })
        .unwrap();
    let signed = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::Sign,
            input: n_veg,
        })
        .unwrap();
    let cubed = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::Cube,
            input: n_temp,
        })
        .unwrap();
    let half_neg = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::HalfNegative,
            input: blended,
        })
        .unwrap();
    let pow_dyn = g
        .insert(GraphNode::Power {
            base: pos_plus,
            exponent: sqrted,
        })
        .unwrap();
    let pow_neg = g
        .insert(GraphNode::Power {
            base: pos_plus,
            exponent: neg_two,
        })
        .unwrap();
    let pow_const_base = g
        .insert(GraphNode::Power {
            base: two,
            exponent: n_temp,
        })
        .unwrap();
    let one_lit = g.insert(GraphNode::Constant(1.0)).unwrap();
    let rounded_1 = g
        .insert(GraphNode::Round {
            mode: RoundMode::Round,
            input: blended,
            multiple: one_lit,
        })
        .unwrap();
    let rounded_dyn = g
        .insert(GraphNode::Round {
            mode: RoundMode::Floor,
            input: dist_euclid,
            multiple: pos_plus,
        })
        .unwrap();
    let trunc_3 = g
        .insert(GraphNode::Round {
            mode: RoundMode::Truncate,
            input: dist_man,
            multiple: three,
        })
        .unwrap();
    let interval_sel = g
        .insert(GraphNode::IntervalSelect {
            input: n_temp,
            thresholds: Arc::from([-0.5_f32, 0.0, 0.5]),
            branches: vec![logged, pow_dyn, pow_neg, pow_const_base],
        })
        .unwrap();
    let end_interp = g
        .insert(GraphNode::Interpolated {
            input: end_islands,
            xz: 8,
            y: 4,
        })
        .unwrap();
    let combined_a = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: interval_sel,
            right: half_neg,
        })
        .unwrap();
    let combined_b = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Subtract,
            left: rounded_1,
            right: rounded_dyn,
        })
        .unwrap();
    let combined_c = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Divide,
            left: cubed,
            right: pos_plus,
        })
        .unwrap();
    let combined_d = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: trunc_3,
            right: dist_cheb,
        })
        .unwrap();
    let combined_e = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: end_interp,
            right: signed,
        })
        .unwrap();

    let roots = [combined_a, combined_b, combined_c, combined_d, combined_e];
    let volumes = [
        DensityVolume::new([8, 8, 8], [-16, 0, -16], [1, 1, 1]).unwrap(),
        DensityVolume::new([4, 6, 4], [1020, -32, -1028], [4, 4, 4]).unwrap(),
        DensityVolume::new([4, 4, 4], [30_000_000, 0, -30_000_000], [8, 4, 8]).unwrap(),
    ];

    verify_roots_parity(
        &g,
        &roots,
        12345,
        true,
        &volumes,
        &WorldFields::default(),
        true,
        "nether_end_all_ops",
    );
}

#[test]
fn cross_noise_octave_deduplication_preserves_exact_bits() {
    let mut g = DensityGraph::new();
    let noise = g
        .register_noise(
            "minecraft:shared_oct".into(),
            make_noise(-4, &[1.0, 0.5, 0.25]),
        )
        .unwrap();
    let zero = g.insert(GraphNode::Constant(0.0)).unwrap();

    // Two distinct noises evaluating identical octaves on a Y=0 plane:
    // ShiftA (xz=0.25, y=0.0) and raw Noise (xz=0.25, y=0.0) with different outer multipliers.
    let shift_a = g
        .insert(GraphNode::OffsetNoise {
            noise,
            kind: ShiftNoiseKind::ShiftA,
        })
        .unwrap();
    let raw_noise = g
        .insert(GraphNode::Noise {
            noise,
            xz_scale: 0.25,
            y_scale: 0.0,
            shift_x: zero,
            shift_y: zero,
            shift_z: zero,
        })
        .unwrap();
    // Same noise at xz=0.25, y=0.25 sliced to Y=0 -> shares table, different y_scale (still exact).
    let raw_3d = g
        .insert(GraphNode::Noise {
            noise,
            xz_scale: 0.25,
            y_scale: 0.25,
            shift_x: zero,
            shift_y: zero,
            shift_z: zero,
        })
        .unwrap();
    let sliced_3d = g
        .insert(GraphNode::Slice {
            axis: Axis::Y,
            coordinate: 0,
            input: raw_3d,
        })
        .unwrap();
    // Second explicit noise using exact same (noise, 0.25, 0.0) wrapped in Multiply(2.5)
    // and another with Shift (xz=0.25, y=0.25) -> shares octaves with `raw_3d`!
    let shift_3d = g
        .insert(GraphNode::OffsetNoise {
            noise,
            kind: ShiftNoiseKind::Shift,
        })
        .unwrap();

    let mut compiler = DensityCompiler::new_seeded(g.clone(), 99, false);
    let program = compiler
        .compile_program(&[shift_a, raw_noise, sliced_3d, shift_3d])
        .unwrap();
    assert!(
        program.stats().fast.cse_hits > 0 || program.stats().fast.deduped_octaves > 0,
        "expected CSE or octave deduplication: {:?}",
        program.stats()
    );

    let volumes = [
        DensityVolume::new([6, 8, 6], [-12, -16, 4], [1, 2, 1]).unwrap(),
        DensityVolume::new([4, 1, 4], [0, 0, 0], [4, 1, 4]).unwrap(),
    ];
    verify_roots_parity(
        &g,
        &[shift_a, raw_noise, sliced_3d, shift_3d],
        99,
        false,
        &volumes,
        &WorldFields::default(),
        true,
        "octave_dedup",
    );
}

#[test]
fn signed_zero_fma_trap_slices_and_wrapping_match_tree_bit_for_bit() {
    let mut g = DensityGraph::new();
    let neg_zero = g.insert(GraphNode::Constant(-0.0)).unwrap();
    let beard = g
        .insert(GraphNode::WorldField(WorldField::Beardifier))
        .unwrap();
    // `-0.0 + 0.0` MUST produce `+0.0` (0x0000_0000), NOT `-0.0` (0x8000_0000)!
    let add_beard = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: neg_zero,
            right: beard,
        })
        .unwrap();
    // Dynamic -0.0 coming from Multiply(grad_y, -0.0) + Beardifier.
    let grad_y = g
        .insert(GraphNode::Gradient {
            axis: Axis::Y,
            tiling: TilingMode::ClampToEdge,
            from: 0,
            to: 4,
            low: 0.0,
            high: 4.0,
        })
        .unwrap();
    let dyn_neg_zero = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Multiply,
            left: grad_y,
            right: neg_zero,
        })
        .unwrap();
    let dyn_add_beard = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: dyn_neg_zero,
            right: beard,
        })
        .unwrap();

    // FMA-trapping Lerp and Spline: a * b + c where FMA differs by 1 ULP.
    let fma_a = g
        .insert(GraphNode::Constant(f32::from_bits(0x3f80_0001)))
        .unwrap(); // 1 + 2^-23
    let fma_b = g
        .insert(GraphNode::Constant(f32::from_bits(0x3f7f_ffff)))
        .unwrap(); // 1 - 2^-24
    let fma_alpha = g
        .insert(GraphNode::Gradient {
            axis: Axis::X,
            tiling: TilingMode::Repeat,
            from: 0,
            to: 7,
            low: 0.12345679,
            high: 0.8765432,
        })
        .unwrap();
    let fma_lerp = g
        .insert(GraphNode::Lerp {
            alpha: fma_alpha,
            first: fma_a,
            second: fma_b,
        })
        .unwrap();

    // Exotic single-axis slices: SliceAxes::X and SliceAxes::Z over a 3D noise.
    let noise = g
        .register_noise("minecraft:slice_test".into(), make_noise(-3, &[1.0, 0.5]))
        .unwrap();
    let zero = g.insert(GraphNode::Constant(0.0)).unwrap();
    let n3d = g
        .insert(GraphNode::Noise {
            noise,
            xz_scale: 0.5,
            y_scale: 0.5,
            shift_x: zero,
            shift_y: zero,
            shift_z: zero,
        })
        .unwrap();
    let slice_x = g
        .insert(GraphNode::Slice {
            axis: Axis::X,
            coordinate: 3,
            input: n3d,
        })
        .unwrap();
    let slice_z = g
        .insert(GraphNode::Slice {
            axis: Axis::Z,
            coordinate: -5,
            input: n3d,
        })
        .unwrap();
    let slice_xz = g
        .insert(GraphNode::Slice {
            axis: Axis::X,
            coordinate: 7,
            input: slice_z,
        })
        .unwrap();

    let roots = [
        add_beard,
        dyn_add_beard,
        fma_lerp,
        slice_x,
        slice_z,
        slice_xz,
    ];
    let volumes = [
        DensityVolume::new([4, 5, 4], [-2, -1, -3], [1, 1, 1]).unwrap(),
        // Wrapping i32 coordinates.
        DensityVolume::new([3, 3, 3], [i32::MAX - 2, i32::MIN, i32::MAX - 1], [2, 2, 2]).unwrap(),
    ];
    verify_roots_parity(
        &g,
        &roots,
        777,
        false,
        &volumes,
        &WorldFields::default(),
        true,
        "signed_zero_fma_slices",
    );
}

#[test]
fn interpolated_lattice_capture_reuse_and_needed_masks_match_tree_bit_for_bit() {
    // Build a pointwise interpolated terrain graph (no WorldFields inside `Interpolated`
    // so `is_pointwise` is true and lattice capture/reuse triggers!).
    let mut g = DensityGraph::new();
    let noise_a = g
        .register_noise(
            "minecraft:lattice_a".into(),
            make_noise(-6, &[1.0, 1.0, 0.5]),
        )
        .unwrap();
    let noise_b = g
        .register_noise("minecraft:lattice_b".into(), make_noise(-5, &[1.0, 0.5]))
        .unwrap();
    let zero = g.insert(GraphNode::Constant(0.0)).unwrap();
    let n1 = g
        .insert(GraphNode::Noise {
            noise: noise_a,
            xz_scale: 0.25,
            y_scale: 0.25,
            shift_x: zero,
            shift_y: zero,
            shift_z: zero,
        })
        .unwrap();
    let n2 = g
        .insert(GraphNode::Noise {
            noise: noise_b,
            xz_scale: 0.5,
            y_scale: 0.25,
            shift_x: zero,
            shift_y: zero,
            shift_z: zero,
        })
        .unwrap();
    let y_grad = g
        .insert(GraphNode::Gradient {
            axis: Axis::Y,
            tiling: TilingMode::ClampToEdge,
            from: -64,
            to: 128,
            low: 1.0,
            high: -1.0,
        })
        .unwrap();
    let sum = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: n1,
            right: n2,
        })
        .unwrap();
    let combined = g
        .insert(GraphNode::Binary {
            kind: GraphBinary::Add,
            left: sum,
            right: y_grad,
        })
        .unwrap();
    let interp = g
        .insert(GraphNode::Interpolated {
            input: combined,
            xz: 4,
            y: 8,
        })
        .unwrap();
    let final_id = g
        .insert(GraphNode::Unary {
            kind: GraphUnary::Squeeze,
            input: interp,
        })
        .unwrap();

    let mut tree_compiler = DensityCompiler::new_seeded(g.clone(), 2026, false);
    let opt = tree_compiler.optimize_root(final_id).unwrap();
    let tree_final = tree_compiler.compile_raw(opt).unwrap();

    let mut ir_compiler = DensityCompiler::new_seeded(g, 2026, false);
    let ir_final = ir_compiler.get_sampler(final_id).unwrap();

    // Capture lattice on aligned coarse volume, then reuse on dense block volume!
    let coarse = DensityVolume::new([4, 12, 4], [0, -64, 0], [4, 8, 4]).unwrap();
    let dense = DensityVolume::new([16, 96, 16], [0, -64, 0], [1, 1, 1]).unwrap();

    let mut tree_ctx = SamplerContext::cached();
    tree_ctx.capture_lattice();
    let mut tree_coarse = vec![0.0; coarse.size()];
    tree_final
        .sample_volume(&mut tree_ctx, &mut tree_coarse, coarse)
        .unwrap();
    let tree_captured = tree_ctx.take_lattice_capture();
    assert!(!tree_captured.is_empty());

    let mut ir_ctx = SamplerContext::cached();
    ir_ctx.capture_lattice();
    let mut ir_coarse = vec![0.0; coarse.size()];
    ir_final
        .sample_volume(&mut ir_ctx, &mut ir_coarse, coarse)
        .unwrap();
    let ir_captured = ir_ctx.take_lattice_capture();
    assert_eq!(ir_captured.len(), tree_captured.len());
    assert_bits_eq(&ir_coarse, &tree_coarse, "captured_coarse");

    tree_ctx.reset();
    tree_ctx.set_lattice(tree_captured);
    let mut tree_dense = vec![0.0; dense.size()];
    tree_final
        .sample_volume(&mut tree_ctx, &mut tree_dense, dense)
        .unwrap();

    ir_ctx.reset();
    ir_ctx.set_lattice(ir_captured);
    let mut ir_dense = vec![0.0; dense.size()];
    ir_final
        .sample_volume(&mut ir_ctx, &mut ir_dense, dense)
        .unwrap();
    assert_bits_eq(&ir_dense, &tree_dense, "reused_lattice_dense");

    // Verify `sample_needed` with sparse column Y-bitmasks.
    let needed_vol = DensityVolume::new([4, 32, 4], [-16, -64, 16], [4, 4, 4]).unwrap();
    let masks: Vec<u64> = (0..16)
        .map(|i| match i % 4 {
            0 => 0,
            1 => u64::MAX,
            2 => 0xAAAA_AAAA,
            _ => 1u64 << (i % 32),
        })
        .collect();
    let mut full_ref = vec![0.0; needed_vol.size()];
    tree_final
        .sample_volume(&mut SamplerContext::default(), &mut full_ref, needed_vol)
        .unwrap();
    let mut ir_needed = vec![0.0; needed_vol.size()];
    ir_final
        .sample_needed(
            &mut SamplerContext::default(),
            &mut ir_needed,
            needed_vol,
            &masks,
        )
        .unwrap();
    for c in 0..16 {
        for y in 0..32 {
            if (masks[c] >> y) & 1 == 1 {
                let idx = c * 32 + y;
                assert_eq!(
                    ir_needed[idx].to_bits(),
                    full_ref[idx].to_bits(),
                    "sample_needed mismatch at col={c} y={y}"
                );
            }
        }
    }
}

#[test]
fn register_pool_uses_less_scratch_ram_than_tree_on_chunk_volume() {
    let (graph, roots) = build_overworld_like_graph();
    let climate_vol = DensityVolume::new([4, 96, 4], [0, -64, 0], [4, 4, 4]).unwrap();

    let mut tree_compiler = DensityCompiler::new_seeded(graph.clone(), 42, false);
    let tree_climate: Vec<Arc<dyn DensitySampler>> = roots[..6]
        .iter()
        .map(|&id| {
            let opt = tree_compiler.optimize_root(id).unwrap();
            tree_compiler.compile_raw(opt).unwrap()
        })
        .collect();

    let mut ir_compiler = DensityCompiler::new_seeded(graph, 42, false);
    let ir_program = ir_compiler.compile_program(&roots[..6]).unwrap();

    let mut tree_ctx = SamplerContext::cached();
    let mut out = vec![0.0; climate_vol.size()];
    for s in &tree_climate {
        s.sample_volume(&mut tree_ctx, &mut out, climate_vol)
            .unwrap();
    }
    let tree_bytes = tree_ctx.scratch_bytes();

    let mut ir_ctx = SamplerContext::cached();
    let mut outs: Vec<Vec<f32>> = vec![vec![0.0; climate_vol.size()]; 6];
    {
        let mut slices: Vec<&mut [f32]> = outs.iter_mut().map(|v| v.as_mut_slice()).collect();
        ir_program
            .eval_volume(&mut ir_ctx, climate_vol, &mut slices)
            .unwrap();
    }
    let ir_bytes = ir_ctx.scratch_bytes();
    assert!(
        ir_bytes < tree_bytes,
        "expected HYPERION scratch bytes ({ir_bytes}) < tree scratch bytes ({tree_bytes})"
    );
}
