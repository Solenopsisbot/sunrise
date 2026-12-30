use crate::game::{
    ServerGame,
    server_side::{
        ServerTurn,
        players::{ServerPlayers, ServerPlayersRef},
    },
};
use sunrise_core::{geometry::Vec3, position::BlockPos};
use sunrise_gameplay_common::game::{
    api_values::block_state::block_listens, lan_actions::TurnRefused,
    native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _,
    native_hooks::base::GameHooks as _, tables::WorldTablesExt as _,
    transactions::TransactionsGameExt as _,
};
use sunrise_items::blocks::RenderShape;
use sunrise_sim::{
    lan::{GuestRead, PlayerBodies as _},
    store::key::EntityKey,
};
use sunrise_sim::{mobs::ai::consume_sprint_offsets, pose::Pose};
use sunrise_world::registry::BlockStateId;

/// Mirror `PlayerMotion::can_spawn_sprint_particle` directly on a hub guest without a turn.
fn guest_sprint_candidate(guest: &GuestRead<'_>) -> Option<(Vec3, Option<[i32; 3]>)> {
    if !guest.body.body.sprinting()
        || guest.spectator()
        || guest.body.death.dead
        || guest.body.body.health() <= 0.0
    {
        return None;
    }
    let support = if let Some(motion) = guest.body.body.motion() {
        if motion.fluids.was_touching_water
            || motion.pose == Pose::Crouching
            || motion.is_in_lava()
            || motion.health.dead_or_dying()
        {
            return None;
        }
        motion.ground.supporting_block.map(|b| [b.x, b.y, b.z])
    } else {
        None
    };
    let [x, y, z] = guest.position();
    Some((Vec3::new(x, y, z), support))
}

impl ServerGame<'_> {
    /// Resume the exact runner's crumb in the same transaction as the block part.
    fn running_effects(
        &mut self,
        lp: &mut ServerTurn,
        id: u32,
        pos: [i32; 3],
        state: BlockStateId,
        apply: impl FnOnce(&mut Self, &mut ServerTurn),
    ) {
        let level = self
            .native_current_level(lp)
            .expect("a subscribed runner is in a live server level");
        let Some(entity) = self.entity(lp, id) else {
            return;
        };
        let [x, y, z] = pos;
        self.storage_transaction(lp, |game, lp, _| {
            let mut cancel = false;
            game.native_add_running_effects(
                lp,
                level,
                state,
                BlockPos::new(x, y, z),
                entity,
                &mut cancel,
            );
            // NeoForge keeps the pre-callback block state's render-shape check on Flow::Continue.
            if !cancel
                && game.native_current_level(lp) == Some(level)
                && game.res.facts().get(state).render_shape != RenderShape::Invisible
            {
                apply(game, lp);
            }
            Ok::<_, std::convert::Infallible>(())
        })
        .expect("infallible crumb transaction");
    }

    /// The sprint-particle step of a guest's base tick on the server; opens a turn only when subscribed.
    pub(in crate::game) fn guest_running_effects(
        &mut self,
        lp: &mut ServerTurn,
        gi: usize,
        conn: u32,
    ) -> Option<usize> {
        let (idx, key, feet, support) = {
            let host = self.server.lan.as_ref()?;
            let idx = if host.hub.guests.get(gi).is_some_and(|g| g.conn == conn) {
                gi
            } else {
                host.hub.guests.connection_index(conn)?
            };
            let guest = &host.hub.guests[idx];
            if !host.hub.here(lp.lv.hub_level(), guest) {
                return None;
            }
            let players = ServerPlayersRef::new(&self.server.players, &lp.common.pl, &lp.pl);
            let read = GuestRead::of(guest, &players)?;
            let Some((feet, support)) = guest_sprint_candidate(&read) else {
                return Some(idx);
            };
            (idx, guest.player, feet, support)
        };
        let pos = self.sprint_particle_pos(lp, feet, support);
        let state = lp.common.lv.world.block(pos[0], pos[1], pos[2]);
        if block_listens(mod_api::HookId::AddRunningEffects, state) {
            match self.as_player_at(lp, idx, conn, |game, lp| game.player_running_effects(lp)) {
                Ok(()) | Err(TurnRefused::Gone) => {}
                Err(TurnRefused::Nested) => {
                    log::error!("guest {conn}: sprint crumbs refused: already inside a turn");
                }
            }
            let host = self.server.lan.as_ref()?;
            let current = host.hub.guests.connection_index(conn)?;
            return host
                .hub
                .here(lp.lv.hub_level(), &host.hub.guests[current])
                .then_some(current);
        }
        if self.res.facts().get(state).render_shape != RenderShape::Invisible {
            let mut players =
                ServerPlayers::new(&mut self.server.players, &mut lp.common.pl, &mut lp.pl);
            let mut body = players.body_parts(key)?;
            if let Some(motion) = body.body.motion_mut() {
                consume_sprint_offsets(&mut motion.random);
            } else {
                consume_sprint_offsets(
                    body.carry
                        .loaded_random
                        .get_or_insert_with(sunrise_level::random_source::fresh_entity_random),
                );
            }
        }
        Some(idx)
    }
    pub(in crate::game) fn mob_running_effects(
        &mut self,
        lp: &mut ServerTurn,
        key: EntityKey,
        id: u32,
        pos: [i32; 3],
        state: BlockStateId,
    ) {
        self.running_effects(lp, id, pos, state, |_, lp| {
            let lv = &mut lp.common.lv;
            if lv
                .store
                .base(key)
                .is_some_and(|base| !base.is_removed() && base.id.get() == id)
                && let Some(mob) = lv.bodies.mobs.get_mut(key)
            {
                consume_sprint_offsets(&mut mob.random);
            }
        });
    }
    pub(in crate::game) fn player_running_effects(&mut self, lp: &mut ServerTurn) {
        let Some(p) = lp
            .common
            .pl
            .player
            .as_ref()
            .filter(|p| p.can_spawn_sprint_particle())
        else {
            return;
        };
        let (id, feet, support) = (p.entity_id, p.position, p.ground.supporting_block);
        let pos = self.sprint_particle_pos(lp, feet, support.map(|b| [b.x, b.y, b.z]));
        let [x, y, z] = pos;
        let state = lp.common.lv.world.block(x, y, z);
        if block_listens(mod_api::HookId::AddRunningEffects, state) {
            self.running_effects(lp, id as u32, pos, state, |_, lp| {
                if let Some(p) = lp.common.pl.player.as_mut()
                    && p.entity_id == id
                {
                    consume_sprint_offsets(&mut p.random);
                }
            });
        } else if self.res.facts().get(state).render_shape != RenderShape::Invisible {
            consume_sprint_offsets(
                &mut lp.common.pl.player.as_mut().expect("acting runner").random,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ServerTurn, guest_sprint_candidate};
    use crate::game::{
        native_entity_refs::tests::{prepare_entity_ticking_neighborhood, run_fresh_cases},
        native_guest_turn_tests::with_guests_at,
    };
    use mod_api::{
        AddRunningEffectsEvent, BlockPart, BlockPos, BlockUpdateFlags, Flow, Hooks, HostSide,
        ModEntry, Registrar, RegistrationContext,
    };
    use std::sync::{Arc, Mutex};
    use sunrise_core::{
        geometry::Vec3,
        position::ChunkPos,
        random::{EntityRandom, LegacyRandom, RandomSource as _},
    };

    use sunrise_sim::{
        lan::{GuestRead, PlayerBodies as _},
        mobs::{Mob, ai::consume_sprint_offsets},
    };

    /// Vanilla 26.3 `net.minecraft.world.level.levelgen.LegacyRandomSource(7)` oracle after 0..=3 sprint ticks.
    const VANILLA_NEXT_LONG_AFTER_TICKS: [i64; 4] = [
        -4_967_725_919_621_401_576,
        6_425_179_856_112_732_765,
        -5_383_181_422_176_253_347,
        2_227_187_148_198_412_255,
    ];

    /// Vanilla 26.3 `Entity.spawnSprintParticle` X/Z `nextDouble()` bit patterns from seed 7.
    const VANILLA_SPRINT_OFFSETS_SEED_7: [(u64, u64); 3] = [
        (0x3fe7_61e2_f51b_b9a0, 0x3fe7_f932_8813_b859),
        (0x3fd6_4ab4_c7d9_84a4, 0x3fec_b67e_8df0_d23c),
        (0x3fe6_a963_248d_9e52, 0x3fd6_85c5_8f3e_147a),
    ];

    fn with_resident_guests(test: impl FnOnce(&mut crate::game::ServerGame<'_>, &mut ServerTurn)) {
        let root = crate::prepared_test_root::prepared_root(&[]);
        with_guests_at(root, |game| {
            game.with_turn(|game, lp| {
                prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
                test(game, lp);
            })
        });
    }
    fn add_runner(
        game: &mut crate::game::ServerGame<'_>,
        lp: &mut ServerTurn,
    ) -> sunrise_sim::store::key::EntityKey {
        use sunrise_sim::store::{
            base::{DEFAULT_MAX_AIR, EntityBase},
            cold::ColdBase,
        };
        let kind = game
            .res
            .mob_types()
            .get("minecraft:ocelot")
            .unwrap()
            .clone();
        let base = EntityBase::new(
            mod_api::EntityId::new(20).unwrap(),
            kind.type_key,
            [0, 0, 0, 20],
            Vec3::new(3.5, 64.0, 5.5),
            DEFAULT_MAX_AIR,
        );
        let mob = Mob::new(kind, 0.0);
        let mut synced = sunrise_sim::mobs::MobSyncedWork::for_mob(&mob, None);
        synced.set_sprinting(true);
        game.admit_new_mob_with_synced(lp, base, ColdBase::new(), mob, &synced)
    }
    #[test]
    fn unmodded_sprint_offset_draws_match_vanilla_26_3_legacy_random() {
        let mut raw = LegacyRandom::new(7);
        for &(expected_x, expected_z) in &VANILLA_SPRINT_OFFSETS_SEED_7 {
            assert_eq!(raw.next_double().to_bits(), expected_x);
            assert_eq!(raw.next_double().to_bits(), expected_z);
        }
        assert_eq!(raw.next_long(), VANILLA_NEXT_LONG_AFTER_TICKS[3]);

        for (ticks, &expected) in VANILLA_NEXT_LONG_AFTER_TICKS.iter().enumerate() {
            let mut rng = LegacyRandom::new(7);
            for _ in 0..ticks {
                consume_sprint_offsets(&mut rng);
            }
            assert_eq!(rng.next_long(), expected, "after {ticks} sprint ticks");
        }
    }

    #[derive(Clone, Default)]
    struct Runner(Arc<Mutex<Vec<(u32, BlockPos)>>>);

    #[mod_api::sunrise_part]
    impl BlockPart for Runner {
        fn add_running_effects(
            &self,
            host: HostSide<'_>,
            event: &mut AddRunningEffectsEvent,
        ) -> Flow {
            let HostSide::Server(host) = host else {
                panic!("expected server runner")
            };
            assert_eq!(host.level("minecraft:overworld"), Some(event.level));
            assert_eq!(event.entity.position(host).unwrap()[1], 64.0);
            self.0
                .lock()
                .unwrap()
                .push((event.entity.id().get(), event.pos));
            if event.entity.id().get() == 13 {
                Flow::Continue
            } else {
                Flow::Cancel
            }
        }
    }

    #[mod_api::__subscriptions]
    impl Hooks for Runner {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            let stone = r.block_key("minecraft:stone");
            r.block_part(stone, self.clone());
        }
    }

    #[derive(Clone, Default)]
    struct MutatingContinue(Arc<Mutex<Vec<u32>>>);

    #[mod_api::sunrise_part]
    impl BlockPart for MutatingContinue {
        fn add_running_effects(
            &self,
            host: HostSide<'_>,
            event: &mut AddRunningEffectsEvent,
        ) -> Flow {
            let HostSide::Server(host) = host else {
                panic!("expected server runner")
            };
            self.0.lock().unwrap().push(event.entity.id().get());
            let air = host.block_state_id("minecraft:air").unwrap();
            assert!(
                event
                    .level
                    .set_block(
                        host,
                        [event.pos.x, event.pos.y, event.pos.z],
                        air,
                        BlockUpdateFlags::NONE,
                    )
                    .unwrap()
            );
            let mut pos = event.entity.position(host).unwrap();
            pos[0] += 1.0;
            event.entity.set_pos(host, pos).unwrap();
            Flow::Continue
        }
    }

    #[mod_api::__subscriptions]
    impl Hooks for MutatingContinue {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            let stone = r.block_key("minecraft:stone");
            r.block_part(stone, self.clone());
        }
    }

    #[test]
    #[ignore = "daily"]
    fn server_runners_ask_the_supporting_block_before_drawing_offsets() {
        if run_fresh_cases(
            "game::native_hooks::running_effects::tests::server_runners_ask_the_supporting_block_before_drawing_offsets",
            "SUNRISE_SERVER_RUNNING_EFFECTS_CHILD",
            &["run"],
        ) {
            return;
        }
        let runner = Runner::default();
        let mods = vec![ModEntry::new("runner", Box::new(runner.clone()))];
        mod_platform::testing::with_mods(mods.into(), || {
            with_resident_guests(|game, lp| {
                let stone = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:stone")
                    .unwrap();
                lp.common.lv.world.set(3, 63, 5, stone).unwrap();
                let floor = BlockPos::new(3, 63, 5);
                for conn in [12, 13] {
                    let key = game
                        .server
                        .lan
                        .as_ref()
                        .unwrap()
                        .hub
                        .guest(conn)
                        .unwrap()
                        .player;
                    game.server
                        .players
                        .get_mut(key)
                        .unwrap()
                        .body_parts()
                        .body
                        .set_sprinting(true);
                    game.as_player(lp, conn, |_, lp| {
                        lp.common.pl.player.as_mut().unwrap().random.set_seed(7)
                    })
                    .unwrap();
                }
                game.tick_guest_connections(lp, false).unwrap();
                assert_eq!(*runner.0.lock().unwrap(), [(12, floor), (13, floor)]);
                // Only the continuing guest consumed the two vanilla X/Z nextDouble draws.
                for (conn, expected) in [
                    (12, VANILLA_NEXT_LONG_AFTER_TICKS[0]),
                    (13, VANILLA_NEXT_LONG_AFTER_TICKS[1]),
                ] {
                    let next = game
                        .as_player(lp, conn, |_, lp| {
                            lp.common.pl.player.as_mut().unwrap().random.next_long()
                        })
                        .unwrap();
                    assert_eq!(next, expected, "guest {conn}");
                }

                add_runner(game, lp);
                game.tick_mobs(lp).unwrap();
                assert_eq!(
                    *runner.0.lock().unwrap(),
                    [(12, floor), (13, floor), (20, floor)]
                );
            })
        });
    }

    #[test]
    #[ignore = "daily"]
    fn continuing_server_part_keeps_rng_draws_after_writing_support_and_moving_runner() {
        if run_fresh_cases(
            "game::native_hooks::running_effects::tests::continuing_server_part_keeps_rng_draws_after_writing_support_and_moving_runner",
            "SUNRISE_SERVER_RUNNING_EFFECTS_MUTATE_CHILD",
            &["run"],
        ) {
            return;
        }
        let part = MutatingContinue::default();
        let mods = vec![ModEntry::new("mutate", Box::new(part.clone()))];
        mod_platform::testing::with_mods(mods.into(), || {
            with_resident_guests(|game, lp| {
                let stone = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:stone")
                    .unwrap();
                let air = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:air")
                    .unwrap();
                lp.common.lv.world.set(3, 63, 5, stone).unwrap();
                let key = game
                    .server
                    .lan
                    .as_ref()
                    .unwrap()
                    .hub
                    .guest(12)
                    .unwrap()
                    .player;
                game.server
                    .players
                    .get_mut(key)
                    .unwrap()
                    .body_parts()
                    .body
                    .set_sprinting(true);
                game.as_player(lp, 12, |_, lp| {
                    lp.common.pl.player.as_mut().unwrap().random.set_seed(7)
                })
                .unwrap();

                let gi = game
                    .server
                    .lan
                    .as_ref()
                    .unwrap()
                    .hub
                    .guests
                    .connection_index(12)
                    .unwrap();
                assert!(game.guest_running_effects(lp, gi, 12).is_some());
                assert_eq!(lp.common.lv.world.block(3, 63, 5), air);
                let next_guest = game
                    .as_player(lp, 12, |_, lp| {
                        lp.common.pl.player.as_mut().unwrap().random.next_long()
                    })
                    .unwrap();
                assert_eq!(next_guest, VANILLA_NEXT_LONG_AFTER_TICKS[1]);

                // Restore stone and exercise a sprinting mob whose part writes the support and moves it.
                lp.common.lv.world.set(3, 63, 5, stone).unwrap();
                let key = add_runner(game, lp);
                lp.common.lv.bodies.mobs.get_mut(key).unwrap().random = LegacyRandom::new(7);
                game.mob_running_effects(lp, key, 20, [3, 63, 5], stone);
                assert_eq!(lp.common.lv.world.block(3, 63, 5), air);
                assert_eq!(
                    lp.common
                        .lv
                        .bodies
                        .mobs
                        .get_mut(key)
                        .unwrap()
                        .random
                        .next_long(),
                    VANILLA_NEXT_LONG_AFTER_TICKS[1]
                );
                assert_eq!(*part.0.lock().unwrap(), [12, 20]);
            })
        });
    }

    #[test]
    #[ignore = "daily"]
    fn unmodded_sprinting_guest_advances_rng_without_a_guest_turn() {
        if run_fresh_cases(
            "game::native_hooks::running_effects::tests::unmodded_sprinting_guest_advances_rng_without_a_guest_turn",
            "SUNRISE_SERVER_RUNNING_EFFECTS_UNMODDED_CHILD",
            &["run"],
        ) {
            return;
        }
        let mods: Vec<ModEntry> = Vec::new();
        mod_platform::testing::with_mods(mods.into(), || {
            with_resident_guests(|game, lp| {
                let stone = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:stone")
                    .unwrap();
                let barrier = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:barrier")
                    .unwrap();
                lp.common.lv.world.set(3, 63, 5, stone).unwrap();
                lp.common.lv.world.set(6, 63, 5, barrier).unwrap();

                for (id, x) in [(12, 3.0), (13, 6.0)] {
                    let guest = game.server.lan.as_ref().unwrap().hub.guest(id).unwrap();
                    let key = guest.player;
                    let read = GuestRead::of(guest, &game.server.players).unwrap();
                    assert!(guest_sprint_candidate(&read).is_none());
                    let mut body = game.server.players.get_mut(key).unwrap().body_parts();
                    body.body.set_position([x, 64.0, 5.0]);
                    body.body.set_sprinting(true);
                    body.carry.loaded_random = Some(EntityRandom::own(LegacyRandom::new(7)));
                    use sunrise_core::game_mode::GameMode;
                    game.server
                        .players
                        .get_mut(key)
                        .unwrap()
                        .mode_parts()
                        .set_mode(GameMode::Spectator);
                    assert!(
                        guest_sprint_candidate(
                            &GuestRead::of(guest, &game.server.players).unwrap()
                        )
                        .is_none()
                    );
                    let record = game.server.players.get_mut(key).unwrap();
                    record.mode_parts().set_mode(GameMode::Survival);
                    record.body_parts().death.dead = true;
                    assert!(
                        guest_sprint_candidate(
                            &GuestRead::of(guest, &game.server.players).unwrap()
                        )
                        .is_none()
                    );
                    game.server
                        .players
                        .get_mut(key)
                        .unwrap()
                        .body_parts()
                        .death
                        .dead = false;
                    let read = GuestRead::of(guest, &game.server.players).unwrap();
                    assert_eq!(
                        guest_sprint_candidate(&read),
                        Some((Vec3::new(x, 64.0, 5.0), None))
                    );
                }
                for tick in 1..=3 {
                    let gi12 = game.guest_index(12).unwrap();
                    let gi13 = game.guest_index(13).unwrap();
                    assert!(game.guest_running_effects(lp, gi12, 12).is_some());
                    assert!(game.guest_running_effects(lp, gi13, 13).is_some());
                    let host = game.server.lan.as_ref().unwrap();
                    assert!(
                        game.server
                            .players
                            .body_view(host.hub.guest(12).unwrap().player)
                            .unwrap()
                            .body
                            .motion()
                            .is_none(),
                        "unsubscribed tick {tick} must not materialize a guest turn"
                    );
                    assert!(
                        game.server
                            .players
                            .body_view(host.hub.guest(13).unwrap().player)
                            .unwrap()
                            .body
                            .motion()
                            .is_none(),
                        "invisible support tick {tick} must not materialize a guest turn"
                    );
                }

                // After 3 unmodded ticks: stone consumed 6 nextDouble() draws, barrier consumed 0.
                let next12 = game
                    .as_player(lp, 12, |_, lp| {
                        lp.common.pl.player.as_mut().unwrap().random.next_long()
                    })
                    .unwrap();
                let next13 = game
                    .as_player(lp, 13, |_, lp| {
                        lp.common.pl.player.as_mut().unwrap().random.next_long()
                    })
                    .unwrap();
                assert_eq!(next12, VANILLA_NEXT_LONG_AFTER_TICKS[3]);
                assert_eq!(next13, VANILLA_NEXT_LONG_AFTER_TICKS[0]);
            })
        });
    }
}
