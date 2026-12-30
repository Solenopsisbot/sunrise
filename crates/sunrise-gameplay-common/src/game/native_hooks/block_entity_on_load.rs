use super::*;

pub trait BlockEntityOnLoadGameExt1<'__sg>: crate::game::SideGame<'__sg> {
    /// Drain attachment notices before either logical side runs block entity tickers.
    fn fire_pending_block_entity_loads(&mut self, lp: &mut crate::game::Turn<Self::TurnSide>) {
        self.side_fire_pending_block_entity_loads(lp);
    }
}
impl<'__sg, G: crate::game::SideGame<'__sg>> BlockEntityOnLoadGameExt1<'__sg> for G {}

pub fn authoritative_world_for_mods(
    resources: &crate::game::Resources,
    seed: i64,
    registry: &sunrise_world::registry::BlockRegistry,
) -> sunrise_level::world::World {
    let mut world = crate::game::world_for_mods(resources.facts().air, seed);
    use mod_api::__private::parts_installation as parts;
    let mut containers = FxHashMap::default(); // LOOKUP
    let mut fluids = FxHashMap::default(); // LOOKUP
    let mut energy = FxHashMap::default(); // LOOKUP
    let mut declarations = FxHashMap::default(); // LOOKUP
    for i in 0..registry.len() as u32 {
        let Some(state) = registry.state(BlockStateId(i)) else {
            continue;
        };
        if !mod_api::__private::is_content_block(&state.name) {
            continue;
        }
        let (container, tanks, buffer) =
            declarations.entry(state.name.as_str()).or_insert_with(|| {
                let container = parts::block_container(&state.name).cloned().map(|mut c| {
                    let slots = c.slots;
                    c.menu = c
                        .menu
                        .filter(|m| mod_menu(m).is_some_and(|(_, size)| size == slots));
                    Arc::new(c)
                });
                (
                    container,
                    parts::block_fluids(&state.name).map(Arc::new),
                    parts::block_energy(&state.name).map(Arc::new),
                )
            });
        if let Some(c) = container {
            containers.insert(i, Arc::clone(c));
        }
        if let Some(f) = tanks {
            fluids.insert(i, Arc::clone(f));
        }
        if let Some(e) = buffer {
            energy.insert(i, Arc::clone(e));
        }
    }
    world.block_entities.set_mod_containers(containers);
    world.block_entities.set_mod_fluids(fluids);
    world.block_entities.set_mod_energy(energy);
    if mod_api::__private::has_part_hook(mod_api::HookId::SetRemoved) {
        world.block_entities.set_removed_filter(Some(|kind| {
            mod_api::__private::block_entity_key_listens(mod_api::HookId::SetRemoved, kind)
        }));
    }
    world.authoritative_group_lifetime(resources.rest().behaviours.clone());
    world
}

/// Configure notice collection before this level can receive any block entities.
pub fn world_for_mods(air: BlockStateId, seed: i64) -> sunrise_level::world::World {
    let mut world = sunrise_level::world::World::new(air, seed);
    world
        .block_entities
        .set_on_load_enabled(mod_api::__private::has_part_hook(
            mod_api::HookId::BlockEntityOnLoad,
        ));
    world
        .block_entities
        .set_data_load_enabled(mod_api::__private::has_part_hook(
            mod_api::HookId::BlockEntityLoadAdditional,
        ));
    world
}

/// Notify subscribers after this instance is attached and its saved data is applied.
pub fn native_block_entity_on_load(call: mod_api::__private::BlockEntityOnLoadCall<'_>) {
    crate::game::native_hooks::fire::fire_block_entity_on_load(call);
}

use crate::game::side_ops::modapi_hooks::ModapiHooksSideGameExt as _;
