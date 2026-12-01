//! Per-position tint data a client mod attaches to a block position
//! (`ClientRenderClientHost::set_block_tint_data`): values a block's
//! [`BlockTintSource`](crate::BlockTintSource) reads through
//! [`BlockAndTintGetter::block_tint_data`](crate::BlockAndTintGetter::block_tint_data) while
//! the chunk mesher runs on its workers, and why a call was refused.

/// Why `set_block_tint_data` changed nothing. The position keeps the data it had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub enum BlockTintDataError {
    /// The client holds no column at the position, or the position is outside the level's height.
    NotLoaded,
}
