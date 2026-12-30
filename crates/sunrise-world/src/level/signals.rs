//! Output-signal notifications for block entities the caller owns.
use super::{Behaviours, LevelAccess, Ticks};
use sunrise_core::position::BlockPos;

impl Behaviours {
    /// Whether `Level.updateNeighbourForOutputSignal` from `pos` meets a comparator: beside `pos`, or
    /// behind a conductor beside it. `state_at` answers none for a chunk that isn't loaded.
    pub fn output_signal_meets_comparator(
        &self,
        pos: BlockPos,
        state_at: impl Fn(BlockPos) -> Option<crate::registry::BlockStateId>,
    ) -> bool {
        let comparator = |state| self.table.is(state, self.named.comparator);
        super::update::HORIZONTAL.into_iter().any(|direction| {
            let beside = super::update::rel(pos, direction);
            state_at(beside).is_some_and(|state| {
                comparator(state)
                    || self.is_redstone_conductor(state)
                        && state_at(super::update::rel(beside, direction)).is_some_and(comparator)
            })
        })
    }
    /// `BlockEntity.setChanged`: a container at `pos` changed its contents, so
    /// comparators reading it (`Level.updateNeighbourForOutputSignal`) update.
    pub fn container_changed<L: LevelAccess + ?Sized>(
        &self,
        level: &mut L,
        ticks: &mut Ticks,
        pos: BlockPos,
    ) {
        let state = level.block_state(pos);
        if !self.is_air(state) {
            let block = self.block(state);
            self.sim(level, ticks)
                .update_neighbour_for_output_signal(pos, block);
        }
    }
}

impl Behaviours {
    /// The update half of `Level.setBlock` for a state the caller already
    /// wrote to storage (entity landing rules write blocks directly):
    /// neighbour updates, then neighbour shape updates, per `flags`.
    pub fn notify_written<L: LevelAccess + ?Sized>(
        &self,
        level: &mut L,
        ticks: &mut Ticks,
        pos: BlockPos,
        flags: i32,
    ) {
        use super::flags as f;
        let state = level.block_state(pos);
        let mut sim = self.sim(level, ticks);
        if flags & f::UPDATE_NEIGHBORS != 0 {
            sim.update_neighbors_at(pos, self.block(state));
        }
        if flags & f::UPDATE_KNOWN_SHAPE == 0 {
            let neighbour_flags = flags & !(f::UPDATE_NEIGHBORS | f::UPDATE_SUPPRESS_DROPS);
            sim.update_neighbour_shapes(state, pos, neighbour_flags, f::UPDATE_LIMIT - 1);
        }
    }
}
