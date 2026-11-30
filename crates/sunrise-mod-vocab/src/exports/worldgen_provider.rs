pub use world::worldgen_provider::{
    HeightProviderBody, HeightProviderDecodeContext, HeightProviderType, IntProviderBody,
    IntProviderDecodeContext, IntProviderType, WorldGenerationContext,
};
mod __private {
    /// The registered provider types, for the executable to hand to the engine's worldgen
    /// decoding before any world opens.
    pub use crate::world::worldgen_provider::{
        height_provider_type_declarations, int_provider_type_declarations,
    };
}
