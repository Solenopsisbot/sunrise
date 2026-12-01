use crate::game::ServerGame;
use crate::game::block_entity_ticks::Enclosing;
use sunrise_game_data::Result;
use sunrise_gameplay::block_entity_ticks::block_ticking_at;
use sunrise_level::{
    block_entities::{Pos, Ticking},
    containers::{BlockEntity, FurnaceKind},
};
use sunrise_sim::furnace::FurnaceCooking;
use sunrise_world::registry::BlockStateId;

impl Drop for Enclosing<'_, '_> {
    fn drop(&mut self) {
        // A pass that ended early left its own; a pass in progress is known by them.
        self.game.server.item_columns = None;
        self.game.server.pass_mobs = None;
        if let Some(scratch) = self.scratch.take() {
            (
                self.game.server.item_columns,
                self.game.server.pass_mobs,
                self.game.spawner_tick_positions,
                self.game.trial_spawner_tick_positions,
            ) = scratch;
        }
    }
}

impl ServerGame<'_> {
    /// `LevelChunk.isTicking` (block coordinates): a block-ticking chunk from
    /// every player's tickets (`update_chunk_tickets`), its entities loaded
    /// (`ServerLevel.areEntitiesLoaded`).
    pub fn block_ticking_area(&self) -> impl Fn(i32, i32) -> bool + use<> {
        let levels = self.server.chunk_ticking.tickets.levels();
        let pending = self.common.world.entities_pending.clone();
        move |x, z| block_ticking_at(&levels, &pending, x, z)
    }
    /// `AbstractFurnaceBlockEntity.serverTick` of the furnace at `pos`, and
    /// its block's `lit` following it.
    pub fn tick_furnace(&mut self, pos: Pos) -> Result<()> {
        // What the hooks need from before the tick, without cloning stacks: the
        // fuel's id if the furnace can be out after this tick's countdown, the
        // input's id (a last item is gone after it smelts) and the result count.
        let before = match self.common.world.block_entities.get(&pos) {
            Some(BlockEntity::Furnace(f)) => (
                f.cooking_timer,
                (f.lit_remaining <= 1)
                    .then(|| f.items[1].as_ref().map(|s| s.item.clone()))
                    .flatten(),
                f.items[0].as_ref().map(|s| s.item.clone()),
                f.items[2].as_ref().map_or(0, |s| s.count),
            ),
            _ => return Ok(()),
        };
        let mut drops = Vec::new();
        let (lit, burning, smelted, smelting, fueled) = {
            let needs_part = mod_api::__private::has_part_hook(mod_api::HookId::CraftingRemainder)
                && matches!(self.world.block_entities.get(&pos), Some(BlockEntity::Furnace(f))
                    if f.lit_remaining <= 1 && f.items[1].as_ref().is_some_and(|s|
                        mod_api::__private::item_listens(mod_api::HookId::CraftingRemainder, &s.item)));
            let Some(BlockEntity::Furnace(furnace)) =
                self.common.world.block_entities.get_mut(&pos)
            else {
                return Ok(());
            };
            let was_lit = furnace.count_down_burn();
            let Some(BlockEntity::Furnace(furnace)) = self.common.world.block_entities.get(&pos)
            else {
                return Ok(());
            };
            let items = world_items!(self);
            let mut random = self.common.world.random.clone();
            let plan = furnace.prepare_tick(
                &self.common.loop_context,
                world_recipes!(self),
                items,
                was_lit,
                |fuel| {
                    sunrise_level::providers::Evaluation::new(self.active_providers(), &mut random)
                        .cooking_fuel(
                            fuel,
                            &mut sunrise_sim::furnace::FurnaceConditions {
                                world: &super::advancements::View(self),
                                pos: [pos.0, pos.1, pos.2],
                            },
                        )
                },
            );
            self.common.world.random = random;
            let step = if needs_part {
                let mut furnace = furnace.clone();
                let step = plan.apply(&mut furnace, &mut drops, |s| self.crafting_remainder(s));
                self.common
                    .world
                    .block_entities
                    .insert(pos, BlockEntity::Furnace(furnace));
                step
            } else {
                let Some(BlockEntity::Furnace(furnace)) =
                    self.common.world.block_entities.get_mut(&pos)
                else {
                    return Ok(());
                };
                plan.apply(furnace, &mut drops, |s| {
                    sunrise_sim::crafting::CraftingRemainder::crafting_remainder(items, s)
                })
            };
            let Some(BlockEntity::Furnace(f)) = self.common.world.block_entities.get(&pos) else {
                return Ok(());
            };
            let burning = before.1.filter(|_| step.consumed_fuel);
            let smelted = f.items[2]
                .as_ref()
                .filter(|after| after.count > before.3)
                .map(|after| (before.2.clone(), after.item.clone()));
            let started = before.0 == 0 && f.cooking_timer > 0;
            let smelting = started
                .then(|| f.items[0].as_ref().map(|item| item.item.clone()))
                .flatten();
            (step.lit, burning, smelted, smelting, step.consumed_fuel)
        };
        // `AbstractFurnaceBlockEntity.serverTick`: `burn` and consuming fuel
        // set the changed flag, so a completed smelt or a refuel marks the
        // chunk and tells comparators even though the block state stays LIT.
        if smelted.is_some() || fueled {
            self.container_changed(pos);
        }
        if let Some(item) = smelting {
            self.native_furnace_start_smelt([pos.0, pos.1, pos.2], &item);
        }
        if let Some(fuel) = burning {
            self.native_furnace_burn([pos.0, pos.1, pos.2], &fuel);
        }
        if let Some((Some(item), result)) = smelted {
            self.native_furnace_smelt([pos.0, pos.1, pos.2], &item, &result);
        }
        for stack in drops {
            self.campfire_drop(pos, stack);
        }
        let Some(lit) = lit else {
            if matches!(self.world.block_entities.get(&pos), Some(BlockEntity::Furnace(f)) if f.idle())
            {
                self.common.world.block_entities.sleep(pos);
            }
            return Ok(());
        };
        let state = self.common.world.block(pos.0, pos.1, pos.2);
        if let Some(mut s) = self.common.pack.assets.registry.state(state).cloned()
            && s.properties.contains_key("lit")
        {
            s.properties.insert("lit".into(), lit.to_string());
            if let Ok(id) = self.common.pack.assets.registry.resolve(&s) {
                self.level_set([pos.0, pos.1, pos.2], id)?;
            }
        }
        Ok(())
    }
    /// Ensure this level's server block-entity and mod tables are bound.
    pub fn ensure_server_ticking_states(&mut self) {
        if !self.common.world.block_entities.has_states() {
            self.bind_server_ticking_states();
            return;
        }
        self.bind_missing_mod_block_entity_tables();
    }

    /// Populate all server block-entity and mod tables on a level's store before publication.
    pub(in crate::game) fn bind_server_block_entity_tables(
        &self,
        block_entities: &mut sunrise_level::block_entities::BlockEntities,
    ) {
        block_entities.set_mod_ticker_states(
            sunrise_gameplay_common::game::api_values::block_state::mod_ticker_states(
                mod_api::LogicalSide::Server,
            ),
        );
        block_entities.set_states(self.ticking_states());
        self.bind_missing_mod_tables_on(block_entities);
    }

    /// Ensure a parked level's server block-entity and mod tables are bound before publication.
    pub(in crate::game) fn ensure_parked_server_tables(
        &mut self,
        dim: sunrise_gameplay_common::game::Dim,
    ) {
        let needs_bind = self
            .server
            .levels
            .0
            .parked
            .get(&dim)
            .is_some_and(|parked| !has_all_server_tables(&parked.world.block_entities));
        if !needs_bind {
            return;
        }
        let Some(mut parked) = self.server.levels.0.parked.remove(&dim) else {
            return;
        };
        if !parked.world.block_entities.has_states() {
            self.bind_server_block_entity_tables(&mut parked.world.block_entities);
        } else {
            self.bind_missing_mod_tables_on(&mut parked.world.block_entities);
        }
        self.server.levels.0.parked.insert(dim, parked);
    }

    /// Bind this level's server ticking states along with any unbound mod tables.
    pub fn bind_server_ticking_states(&mut self) {
        self.common.world.block_entities.set_mod_ticker_states(
            sunrise_gameplay_common::game::api_values::block_state::mod_ticker_states(
                mod_api::LogicalSide::Server,
            ),
        );
        let states = self.ticking_states();
        self.common.world.block_entities.set_states(states);
        self.bind_missing_mod_block_entity_tables();
    }

    fn bind_missing_mod_tables_on(
        &self,
        block_entities: &mut sunrise_level::block_entities::BlockEntities,
    ) {
        if !block_entities.has_mod_containers_table() {
            block_entities.set_mod_containers(self.native_containers());
        }
        if !block_entities.has_mod_fluids_table() {
            block_entities.set_mod_fluids(self.native_fluid_tables());
        }
        if !block_entities.has_mod_energy_table() {
            block_entities.set_mod_energy(self.native_energy_tables());
        }
    }

    fn bind_missing_mod_block_entity_tables(&mut self) {
        if !self.common.world.block_entities.has_mod_containers_table() {
            let containers = self.native_containers();
            self.common
                .world
                .block_entities
                .set_mod_containers(containers);
        }
        if !self.common.world.block_entities.has_mod_fluids_table() {
            let fluids = self.native_fluid_tables();
            self.common.world.block_entities.set_mod_fluids(fluids);
        }
        if !self.common.world.block_entities.has_mod_energy_table() {
            let energy = self.native_energy_tables();
            self.common.world.block_entities.set_mod_energy(energy);
        }
    }
    /// `BlockState.getTicker` of every state, for the block entities ticked
    /// here. A creaking heart keeps its slot while uprooted (see
    /// `tick_creaking_heart`).
    pub fn ticking_states(&self) -> Vec<Ticking> {
        let registry = self.common.pack.assets.registry;
        (0..registry.len())
            .map(|i| {
                let state = BlockStateId(i as u32);
                let name: &str = &self.common.res.facts().get(state).name;
                let factory = sunrise_game_data::block_entity_types::factory_block(name);
                match factory {
                    "minecraft:hopper"
                    | "minecraft:crafter"
                    | "minecraft:beacon"
                    | "minecraft:creaking_heart"
                    | "minecraft:spawner"
                    | "minecraft:trial_spawner"
                    | "minecraft:vault"
                    | "minecraft:beehive"
                    | "minecraft:bee_nest"
                    | "minecraft:brewing_stand"
                    | "minecraft:daylight_detector"
                    | "minecraft:end_gateway"
                    // Lit, cookTick; unlit, cooldownTick.
                    | "minecraft:campfire"
                    | "minecraft:soul_campfire" => Ticking::Yes,
                    // Every state but dry has a ticker.
                    "minecraft:potent_sulfur" => {
                        let dry = registry
                            .state(state)
                            .and_then(|s| s.properties.get("potent_sulfur_state"))
                            .is_some_and(|v| v == "dry");
                        if dry { Ticking::Idle } else { Ticking::Yes }
                    }
                    "minecraft:jukebox" => {
                        let record = registry
                            .state(state)
                            .and_then(|s| s.properties.get("has_record"))
                            .is_some_and(|v| v == "true");
                        if record { Ticking::Yes } else { Ticking::Idle }
                    }
                    n if FurnaceKind::from_block(n).is_some() => Ticking::Yes,
                    _ => Ticking::No,
                }
            })
            .collect()
    }
}

fn has_all_server_tables(block_entities: &sunrise_level::block_entities::BlockEntities) -> bool {
    block_entities.has_states()
        && block_entities.has_mod_containers_table()
        && block_entities.has_mod_fluids_table()
        && block_entities.has_mod_energy_table()
}

use sunrise_gameplay_common::game::tables::GameItems as _;

use sunrise_gameplay_common::game::GameGameExt1 as _;

use sunrise_gameplay_common::game::native_block_states::NativeBlockStatesGameExt1 as _;
