use mod_api::LevelRef;
use sunrise_core::position::BlockPos;
use sunrise_world::registry::BlockStateId;

impl crate::game::ServerGame<'_> {
    /// `BlockState.isValidSpawn`: asks the block's parts whether `entity_type` may spawn on `state` at `pos`.
    #[inline(always)]
    pub(in crate::game) fn native_is_valid_spawn(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        call: super::fire::IsValidSpawnCall<'_>,
    ) {
        self.fire_is_valid_spawn(lp, call);
    }

    /// `BlockState.isValidSpawn(level, pos, entity)` for `state` at `pos`, resolving `level` only when subscribed.
    #[inline]
    pub(in crate::game) fn block_spawnable_at(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        level: impl FnOnce() -> Option<LevelRef>,
        entity: &str,
        pos: [i32; 3],
        state: BlockStateId,
        declared: bool,
    ) -> bool {
        if !self.native_authoritative()
            || !sunrise_gameplay_common::game::api_values::block_state::block_listens(
                mod_api::HookId::IsValidSpawn,
                state,
            )
        {
            return declared;
        }
        let Some(entity_type) = mod_api::__private::resolved_entity_type_key(entity) else {
            log::warn!(
                "is_valid_spawn: unknown entity type {entity} for state {state:?} at {pos:?}; using the declared answer {declared}"
            );
            return declared;
        };
        let Some(level) = level() else {
            log::warn!(
                "is_valid_spawn: no level for {entity} on state {state:?} at {pos:?}; using the declared answer {declared}"
            );
            return declared;
        };
        let mut spawnable = declared;
        if let Err(error) = sunrise_level::crash::contain(|| {
            self.native_is_valid_spawn(
                lp,
                super::fire::IsValidSpawnCall {
                    level,
                    pos: BlockPos::new(pos[0], pos[1], pos[2]),
                    state,
                    entity_type,
                    spawnable: &mut spawnable,
                },
            );
        }) {
            log::warn!("is_valid_spawn callback failed: {error}");
            return declared;
        }
        spawnable
    }
}
