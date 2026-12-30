use super::*;
use crate::game::spill_common::BlockDropEntity;
impl GameLevel<'_> {
    pub(in crate::game) fn native_exp_drop(&self, call: super::fire::ExpDropCall<'_>) {
        self.fire_exp_drop(call);
    }
}

/// Whether a break of `state` lends its block entity's saved data: a `block_drops` listener, or a
/// part of the block that answers `exp_drop`.
pub fn wants_drop_data(state: BlockStateId) -> bool {
    mod_api::__private::listened(mod_api::HookId::BlockDrops)
        || crate::game::api_values::block_state::block_listens(mod_api::HookId::ExpDrop, state)
}

impl GameLevel<'_> {
    /// Whether `state`'s block has an authoritative `exp_drop` part subscription without dispatching.
    pub fn part_break_experience_listens(&self, state: BlockStateId) -> bool {
        self.native_authoritative
            && crate::game::api_values::block_state::block_listens(mod_api::HookId::ExpDrop, state)
    }

    /// Ask the block's `exp_drop` parts (NeoForge `BlockState.getExpDrop`), lending the level's `random` stream; `None` if unanswered.
    pub fn part_break_experience(
        &self,
        pos: BlockPos,
        state: BlockStateId,
        breaker: Option<u128>,
        tool: Option<&ItemStack>,
        block_entity: BlockDropEntity<'_>,
        random: &mut dyn mod_api::RandomSource,
    ) -> Option<u32> {
        if !self.part_break_experience_listens(state) {
            return None;
        }
        let source = block_entity;
        let (block_entity, breaker) = self.drop_event_refs(pos, breaker, source);
        let block_entity_data = source.lent_data(block_entity.is_some());
        let mut experience = None;
        self.native_exp_drop(super::fire::ExpDropCall {
            dimension: self.dimension,
            pos,
            state,
            block_entity,
            block_entity_data,
            breaker,
            tool,
            random,
            experience: &mut experience,
        });
        experience.map(|value| value.max(0) as u32)
    }
}

impl GameLevel<'_> {
    /// The block entity bound to this break and the entity that broke it, as a block's drop and
    /// experience hooks give them (`BlockDropsEvent.getBlockEntity` and `getBreaker`): the
    /// resident block entity only when its original generation still stands at `pos`, the
    /// player's entity for a player's break (`breaker`, their UUID), or the mob in `drop_entity`
    /// while its break at this position runs.
    pub(in crate::game) fn drop_event_refs(
        &self,
        pos: BlockPos,
        breaker: Option<u128>,
        entity: BlockDropEntity<'_>,
    ) -> (Option<mod_api::BlockEntityRef>, Option<mod_api::EntityRef>) {
        let at = [pos.x, pos.y, pos.z];
        let block_entity = match entity {
            BlockDropEntity::Resident(expected_generation, _) => self.api_level.and_then(|level| {
                let key = (pos.x, pos.y, pos.z);
                self.world.block_entities.get(&key)?;
                let generation = self.world.block_entities.generation(&key)?;
                (generation == expected_generation)
                    .then(|| mod_api::__private::game::block_entity_ref(level, at, generation))
            }),
            BlockDropEntity::None | BlockDropEntity::Saved(_) => None,
        };
        let breaker = if breaker.is_some() {
            self.acting_player_ref()
        } else {
            self.drop_entity
                .filter(|_| self.drop_breaker_at == Some(pos))
        };
        (block_entity, breaker)
    }

    /// The acting player's exact current body, none unless level, entity id and incarnation are all known.
    fn acting_player_ref(&self) -> Option<mod_api::EntityRef> {
        let (level, id, incarnation) = (
            self.api_level?,
            self.native_player_entity?,
            self.native_player_incarnation?,
        );
        Some(mod_api::EntityRef::new(
            level.epoch(),
            mod_api::EntityId::from_wire(id)?,
            incarnation,
        ))
    }
}

impl GameLevel<'_> {
    /// Capture the resident block entity's generation at `pos`, if one currently exists.
    pub fn resident_block_entity(&self, pos: BlockPos) -> BlockDropEntity<'static> {
        BlockDropEntity::at(self.world, (pos.x, pos.y, pos.z), None)
    }
}
