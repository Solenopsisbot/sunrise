//! #1666: a content block whose block entity publishes its shapes
//! (`shapes_from_block_entity`), on a game over the prepared resources.
use mod_api::*;
use std::ops::ControlFlow;
use std::sync::Arc;
use sunrise_core::geometry::Vec3;
use sunrise_gameplay_common::game::GameGameExt1;
use {
    sunrise_gameplay::game::native_entity_refs::tests::run_fresh_cases,
    sunrise_gameplay::game::native_entity_refs::tests::with_game_at,
};

/// The hit a ray found: `None` for a miss, an unloaded column or an unanswerable shape.
fn found(outcome: Result<ClipOutcome, ClipError>) -> Option<ClipHit> {
    match outcome {
        Ok(ClipOutcome::Hit(hit)) => Some(hit),
        _ => None,
    }
}

pub(super) const BUS: &str = "shapes:bus";
/// A flagged block on a template with a dynamic shape and a random outline offset
/// (`minecraft:bamboo`).
const TUFT: &str = "shapes:tuft";

/// A mod whose blocks [`BUS`] and [`TUFT`] take their shapes from their block entity,
/// and the block entity type that owns both.
struct Bus;
#[mod_api::__subscriptions]
impl Hooks for Bus {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        r.block_entity_type("bus").blocks(&[BUS, TUFT]).build();
    }
    fn blocks(&self, _: &RegistrationContext, event: &mut BlocksEvent<'_>) {
        for (id, template) in [(BUS, "minecraft:stone"), (TUFT, "minecraft:bamboo")] {
            let mut block = mod_api::Block::new(id, template);
            block.shapes_from_block_entity = true;
            event.register(block).unwrap();
        }
    }
}

/// The mod installed, a game on its content root with a player over chunk (0, 0).
pub(super) fn with_bus(test: impl FnOnce(&mut sunrise_gameplay::game::ServerGame<'_>)) {
    let mods: Mods = vec![ModEntry::new("shapes", Box::new(Bus))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        mod_api::__private::mark_game_thread();
        let base = std::path::PathBuf::from(std::env::var_os("SUNRISE_TEST_RESOURCES").unwrap());
        let root =
            sunrise_gameplay_common::game::mods::content_root(&base, &Default::default()).unwrap();
        with_game_at(root.prepared().to_path_buf(), |game| {
            game.with_turn(|game, lp| {
                game.options.dedicated = Some(Vec::new());
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
                lp.common
                    .pl
                    .player
                    .set_live(sunrise_sim::motion::PlayerMotion::new(
                        game.motion,
                        Vec3::new(8.5, 70.0, 8.5),
                    ));
                game.update_chunk_tickets(lp);
            });
            test(game);
        });
    });
}

/// Places `block` at `pos` in the level in place, with its block entity and no shapes
/// published yet.
pub(super) fn place(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
    block: &str,
    pos: [i32; 3],
) -> BlockEntityRef {
    let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
    let state = game.pack.assets.registry.default_state(block).unwrap();
    assert!(
        game.level_set_block(lp, level, pos, state, BlockUpdateFlags::NONE)
            .unwrap()
    );
    game.block_entity(lp, level, pos)
        .expect("the block has its block entity")
}

/// Places [`BUS`] at `pos` in the level in place and publishes `shapes` from its block entity.
fn publish(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
    pos: [i32; 3],
    shapes: BlockEntityShapes,
) {
    let entity = place(game, lp, BUS, pos);
    assert_eq!(
        game.block_entity_set_shapes(lp, entity, Some(shapes)),
        Ok(true)
    );
}

pub(super) fn shapes(collision: &[[f64; 6]], outline: &[[f64; 6]]) -> BlockEntityShapes {
    BlockEntityShapes {
        collision: collision.to_vec(),
        outline: outline.to_vec(),
    }
}

pub(super) const HALF: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 0.5, 1.0];
const LOW: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 0.25, 1.0];
pub(super) const SMALL: [f64; 6] = [0.25, 0.0, 0.25, 0.75, 0.25, 0.75];
pub(super) const FULL: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
const TALL: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 0.75, 1.0];
const THIN: [f64; 6] = [0.45, 0.0, 0.45, 0.55, 0.25, 0.55];

/// Whether this is the parent process, which ran test `name` in a child process
/// (the content root freezes the process's block entity types).
fn fresh(name: &str) -> bool {
    run_fresh_cases(
        &format!("cut_layout::game::published_shape_game_tests::{name}"),
        "SUNRISE_PUBLISHED_SHAPE_CHILD",
        &["run"],
    )
}

/// Two levels hold the block at the same position with different published
/// shapes: each level's query answers with its own, the one in place and the
/// parked one alike (`level_block_shape`, the empty-context shape query).
#[test]
#[ignore = "daily"]
fn each_level_answers_with_its_own_published_shape() {
    if fresh("each_level_answers_with_its_own_published_shape") {
        return;
    }
    with_bus(|game| {
        game.with_turn(|game, lp| {
            let pos = [2, 64, 2];
            let state = game.pack.assets.registry.default_state(BUS).unwrap();
            let overworld = game.level(lp, lp.common.lv.dim().id()).unwrap();
            publish(game, lp, pos, shapes(&[HALF], &[SMALL]));
            assert!(
                (lp.common.lv.dim() != crate::game::Dim::Nether
                    && !game.common.options.execution_role.is_client())
                .then_some(lp.common.lv.dim())
                .filter(|_| game.set_root_dim(lp, crate::game::Dim::Nether).is_ok())
                .is_some()
            );
            lp.common
                .lv
                .world
                .chunks
                .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
            let nether = game.level(lp, lp.common.lv.dim().id()).unwrap();
            publish(game, lp, pos, shapes(&[LOW], &[TALL]));
            for (level, collision, outline) in [(overworld, HALF, SMALL), (nether, LOW, TALL)] {
                assert_eq!(
                    game.collect_level_block_shape(
                        lp,
                        level,
                        state,
                        pos,
                        BlockShapeKind::Collision
                    ),
                    Some(vec![collision])
                );
                assert_eq!(
                    game.collect_level_block_shape(lp, level, state, pos, BlockShapeKind::Outline),
                    Some(vec![outline])
                );
            }
            assert!(
                (lp.common.lv.dim() != crate::game::Dim::Overworld
                    && !game.common.options.execution_role.is_client())
                .then_some(lp.common.lv.dim())
                .filter(|_| game.set_root_dim(lp, crate::game::Dim::Overworld).is_ok())
                .is_some()
            );
            // Back in the overworld, the nether is the parked level.
            assert_eq!(
                game.collect_level_block_shape(lp, nether, state, pos, BlockShapeKind::Collision),
                Some(vec![LOW])
            );
            assert_eq!(
                game.collect_level_block_shape(lp, nether, state, pos, BlockShapeKind::Outline),
                Some(vec![TALL])
            );
            assert_eq!(
                game.collect_level_block_shape(
                    lp,
                    overworld,
                    state,
                    pos,
                    BlockShapeKind::Collision
                ),
                Some(vec![HALF])
            );
            let bounds = [2.25, 64.125, 2.25, 2.75, 64.375, 2.75];
            for (level, top) in [(nether, 64.25), (overworld, 64.5)] {
                let mut boxes = Vec::new();
                assert_eq!(
                    level.visit_block_collisions(
                        &sunrise_gameplay::game::server_side::ServerAtRef { g: game, lp: &*lp },
                        bounds,
                        &mut |shape| {
                            boxes.extend(shape.boxes());
                            ControlFlow::Continue(())
                        }
                    ),
                    Some(ControlFlow::Continue(()))
                );
                assert_eq!(boxes, [[2.0, 64.0, 2.0, 3.0, top, 3.0]]);
                assert_eq!(
                    level.has_collisions(
                        &sunrise_gameplay::game::server_side::ServerAtRef { g: game, lp: &*lp },
                        bounds
                    ),
                    Some(true)
                );
            }
        })
    });
}

/// The published shape, not the declared full block, decides the entity collision
/// query (a box falling onto it lands on its top), the block collision scan, a
/// collider ray, an outline ray (selection) and support (a half shape holds no
/// full face up, a full one does). Before the first publish and once cleared, the
/// declared full block applies again.
#[test]
#[ignore = "daily"]
fn collision_selection_and_support_read_the_published_shape() {
    if fresh("collision_selection_and_support_read_the_published_shape") {
        return;
    }
    with_bus(|game| {
        game.with_turn(|game, lp| {
            let pos = [2, 64, 2];
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            let entity = place(game, lp, BUS, pos);
            let outline_hit =
                |game: &sunrise_gameplay::game::ServerGame<'_>,
                 lp: &sunrise_gameplay::game::server_side::ServerTurn| {
                    found(game.level_clip(
                        lp,
                        level,
                        [2.5, 66.0, 2.5],
                        [2.5, 63.0, 2.5],
                        ClipBlock::Outline,
                        ClipFluid::None,
                        CollisionContext::Empty,
                    ))
                    .map(|hit| hit.location[1])
                };
            assert_eq!(
                outline_hit(game, lp),
                Some(65.0),
                "declared before the first publish"
            );
            assert_eq!(
                game.block_entity_set_shapes(lp, entity, Some(shapes(&[HALF], &[SMALL]))),
                Ok(true)
            );
            // The entity collision query (`Entity.collide`): a 0.6-wide box falling from 66.
            let mut scene = sunrise_level::collisions::SceneCollisions {
                world: &lp.common.lv.world,
                binding: game.collision,
                subject: None,
            };
            let falling = sunrise_core::geometry::Aabb::new(
                Vec3::new(2.2, 66.0, 2.2),
                Vec3::new(2.8, 67.8, 2.8),
            );
            // Through the move gate (#2414), as every entity's move resolves.
            let fall = Vec3::new(0.0, -3.0, 0.0);
            let mut gate = sunrise_sim::move_gate::armed(
                &game.loop_context,
                99,
                "minecraft:zombie",
                sunrise_world::entity_move::MoverType::SelfMovement,
                fall,
            );
            let moved = sunrise_sim::move_gate::scene_resolve(
                &mut gate, &mut scene, falling, fall, 0.6, false,
            )
            .unwrap();
            assert_eq!(66.0 + moved.y, 64.5, "it lands on the published top");
            let mut boxes = Vec::new();
            assert_eq!(
                level.visit_block_collisions(
                    &sunrise_gameplay::game::server_side::ServerAtRef { g: game, lp: &*lp },
                    [2.0, 64.0, 2.0, 3.0, 65.0, 3.0],
                    &mut |shape| {
                        boxes.extend(shape.boxes());
                        ControlFlow::Continue(())
                    }
                ),
                Some(ControlFlow::Continue(()))
            );
            assert_eq!(boxes, [[2.0, 64.0, 2.0, 3.0, 64.5, 3.0]]);
            let down = |game: &sunrise_gameplay::game::ServerGame<'_>,
                        lp: &sunrise_gameplay::game::server_side::ServerTurn,
                        blocks| {
                found(game.level_clip(
                    lp,
                    level,
                    [2.5, 66.0, 2.5],
                    [2.5, 63.0, 2.5],
                    blocks,
                    ClipFluid::None,
                    CollisionContext::Empty,
                ))
                .map(|hit| (hit.miss, hit.block, hit.location))
            };
            assert_eq!(
                down(game, lp, ClipBlock::Collider),
                Some((false, pos, [2.5, 64.5, 2.5]))
            );
            assert_eq!(
                down(game, lp, ClipBlock::Outline),
                Some((false, pos, [2.5, 64.25, 2.5])),
                "selection stops on the published outline"
            );
            assert_eq!(
                game.level_block_face_sturdy(lp, level, pos, BlockFace::Up, SupportType::Full),
                Some(false)
            );
            let entity = game.block_entity(lp, level, pos).unwrap();
            assert_eq!(
                game.block_entity_set_shapes(lp, entity, Some(shapes(&[FULL], &[FULL]))),
                Ok(true)
            );
            assert_eq!(
                game.level_block_face_sturdy(lp, level, pos, BlockFace::Up, SupportType::Full),
                Some(true)
            );
            assert_eq!(game.block_entity_set_shapes(lp, entity, None), Ok(true));
            assert_eq!(
                outline_hit(game, lp),
                Some(65.0),
                "declared again once cleared"
            );
        });
    });
}

/// Pathfinding stands where collision does: `WalkNodeEvaluator.getFloorLevel`
/// is the block below's collision top, so over a published half shape a node
/// stands at 64.5, as a falling entity lands, not on the declared full block.
#[test]
#[ignore = "daily"]
fn pathfinding_stands_on_the_published_collision_top() {
    if fresh("pathfinding_stands_on_the_published_collision_top") {
        return;
    }
    with_bus(|game| {
        game.with_turn(|game, lp| {
            let pos = [2, 64, 2];
            let entity = place(game, lp, BUS, pos);
            // Unflagged controls: stone and a vanilla bottom slab keep their own tops.
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            for (block, x) in [("minecraft:stone", 5), ("minecraft:oak_slab", 6)] {
                let state = game.pack.assets.registry.default_state(block).unwrap();
                assert!(
                    game.level_set_block(lp, level, [x, 64, 2], state, BlockUpdateFlags::NONE)
                        .unwrap()
                );
            }
            let floor = |game: &sunrise_gameplay::game::ServerGame<'_>,
                         lp: &sunrise_gameplay::game::server_side::ServerTurn,
                         x: i32| {
                sunrise_gameplay::game::server_side::ServerAtRef { g: game, lp }
                    .mob_world_base(&[])
                    .floor_level(x, 65, 2)
            };
            assert_eq!((floor(game, lp, 5), floor(game, lp, 6)), (65.0, 64.5));
            assert_eq!(
                floor(game, lp, 2),
                65.0,
                "declared before the first publish"
            );
            assert_eq!(
                game.block_entity_set_shapes(lp, entity, Some(shapes(&[HALF], &[SMALL]))),
                Ok(true)
            );
            {
                let at = sunrise_gameplay::game::server_side::ServerAtRef {
                    g: &*game,
                    lp: &*lp,
                };
                let world = at.mob_world_base(&[]);
                assert_eq!(world.floor_level(2, 65, 2), 64.5);
                // `getBlockFloorHeight`: the block's own collision top.
                assert_eq!(world.block_floor_height(2, 64, 2), 0.5);
                let kind = game
                    .res
                    .mob_types()
                    .get("minecraft:zombie")
                    .unwrap()
                    .clone();
                let mut base = sunrise_sim::store::base::EntityBase::new(
                    mod_api::EntityId::new(50).unwrap(),
                    kind.type_key,
                    [0; 4],
                    Vec3::new(2.5, 64.5, 2.5),
                    sunrise_sim::store::base::DEFAULT_MAX_AIR,
                );
                let mut zombie = sunrise_sim::mobs::Mob::new(kind, 0.0);
                let mut synced = sunrise_sim::mobs::MobSyncedWork::for_mob(&zombie, None);
                let path_mob = zombie.path_mob(&base, synced.read());
                let finder = sunrise_sim::mobs::path::Finder::new(
                    &world,
                    &path_mob,
                    sunrise_sim::mobs::path::Evaluator::Walk,
                );
                assert_eq!(finder.static_floor(2, 65, 2), 64.5);
                drop(finder);
                // `MoveControl.tick`: standing on the published top, walking on, it doesn't jump.
                base.flags
                    .insert(sunrise_sim::store::base::BaseFlags::ON_GROUND);
                zombie.ai.mov.wanted = [5.5, 64.5, 2.5];
                zombie.ai.mov.speed_modifier = 1.0;
                zombie.ai.mov.operation = sunrise_sim::mobs::control::Operation::MoveTo;
                zombie.move_control_tick(&mut base, &mut synced, &world, &mut Vec::new());
                assert!(!zombie.ai.jump, "no jump on the published half");
            }
            assert_eq!(game.block_entity_set_shapes(lp, entity, None), Ok(true));
            assert_eq!(floor(game, lp, 2), 65.0, "declared again once cleared");
        });
    });
}

/// A flagged block on `minecraft:bamboo`, whose shape is dynamic and whose outline
/// takes a random offset: once its entity publishes, an outline ray (selection)
/// stops on the published outline moved by that offset, where the game's own
/// outline boxes put it, and a collider ray on the published collision instead of
/// refusing the dynamic shape.
#[test]
#[ignore = "daily"]
fn a_published_shape_stands_over_a_dynamic_template_and_takes_its_offset() {
    if fresh("a_published_shape_stands_over_a_dynamic_template_and_takes_its_offset") {
        return;
    }
    with_bus(|game| {
        game.with_turn(|game, lp| {
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            // Before the first publish and once cleared, the dynamic shape is refused again.
            let down =
                |game: &sunrise_gameplay::game::ServerGame<'_>,
                 lp: &sunrise_gameplay::game::server_side::ServerTurn| {
                    game.level_clip(
                        lp,
                        level,
                        [0.5, 66.0, 9.5],
                        [0.5, 63.0, 9.5],
                        ClipBlock::Collider,
                        ClipFluid::None,
                        CollisionContext::Empty,
                    )
                };
            let entity = place(game, lp, TUFT, [0, 64, 9]);
            assert!(down(game, lp).is_err(), "refused before the first publish");
            assert_eq!(
                game.block_entity_set_shapes(lp, entity, Some(shapes(&[HALF], &[THIN]))),
                Ok(true)
            );
            assert_eq!(found(down(game, lp)).map(|hit| hit.location[1]), Some(64.5));
            assert_eq!(game.block_entity_set_shapes(lp, entity, None), Ok(true));
            assert!(down(game, lp).is_err(), "refused again once cleared");
            let mut offset_seen = false;
            for x in 0..8 {
                let pos = [x, 64, 6];
                let entity = place(game, lp, TUFT, pos);
                assert_eq!(
                    game.block_entity_set_shapes(lp, entity, Some(shapes(&[HALF], &[THIN]))),
                    Ok(true)
                );
                let boxes = game.outline_boxes(lp, pos);
                assert_eq!(boxes.len(), 1, "{pos:?}");
                let [x0, _, z0, x1, y1, z1] = boxes[0];
                assert_eq!(y1, 64.25, "{pos:?}: the offset is horizontal only");
                let (cx, cz) = ((x0 + x1) / 2.0, (z0 + z1) / 2.0);
                offset_seen |= (cx - f64::from(x) - 0.5).abs() > 0.06 || (cz - 6.5).abs() > 0.06;
                let hit = found(game.level_clip(
                    lp,
                    level,
                    [cx, 66.0, cz],
                    [cx, 63.0, cz],
                    ClipBlock::Outline,
                    ClipFluid::None,
                    CollisionContext::Empty,
                ))
                .map(|hit| (hit.miss, hit.block, hit.location));
                assert_eq!(
                    hit,
                    Some((false, pos, [cx, y1, cz])),
                    "{pos:?}: the offset outline"
                );
                let collider = found(game.level_clip(
                    lp,
                    level,
                    [f64::from(x) + 0.5, 66.0, 6.5],
                    [f64::from(x) + 0.5, 63.0, 6.5],
                    ClipBlock::Collider,
                    ClipFluid::None,
                    CollisionContext::Empty,
                ))
                .map(|hit| hit.location[1]);
                assert_eq!(collider, Some(64.5), "{pos:?}: the published collision");
            }
            assert!(offset_seen, "some column's outline is offset");
        });
    });
}

/// With no declared offset keys, a bamboo template moves its published outline to the
/// vanilla column, not its published collision. The outline ray only crosses the moved box.
#[test]
#[ignore = "daily"]
fn inherited_published_outline_hits_at_the_template_column() {
    if fresh("inherited_published_outline_hits_at_the_template_column") {
        return;
    }
    with_bus(|game| {
        game.with_turn(|game, lp| {
            let pos = [1, 64, 2];
            let entity = place(game, lp, TUFT, pos);
            assert_eq!(
                game.block_entity_set_shapes(lp, entity, Some(shapes(&[HALF], &[THIN]))),
                Ok(true)
            );
            // Vanilla's XZ column offset at (1, 2) is (-0.1166666597, -0.1833333299).
            let x = 1.3833333402872086;
            let z = 2.3166666701436043;
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            let ray = |mode| {
                found(game.level_clip(
                    lp,
                    level,
                    [x, 66.0, z],
                    [x, 63.0, z],
                    mode,
                    ClipFluid::None,
                    CollisionContext::Empty,
                ))
                .map(|hit| (hit.block, hit.location))
            };
            assert_eq!(ray(ClipBlock::Outline), Some((pos, [x, 64.25, z])));
            assert_eq!(ray(ClipBlock::Collider), Some((pos, [x, 64.5, z])));
            let [bounds]: [[f64; 6]; 1] = game.outline_boxes(lp, pos).try_into().unwrap();
            assert!((bounds[0] - 1.3333333402872086).abs() < 1.0e-12);
            assert!((bounds[2] - 2.2666666701436043).abs() < 1.0e-12);
        });
    });
}

/// A publish that a transaction aborts puts the old shape back and tells the neighbours, as the
/// publish did: the water beside the block is scheduled again to read the restored shape.
#[test]
#[ignore = "daily"]
fn an_aborted_publish_restores_the_shape_and_notifies_the_neighbours() {
    if fresh("an_aborted_publish_restores_the_shape_and_notifies_the_neighbours") {
        return;
    }
    with_bus(|game| {
        game.with_turn(|game, lp| {
            let pos = [2, 64, 2];
            let state = game.pack.assets.registry.default_state(BUS).unwrap();
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            publish(game, lp, pos, shapes(&[HALF], &[SMALL]));
            let water = game
                .pack
                .assets
                .registry
                .default_state("minecraft:water")
                .unwrap();
            assert!(
                game.level_set_block(lp, level, [3, 64, 2], water, BlockUpdateFlags::NONE)
                    .unwrap()
            );
            let entity = game.block_entity(lp, level, pos).unwrap();
            game.storage_scope(lp, |game, lp, _| {
                assert_eq!(
                    game.block_entity_set_shapes(lp, entity, Some(shapes(&[LOW], &[TALL]))),
                    Ok(true)
                );
                // What the publish scheduled is dropped, so only the abort's notice can schedule again.
                let chunk = sunrise_core::position::ChunkPos::new(0, 0);
                lp.common.lv.block_ticks.remove_chunk(chunk);
                lp.common.lv.block_ticks.add_empty_chunk(chunk).unwrap();
                assert_eq!(lp.common.lv.block_ticks.fluids.count(), 0);
                ((), false)
            });
            assert_eq!(
                game.collect_level_block_shape(lp, level, state, pos, BlockShapeKind::Collision),
                Some(vec![HALF])
            );
            assert!(
                lp.common.lv.block_ticks.fluids.count() > 0,
                "the aborted publish told the water beside it"
            );
        });
    });
}

/// #7570: `BlockPart::outline_shape` reads its scoped `LevelSide` host and query facts across
/// client selection/drawing, server `clip_ray`/`LevelRef::clip`, exact reach limits, striders,
/// and LAN guest aiming rays, while leaving collision unchanged and unsubscribed blocks zero-cost.
#[test]
#[ignore = "daily"]
fn outline_shape_part_targets_and_draws_for_held_configurator() {
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    if fresh("outline_shape_part_targets_and_draws_for_held_configurator") {
        return;
    }
    const TRANSMITTER: &str = "shapes:transmitter";
    const PLAIN: &str = "shapes:plain_bus";
    const CONFIGURATOR: &str = "minecraft:blaze_rod";
    const PART_BOX: [f64; 6] = [0.25, 0.25, 0.25, 0.75, 0.75, 0.75];
    const NEIGHBOR_BOX: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 0.25, 1.0];
    const STRIDER_BOX: [f64; 6] = [0.125, 0.0, 0.125, 0.875, 0.875, 0.875];
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static FIRST_QUERY: Mutex<Option<(Option<u32>, bool)>> = Mutex::new(None);
    CALLS.store(0, Ordering::SeqCst);

    struct TransmitterPart;
    #[mod_api::sunrise_part]
    impl mod_api::BlockPart for TransmitterPart {
        fn outline_shape(
            &self,
            level: mod_api::LevelSide<'_>,
            event: &mut mod_api::OutlineShapeEvent<'_>,
        ) {
            CALLS.fetch_add(1, Ordering::SeqCst);
            FIRST_QUERY.lock().unwrap().get_or_insert((
                event.query.entity(lp),
                event.query.is_holding_item(CONFIGURATOR),
            ));
            let (mod_api::LevelSide::Server(host) | mod_api::LevelSide::Client(host)) = level;
            let above = [event.pos.x, event.pos.y + 1, event.pos.z];
            if host.block_state(above).and_then(|s| host.state_block(s)) == Some("minecraft:stone")
            {
                *event.shape = Some(mod_api::VoxelShape::try_from_boxes(&[NEIGHBOR_BOX]).unwrap());
            } else if event
                .query
                .can_stand_on_fluid("minecraft:empty", "minecraft:lava")
            {
                *event.shape = Some(mod_api::VoxelShape::try_from_boxes(&[STRIDER_BOX]).unwrap());
            } else if event.query.is_holding_item(CONFIGURATOR) {
                *event.shape = Some(mod_api::VoxelShape::try_from_boxes(&[PART_BOX]).unwrap());
            }
        }
    }

    struct TransmitterMod;
    #[mod_api::__subscriptions]
    impl Hooks for TransmitterMod {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            r.block_entity_type("bus")
                .blocks(&[TRANSMITTER, PLAIN])
                .build();
            let key = r.block_key(TRANSMITTER);
            r.block_part(key, TransmitterPart);
        }
        fn blocks(&self, _: &RegistrationContext, event: &mut BlocksEvent<'_>) {
            for id in [TRANSMITTER, PLAIN] {
                let mut block = mod_api::Block::new(id, "minecraft:stone");
                block.shapes_from_block_entity = true;
                event.register(block).unwrap();
            }
        }
    }

    let mods: Mods = vec![ModEntry::new("shapes", Box::new(TransmitterMod))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        mod_api::__private::mark_game_thread();
        let base = crate::prepared_test_root::prepared_root(&[]);
        let root =
            sunrise_gameplay_common::game::mods::content_root(&base, &Default::default()).unwrap();

        // Client side: selection raycast (`clip_ray`) and drawn outline (`outline_edges_iter`).
        #[cfg(feature = "client")]
        {
            let expected_edges = |boxes: &[[f64; 6]], pos: [i32; 3]| -> Vec<[f64; 6]> {
                let shape = mod_api::__private::voxel_shape_into_core(
                    mod_api::VoxelShape::try_from_boxes(boxes).unwrap(),
                );
                shape
                    .edges()
                    .into_iter()
                    .map(|e| std::array::from_fn(|i| f64::from(pos[i % 3]) + e[i]))
                    .collect()
            };
            sunrise_client_gameplay::game::native_entity_refs::tests::with_game_role_client(
                root.prepared().to_path_buf(),
                sunrise_gameplay_common::game::execution_role::ExecutionRole::Client,
                |game| {
                    game.with_here(|game, lp| {
                        lp.common
                            .lv
                            .world
                            .chunks
                            .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
                        lp.common
                            .pl
                            .player
                            .set_live(sunrise_sim::motion::PlayerMotion::new(
                                game.common.motion,
                                Vec3::new(2.5, 66.0, 2.5),
                            ));
                        let tx_pos = [2, 64, 2];
                        let plain_pos = [5, 64, 2];
                        let tx_state = game
                            .common
                            .pack
                            .assets
                            .registry
                            .default_state(TRANSMITTER)
                            .unwrap();
                        let plain_state = game
                            .common
                            .pack
                            .assets
                            .registry
                            .default_state(PLAIN)
                            .unwrap();
                        let stone_state = game
                            .common
                            .pack
                            .assets
                            .registry
                            .default_state("minecraft:stone")
                            .unwrap();
                        let air_state = lp.common.lv.world.air;
                        lp.common
                            .lv
                            .world
                            .set(tx_pos[0], tx_pos[1], tx_pos[2], tx_state)
                            .unwrap();
                        lp.common
                            .lv
                            .world
                            .set(plain_pos[0], plain_pos[1], plain_pos[2], plain_state)
                            .unwrap();
                        let published = Arc::new(
                        sunrise_level::chunk::block_entity::published_shapes::PublishedShapes::new(
                            shapes(&[FULL], &[HALF]),
                        )
                        .unwrap(),
                    );
                        for pos in [tx_pos, plain_pos] {
                            let mut be = sunrise_level::chunk::block_entity::ModBlockEntity::new(
                                "shapes:bus".into(),
                                Default::default(),
                            );
                            be.set_shapes(Some(Arc::clone(&published)));
                            lp.common.lv.world.block_entities.insert(
                                (pos[0], pos[1], pos[2]),
                                sunrise_level::chunk::block_entity::BlockEntity::Mod(Box::new(be)),
                            );
                        }
                        lp.common.pl.inventory[0] =
                            Some(sunrise_items::items::ItemStack::new(CONFIGURATOR, 1));
                        lp.common.pl.inventory[1] =
                            Some(sunrise_items::items::ItemStack::new("minecraft:stick", 1));

                        // Configurator in hand: targeted box and drawn outline both use PART_BOX.
                        lp.common.pl.selected = 0;
                        game.common.sync_main_hand(&mut lp.common);
                        let center_hit = game
                            .clip_ray(lp, [2.5, 66.0, 2.5], [0.0, -1.0, 0.0], 5.0)
                            .expect("center hits part box");
                        assert_eq!(center_hit.pos, tx_pos);
                        assert_eq!(center_hit.point[1], 64.75);
                        // Exact reach endpoint (y = 65.75 - 1.0 == 64.75) misses, matching VoxelShape::clip.
                        assert!(
                            game.clip_ray(lp, [2.5, 65.75, 2.5], [0.0, -1.0, 0.0], 1.0)
                                .is_none(),
                            "exact-endpoint ray misses part box"
                        );
                        assert!(
                            game.clip_ray(lp, [2.1, 66.0, 2.1], [0.0, -1.0, 0.0], 5.0)
                                .is_none(),
                            "corner outside part box misses while configurator is held"
                        );
                        let drawn: Vec<_> = game.outline_edges_iter(lp, tx_state, tx_pos).collect();
                        assert_eq!(drawn, expected_edges(&[PART_BOX], tx_pos));

                        // Live level read via scoped LevelSide host on both selection and drawing.
                        lp.common.pl.selected = 1;
                        game.common.sync_main_hand(&mut lp.common);
                        lp.common
                            .lv
                            .world
                            .set(tx_pos[0], tx_pos[1] + 1, tx_pos[2], stone_state)
                            .unwrap();
                        let live_hit = game
                            .clip_ray(lp, [1.5, 64.1, 2.5], [1.0, 0.0, 0.0], 2.0)
                            .expect("side ray hits neighbor-driven box");
                        assert_eq!(live_hit.pos, tx_pos);
                        assert!(
                            game.clip_ray(lp, [1.5, 64.4, 2.5], [1.0, 0.0, 0.0], 2.0)
                                .is_none(),
                            "above 0.25 misses neighbor-driven box"
                        );
                        let live_drawn: Vec<_> =
                            game.outline_edges_iter(lp, tx_state, tx_pos).collect();
                        assert_eq!(live_drawn, expected_edges(&[NEIGHBOR_BOX], tx_pos));
                        lp.common
                            .lv
                            .world
                            .set(tx_pos[0], tx_pos[1] + 1, tx_pos[2], air_state)
                            .unwrap();

                        // Another item in hand: both targeting and drawn outline fall back to HALF.
                        let corner_hit = game
                            .clip_ray(lp, [2.1, 66.0, 2.1], [0.0, -1.0, 0.0], 5.0)
                            .expect("corner hits published half-box");
                        assert_eq!(corner_hit.pos, tx_pos);
                        assert_eq!(corner_hit.point[1], 64.5);
                        let drawn_fallback: Vec<_> =
                            game.outline_edges_iter(lp, tx_state, tx_pos).collect();
                        assert_eq!(drawn_fallback, expected_edges(&[HALF], tx_pos));

                        // Plain block without an outline_shape part keeps its published shape at zero calls.
                        lp.common.pl.selected = 0;
                        game.common.sync_main_hand(&mut lp.common);
                        let before = CALLS.load(Ordering::SeqCst);
                        let plain_hit = game
                            .clip_ray(lp, [5.1, 66.0, 2.1], [0.0, -1.0, 0.0], 5.0)
                            .expect("plain block hits published half-box");
                        assert_eq!(plain_hit.pos, plain_pos);
                        assert_eq!(plain_hit.point[1], 64.5);
                        let plain_edges: Vec<_> = game
                            .outline_edges_iter(lp, plain_state, plain_pos)
                            .collect();
                        assert_eq!(plain_edges, expected_edges(&[HALF], plain_pos));
                        assert_eq!(
                            CALLS.load(Ordering::SeqCst),
                            before,
                            "unsubscribed block never invokes outline_shape"
                        );
                    })
                },
            );
        }

        // Server side: selection, LevelRef::clip (reach + strider + live level), and LAN guest aim.
        with_game_at(root.prepared().to_path_buf(), |game| {
            game.with_turn(|game, lp| {
                game.options.dedicated = Some(Vec::new());
                use sunrise_gameplay::game::native_entity_refs::tests::{
                    bind_local_player, prepare_entity_ticking_neighborhood,
                };
                prepare_entity_ticking_neighborhood(
                    game,
                    lp,
                    sunrise_core::position::ChunkPos::new(0, 0),
                );
                lp.common
                    .pl
                    .player
                    .set_live(sunrise_sim::motion::PlayerMotion::new(
                        game.motion,
                        Vec3::new(2.5, 66.0, 2.5),
                    ));
                bind_local_player(game, lp, 20, 123);
                game.update_chunk_tickets(lp);
                let pos = [2, 64, 2];
                let plain_pos = [5, 64, 2];
                let entity = place(game, lp, TRANSMITTER, pos);
                assert_eq!(
                    game.block_entity_set_shapes(lp, entity, Some(shapes(&[FULL], &[HALF]))),
                    Ok(true)
                );
                let plain_entity = place(game, lp, PLAIN, plain_pos);
                assert_eq!(
                    game.block_entity_set_shapes(lp, plain_entity, Some(shapes(&[FULL], &[HALF]))),
                    Ok(true)
                );
                lp.common.pl.inventory[0] =
                    Some(sunrise_items::items::ItemStack::new(CONFIGURATOR, 1));
                lp.common.pl.inventory[1] =
                    Some(sunrise_items::items::ItemStack::new("minecraft:stick", 1));
                let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
                let player_ref = game.entity(lp, 20).expect("resident player");

                // Exact-endpoint agreement between `clip_ray` and `LevelRef::clip(Outline)`.
                lp.common.pl.selected = 0;
                game.common.sync_main_hand(&mut lp.common);
                let hit = game
                    .clip_ray(lp, [2.5, 66.0, 2.5], [0.0, -1.0, 0.0], 5.0)
                    .expect("server ray hits part box");
                assert_eq!(hit.point[1], 64.75);
                assert!(
                    game.clip_ray(lp, [2.5, 65.75, 2.5], [0.0, -1.0, 0.0], 1.0)
                        .is_none(),
                    "server clip_ray misses exact endpoint"
                );
                assert_eq!(
                    game.level_clip(
                        lp,
                        level,
                        [2.5, 65.75, 2.5],
                        [2.5, 64.75, 2.5],
                        ClipBlock::Outline,
                        ClipFluid::None,
                        CollisionContext::Entity(player_ref),
                    ),
                    Ok(ClipOutcome::Miss),
                    "LevelRef::clip(Outline) misses exact endpoint"
                );
                assert_eq!(
                    found(game.level_clip(
                        lp,
                        level,
                        [2.5, 65.75, 2.5],
                        [2.5, 64.74, 2.5],
                        ClipBlock::Outline,
                        ClipFluid::None,
                        CollisionContext::Entity(player_ref),
                    ))
                    .map(|h| h.location[1]),
                    Some(64.75)
                );
                assert!(
                    game.clip_ray(lp, [2.1, 66.0, 2.1], [0.0, -1.0, 0.0], 5.0)
                        .is_none()
                );

                // Strider entity clip reports `can_stand_on_fluid("minecraft:lava") == true`.
                let strider = game
                    .level_summon(
                        lp,
                        level,
                        "minecraft:strider",
                        [2.5, 66.0, 2.5],
                        Default::default(),
                    )
                    .expect("summon strider")
                    .expect("strider entity");
                assert_eq!(
                    found(game.level_clip(
                        lp,
                        level,
                        [2.5, 66.0, 2.5],
                        [2.5, 63.0, 2.5],
                        ClipBlock::Outline,
                        ClipFluid::None,
                        CollisionContext::Entity(strider),
                    ))
                    .map(|h| h.location[1]),
                    Some(64.875),
                    "strider outline clip sees lava standability"
                );

                // Live level read via scoped LevelSide on server.
                lp.common.pl.selected = 1;
                game.common.sync_main_hand(&mut lp.common);
                let stone_state = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:stone")
                    .unwrap();
                let air_state = lp.common.lv.world.air;
                game.level_set_block(
                    lp,
                    level,
                    [pos[0], pos[1] + 1, pos[2]],
                    stone_state,
                    BlockUpdateFlags::NONE,
                )
                .unwrap();
                assert!(
                    game.clip_ray(lp, [1.5, 64.1, 2.5], [1.0, 0.0, 0.0], 2.0)
                        .is_some()
                );
                assert!(
                    game.clip_ray(lp, [1.5, 64.4, 2.5], [1.0, 0.0, 0.0], 2.0)
                        .is_none()
                );
                game.level_set_block(
                    lp,
                    level,
                    [pos[0], pos[1] + 1, pos[2]],
                    air_state,
                    BlockUpdateFlags::NONE,
                )
                .unwrap();

                let before = CALLS.load(Ordering::SeqCst);
                let plain_hit = game
                    .clip_ray(lp, [5.1, 66.0, 2.1], [0.0, -1.0, 0.0], 5.0)
                    .expect("server plain block hits published half-box");
                assert_eq!(plain_hit.pos, plain_pos);
                assert_eq!(plain_hit.point[1], 64.5);
                assert_eq!(CALLS.load(Ordering::SeqCst), before);
                let collider = found(game.level_clip(
                    lp,
                    level,
                    [2.1, 66.0, 2.1],
                    [2.1, 63.0, 2.1],
                    ClipBlock::Collider,
                    ClipFluid::None,
                    CollisionContext::Empty,
                ))
                .map(|h| h.location[1]);
                assert_eq!(
                    collider,
                    Some(65.0),
                    "collision stays on published FULL box"
                );

                let hit = game
                    .clip_ray(lp, [2.1, 66.0, 2.1], [0.0, -1.0, 0.0], 5.0)
                    .expect("server ray falls back to published HALF box");
                assert_eq!(hit.point[1], 64.5);

                // Mob interactions call look_at_entity before the guest swap. Attacks on mobs bypass it.
                let target_mob = game
                    .level_summon(
                        lp,
                        level,
                        "minecraft:pig",
                        [4.5, 64.0, 2.5],
                        Default::default(),
                    )
                    .expect("summon pig")
                    .expect("pig entity");
                let _rx = sunrise_gameplay::game::lan::world_spawn_sync_tests::host_for(game, lp);
                let key = game.server.lan.as_mut().unwrap().hub.guests.update(0, |g| {
                    g.dimension = "minecraft:overworld".into();
                    g.player
                });
                let (items, mut body) =
                    sunrise_sim::lan::PlayerBodies::both(&mut game.server.players, key).unwrap();
                body.seed([0.5, 63.0, 2.5]);
                *items.selected = 0;
                items.items.inventory[0] =
                    Some(sunrise_items::items::ItemStack::new(CONFIGURATOR, 1));
                // Host holds stick (slot 1), guest holds configurator (slot 0).
                lp.common.pl.selected = 1;
                game.common.sync_main_hand(&mut lp.common);
                *FIRST_QUERY.lock().unwrap() = None;
                game.guest_interact(
                    lp,
                    1,
                    0,
                    target_mob.id().get() as i32,
                    Hand::Main,
                    [0.0, 0.5, 0.0],
                )
                .expect("guest interaction is in range");
                assert_eq!(*FIRST_QUERY.lock().unwrap(), Some((Some(1), true)));
            });
        });
    });
}

use sunrise_gameplay_common::game::transactions::TransactionsGameExt as _;

use sunrise_gameplay_common::game::native_block_entity_read::NativeBlockEntityReadGameExt1 as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt5 as _;
