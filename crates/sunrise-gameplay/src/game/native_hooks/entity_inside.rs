#[cfg(any(test, feature = "test-support"))]
pub mod sweep_tests {
    /// Sweeps the player's move through two stone blocks; returns velocity x before and after, and whether it died.
    pub fn sweep_game_player(
        game: &mut crate::game::ServerGame<'_>,
        lp: &mut crate::game::server_side::ServerTurn,
    ) -> (f64, f64, bool) {
        game.options.dedicated = Some(Vec::new());
        let stone = game
            .pack
            .assets
            .registry
            .default_state("minecraft:stone")
            .unwrap();
        lp.common.lv.world.chunks.insert(
            (0, 0),
            std::sync::Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)),
        );
        for x in [1, 2] {
            lp.common.lv.world.set(x, 100, 0, stone).unwrap();
        }
        if lp.common.pl.player.is_none() {
            game.hold_console_body(
                lp,
                Box::new(sunrise_sim::motion::PlayerMotion::new(
                    game.motion,
                    sunrise_core::geometry::Vec3::new(0.5, 100.0, 0.5),
                )),
            );
        }
        lp.common.pl.player.as_mut().unwrap().history.add(
            sunrise_world::entity_move::MovementRecord {
                from: sunrise_core::geometry::Vec3::new(0.5, 100.0, 0.5),
                to: sunrise_core::geometry::Vec3::new(2.5, 100.0, 0.5),
                original: None,
            },
        );
        sweep_game_player_live(
            game,
            lp,
            sunrise_core::geometry::Vec3::new(0.5, 100.0, 0.5),
            false,
        )
    }

    /// Runs the player's inside-block sweep: collect, flush live, then finish freezing.
    pub fn sweep_game_player_live(
        game: &mut crate::game::ServerGame<'_>,
        lp: &mut crate::game::server_side::ServerTurn,
        from: sunrise_core::geometry::Vec3,
        with_stuck_pass: bool,
    ) -> (f64, f64, bool) {
        use sunrise_sim::motion::MotionWorld;
        let before = lp.common.pl.player.as_ref().unwrap().velocity.x;
        let effects = {
            let side = server_game_side!(lp; game);
            let damage_tags = sunrise_entity_data::damage::test_generation(&[]);
            let entities: [sunrise_core::geometry::Aabb; 0] = [];
            let mut w = MotionWorld {
                side: &side,
                tag_items: Some(server_world_items!(game)),
                damage_tags: &damage_tags,
                block_registries: Some(&game.common.pack.block_registries),
                loop_context: &game.common.loop_context,
                damage_hooks: &game.common.damage_hooks,
                entities: &entities,
                player: lp.common.pl.player.as_mut().unwrap(),
                scene: &mut lp.common.lv.world,
                assets: &game.common.pack.assets,
                collision_binding: game.common.collision,
                resources: game.common.motion,
                game_time: game.common.level_data.game_time,
                health_rules: game.common.level_data.health_rules,
                health: &game.common.health_resources,
            };
            sunrise_sim::block_contact::in_level(
                sunrise_sim::parallel::TickThread::mint(),
                Some("minecraft:overworld"),
                || {
                    if with_stuck_pass {
                        w.server_stuck_in_blocks(from).unwrap();
                    }
                    w.collect_server_block_damage(from).unwrap()
                },
            )
        };
        game.flush_player_inside(lp, effects);
        {
            let sunrise_gameplay_common::game::CommonGame {
                pack,
                motion,
                health_resources,
                damage_hooks,
                loop_context,
                collision,
                level_data,
                ..
            } = &mut game.common;
            let lv = &mut lp.common.lv;
            let pl = &mut lp.common.pl;
            let damage_tags = sunrise_entity_data::damage::test_generation(&[]);
            let entities: [sunrise_core::geometry::Aabb; 0] = [];
            let mut w = MotionWorld {
                side: sunrise_sim::motion::dry_side(),
                tag_items: None,
                damage_tags: &damage_tags,
                block_registries: Some(&pack.block_registries),
                loop_context,
                damage_hooks,
                entities: &entities,
                player: pl.player.as_mut().unwrap(),
                scene: &mut lv.world,
                assets: &pack.assets,
                collision_binding: collision,
                resources: motion,
                game_time: level_data.game_time,
                health_rules: level_data.health_rules,
                health: health_resources,
            };
            let _ = w.finish_server_block_damage_freezing();
        }
        let player = lp.common.pl.player.as_ref().unwrap();
        (before, player.velocity.x, player.health.dead_or_dying())
    }
    /// The item's sweep fixture: the same blocks as the player's, for `sweep_item_inside`.
    pub fn item_at_blocks(
        game: &mut crate::game::ServerGame<'_>,
        lp: &mut crate::game::server_side::ServerTurn,
    ) -> sunrise_sim::entities::ItemEntity {
        let stone = game
            .pack
            .assets
            .registry
            .default_state("minecraft:stone")
            .unwrap();
        lp.common.lv.world.chunks.insert(
            (0, 0),
            std::sync::Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)),
        );
        for x in [1, 2] {
            lp.common.lv.world.set(x, 100, 0, stone).unwrap();
        }
        let mut item = sunrise_sim::entities::ItemEntity::new(
            sunrise_items::items::ItemStack::new("minecraft:stone", 1),
            sunrise_core::geometry::Vec3::new(2.5, 100.0, 0.5),
            0.0,
        );
        item.previous = sunrise_core::geometry::Vec3::new(0.5, 100.0, 0.5);
        item
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use sunrise_core::geometry::Vec3;
    use sunrise_gameplay_common::game::test_fixtures::run_fresh_cases;
    use sunrise_world::native_load_context::LoopSide;

    type Contacts = Arc<Mutex<Vec<(u32, String)>>>;

    #[derive(Clone, Default)]
    struct Oil {
        server: Contacts,
        client: Contacts,
    }

    #[mod_api::sunrise_part]
    impl mod_api::FluidPart for Oil {
        fn fluid_entity_inside(
            &self,
            level: mod_api::LevelRandomSide<'_>,
            event: &mut mod_api::FluidEntityInsideEvent<'_>,
        ) {
            let contacts = match level {
                mod_api::LevelRandomSide::Server(host) => {
                    let pos = [event.pos.x, event.pos.y, event.pos.z];
                    let state = host.fluid_state(pos).expect("resident oil source");
                    assert_eq!((state.source, state.amount), (true, 8));
                    assert!(host.fluid_state([0, 100, 0]).unwrap().is_empty());
                    assert!(host.fluid_state([-1, 100, 0]).is_none());
                    assert!(host.fluid_state([1, host.min_y() - 1, 0]).is_none());
                    self.server.clone()
                }
                mod_api::LevelRandomSide::Client(_) => self.client.clone(),
            };
            event.run_after(mod_api::InsideEffect::LavaIgnite, move |player| {
                contacts
                    .lock()
                    .unwrap()
                    .push((player.id(), player.kind().into()));
            });
        }
    }

    #[mod_api::__subscriptions]
    impl mod_api::Hooks for Oil {
        fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
            r.declare_world_fluid("oil", mod_api::WorldFluid::default());
            r.fluid_part("oily:oil", self.clone());
        }
    }

    #[test]
    #[ignore = "daily"]
    fn a_player_in_mod_fluid_gets_one_callback_per_contact() {
        let name = std::thread::current();
        if run_fresh_cases(
            name.name().unwrap(),
            "SUNRISE_PLAYER_FLUID_CHILD",
            &["sweep"],
        ) {
            return;
        }
        mod_platform::__private::test_platform::install();
        let oil = Oil::default();
        let mods: mod_api::Mods =
            vec![mod_api::ModEntry::new("oily", Box::new(oil.clone()))].into();
        mod_platform::__private::install(mods.clone());
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        let root = sunrise_gameplay_common::game::mods::content_root(
            &crate::prepared_test_root::prepared_root(&[]),
            &Default::default(),
        )
        .unwrap();
        crate::game::native_entity_refs::tests::with_game_at(root.prepared().into(), |game| {
            game.with_turn(|game, lp| {
                let state = game.pack.assets.registry.default_state("oily:oil").unwrap();
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
                lp.common
                    .lv
                    .world
                    .set(1, 100, 0, state)
                    .expect("place the oil source in the resident server chunk");
                let inside = Vec3::new(1.5, 100.25, 0.5);
                let mut player = sunrise_sim::motion::PlayerMotion::new(game.motion, inside);
                player.entity_id = 37;
                game.hold_console_body(lp, Box::new(player));
                // Early stuck and damage passes see one move; each tick inside the source flushes one callback.
                for at in [inside, inside, Vec3::new(1.5, 100.95, 0.5)] {
                    lp.common.pl.player.as_mut().unwrap().position = at;
                    super::sweep_tests::sweep_game_player_live(game, lp, at, true);
                    let seen = std::mem::take(&mut *oil.server.lock().unwrap());
                    if at == inside {
                        assert_eq!(seen, [(37, "minecraft:player".to_string())]);
                    } else {
                        // Still inside the liquid block, but above its fluid surface.
                        assert!(seen.is_empty(), "{seen:?}");
                    }
                }

                // Prediction collects on the local player's level with a client host.
                let mut scene = sunrise_level::world::World::test_scene_with_placements(
                    &game.pack.assets,
                    &[(sunrise_core::position::BlockPos::new(1, 100, 0), state)],
                    1,
                )
                .expect("build the resident client scene around the oil source");
                let mut local = sunrise_sim::motion::PlayerMotion::new(game.motion, inside);
                local.entity_id = 37;
                local.client_side = true;
                let context = sunrise_sim::test_resources::loop_context(LoopSide::Client);
                let side = server_game_side!(lp; game);
                let damage_tags = sunrise_entity_data::damage::test_generation(&[]);
                let mut motion = sunrise_sim::motion::MotionWorld {
                    damage_tags: &damage_tags,
                    game_time: game.level_data.game_time,
                    health_rules: game.level_data.health_rules,
                    entities: &[],
                    player: &mut local,
                    scene: &mut scene,
                    assets: &game.pack.assets,
                    collision_binding: game.collision,
                    resources: game.motion,
                    health: &game.health_resources,
                    tag_items: None,
                    loop_context: &context,
                    side: &side,
                    damage_hooks: &game.damage_hooks,
                    block_registries: Some(&game.pack.block_registries),
                };
                motion.apply_effects_from_blocks().unwrap();
                assert_eq!(
                    *oil.client.lock().unwrap(),
                    [(37, "minecraft:player".to_string())]
                );
                motion.replayed_tick(Default::default(), false).unwrap();
                assert_eq!(oil.client.lock().unwrap().len(), 1);
                assert!(oil.server.lock().unwrap().is_empty());
            });
        });
    }

    #[test]
    #[ignore = "daily"]
    fn an_arrow_in_mod_fluid_dispatches_with_only_a_fluid_subscriber() {
        let name = std::thread::current();
        if run_fresh_cases(
            name.name().unwrap(),
            "SUNRISE_ARROW_FLUID_CHILD",
            &["sweep"],
        ) {
            return;
        }
        #[derive(Clone, Default)]
        struct ArrowOil {
            hits: Arc<Mutex<Vec<(u32, String, String, [i32; 3])>>>,
        }
        #[mod_api::sunrise_part]
        impl mod_api::FluidPart for ArrowOil {
            fn fluid_entity_inside(
                &self,
                level: mod_api::LevelRandomSide<'_>,
                event: &mut mod_api::FluidEntityInsideEvent<'_>,
            ) {
                let hits = self.hits.clone();
                let fluid = event.fluid.to_owned();
                let pos = [event.pos.x, event.pos.y, event.pos.z];
                let mod_api::LevelRandomSide::Server(host) = level else {
                    panic!("arrow contacts are server-owned");
                };
                let state = host.fluid_state(pos).expect("resident oil");
                let expected = if pos[0] == 1 { (true, 8) } else { (false, 7) };
                assert_eq!((state.source, state.amount), expected);
                event.apply(mod_api::InsideEffect::LavaIgnite);
                event.run_after(mod_api::InsideEffect::LavaIgnite, move |entity| {
                    hits.lock().unwrap().push((
                        entity.id(),
                        entity.kind().into(),
                        fluid.clone(),
                        pos,
                    ));
                });
            }
        }
        #[mod_api::__subscriptions]
        impl mod_api::Hooks for ArrowOil {
            fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
                r.declare_world_fluid("oil", mod_api::WorldFluid::default());
                r.declare_world_fluid("cold", mod_api::WorldFluid::default());
                r.fluid_part("oily:oil", self.clone());
            }
        }

        mod_platform::__private::test_platform::install();
        let oil = ArrowOil::default();
        let mods: mod_api::Mods =
            vec![mod_api::ModEntry::new("oily", Box::new(oil.clone()))].into();
        mod_platform::__private::install(mods.clone());
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        let root = sunrise_gameplay_common::game::mods::content_root(
            &crate::prepared_test_root::prepared_root(&[]),
            &Default::default(),
        )
        .unwrap();
        crate::game::native_entity_refs::tests::with_game_at(root.prepared().into(), |game| {
            game.with_turn(|game, lp| {
                let registry = game.pack.assets.registry;
                let source = registry.default_state("oily:oil").unwrap();
                let flowing = registry
                    .resolve(&sunrise_world::chunk::BlockState {
                        name: "oily:oil".into(),
                        properties: [("level".to_string(), "1".to_string())].into(),
                    })
                    .unwrap();
                let cold = registry.default_state("oily:cold").unwrap();
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
                lp.common.lv.world.set(1, 100, 0, source).unwrap();
                lp.common.lv.world.set(2, 100, 0, flowing).unwrap();
                lp.common.lv.world.set(3, 100, 0, cold).unwrap();
                // Confirm no BlockPart is subscribed so the arrow path relies strictly on the fluid subscriber.
                assert!(!mod_api::__private::has_scoped_hook(
                    mod_api::HookId::EntityInside
                ));
                assert!(mod_api::__private::fluid_listens(
                    mod_api::HookId::FluidEntityInside,
                    "oily:oil"
                ));
                assert!(!mod_api::__private::fluid_listens(
                    mod_api::HookId::FluidEntityInside,
                    "oily:cold"
                ));

                let make_arrow = |pos: Vec3| {
                    sunrise_sim::projectiles::Projectile::new(
                        sunrise_sim::projectiles::ProjectileKind::Arrow {
                            base_damage: 2.0,
                            critical: false,
                            effect: None,
                        },
                        pos,
                        None,
                    )
                };
                let launch = |game: &mut crate::game::ServerGame<'_>,
                              lp: &mut crate::game::server_side::ServerTurn,
                              shot,
                              velocity,
                              seed| {
                    let (key, id) = game
                        .add_projectile(
                            lp,
                            shot,
                            velocity,
                            sunrise_sim::save::Constructed::from_random(
                                sunrise_core::random::EntityRandom::own(
                                    sunrise_core::random::LegacyRandom::new(seed),
                                ),
                            ),
                        )
                        .unwrap();
                    sunrise_sim::block_contact::in_level(
                        sunrise_sim::parallel::TickThread::mint(),
                        Some("minecraft:overworld"),
                        || game.tick_projectile_body(lp, key).unwrap(),
                    );
                    (key, id)
                };
                // Live flying arrow sweeps across source, flowing, and unsubscribed cold fluid cells.
                let (key, id) = launch(
                    game,
                    lp,
                    make_arrow(Vec3::new(0.5, 100.25, 0.5)),
                    Vec3::new(3.0, 0.0, 0.0),
                    41,
                );
                assert_eq!(
                    std::mem::take(&mut *oil.hits.lock().unwrap()),
                    vec![
                        (id, "minecraft:arrow".into(), "oily:oil".into(), [1, 100, 0]),
                        (id, "minecraft:arrow".into(), "oily:oil".into(), [2, 100, 0]),
                    ]
                );
                assert!(
                    lp.common
                        .lv
                        .bodies
                        .projectiles
                        .get(key)
                        .unwrap()
                        .arrow
                        .as_ref()
                        .unwrap()
                        .fire_ticks
                        >= 300
                );
                game.remove_projectile_row(lp, key);

                // An arrow flying above the fluid surface stays untouched.
                let (key, _) = launch(
                    game,
                    lp,
                    make_arrow(Vec3::new(0.5, 100.95, 0.5)),
                    Vec3::new(2.0, 0.0, 0.0),
                    42,
                );
                assert!(oil.hits.lock().unwrap().is_empty());
                game.remove_projectile_row(lp, key);

                // A stuck arrow inside the fluid still dispatches fluid contact.
                let mut stuck = make_arrow(Vec3::new(1.5, 100.25, 0.5));
                let st = stuck.arrow.as_mut().unwrap();
                st.in_ground = true;
                st.last_state = Some(source);
                let (key, id) = launch(game, lp, stuck, Vec3::ZERO, 43);
                assert_eq!(
                    std::mem::take(&mut *oil.hits.lock().unwrap()),
                    vec![(id, "minecraft:arrow".into(), "oily:oil".into(), [1, 100, 0])]
                );
                game.remove_projectile_row(lp, key);

                // An arrow with `no_physics` is not affected by blocks or fluids.
                let mut noclip = make_arrow(Vec3::new(1.5, 100.25, 0.5));
                noclip.arrow.as_mut().unwrap().no_physics = true;
                launch(game, lp, noclip, Vec3::ZERO, 44);
                assert!(oil.hits.lock().unwrap().is_empty());
            });
        });
    }
}

#[cfg(test)]
#[path = "entity_inside_canceled_arrow_tests.rs"]
mod canceled_arrow_tests;
