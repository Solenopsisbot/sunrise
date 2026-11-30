//! Integer and height provider types a mod registers: vanilla's `IntProviderType` and
//! `HeightProviderType` (`Registries.INT_PROVIDER_TYPE` and
//! `Registries.HEIGHT_PROVIDER_TYPE`), as
//! [`Registrar::register_int_provider_type`](crate::Registrar::register_int_provider_type) and
//! [`Registrar::register_height_provider_type`](crate::Registrar::register_height_provider_type)
//! hand them over once at startup.
//!
//! A placed feature's `count` or `height_range`, a carver's or block column's provider, or any
//! other site decoded from an `IntProvider` or `HeightProvider` whose `"type"` names a mod's
//! then decodes by the mod's code when the definition loads, and samples by it on the worldgen
//! worker threads in vanilla's draw order.
//!
//! As with feature, structure and placement modifier types, there is no `Host` here: a
//! provider is decoded once at load and sampled on worker threads, so it keeps no mutable state
//! and the same random gives the same values.
use super::feature_type::FeatureError;
use crate::RandomSource;
use std::sync::Arc;
use sunrise_core::nbt::Tag;

/// A mod's integer provider type: the codec of vanilla's `IntProviderType`. The game keeps one
/// instance per registered type. It must be deterministic and stateless.
pub trait IntProviderType: Send + Sync + 'static {
    /// Decode one integer provider. `config` is the value converted from the data pack's JSON to
    /// NBT, with `type` included. A typed error fails the definition's decode (reported, and the
    /// rest of the data pack loads on), matching vanilla's codec failure for an invalid
    /// `IntProvider`.
    fn decode(
        &self,
        context: &dyn IntProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn IntProviderBody>, FeatureError>;
}

/// What [`IntProviderType::decode`] sees: nested providers decoded through the game's own codec,
/// vanilla's or a mod's.
pub trait IntProviderDecodeContext {
    /// Decode a nested integer provider of any type through `IntProvider.CODEC`, so a provider
    /// that wraps another holds it. Decode once and keep the value.
    fn int_provider(&self, config: &Tag) -> Result<Arc<dyn IntProviderBody>, FeatureError>;
}

/// A decoded integer provider of a mod's type: vanilla's `IntProvider`. Samples on worldgen
/// worker threads, so it must be immutable and deterministic.
pub trait IntProviderBody: Send + Sync + std::fmt::Debug {
    /// `IntProvider.sample(RandomSource)`: one value inside [`bounds`](Self::bounds), drawing
    /// from `random` in vanilla's order and never from anywhere else.
    fn sample(&self, random: &mut dyn RandomSource) -> i32;
    /// `IntProvider.minInclusive` and `IntProvider.maxInclusive`: the range the game checks a
    /// provider against where it decodes one within `IntProviders.codec(min, max)`.
    fn bounds(&self) -> [i32; 2];
}

/// A mod's height provider type: the codec of vanilla's `HeightProviderType`. The game keeps one
/// instance per registered type. It must be deterministic and stateless.
pub trait HeightProviderType: Send + Sync + 'static {
    /// Decode one height provider. `config` is the value converted from the data pack's JSON to
    /// NBT, with `type` included. A typed error fails the definition's decode (reported, and the
    /// rest of the data pack loads on), matching vanilla's codec failure for an invalid
    /// `HeightProvider`.
    fn decode(
        &self,
        context: &dyn HeightProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn HeightProviderBody>, FeatureError>;
}

/// What [`HeightProviderType::decode`] sees: nested providers decoded through the game's own
/// codec, vanilla's or a mod's.
pub trait HeightProviderDecodeContext {
    /// Decode a nested height provider of any type through `HeightProvider.CODEC`, so a provider
    /// that wraps another holds it. Decode once and keep the value.
    fn height_provider(&self, config: &Tag) -> Result<Arc<dyn HeightProviderBody>, FeatureError>;
}

/// A decoded height provider of a mod's type: vanilla's `HeightProvider`. Samples on worldgen
/// worker threads, so it must be immutable and deterministic.
pub trait HeightProviderBody: Send + Sync + std::fmt::Debug {
    /// `HeightProvider.sample(RandomSource, WorldGenerationContext)`: a block Y inside the range
    /// the provider describes, drawing from `random` in vanilla's order and never from anywhere
    /// else. `context` resolves `above_bottom`/`below_top`-style settings against the generation
    /// bounds.
    fn sample(&self, random: &mut dyn RandomSource, context: WorldGenerationContext) -> i32;
}

/// The generation bounds a height provider samples in, vanilla's `WorldGenerationContext`:
/// the level's lowest block Y and its build height, plus the world's sea level for settings
/// relative to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WorldGenerationContext {
    /// Lowest block Y of the generation range (`getMinGenY`).
    pub min_y: i32,
    /// Build height in blocks above [`min_y`](Self::min_y) (`getGenDepth`).
    pub height: i32,
    /// The world's sea level, for a setting relative to it.
    pub sea_level: i32,
}

impl WorldGenerationContext {
    /// Construct generation bounds from their minimum, height and sea level.
    pub const fn new(min_y: i32, height: i32, sea_level: i32) -> Self {
        Self {
            min_y,
            height,
            sea_level,
        }
    }
}

/// A registered API behaviour; the game builds its engine adapter at startup.
pub(crate) struct IntProviderTypeInfo {
    pub(crate) id: Box<str>,
    pub(crate) ty: Arc<dyn IntProviderType>,
}

/// A registered API behaviour; the game builds its engine adapter at startup.
pub(crate) struct HeightProviderTypeInfo {
    pub(crate) id: Box<str>,
    pub(crate) ty: Arc<dyn HeightProviderType>,
}

/// Registered integer provider types, for the hidden game integration boundary.
// hidden: the game's startup adapter reads the registered behaviours; mods declare them through the registrar.
#[doc(hidden)]
pub fn int_provider_type_declarations() -> Vec<(String, Arc<dyn IntProviderType>)> {
    crate::parts::installed_int_provider_type_list()
        .iter()
        .map(|info| (info.id.to_string(), info.ty.clone()))
        .collect()
}

/// Registered height provider types, for the hidden game integration boundary.
// hidden: the game's startup adapter reads the registered behaviours; mods declare them through the registrar.
#[doc(hidden)]
pub fn height_provider_type_declarations() -> Vec<(String, Arc<dyn HeightProviderType>)> {
    crate::parts::installed_height_provider_type_list()
        .iter()
        .map(|info| (info.id.to_string(), info.ty.clone()))
        .collect()
}
