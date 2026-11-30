#[cfg(feature = "client")]
use mod_api::BlockTintDataError;

#[cfg(feature = "client")]
impl crate::game::ClientGame<'_> {
    /// `data` replaces the per-position tint values attached to the block at `pos`, its section
    /// meshed again when they change.
    pub(in crate::game) fn set_block_tint_data(
        &mut self,
        pos: [i32; 3],
        data: &[u32],
    ) -> Result<(), BlockTintDataError> {
        let [x, y, z] = pos;
        self.common.world.set_tint_data(x, y, z, data)
    }
}
