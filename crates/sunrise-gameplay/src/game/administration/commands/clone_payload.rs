//! Snapshot what the level keeps beside clone's selected block entities.
use sunrise_core::nbt::Tag;
use sunrise_gameplay_common::hoppers::HopperState;
use sunrise_level::containers::BlockEntity;
use sunrise_level::world::BlockEntityExtras;

pub(in crate::game) struct CloneBlockPayload {
    entity: Option<BlockEntity>,
    name: Option<Tag>,
    extras: BlockEntityExtras,
    hopper: Option<HopperState>,
}
impl crate::game::ServerGame<'_> {
    pub(in crate::game::server_side) fn clone_block_payload(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
    ) -> CloneBlockPayload {
        CloneBlockPayload {
            entity: lp.common.lv.world.block_entities.get(&key).cloned(),
            name: lp.common.lv.world.block_names.get(&key).cloned(),
            extras: lp.common.lv.world.block_entity_extras(key),
            // The clone is a new block entity: it has the cooldown, not the time of the last tick.
            hopper: (lp.lv.hoppers.get(&key))
                .map(|hopper| HopperState::with_cooldown(hopper.cooldown)),
        }
    }
    /// Replacements discard the previous marker before removal can access it.
    pub(in crate::game::server_side) fn discard_clone_loot(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        pos: [i32; 3],
    ) {
        let world = &mut lp.common.lv.world;
        if sunrise_gameplay_common::game::container_loot_level::take_block_pending(
            world,
            (pos[0], pos[1], pos[2]),
        )
        .is_some()
        {
            world.modified.insert((pos[0] >> 4, pos[2] >> 4));
        }
    }
    /// `displaced`: the generation at `pos` before the clone's block was placed.
    pub(in crate::game::server_side) fn apply_clone_payload(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        pos: [i32; 3],
        displaced: Option<u64>,
        mut payload: CloneBlockPayload,
    ) {
        let key = (pos[0], pos[1], pos[2]);
        if let Some(entity) = payload.entity {
            let world = &mut lp.common.lv.world;
            let placed = world.block_entities.generation(&key);
            if placed.is_some() && placed != displaced {
                // `BlockEntity.loadCustomOnly`: the instance the placement made takes the data.
                world.block_entities.insert(key, entity);
            } else {
                world.replace_block_entity(key, entity);
            }
            self.flush_retired_block_entities(lp);
            match payload.name {
                Some(name) => lp.common.lv.world.block_names.insert(key, name),
                None => lp.common.lv.world.block_names.remove(&key),
            };
            if let Some(Tag::Compound(source)) = &mut payload.extras.source {
                source.insert("x".into(), Tag::Int(pos[0]));
                source.insert("y".into(), Tag::Int(pos[1]));
                source.insert("z".into(), Tag::Int(pos[2]));
            }
            lp.common
                .lv
                .world
                .set_block_entity_extras(key, payload.extras);
            match payload.hopper {
                Some(hopper) => lp.lv.hoppers.insert(key, hopper),
                None => lp.lv.hoppers.remove(&key),
            };
            self.notify_block_entity_load_additional(lp, key);
        }
    }
}

use sunrise_gameplay_common::game::native_hooks::block_entity_load_additional::BlockEntityLoadAdditionalGameExt1 as _;
