//! The departing block entity instance's last notice, for the `set_removed` hook.
use super::*;

impl GameLevel<'_> {
    /// Tell the parts of a mod block entity of `kind` that `block_entity` at `pos` left the level.
    #[inline(always)]
    pub fn native_set_removed(
        &mut self,
        kind: mod_api::BlockEntityTypeKey,
        pos: BlockPos,
        block_entity: BlockEntityRef,
    ) {
        self.fire_set_removed(kind, pos, block_entity);
    }

    /// Dispatch every committed live mod block entity retirement queued on this world.
    pub fn drain_retired_mod_block_entities(&mut self) {
        while let Some(retired) = self.world.block_entities.next_retired_mod() {
            let Some(level) = self.api_level else {
                log::warn!(
                    "Sunrise: set_removed not told for {:?} at {}, {}, {}: the level has no mod API handle",
                    retired.kind,
                    retired.pos.0,
                    retired.pos.1,
                    retired.pos.2
                );
                continue;
            };
            let pos = BlockPos::new(retired.pos.0, retired.pos.1, retired.pos.2);
            let removed = mod_api::__private::game::block_entity_ref(
                level,
                [retired.pos.0, retired.pos.1, retired.pos.2],
                retired.generation,
            );
            self.native_set_removed(retired.kind, pos, removed);
        }
    }
}
