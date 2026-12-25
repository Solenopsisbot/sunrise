#[cfg(feature = "client")]
use mod_api::BlockTintDataError;

#[cfg(feature = "client")]
impl crate::game::ClientGame<'_> {
    /// Replace per-position tint data at `pos`, remeshing affected sections on change.
    pub(in crate::game) fn set_block_tint_data(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        pos: [i32; 3],
        data: &[u32],
    ) -> Result<(), BlockTintDataError> {
        let [x, y, z] = pos;
        lp.common.lv.world.set_tint_data(x, y, z, data)
    }
}
