use mod_api::LevelRef;
use sunrise_core::position::BlockPos;
use sunrise_world::registry::BlockStateId;

impl crate::game::ServerGame<'_> {
    /// `BlockState.isValidSpawn`: the parts of the block `state` at `pos` may answer whether a
    /// mob of `entity_type` may spawn on it. The level is read-only.
    #[inline(always)]
    pub(in crate::game) fn native_is_valid_spawn(&self, call: super::fire::IsValidSpawnCall<'_>) {
        self.fire_is_valid_spawn(call);
    }

    /// `BlockState.isValidSpawn(level, pos, entity)` of the block `state` at `pos`: `declared`,
    /// the block's own spawn rule, or what its parts answer (`native_is_valid_spawn`). The level
    /// is read-only, and a part that panics keeps the declared rule. A state whose block has no
    /// part answering costs one table lookup, and the answer is unchanged when `entity` names no
    /// registered entity type.
    pub(in crate::game) fn block_spawnable_at(
        &self,
        level: LevelRef,
        entity: &str,
        pos: [i32; 3],
        state: BlockStateId,
        declared: bool,
    ) -> bool {
        if !self.native_authoritative() {
            return declared;
        }
        if !sunrise_gameplay_common::game::api_values::block_state::block_listens(
            mod_api::HookId::IsValidSpawn,
            state,
        ) {
            return declared;
        }
        let Some(entity_type) = mod_api::__private::resolved_entity_type_key(entity) else {
            return declared;
        };
        let mut spawnable = declared;
        if let Err(error) = sunrise_level::crash::contain(|| {
            self.native_is_valid_spawn(super::fire::IsValidSpawnCall {
                level,
                pos: BlockPos::new(pos[0], pos[1], pos[2]),
                state,
                entity_type,
                spawnable: &mut spawnable,
            });
        }) {
            log::warn!("is_valid_spawn callback failed: {error}");
            return declared;
        }
        spawnable
    }
}
