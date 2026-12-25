//! The `collision_shape` Part method (vanilla's `getCollisionShape` with its `CollisionContext`).
//! The client library asks through `native_client_hooks` from inside a move; only a state whose
//! block has a subscribing part is converted, and a part that faults loses only its answer.
use super::api_values::{TryIntoApi, block_state};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use sunrise_core::{geometry::VoxelShape, position::BlockPos};
use sunrise_world::{
    block_collision::BlockCollisionRegistry, native_load_context::LoopContext,
    part_collision::InParts, registry::BlockStateId,
};

thread_local! {
    /// The parts of the level being ticked, kept between ticks so their answers' storage and the
    /// names they share are not built again each tick.
    static PARTS: RefCell<Option<Rc<sunrise_sim::collision_parts::ModParts>>> =
        const { RefCell::new(None) };
}

/// Dispatches through the shared Part dispatcher, which restores only the failed
/// invocation's output on unwind. Native callers receive the already-built shape.
pub fn collision_shape(
    context: &LoopContext,
    pos: BlockPos,
    state: BlockStateId,
    query: &mod_api::CollisionQuery,
    shape: &mut Option<VoxelShape>,
) {
    if !block_state::block_listens(mod_api::HookId::CollisionShape, state) {
        return;
    }
    let Ok(api_state) = state.try_into_api() else {
        return;
    };
    let mut answer = None;
    mod_api::dispatch_collision_shape(
        &sunrise_level::api_context::LoopReader(context).context(),
        pos,
        api_state,
        query,
        &mut answer,
    );
    *shape = answer.map(mod_api::__private::voxel_shape_into_core);
}

/// Marks the states of `collision` whose parts answer `collision_shape`, and only them.
fn mark_part_states(collision: &BlockCollisionRegistry<'_>) {
    collision.set_part_states(
        (0..collision.registry().len())
            .map(|id| BlockStateId(id as u32))
            .filter(|state| block_state::block_listens(mod_api::HookId::CollisionShape, *state)),
    );
}

/// Enables the level's collision parts for this thread and dimension only when a part subscribes.
fn enter_parts(context: &Arc<LoopContext>, dimension: &str) -> Option<InParts> {
    mod_api::__private::has_scoped_hook(mod_api::HookId::CollisionShape).then(|| {
        let parts = PARTS.with_borrow_mut(|slot| {
            let parts = slot.get_or_insert_with(|| {
                Rc::new(sunrise_sim::collision_parts::ModParts::new(Arc::clone(
                    context,
                )))
            });
            parts.begin_tick(context, dimension);
            Rc::clone(parts)
        });
        InParts::enter(parts)
    })
}

impl crate::game::CommonGame<'_> {
    /// Marks the states whose parts answer `collision_shape` in the collision tables, so scans
    /// keep them in the cells around their own. Between ticks, after the parts are resolved.
    pub(in crate::game) fn mark_collision_shape_states(&self) {
        mark_part_states(self.collision);
    }

    /// The parts that answer this tick's collision queries, until the guard drops: none when no
    /// mod has a part that answers them, so the tick pays nothing.
    pub fn collision_parts(&self, lp: &crate::game::CommonTurn) -> Option<InParts> {
        enter_parts(&self.loop_context, lp.lv.dim().id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use sunrise_world::native_load_context::{DataLoadOrigin, LoadContext, LoadInputs, LoopSide};

    #[derive(Clone, Copy)]
    enum Mode {
        Answer,
        Panic,
        Refuse,
        Observe,
    }
    /// One Part type per mod: a block takes a Part type once (`insert_part`).
    struct Part<const MOD: u8>(Mode, Arc<AtomicUsize>);
    #[mod_api::sunrise_part]
    impl<const MOD: u8> mod_api::BlockPart for Part<MOD> {
        fn collision_shape(
            &self,
            _: &dyn mod_api::LoopContext,
            event: &mut mod_api::CollisionShapeEvent<'_>,
        ) {
            self.1.fetch_add(1, Ordering::SeqCst);
            let half = [[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]];
            match self.0 {
                Mode::Answer => {
                    *event.shape = Some(mod_api::VoxelShape::try_from_boxes(&half).unwrap())
                }
                Mode::Panic => {
                    *event.shape = Some(mod_api::VoxelShape::empty());
                    panic!("a part that faults");
                }
                Mode::Refuse => {
                    if let Ok(shape) = mod_api::VoxelShape::try_from_boxes(&[[f64::NAN; 6]]) {
                        *event.shape = Some(shape);
                    }
                }
                Mode::Observe => {
                    assert!(event.shape.as_ref().unwrap().boxes().eq(half));
                    *event.shape = Some(mod_api::VoxelShape::empty());
                }
            }
        }
    }

    #[test]
    fn a_failed_shape_answer_does_not_erase_other_parts_on_the_same_block() {
        let calls: Vec<_> = (0..4).map(|_| Arc::new(AtomicUsize::new(0))).collect();
        struct Listener(Mode, Arc<AtomicUsize>);
        #[mod_api::__subscriptions]
        impl mod_api::Hooks for Listener {
            fn register(
                &self,
                registrar: &mut dyn mod_api::Registrar,
                _: &mod_api::RegistrationContext,
            ) {
                let key = registrar.block_key("minecraft:stone");
                let calls = self.1.clone();
                match self.0 {
                    Mode::Answer => registrar.block_part(key, Part::<0>(self.0, calls)),
                    Mode::Panic => registrar.block_part(key, Part::<1>(self.0, calls)),
                    Mode::Refuse => registrar.block_part(key, Part::<2>(self.0, calls)),
                    Mode::Observe => registrar.block_part(key, Part::<3>(self.0, calls)),
                }
            }
        }
        let mods: mod_api::Mods = [
            ("shape_a", Mode::Answer),
            ("shape_b", Mode::Panic),
            ("shape_c", Mode::Refuse),
            ("shape_d", Mode::Observe),
        ]
        .into_iter()
        .zip(&calls)
        .map(|((id, mode), calls)| {
            mod_api::ModEntry::new(id, Box::new(Listener(mode, calls.clone())))
        })
        .collect::<Vec<_>>()
        .into();
        mod_platform::testing::with_mods(mods.clone(), || {
            mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
            let facts = r#"{"defaults":{"minecraft:air":3,"minecraft:stone":0,"minecraft:dirt":1,"minecraft:gravel":2},"states":[["s",false,false,"","minecraft:stone"],["d",false,false,"","minecraft:dirt"],["g",false,false,"","minecraft:gravel"],["a",true,false,"","minecraft:air"]]}"#;
            let registry =
                sunrise_world::registry::BlockRegistry::from_facts_json(facts.as_bytes()).unwrap();
            crate::game::api_values::resolve_block_definitions(&registry).unwrap();
            mod_api::__private::resolve_parts(
                &Default::default(),
                &Default::default(),
                mod_api::__private::KnownIds {
                    block: &|_| true,
                    item: &|_| false,
                },
            )
            .unwrap();
            let inputs = Arc::new(LoadInputs::new(Default::default(), std::env::temp_dir()));
            let context = LoadContext::new(DataLoadOrigin::ServerDataLoad, inputs, [])
                .loop_context(LoopSide::Server, [] as [&str; 0]);
            let ask = |state: u32| {
                let mut shape = None;
                collision_shape(
                    &context,
                    BlockPos::new(1, 64, 1),
                    BlockStateId(state),
                    &mod_api::CollisionQuery::default(),
                    &mut shape,
                );
                shape
            };
            for _ in 0..2 {
                assert!(ask(0).unwrap().is_empty());
            }
            for count in calls {
                assert_eq!(count.load(Ordering::SeqCst), 2);
            }
        });
    }

    /// `minecraft:air` (state 0) and `minecraft:stone` (state 1, a full cube) as the registry and
    /// the collision tables have them.
    fn stone_tables() -> (
        sunrise_world::registry::BlockRegistry,
        sunrise_core::nbt::Tag,
    ) {
        use sunrise_core::{
            geometry::{Axis, VoxelShape},
            nbt::Tag,
        };
        let names = || {
            ["minecraft:air", "minecraft:stone"]
                .map(|name| Tag::String(name.into()))
                .to_vec()
        };
        let registry = sunrise_world::registry::BlockRegistry::from_nbt(&Tag::compound([
            ("DataVersion", Tag::Int(sunrise_world::DATA_VERSION)),
            ("states", Tag::List(names())),
            (
                "defaults",
                Tag::compound([
                    ("minecraft:air", Tag::Int(0)),
                    ("minecraft:stone", Tag::Int(1)),
                ]),
            ),
        ]))
        .unwrap();
        let empty = VoxelShape::empty();
        let (min, max) = empty.discrete_bounds();
        let axes = empty.cube_coordinate_axes();
        let bits = |axis| {
            Tag::LongArray(
                empty
                    .coordinates(axis)
                    .iter()
                    .map(|n| n.to_bits() as i64)
                    .collect(),
            )
        };
        let air = Tag::compound([
            ("canonical", Tag::Byte(0)),
            ("cube", Tag::Byte(i8::from(empty.is_cube()))),
            (
                "cube_axes",
                Tag::Byte((axes[0] as i8) | ((axes[1] as i8) << 1) | ((axes[2] as i8) << 2)),
            ),
            ("x", bits(Axis::X)),
            ("y", bits(Axis::Y)),
            ("z", bits(Axis::Z)),
            ("occupied", Tag::ByteArray(vec![])),
            ("discrete_min", Tag::IntArray(min.to_vec())),
            ("discrete_max", Tag::IntArray(max.to_vec())),
        ]);
        let one = Tag::LongArray(vec![0, 1.0f64.to_bits() as i64]);
        let cube = Tag::compound([
            ("canonical", Tag::Byte(0)),
            ("cube", Tag::Byte(1)),
            ("cube_axes", Tag::Byte(7)),
            ("x", one.clone()),
            ("y", one.clone()),
            ("z", one),
            ("occupied", Tag::ByteArray(vec![1])),
            ("discrete_min", Tag::IntArray(vec![0; 3])),
            ("discrete_max", Tag::IntArray(vec![1; 3])),
        ]);
        let table = Tag::compound([
            ("DataVersion", Tag::Int(sunrise_world::DATA_VERSION)),
            ("states", Tag::List(names())),
            ("shapes", Tag::List(vec![cube, air])),
            ("cached_shapes", Tag::IntArray(vec![1, 0])),
        ]);
        (registry, table)
    }

    fn stone_tables_passable() -> (
        sunrise_world::registry::BlockRegistry,
        sunrise_core::nbt::Tag,
    ) {
        let (registry, mut table) = stone_tables();
        if let sunrise_core::nbt::Tag::Compound(ref mut fields) = table {
            fields.insert(
                "cached_shapes".into(),
                sunrise_core::nbt::Tag::IntArray(vec![1, 1]),
            );
        }
        (registry, table)
    }

    fn two_state_facts(
        registry: &sunrise_world::registry::BlockRegistry,
    ) -> sunrise_items::blocks::BlockFacts {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("gameplay-facts.json"),
            serde_json::json!({
                "states": [
                    {"id": 0, "sound": {"identity": "other"}},
                    {"id": 1, "sound": {"identity": "other"}},
                ]
            })
            .to_string(),
        )
        .unwrap();
        let behaviours = serde_json::json!({
            "states": [[0, 0], [0, 0]],
            "blocks": [
                {"name": "minecraft:air", "class": ["AirBlock", "Block"]},
                {"name": "minecraft:stone", "class": ["Block"]},
            ]
        });
        sunrise_items::blocks::BlockFacts::load_with_behaviour_json(
            dir.path(),
            registry,
            &behaviours,
        )
        .unwrap()
    }

    /// A block part alone opens the collision gate for player 7 in the overworld.
    #[test]
    fn a_registered_part_gives_a_moving_entity_its_shape() {
        use sunrise_core::geometry::{Aabb, Vec3};
        use sunrise_level::{chunk::Chunk, collisions::SceneCollisions, world::World};
        use sunrise_world::{
            collision_context::{CollisionContext, CollisionEntity, EntityContextKind},
            entity_obstruction::EntityIdentity,
        };
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        struct Barrier;
        #[mod_api::sunrise_part]
        impl mod_api::BlockPart for Barrier {
            fn collision_shape(
                &self,
                _: &dyn mod_api::LoopContext,
                event: &mut mod_api::CollisionShapeEvent<'_>,
            ) {
                ASKED.fetch_add(1, Ordering::SeqCst);
                if event.query.kind() == mod_api::CollisionEntityKind::Player
                    && event.query.entity() == Some(7)
                    && event.query.dimension() == Some("minecraft:overworld")
                {
                    *event.shape = Some(mod_api::VoxelShape::empty());
                }
            }
        }
        #[derive(Default)]
        struct Walker;
        #[mod_api::__subscriptions]
        impl mod_api::Hooks for Walker {
            fn register(
                &self,
                registrar: &mut dyn mod_api::Registrar,
                _: &mod_api::RegistrationContext,
            ) {
                let stone = registrar.block_key("minecraft:stone");
                registrar.block_part(stone, Barrier);
            }
        }
        let mods: mod_api::Mods =
            vec![mod_api::ModEntry::new("collision_walk", Box::new(Walker))].into();
        crate::game::native_hooks::install_client_hooks();
        mod_platform::testing::with_mods(mods.clone(), || {
            mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
            let (registry, table) = stone_tables();
            crate::game::api_values::resolve_block_definitions(&registry).unwrap();
            mod_api::__private::resolve_parts(
                &Default::default(),
                &Default::default(),
                mod_api::__private::KnownIds {
                    block: &|_| true,
                    item: &|_| false,
                },
            )
            .unwrap();
            let cached =
                sunrise_world::collision::CachedCollisionRegistry::from_nbt(&table, &registry)
                    .unwrap();
            let binding = BlockCollisionRegistry::new(Arc::new(cached)).unwrap();
            mark_part_states(&binding);
            let inputs = Arc::new(LoadInputs::new(Default::default(), std::env::temp_dir()));
            let context = Arc::new(
                LoadContext::new(DataLoadOrigin::ServerDataLoad, inputs, [])
                    .loop_context(LoopSide::Server, [] as [&str; 0]),
            );
            let mut world = World::new(BlockStateId(0), 0);
            world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            world.set(1, 64, 1, BlockStateId(1)).unwrap();
            // A player standing west of the stone walks a block east into it.
            let walk = |id: u64| {
                let body = Aabb::new(Vec3::new(0.3, 64.0, 1.2), Vec3::new(0.9, 65.8, 1.8));
                let delta = Vec3::new(1.0, 0.0, 0.0);
                let mut scene = SceneCollisions {
                    world: &world,
                    binding: &binding,
                    subject: None,
                };
                let mut gate = sunrise_sim::move_gate::armed(
                    &context,
                    id as u32,
                    "minecraft:player",
                    sunrise_world::entity_move::MoverType::Player,
                    delta,
                );
                let player = CollisionContext::for_entity(
                    CollisionEntity {
                        identity: EntityIdentity(id),
                        kind: EntityContextKind::Player,
                        y: 64.0,
                        descending: false,
                        main_hand: Some(sunrise_world::collision_context::CollisionItem::EMPTY),
                    },
                    false,
                );
                sunrise_sim::move_gate::scene_resolve_with_context(
                    &mut gate, &mut scene, body, delta, 0.6, true, player,
                )
                .unwrap()
                .x
            };
            ASKED.store(0, Ordering::SeqCst);
            // The level tick's parts, as the client and the server enter them.
            let parts = enter_parts(&context, "minecraft:overworld");
            assert!(
                parts.is_some(),
                "a part that answers collision_shape opens the tick's parts"
            );
            // The body's east face is at x = 0.9 and the stone's west face at x = 1.0, so a
            // stopped player moves 1.0 - 0.9 in f64, which is 0.09999999999999998, not 0.1.
            const TO_THE_FACE: f64 = 0.09999999999999998;
            assert_eq!(walk(7), 1.0, "the barrier is open for player 7");
            assert_eq!(walk(8), TO_THE_FACE, "player 8 stops at the stone's face");
            assert!(ASKED.load(Ordering::SeqCst) > 0);
            drop(parts);
            // The same position in another level is another block to the part.
            let parts = enter_parts(&context, "minecraft:the_nether");
            assert_eq!(walk(7), TO_THE_FACE, "the barrier is the overworld's");
            // Outside the tick's parts the stone is its own cube for everyone, and the part is
            // not asked.
            drop(parts);
            ASKED.store(0, Ordering::SeqCst);
            assert_eq!(walk(7), TO_THE_FACE);
            assert_eq!(ASKED.load(Ordering::SeqCst), 0);
        });
    }

    /// Production arrow, trident, generic projectile and fishing bobber clips hit a projectile-only part with their exact id while non-projectiles pass through.
    #[test]
    fn production_projectile_clips_hit_projectile_only_block_part_and_let_non_projectiles_pass() {
        use std::collections::BTreeSet;
        use std::sync::Mutex;
        use sunrise_core::geometry::{Aabb, Vec3};
        use sunrise_level::{chunk::Chunk, collisions::SceneCollisions, world::World};
        use sunrise_sim::{
            entities::arrows::{self, ArrowScene},
            mobs::Who,
            motion::FluidResources,
            projectiles::{Hit, Projectile, ProjectileKind, ProjectileWorld},
        };
        use sunrise_world::{
            collision_context::{
                CollisionContext, CollisionEntity, CollisionItem, EntityContextKind,
            },
            entity_obstruction::EntityIdentity,
        };

        static SEEN: Mutex<Vec<(mod_api::CollisionEntityKind, Option<u32>)>> =
            Mutex::new(Vec::new());
        struct ProjectileOnlyWall;
        #[mod_api::sunrise_part]
        impl mod_api::BlockPart for ProjectileOnlyWall {
            fn collision_shape(
                &self,
                _: &dyn mod_api::LoopContext,
                event: &mut mod_api::CollisionShapeEvent<'_>,
            ) {
                SEEN.lock()
                    .unwrap()
                    .push((event.query.kind(), event.query.entity()));
                if event.query.kind() == mod_api::CollisionEntityKind::Projectile {
                    *event.shape = Some(
                        mod_api::VoxelShape::try_from_boxes(&[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]])
                            .unwrap(),
                    );
                }
            }
        }
        #[derive(Default)]
        struct ProjectileGateMod;
        #[mod_api::__subscriptions]
        impl mod_api::Hooks for ProjectileGateMod {
            fn register(
                &self,
                registrar: &mut dyn mod_api::Registrar,
                _: &mod_api::RegistrationContext,
            ) {
                let stone = registrar.block_key("minecraft:stone");
                registrar.block_part(stone, ProjectileOnlyWall);
            }
        }

        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "projectile_wall",
            Box::new(ProjectileGateMod),
        )]
        .into();
        crate::game::native_hooks::install_client_hooks();
        mod_platform::testing::with_mods(mods.clone(), || {
            mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
            let (registry, table) = stone_tables_passable();
            crate::game::api_values::resolve_block_definitions(&registry).unwrap();
            mod_api::__private::resolve_parts(
                &Default::default(),
                &Default::default(),
                mod_api::__private::KnownIds {
                    block: &|_| true,
                    item: &|_| false,
                },
            )
            .unwrap();
            let facts = two_state_facts(&registry);
            let fluids =
                FluidResources::from_registry(&registry, &facts, &BTreeSet::new()).unwrap();
            let cached =
                sunrise_world::collision::CachedCollisionRegistry::from_nbt(&table, &registry)
                    .unwrap();
            let binding = BlockCollisionRegistry::new(Arc::new(cached)).unwrap();
            mark_part_states(&binding);
            let inputs = Arc::new(LoadInputs::new(Default::default(), std::env::temp_dir()));
            let context = Arc::new(
                LoadContext::new(DataLoadOrigin::ServerDataLoad, inputs, [])
                    .loop_context(LoopSide::Server, [] as [&str; 0]),
            );
            let mut world = World::new(BlockStateId(0), 0);
            world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            world.set(1, 64, 1, BlockStateId(1)).unwrap();

            let _parts = enter_parts(&context, "minecraft:overworld")
                .expect("collision_shape part opens tick parts");

            // 1. Arrow production clip (`arrows::tick` -> `ArrowScene::clip`).
            SEEN.lock().unwrap().clear();
            let scene = ArrowScene {
                world: &world,
                registry: &registry,
                facts: &facts,
                collision: &binding,
                fluids: &fluids,
                loop_context: &context,
                raining: &|_| false,
                mob_griefing: false,
                tnt_explodes: false,
                mob_hooks: None,
                owners: &(),
            };
            let mut arrow = Projectile::new(
                ProjectileKind::Arrow {
                    base_damage: 2.0,
                    critical: false,
                    effect: None,
                },
                Vec3::new(0.2, 64.5, 1.5),
                None,
            );
            let mut pos = Vec3::new(0.2, 64.5, 1.5);
            let mut random =
                sunrise_core::random::EntityRandom::own(sunrise_core::random::LegacyRandom::new(0));
            let mut vel = Vec3::new(1.5, 0.0, 0.0);
            let (_, arrow_hit) = arrows::tick(
                &mut arrow,
                arrows::ArrowBody {
                    id: 41,
                    pos: &mut pos,
                    vel: &mut vel,
                    random: &mut random,
                },
                &scene,
                &[],
            );
            assert!(
                matches!(
                    arrow_hit,
                    Hit::Block {
                        pos: [1, 64, 1],
                        ..
                    }
                ),
                "arrow should hit projectile-only block: {arrow_hit:?}"
            );
            assert!(
                SEEN.lock()
                    .unwrap()
                    .contains(&(mod_api::CollisionEntityKind::Projectile, Some(41)))
            );

            // 2. Trident production clip (`arrows::clip_block_hit`).
            SEEN.lock().unwrap().clear();
            let trident_hit = arrows::clip_block_hit(
                EntityIdentity(42),
                &world,
                &facts,
                &binding,
                Vec3::new(0.2, 64.5, 1.5),
                Vec3::new(1.5, 0.0, 0.0),
            );
            assert_eq!(
                trident_hit.map(|(_, pos, _)| pos),
                Some(BlockPos::new(1, 64, 1))
            );
            assert!(
                SEEN.lock()
                    .unwrap()
                    .contains(&(mod_api::CollisionEntityKind::Projectile, Some(42)))
            );

            // 3. Generic projectile production clip (`Projectile::tick` via `clip_projectile_blocks`).
            struct ClipProjWorld<'a, 'r> {
                world: &'a World,
                facts: &'a sunrise_items::blocks::BlockFacts,
                collision: &'a BlockCollisionRegistry<'r>,
                projectile: EntityIdentity,
            }
            impl ProjectileWorld for ClipProjWorld<'_, '_> {
                fn clip(&self, from: Vec3, to: Vec3) -> Option<(Vec3, [i32; 3], [i32; 3])> {
                    crate::projectile_world::clip_projectile_blocks(
                        self.world,
                        self.facts,
                        self.collision,
                        self.projectile,
                        from,
                        to,
                        None,
                    )
                }
                fn in_water(&self, _: Aabb) -> bool {
                    false
                }
                fn targets(&self) -> &[(Who, Aabb)] {
                    &[]
                }
            }
            SEEN.lock().unwrap().clear();
            let mut snowball =
                Projectile::new(ProjectileKind::Snowball, Vec3::new(0.2, 64.5, 1.5), None);
            let mut pos = Vec3::new(0.2, 64.5, 1.5);
            let mut random =
                sunrise_core::random::EntityRandom::own(sunrise_core::random::LegacyRandom::new(0));
            let mut vel = Vec3::new(1.5, 0.0, 0.0);
            let proj_world = ClipProjWorld {
                world: &world,
                facts: &facts,
                collision: &binding,
                projectile: EntityIdentity(43),
            };
            let (keep, snowball_hit) = snowball.tick(&proj_world, &mut pos, &mut vel, &mut random);
            assert!(!keep);
            assert!(
                matches!(
                    snowball_hit,
                    Hit::Block {
                        pos: [1, 64, 1],
                        ..
                    }
                ),
                "snowball should hit projectile-only block: {snowball_hit:?}"
            );
            assert!(
                SEEN.lock()
                    .unwrap()
                    .contains(&(mod_api::CollisionEntityKind::Projectile, Some(43)))
            );

            // 4. Fishing bobber production clip (`clip_hook_block`) and movement collision.
            SEEN.lock().unwrap().clear();
            let bobber_hit = crate::game::held_items::clip_hook_block(
                &world,
                &facts,
                &binding,
                EntityIdentity(44),
                Vec3::new(0.2, 64.5, 1.5),
                Vec3::new(1.7, 64.5, 1.5),
            );
            assert_eq!(
                bobber_hit.map(|hit| hit.block),
                Some(BlockPos::new(1, 64, 1))
            );
            assert!(
                SEEN.lock()
                    .unwrap()
                    .contains(&(mod_api::CollisionEntityKind::Projectile, Some(44)))
            );
            SEEN.lock().unwrap().clear();
            let mut scene = SceneCollisions {
                world: &world,
                binding: &binding,
                subject: None,
            };
            let mut gate = sunrise_sim::move_gate::armed(
                &context,
                45,
                "minecraft:fishing_bobber",
                sunrise_world::entity_move::MoverType::SelfMovement,
                Vec3::new(1.0, 0.0, 0.0),
            );
            let bobber_moved = sunrise_sim::move_gate::scene_resolve_with_context(
                &mut gate,
                &mut scene,
                crate::game::fishing_common::bounds(Vec3::new(0.75, 64.5, 1.5)),
                Vec3::new(1.0, 0.0, 0.0),
                0.0,
                false,
                CollisionContext::projectile(EntityIdentity(45), 64.5),
            )
            .unwrap();
            assert!(
                bobber_moved.x < 0.2,
                "bobber movement should stop at projectile-only wall: {bobber_moved:?}"
            );
            assert!(
                SEEN.lock()
                    .unwrap()
                    .contains(&(mod_api::CollisionEntityKind::Projectile, Some(45)))
            );

            // 5. Non-projectiles pass straight through the same projectile-only block.
            for (id, ctx_kind, api_kind, living) in [
                (
                    7_u64,
                    EntityContextKind::Player,
                    mod_api::CollisionEntityKind::Player,
                    true,
                ),
                (
                    8_u64,
                    EntityContextKind::Living,
                    mod_api::CollisionEntityKind::Living,
                    true,
                ),
                (
                    9_u64,
                    EntityContextKind::Item,
                    mod_api::CollisionEntityKind::Item,
                    false,
                ),
                (
                    10_u64,
                    EntityContextKind::Other,
                    mod_api::CollisionEntityKind::Other,
                    false,
                ),
            ] {
                SEEN.lock().unwrap().clear();
                let mut scene = SceneCollisions {
                    world: &world,
                    binding: &binding,
                    subject: None,
                };
                let delta = Vec3::new(1.0, 0.0, 0.0);
                let mut gate = sunrise_sim::move_gate::armed(
                    &context,
                    id as u32,
                    "minecraft:player",
                    sunrise_world::entity_move::MoverType::SelfMovement,
                    delta,
                );
                let mover = CollisionContext::for_entity(
                    CollisionEntity {
                        identity: EntityIdentity(id),
                        kind: ctx_kind,
                        y: 64.0,
                        descending: false,
                        main_hand: living.then_some(CollisionItem::EMPTY),
                    },
                    false,
                );
                let moved = sunrise_sim::move_gate::scene_resolve_with_context(
                    &mut gate,
                    &mut scene,
                    Aabb::new(Vec3::new(0.3, 64.0, 1.2), Vec3::new(0.9, 65.8, 1.8)),
                    delta,
                    0.0,
                    false,
                    mover,
                )
                .unwrap();
                assert_eq!(
                    moved.x, 1.0,
                    "{ctx_kind:?} should pass through projectile-only block"
                );
                assert!(SEEN.lock().unwrap().contains(&(api_kind, Some(id as u32))));
            }
        });
    }

    /// Arrow entity-margin clip publishes the arrow's live y (`source.getY()`), not the margin ray origin `outside.y`.
    #[test]
    fn arrow_margin_clip_publishes_live_arrow_y_not_ray_origin_y() {
        use std::collections::BTreeSet;
        use std::sync::Mutex;
        use sunrise_core::geometry::{Aabb, Vec3};
        use sunrise_level::{chunk::Chunk, world::World};
        use sunrise_sim::{
            entities::arrows::{self, ArrowScene},
            mobs::Who,
            motion::FluidResources,
            projectiles::{Hit, Projectile, ProjectileKind},
        };

        const SLAB: [[f64; 6]; 1] = [[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]];
        static OBSERVED: Mutex<Vec<(Option<u32>, bool)>> = Mutex::new(Vec::new());
        struct SlabBelowLiveY;
        #[mod_api::sunrise_part]
        impl mod_api::BlockPart for SlabBelowLiveY {
            fn collision_shape(
                &self,
                _: &dyn mod_api::LoopContext,
                event: &mut mod_api::CollisionShapeEvent<'_>,
            ) {
                let above =
                    event
                        .query
                        .is_above(&SLAB, [event.pos.x, event.pos.y, event.pos.z], false);
                OBSERVED.lock().unwrap().push((event.query.entity(), above));
                if event.query.kind() == mod_api::CollisionEntityKind::Projectile && !above {
                    *event.shape = Some(mod_api::VoxelShape::try_from_boxes(&SLAB).unwrap());
                }
            }
        }
        #[derive(Default)]
        struct MarginHeightMod;
        #[mod_api::__subscriptions]
        impl mod_api::Hooks for MarginHeightMod {
            fn register(
                &self,
                registrar: &mut dyn mod_api::Registrar,
                _: &mod_api::RegistrationContext,
            ) {
                let stone = registrar.block_key("minecraft:stone");
                registrar.block_part(stone, SlabBelowLiveY);
            }
        }

        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "arrow_margin_y",
            Box::new(MarginHeightMod),
        )]
        .into();
        crate::game::native_hooks::install_client_hooks();
        mod_platform::testing::with_mods(mods.clone(), || {
            mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
            let (registry, table) = stone_tables_passable();
            crate::game::api_values::resolve_block_definitions(&registry).unwrap();
            mod_api::__private::resolve_parts(
                &Default::default(),
                &Default::default(),
                mod_api::__private::KnownIds {
                    block: &|_| true,
                    item: &|_| false,
                },
            )
            .unwrap();
            let facts = two_state_facts(&registry);
            let fluids =
                FluidResources::from_registry(&registry, &facts, &BTreeSet::new()).unwrap();
            let cached =
                sunrise_world::collision::CachedCollisionRegistry::from_nbt(&table, &registry)
                    .unwrap();
            let binding = BlockCollisionRegistry::new(Arc::new(cached)).unwrap();
            mark_part_states(&binding);
            let inputs = Arc::new(LoadInputs::new(Default::default(), std::env::temp_dir()));
            let context = Arc::new(
                LoadContext::new(DataLoadOrigin::ServerDataLoad, inputs, [])
                    .loop_context(LoopSide::Server, [] as [&str; 0]),
            );
            let mut world = World::new(BlockStateId(0), 0);
            world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            world.set(2, 64, 1, BlockStateId(1)).unwrap();

            let _parts = enter_parts(&context, "minecraft:overworld")
                .expect("collision_shape part opens tick parts");
            let scene = ArrowScene {
                world: &world,
                registry: &registry,
                facts: &facts,
                collision: &binding,
                fluids: &fluids,
                loop_context: &context,
                raining: &|_| false,
                mob_griefing: false,
                tnt_explodes: false,
                mob_hooks: None,
                owners: &(),
            };

            // Case A: live y (64.2) < 64.5 < outside.y (64.55), so the slab blocks the margin ray to target center.
            OBSERVED.lock().unwrap().clear();
            let mut low_arrow = Projectile::new(
                ProjectileKind::Arrow {
                    base_damage: 2.0,
                    critical: false,
                    effect: None,
                },
                Vec3::new(0.5, 64.2, 1.5),
                None,
            );
            let mut pos = Vec3::new(0.5, 64.2, 1.5);
            let mut random =
                sunrise_core::random::EntityRandom::own(sunrise_core::random::LegacyRandom::new(0));
            low_arrow.age = 10;
            let mut vel = Vec3::new(2.0, 0.5, 0.0);
            let low_target = [(
                Who::Mob(99),
                Aabb::new(Vec3::new(2.2, 64.0, 1.3), Vec3::new(2.6, 64.4, 1.7)),
            )];
            let (_, low_hit) = arrows::tick(
                &mut low_arrow,
                arrows::ArrowBody {
                    id: 51,
                    pos: &mut pos,
                    vel: &mut vel,
                    random: &mut random,
                },
                &scene,
                &low_target,
            );
            assert!(
                matches!(low_hit, Hit::None),
                "margin clip must use arrow live y (64.2) so slab blocks target: {low_hit:?}"
            );
            let low_seen = OBSERVED.lock().unwrap().clone();
            assert!(
                low_seen.len() >= 2 && low_seen.iter().all(|&(id, above)| id == Some(51) && !above),
                "both flight and margin clips must report live y below slab: {low_seen:?}"
            );

            // Case B: outside.y (64.45) < 64.5 < live y (64.8), so the block stays open and the margin ray hits the target.
            OBSERVED.lock().unwrap().clear();
            let mut high_arrow = Projectile::new(
                ProjectileKind::Arrow {
                    base_damage: 2.0,
                    critical: false,
                    effect: None,
                },
                Vec3::new(0.5, 64.8, 1.5),
                None,
            );
            let mut pos = Vec3::new(0.5, 64.8, 1.5);
            let mut random =
                sunrise_core::random::EntityRandom::own(sunrise_core::random::LegacyRandom::new(0));
            high_arrow.age = 10;
            let mut vel = Vec3::new(2.0, -0.5, 0.0);
            let high_target = [(
                Who::Mob(99),
                Aabb::new(Vec3::new(2.2, 64.0, 1.3), Vec3::new(2.6, 64.2, 1.7)),
            )];
            let (_, high_hit) = arrows::tick(
                &mut high_arrow,
                arrows::ArrowBody {
                    id: 52,
                    pos: &mut pos,
                    vel: &mut vel,
                    random: &mut random,
                },
                &scene,
                &high_target,
            );
            assert!(
                matches!(
                    high_hit,
                    Hit::Entity {
                        who: Who::Mob(99),
                        ..
                    }
                ),
                "margin clip must use arrow live y (64.8) so slab stays open: {high_hit:?}"
            );
            let high_seen = OBSERVED.lock().unwrap().clone();
            assert!(
                high_seen.len() >= 2
                    && high_seen.iter().all(|&(id, above)| id == Some(52) && above),
                "both flight and margin clips must report live y above slab: {high_seen:?}"
            );
        });
    }
}
