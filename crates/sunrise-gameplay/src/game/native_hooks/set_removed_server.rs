//! Server flush for live mod block entity `set_removed` retirements.
use crate::game::ServerGame;
use sunrise_gameplay_common::game::GameGameExt1 as _;

impl ServerGame<'_> {
    /// Dispatch committed live mod block entity retirements, entering `with_level` only when non-empty.
    pub(in crate::game) fn flush_retired_block_entities(&mut self) {
        if !self.common.world.block_entities.has_retired_mods() {
            return;
        }
        self.with_level(|_, level, _| level.drain_retired_mod_block_entities());
    }
}
