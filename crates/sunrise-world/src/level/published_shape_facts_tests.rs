//! Parity and zero-allocation tests for precomputed published-shape facts (#1775).
use super::*;
use crate::{
    block_support::{PublishedShapeFacts, SupportType},
    level::tests::TestLevel,
};
use sunrise_core::{
    geometry::{Aabb, Direction, ShapeOp, Vec3, VoxelShape},
    position::BlockPos,
};

fn shape_from_boxes(boxes: &[[f64; 6]]) -> VoxelShape {
    let mut shape = VoxelShape::empty();
    for b in boxes {
        let part = VoxelShape::from_box(Aabb::new(
            Vec3::new(b[0], b[1], b[2]),
            Vec3::new(b[3], b[4], b[5]),
        ))
        .unwrap();
        shape = shape.join_unoptimized(&part, ShapeOp::OR).unwrap();
    }
    shape
}

fn varied_shapes() -> Vec<(&'static str, VoxelShape)> {
    let px = |v: f64| v / 16.0;
    vec![
        ("empty", VoxelShape::empty()),
        ("full_cube", VoxelShape::block()),
        (
            "bottom_slab",
            shape_from_boxes(&[[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]]),
        ),
        (
            "top_slab",
            shape_from_boxes(&[[0.0, 0.5, 0.0, 1.0, 1.0, 1.0]]),
        ),
        (
            "tall_slab",
            shape_from_boxes(&[[0.0, 0.0, 0.0, 1.0, 0.75, 1.0]]),
        ),
        (
            "center_post",
            shape_from_boxes(&[[px(7.0), 0.0, px(7.0), px(9.0), 1.0, px(9.0)]]),
        ),
        (
            "bowl_rim",
            shape_from_boxes(&[
                [0.0, 0.0, 0.0, 1.0, 1.0, px(2.0)],
                [0.0, 0.0, px(14.0), 1.0, 1.0, 1.0],
                [0.0, 0.0, px(2.0), px(2.0), 1.0, px(14.0)],
                [px(14.0), 0.0, px(2.0), 1.0, 1.0, px(14.0)],
            ]),
        ),
        (
            "custom_multi_box",
            shape_from_boxes(&[
                [0.0, 0.0, 0.0, 1.0, 0.5, 1.0],
                [0.0, 0.5, 0.0, 1.0, 1.0, 0.5],
                [0.75, 0.5, 0.5, 1.0, 1.0, 1.0],
            ]),
        ),
        (
            "non_dyadic_box",
            shape_from_boxes(&[[0.1, 0.0, 0.2, 0.9, 1.0, 0.8]]),
        ),
        (
            "protruding_box",
            shape_from_boxes(&[[0.0, 0.0, 0.0, 1.0, 1.25, 1.0]]),
        ),
    ]
}

#[test]
fn published_shape_facts_match_per_query_analysis_across_shapes() {
    let (registry, b) = data::can_place_fixture();
    let stone = registry.default_state("minecraft:stone").unwrap();
    let shapes = varied_shapes();
    let mut level = TestLevel::new(&b);
    let mut ticks = Ticks::new(0);

    for (index, (name, shape)) in shapes.iter().enumerate() {
        let pos = BlockPos::new(index as i32, 64, 0);
        level.set_raw(pos, stone);
        level.publish(pos, shape.clone());

        let facts = PublishedShapeFacts::from_shape(shape).unwrap();
        let expected_info = data::analyse_shape(shape).unwrap();
        assert_eq!(
            facts.shape_info(),
            expected_info,
            "{name}: ShapeInfo mismatch"
        );

        // Verify direct facts and level readers agree with per-query analysis.
        {
            let sim = b.sim(&mut level, &mut ticks);
            assert_eq!(
                sim.shape_info_at(stone, pos),
                expected_info,
                "{name}: shape_info_at"
            );
            let rigid_up = SupportType::Rigid
                .is_supporting(shape, Direction::Up)
                .unwrap();
            assert_eq!(
                facts.is_face_sturdy(Direction::Up, SupportType::Rigid),
                rigid_up,
                "{name}: rigid fact"
            );
            assert_eq!(
                sim.can_support_rigid_block(pos),
                rigid_up,
                "{name}: can_support_rigid_block"
            );

            for dir in Direction::ALL {
                let full_support = SupportType::Full.is_supporting(shape, dir).unwrap();
                let center_support = SupportType::Center.is_supporting(shape, dir).unwrap();
                let rigid_support = SupportType::Rigid.is_supporting(shape, dir).unwrap();
                let face_full = expected_info.full_faces & (1 << dir as u8) != 0;

                assert_eq!(
                    facts.is_face_sturdy(dir, SupportType::Full),
                    full_support,
                    "{name} {dir:?}: sturdy Full"
                );
                assert_eq!(
                    facts.is_face_sturdy(dir, SupportType::Center),
                    center_support,
                    "{name} {dir:?}: sturdy Center"
                );
                assert_eq!(
                    facts.is_face_sturdy(dir, SupportType::Rigid),
                    rigid_support,
                    "{name} {dir:?}: sturdy Rigid"
                );
                assert_eq!(
                    facts.is_face_full(dir),
                    face_full,
                    "{name} {dir:?}: is_face_full"
                );
                assert_eq!(sim.sturdy(pos, dir), full_support, "{name} {dir:?}: sturdy");
                assert_eq!(
                    sim.can_support_center(pos, dir),
                    center_support,
                    "{name} {dir:?}: can_support_center"
                );
                assert_eq!(
                    sim.collision_face_full_at(pos, dir),
                    face_full,
                    "{name} {dir:?}: collision_face_full_at"
                );

                let opp = dir.opposite();
                let expected_multiface = SupportType::Full.is_supporting(shape, opp).unwrap()
                    || (expected_info.full_faces & (1 << opp as u8) != 0);
                assert_eq!(
                    facts.multiface_can_attach(dir),
                    expected_multiface,
                    "{name} {dir:?}: multiface fact"
                );
                assert_eq!(
                    sim.multiface_can_attach_at(pos, dir),
                    expected_multiface,
                    "{name} {dir:?}: multiface_can_attach_at"
                );
            }
        }

        let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
        assert_eq!(
            b.snow_survives(&level, above),
            expected_info.full_faces & (1 << Direction::Up as u8) != 0,
            "{name}: weather::snow_survives"
        );
    }

    // Independent geometric expectations for representative shapes.
    let by_name = |target: &str| {
        let shape = &shapes.iter().find(|(n, _)| *n == target).unwrap().1;
        PublishedShapeFacts::from_shape(shape).unwrap()
    };

    let empty = by_name("empty");
    assert_eq!(empty, PublishedShapeFacts::default());

    let full = by_name("full_cube");
    assert_eq!(full.shape_info.full_faces, 0b0011_1111);
    assert_eq!(full.shape_info.nonempty_faces, 0b0011_1111);
    assert_eq!(full.shape_info.wall_cover, 0b0001_1111);
    assert_eq!(full.sturdy, [0b0011_1111; 3]);

    let slab = by_name("bottom_slab");
    assert!(slab.is_face_full(Direction::Down));
    assert!(!slab.is_face_full(Direction::Up));
    assert!(!slab.shape_info.is_face_nonempty(Direction::Up));
    assert!(slab.is_face_sturdy(Direction::Down, SupportType::Full));
    assert!(!slab.is_face_sturdy(Direction::Up, SupportType::Rigid));
    assert_eq!(slab.shape_info.wall_cover, 0b0001_1111);

    let post = by_name("center_post");
    assert!(post.is_face_sturdy(Direction::Up, SupportType::Center));
    assert!(post.is_face_sturdy(Direction::Down, SupportType::Center));
    assert!(!post.is_face_sturdy(Direction::Up, SupportType::Full));
    assert!(!post.is_face_sturdy(Direction::Up, SupportType::Rigid));
    assert_eq!(post.shape_info.wall_cover, 0b0000_0001);

    let bowl = by_name("bowl_rim");
    assert!(bowl.is_face_sturdy(Direction::Up, SupportType::Rigid));
    assert!(bowl.is_face_sturdy(Direction::Down, SupportType::Rigid));
    assert!(!bowl.is_face_sturdy(Direction::Up, SupportType::Full));
    assert!(!bowl.is_face_sturdy(Direction::Up, SupportType::Center));
    assert!(bowl.is_face_full(Direction::North));
    assert!(bowl.is_face_full(Direction::East));
}

#[test]
fn published_shape_queries_allocate_zero_times() {
    use sunrise_threads::alloc_count::here;

    let (registry, b) = data::can_place_fixture();
    let stone = registry.default_state("minecraft:stone").unwrap();
    let shapes = varied_shapes();
    let positions: Vec<BlockPos> = (0..shapes.len())
        .map(|i| BlockPos::new(i as i32, 64, 0))
        .collect();
    let mut level = TestLevel::new(&b);
    for (&pos, (_, shape)) in positions.iter().zip(&shapes) {
        level.set_raw(pos, stone);
        level.publish(pos, shape.clone());
    }
    let mut ticks = Ticks::new(0);

    let mut run_queries = || {
        let mut hits = 0u64;
        {
            let sim = b.sim(&mut level, &mut ticks);
            for &pos in &positions {
                let info = sim.shape_info_at(stone, pos);
                hits += u64::from(info.full_faces)
                    + u64::from(info.nonempty_faces)
                    + u64::from(info.wall_cover);
                hits += u64::from(sim.can_support_rigid_block(pos));
                for dir in Direction::ALL {
                    hits += u64::from(sim.sturdy(pos, dir));
                    hits += u64::from(sim.can_support_center(pos, dir));
                    hits += u64::from(sim.collision_face_full_at(pos, dir));
                    hits += u64::from(sim.multiface_can_attach_at(pos, dir));
                }
            }
        }
        for &pos in &positions {
            let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
            hits += u64::from(b.snow_survives(&level, above));
        }
        hits
    };

    // Warm up once, then verify every query performs zero heap allocations.
    let expected = run_queries();
    let before = here();
    let actual = run_queries();
    let counts = here().since(before);
    assert_eq!(actual, expected);
    assert_eq!(
        counts.allocs, 0,
        "expected 0 allocations across published-shape queries, got {counts:?}"
    );
    assert_eq!(
        counts.bytes, 0,
        "expected 0 allocated bytes across published-shape queries, got {counts:?}"
    );
}
