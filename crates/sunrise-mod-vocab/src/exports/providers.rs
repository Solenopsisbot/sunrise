pub use world::providers::{
    HeightProvider, HeightProviderDecodeContext, HeightProviderRef, HeightProviderType,
    IntProvider, IntProviderDecodeContext, IntProviderRef, IntProviderType, VerticalAnchor,
    WorldGenerationContext,
};
mod __private {
    /// The registered integer and height provider types, and the handles the
    /// game's adapter builds for nested decodes.
    pub use crate::world::providers::{
        height_provider_ref, height_provider_type_declarations, int_provider_ref,
        int_provider_type_declarations,
    };
}
