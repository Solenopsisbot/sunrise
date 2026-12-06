use crate::game::ServerGame;
use sunrise_core::{geometry::Vec3, position::BlockPos, random::EntityRandom};
use sunrise_gameplay_common::game::{
    api_values::block_state::block_listens, lan_actions::TurnRefused,
    native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _,
    native_hooks::base::GameHooks as _, tables::WorldTablesExt as _,
    transactions::TransactionsGameExt as _,
};
use sunrise_items::blocks::RenderShape;
use sunrise_sim::{lan::guest::Guest, mobs::ai::consume_sprint_offsets, pose::Pose};
use sunrise_world::registry::BlockStateId;

/// Mirror `PlayerMotion::can_spawn_sprint_particle` directly on a hub guest without a turn.
fn guest_sprint_candidate(guest: &Guest) -> Option<(Vec3, Option<[i32; 3]>)> {
    if !guest.sprinting || guest.spectator() || guest.dead || guest.health <= 0.0 {
        return None;
    }
    let support = if let Some(motion) = guest.motion.as_deref() {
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
    let [x, y, z] = guest.position;
    Some((Vec3::new(x, y, z), support))
}

/// Advance an unsubscribed guest's own random in place without opening a guest turn.
fn consume_guest_sprint_offsets(guest: &mut Guest, feet: Vec3) {
    if let Some(motion) = guest.motion.as_mut() {
        consume_sprint_offsets(&mut motion.random);
    } else {
        let mut random = guest.loaded_random.take().unwrap_or_else(|| {
            EntityRandom::own(sunrise_sim::mobs::entity_random(
                guest.entity_id as u32,
                feet,
            ))
        });
        consume_sprint_offsets(&mut random);
        guest.loaded_random = Some(random);
    }
}

impl ServerGame<'_> {
    /// Resume the exact runner's crumb in the same transaction as the block part.
    fn running_effects(
        &mut self,
        id: u32,
        pos: [i32; 3],
        state: BlockStateId,
        apply: impl FnOnce(&mut Self),
    ) {
        let level = self
            .native_current_level()
            .expect("a subscribed runner is in a live server level");
        let entity = mod_api::EntityRef::new(level.epoch(), id);
        let [x, y, z] = pos;
        self.storage_transaction(|game, _| {
            let mut cancel = false;
            game.native_add_running_effects(
                level,
                state,
                BlockPos::new(x, y, z),
                entity,
                &mut cancel,
            );
            // NeoForge keeps the pre-callback block state's render-shape check on Flow::Continue.
            if !cancel
                && game.native_current_level() == Some(level)
                && game.res.facts().get(state).render_shape != RenderShape::Invisible
            {
                apply(game);
            }
            Ok::<_, std::convert::Infallible>(())
        })
        .expect("infallible crumb transaction");
    }

    /// Server `Entity.baseTick` sprint-particle step for a guest; opens a turn only when subscribed.
    pub(in crate::game) fn guest_running_effects(&mut self, gi: usize, conn: u32) -> Option<usize> {
        let (idx, feet, support) = {
            let host = self.server.lan.as_ref()?;
            let idx = if host.hub.guests.get(gi).is_some_and(|g| g.conn == conn) {
                gi
            } else {
                host.hub.guests.connection_index(conn)?
            };
            let guest = &host.hub.guests[idx];
            if !host.hub.here(guest) {
                return None;
            }
            let Some((feet, support)) = guest_sprint_candidate(guest) else {
                return Some(idx);
            };
            (idx, feet, support)
        };
        let pos = self.sprint_particle_pos(feet, support);
        let state = self.world.block(pos[0], pos[1], pos[2]);
        if block_listens(mod_api::HookId::AddRunningEffects, state) {
            match self.as_guest_at(idx, conn, |game| game.player_running_effects()) {
                Ok(()) | Err(TurnRefused::Gone) => {}
                Err(TurnRefused::Nested) => {
                    log::error!("guest {conn}: sprint crumbs refused: already inside a turn");
                }
            }
            let host = self.server.lan.as_ref()?;
            let current = host.hub.guests.connection_index(conn)?;
            return host.hub.here(&host.hub.guests[current]).then_some(current);
        }
        if self.res.facts().get(state).render_shape != RenderShape::Invisible
            && let Some(host) = self.server.lan.as_mut()
        {
            host.hub.guests.update(idx, |guest| {
                consume_guest_sprint_offsets(guest, feet);
            });
        }
        Some(idx)
    }

    pub(in crate::game) fn mob_running_effects(
        &mut self,
        index: usize,
        pos: [i32; 3],
        state: BlockStateId,
    ) {
        let mob = &self.common.entities.mobs[index];
        let (id, join) = (mob.core.id, mob.core.join);
        self.running_effects(id, pos, state, |game| {
            if let Some(mob) = game
                .common
                .mob_index
                .get_mut(&mut game.common.entities.mobs, id)
                && mob.core.join == join
                && !mob.removed
            {
                consume_sprint_offsets(&mut mob.random);
            }
        });
    }

    pub(in crate::game) fn player_running_effects(&mut self) {
        let Some(p) = self
            .common
            .player
            .as_ref()
            .filter(|p| p.can_spawn_sprint_particle())
        else {
            return;
        };
        let (id, feet, support) = (p.entity_id, p.position, p.ground.supporting_block);
        let pos = self.sprint_particle_pos(feet, support.map(|b| [b.x, b.y, b.z]));
        let [x, y, z] = pos;
        let state = self.world.block(x, y, z);
        if block_listens(mod_api::HookId::AddRunningEffects, state) {
            self.running_effects(id as u32, pos, state, |game| {
                if let Some(p) = game.common.player.as_mut()
                    && p.entity_id == id
                {
                    consume_sprint_offsets(&mut p.random);
                }
            });
        } else if self.res.facts().get(state).render_shape != RenderShape::Invisible {
            consume_sprint_offsets(&mut self.common.player.as_mut().expect("acting runner").random);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{consume_guest_sprint_offsets, guest_sprint_candidate};
    use crate::game::{
        native_entity_refs::tests::{prepare_entity_ticking_neighborhood, run_fresh_cases},
        native_guest_turn_tests::with_guests_at,
    };
    use mod_api::{
        AddRunningEffectsEvent, BlockPart, BlockPos, BlockUpdateFlags, Flow, Hooks, HostSide,
        ModEntry, Registrar, RegistrationContext,
    };
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicI32, AtomicUsize},
    };
    use sunrise_core::{
        geometry::Vec3,
        position::ChunkPos,
        random::{EntityRandom, LegacyRandom, RandomSource as _},
    };
    use sunrise_protocol::packets::configuration::ClientInformation;
    use sunrise_sim::{
        lan::{Joined, PlayerSender, guest::Guest},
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

    fn with_resident_guests(test: impl FnOnce(&mut crate::game::ServerGame<'_>)) {
        let root = crate::prepared_test_root::prepared_root(&[]);
        with_guests_at(root, |game| {
            prepare_entity_ticking_neighborhood(game, ChunkPos::new(0, 0));
            test(game);
        });
    }

    fn bare_guest(id: u32) -> Guest {
        let (tx, _rx) = std::sync::mpsc::channel();
        Guest::new(
            Joined {
                conn: id,
                uuid: u128::from(id),
                name: format!("runner{id}"),
                properties: Vec::new(),
                info: ClientInformation::new(8),
                brand: String::new(),
                sender: PlayerSender::new(tx, Arc::new(AtomicUsize::new(0))),
                latency: Arc::new(AtomicI32::new(0)),
                address: "127.0.0.1:1".parse().unwrap(),
                expected: false,
            },
            id as i32,
            [3.5, 64.0, 5.5],
            10,
        )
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

        // Uninitialized guest advances loaded_random without requiring a borrowed body.
        let mut guest = bare_guest(12);
        guest.sprinting = true;
        guest.loaded_random = Some(EntityRandom::own(LegacyRandom::new(7)));
        let (feet, support) = guest_sprint_candidate(&guest).expect("sprinting living guest");
        assert_eq!((feet, support), (Vec3::new(3.5, 64.0, 5.5), None));
        consume_guest_sprint_offsets(&mut guest, feet);
        assert!(guest.motion.is_none());
        assert_eq!(
            guest.loaded_random.as_mut().unwrap().next_long(),
            VANILLA_NEXT_LONG_AFTER_TICKS[1]
        );

        guest.sprinting = false;
        assert!(guest_sprint_candidate(&guest).is_none());
        guest.sprinting = true;
        guest.game_mode = 3;
        assert!(guest_sprint_candidate(&guest).is_none());
        guest.game_mode = 0;
        guest.dead = true;
        assert!(guest_sprint_candidate(&guest).is_none());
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
            self.0.lock().unwrap().push((event.entity.id(), event.pos));
            if event.entity.id() == 13 {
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
            self.0.lock().unwrap().push(event.entity.id());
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
            with_resident_guests(|game| {
                let stone = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:stone")
                    .unwrap();
                game.world.set(3, 63, 5, stone).unwrap();
                let floor = BlockPos::new(3, 63, 5);
                for conn in [12, 13] {
                    game.server
                        .lan
                        .as_mut()
                        .unwrap()
                        .hub
                        .update_guest(conn, |g| g.sprinting = true)
                        .unwrap();
                    game.as_guest(conn, |g| {
                        g.common.player.as_mut().unwrap().random.set_seed(7)
                    })
                    .unwrap();
                }
                game.tick_guest_connections(false).unwrap();
                assert_eq!(*runner.0.lock().unwrap(), [(12, floor), (13, floor)]);
                // Only the continuing guest consumed the two vanilla X/Z nextDouble draws.
                for (conn, expected) in [
                    (12, VANILLA_NEXT_LONG_AFTER_TICKS[0]),
                    (13, VANILLA_NEXT_LONG_AFTER_TICKS[1]),
                ] {
                    let next = game
                        .as_guest(conn, |g| {
                            g.common.player.as_mut().unwrap().random.next_long()
                        })
                        .unwrap();
                    assert_eq!(next, expected, "guest {conn}");
                }

                let kind = game
                    .res
                    .mob_types()
                    .get("minecraft:ocelot")
                    .unwrap()
                    .clone();
                let mut mob = Mob::new(20, kind, Vec3::new(3.5, 64.0, 5.5), 0.0);
                mob.extra.sprinting = true;
                game.entities.mobs.push(mob);
                game.tick_mobs().unwrap();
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
            with_resident_guests(|game| {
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
                game.world.set(3, 63, 5, stone).unwrap();
                game.server
                    .lan
                    .as_mut()
                    .unwrap()
                    .hub
                    .update_guest(12, |g| g.sprinting = true)
                    .unwrap();
                game.as_guest(12, |g| g.common.player.as_mut().unwrap().random.set_seed(7))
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
                assert!(game.guest_running_effects(gi, 12).is_some());
                assert_eq!(game.world.block(3, 63, 5), air);
                let next_guest = game
                    .as_guest(12, |g| g.common.player.as_mut().unwrap().random.next_long())
                    .unwrap();
                assert_eq!(next_guest, VANILLA_NEXT_LONG_AFTER_TICKS[1]);

                // Restore stone and exercise a sprinting mob whose part writes the support and moves it.
                game.world.set(3, 63, 5, stone).unwrap();
                let kind = game
                    .res
                    .mob_types()
                    .get("minecraft:ocelot")
                    .unwrap()
                    .clone();
                let mut mob = Mob::new(20, kind, Vec3::new(3.5, 64.0, 5.5), 0.0);
                mob.extra.sprinting = true;
                mob.random = LegacyRandom::new(7);
                game.entities.mobs.push(mob);
                game.mob_running_effects(0, [3, 63, 5], stone);
                assert_eq!(game.world.block(3, 63, 5), air);
                assert_eq!(
                    game.entities.mobs[0].random.next_long(),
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
            with_resident_guests(|game| {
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
                game.world.set(3, 63, 5, stone).unwrap();
                game.world.set(6, 63, 5, barrier).unwrap();

                // Guest 12 runs uninitialized over stone: guest_running_effects must not open a turn.
                game.server
                    .lan
                    .as_mut()
                    .unwrap()
                    .hub
                    .update_guest(12, |g| {
                        g.sprinting = true;
                        g.loaded_random = Some(EntityRandom::own(LegacyRandom::new(7)));
                    })
                    .unwrap();
                game.server
                    .lan
                    .as_mut()
                    .unwrap()
                    .hub
                    .update_guest(13, |g| {
                        g.position = [6.0, 64.0, 5.0];
                        g.sprinting = true;
                        g.loaded_random = Some(EntityRandom::own(LegacyRandom::new(7)));
                    })
                    .unwrap();

                for tick in 1..=3 {
                    let gi12 = game.guest_index(12).unwrap();
                    let gi13 = game.guest_index(13).unwrap();
                    assert!(game.guest_running_effects(gi12, 12).is_some());
                    assert!(game.guest_running_effects(gi13, 13).is_some());
                    let host = game.server.lan.as_ref().unwrap();
                    assert!(
                        host.hub.guest(12).unwrap().motion.is_none(),
                        "unsubscribed tick {tick} must not materialize a guest turn"
                    );
                    assert!(
                        host.hub.guest(13).unwrap().motion.is_none(),
                        "invisible support tick {tick} must not materialize a guest turn"
                    );
                }

                // After 3 unmodded ticks: stone consumed 6 nextDouble() draws, barrier consumed 0.
                let next12 = game
                    .as_guest(12, |g| g.common.player.as_mut().unwrap().random.next_long())
                    .unwrap();
                let next13 = game
                    .as_guest(13, |g| g.common.player.as_mut().unwrap().random.next_long())
                    .unwrap();
                assert_eq!(next12, VANILLA_NEXT_LONG_AFTER_TICKS[3]);
                assert_eq!(next13, VANILLA_NEXT_LONG_AFTER_TICKS[0]);
            })
        });
    }
}
