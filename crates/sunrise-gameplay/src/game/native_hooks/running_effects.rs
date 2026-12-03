use crate::game::ServerGame;
use sunrise_core::position::BlockPos;
use sunrise_gameplay_common::game::{
    api_values::block_state::block_listens,
    native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _,
    native_hooks::base::GameHooks as _, tables::WorldTablesExt as _,
    transactions::TransactionsGameExt as _,
};
use sunrise_items::blocks::RenderShape;
use sunrise_sim::mobs::ai::consume_sprint_offsets;
use sunrise_world::registry::BlockStateId;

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
            if !cancel
                && game.native_current_level() == Some(level)
                && game.world.block(x, y, z) == state
                && game.res.facts().get(state).render_shape != RenderShape::Invisible
            {
                apply(game);
            }
            Ok::<_, std::convert::Infallible>(())
        })
        .expect("infallible crumb transaction");
    }

    pub(in crate::game) fn mob_running_effects(
        &mut self,
        index: usize,
        pos: [i32; 3],
        state: BlockStateId,
    ) {
        let mob = &self.common.entities.mobs[index];
        let (id, join, feet, support) = (
            mob.core.id,
            mob.core.join,
            mob.core.position,
            mob.ground.supporting_block,
        );
        self.running_effects(id, pos, state, |game| {
            if let Some(mob) = game
                .common
                .mob_index
                .get_mut(&mut game.common.entities.mobs, id)
                && mob.core.join == join
                && !mob.removed
                && mob.core.position == feet
                && mob.ground.supporting_block == support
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
                    && p.position == feet
                    && p.ground.supporting_block == support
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
    use crate::game::{
        native_entity_refs::tests::run_fresh_cases, native_guest_turn_tests::with_resident_guests,
    };
    use mod_api::{
        AddRunningEffectsEvent, BlockPart, BlockPos, Flow, Hooks, HostSide, ModEntry, Registrar,
        RegistrationContext,
    };
    use std::sync::{Arc, Mutex};
    use sunrise_core::{
        geometry::Vec3,
        random::{LegacyRandom, RandomSource as _},
    };
    use sunrise_sim::mobs::Mob;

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
                // Both players went through the same server body tick. Only the
                // continued crumb advanced the player's random for x and z.
                for conn in [12, 13] {
                    let mut expected = LegacyRandom::new(7);
                    if conn == 13 {
                        expected.next_double();
                        expected.next_double();
                    }
                    let next = game
                        .as_guest(conn, |g| {
                            g.common.player.as_mut().unwrap().random.next_long()
                        })
                        .unwrap();
                    assert_eq!(next, expected.next_long(), "guest {conn}");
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
}
