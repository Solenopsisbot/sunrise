//! `BlockEntity.setRemoved`: the departing instance's last notice.
use super::*;

impl GameLevel<'_> {
    /// Tell the parts of a mod block entity of `kind` that the instance at `pos`, `block_entity`,
    /// has left the level for good.
    #[inline(always)]
    pub fn native_set_removed(
        &mut self,
        kind: mod_api::BlockEntityTypeKey,
        pos: BlockPos,
        block_entity: BlockEntityRef,
    ) {
        self.fire_set_removed(kind, pos, block_entity);
    }
}
