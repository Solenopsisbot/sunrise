//! Exports of `crate::parts` items defined in `parts/block_entities.rs`.
pub use parts::{BlockCapabilityProvider, BlockProvider, BlockProviders, block_providers};
mod __private {
    pub use crate::parts::block_entity_key_listens;
    pub use crate::parts::{
        BlockEntityImplicitHooks, BlockEntityTickerSelector, RegisteredBlockEntityImplicitHooks,
        RegisteredBlockEntityTickerSelector, RegisteredBlockEntityTransform,
        block_entity_block_listens, block_entity_implicit_components, block_entity_implicit_hooks,
        block_entity_ticker_selectors, block_entity_transforms, block_entity_type_listens,
        block_entity_types,
    };
    pub use crate::parts::{RegisteredBlockEntityMenuTitle, block_entity_menu_title};
}
