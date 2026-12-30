pub use world::block_state_provider_type::{
    BlockStateProvider, BlockStateProviderContext, BlockStateProviderDecodeContext,
    BlockStateProviderRef, BlockStateProviderType,
};
mod __private {
    /// The registered block state provider types, and the handles the game's
    /// adapter builds and reads back.
    pub use crate::world::block_state_provider_type::{
        block_state_provider_payload, block_state_provider_ref,
        block_state_provider_type_declarations,
    };
}
