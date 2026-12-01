//! Worldgen integer providers (`BuiltInRegistries.INT_PROVIDER_TYPE`) and
//! height providers (`BuiltInRegistries.HEIGHT_PROVIDER_TYPE`). A trait mod
//! registers them once at startup with
//! [`Registrar::register_int_provider_type`](crate::Registrar::register_int_provider_type)
//! and
//! [`Registrar::register_height_provider_type`](crate::Registrar::register_height_provider_type).
//!
//! Any data pack definition that decodes an `IntProvider` or `HeightProvider`
//! (`count`, `count_on_every_layer`, `cuboid`, `offset`, `height_range`,
//! carvers, structures, configured features, dimension types and datapack
//! registry `IntProvider` fields) whose `"type"` names a mod's registered ID
//! decodes once when the definition loads and samples directly through the
//! mod's provider with no per-chunk decode or lookup.
//!
//! There is no `Host` in `sample`: providers run on worldgen worker threads, so
//! they must be `Send + Sync` and draw randomness only from the passed
//! [`RandomSource`]. A provider driven by live config reads its own atomics.
use super::feature_type::FeatureError;
use crate::RandomSource;
use std::any::Any;
use std::sync::Arc;
use sunrise_core::nbt::Tag;

/// World vertical bounds handed to [`HeightProvider::sample`], mirroring
/// vanilla's `WorldGenerationContext`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: in-process world generation bounds passed to height providers on worker threads.
pub struct WorldGenerationContext {
    /// Minimum buildable Y (`getMinGenY`).
    pub min_y: i32,
    /// Total generation height in blocks (`getGenDepth`).
    pub height: i32,
    /// World sea level (`seaLevel`).
    pub sea_level: i32,
}
impl WorldGenerationContext {
    /// Construct vertical bounds from minimum Y, total generation height and sea level.
    pub const fn new(min_y: i32, height: i32, sea_level: i32) -> Self {
        Self {
            min_y,
            height,
            sea_level,
        }
    }

    /// Highest inclusive block Y coordinate in this generation context.
    pub const fn max_y(self) -> i32 {
        self.min_y.wrapping_add(self.height).wrapping_sub(1)
    }
}

/// A vertical height anchor (`VerticalAnchor`), resolved against a
/// [`WorldGenerationContext`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: in-process height anchor decoded and resolved on worldgen worker threads.
pub enum VerticalAnchor {
    /// Fixed world Y coordinate (`{"absolute": y}`).
    Absolute(i32),
    /// Offset above the world's minimum Y (`{"above_bottom": offset}`).
    AboveBottom(i32),
    /// Offset below the world's top Y (`{"below_top": offset}`).
    BelowTop(i32),
    /// Offset relative to sea level (`{"relative_to_sea_level": offset}`).
    RelativeToSeaLevel(i32),
}
impl VerticalAnchor {
    /// Resolve this anchor against `context`, using vanilla's wrapping arithmetic.
    pub const fn resolve(self, context: WorldGenerationContext) -> i32 {
        match self {
            Self::Absolute(y) => y,
            Self::AboveBottom(offset) => context.min_y.wrapping_add(offset),
            Self::BelowTop(offset) => context
                .height
                .wrapping_sub(1)
                .wrapping_add(context.min_y)
                .wrapping_sub(offset),
            Self::RelativeToSeaLevel(offset) => context.sea_level.wrapping_add(offset),
        }
    }
}

/// A mod's integer provider type: the codec of vanilla's `IntProviderType`
/// (`BuiltInRegistries.INT_PROVIDER_TYPE`). The game keeps one instance per
/// registered type.
pub trait IntProviderType: Send + Sync + 'static {
    /// Decode one integer provider. `config` is the provider entry converted
    /// from the data pack's JSON to NBT, with `type` included.
    ///
    /// Returning `Err(FeatureError)` fails only the definition naming this
    /// provider (reported, while the rest of the data pack loads on), matching
    /// vanilla's codec failure for an invalid provider.
    fn decode(
        &self,
        context: &dyn IntProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn IntProvider>, FeatureError>;
}

/// What [`IntProviderType::decode`] sees while a feature, carver, structure,
/// dimension type or datapack entry loads.
pub trait IntProviderDecodeContext {
    /// Decode a nested integer provider of any type, vanilla's or a mod's,
    /// through `IntProvider.CODEC`.
    fn int_provider(&self, config: &Tag) -> Result<IntProviderRef, FeatureError>;
}

/// A decoded integer provider of any type, vanilla's or a mod's: a handle the
/// game resolves once at decode with no lookup per sample. Clone freely; clones
/// share one provider.
#[derive(Clone)]
#[non_exhaustive]
// no wire: a handle to an integer provider the game holds on worldgen workers.
pub struct IntProviderRef {
    bounds: Arc<dyn Fn() -> [i32; 2] + Send + Sync>,
    sampler: Arc<dyn Fn(&mut dyn RandomSource) -> Result<i32, FeatureError> + Send + Sync>,
    mod_provider: Option<Arc<dyn IntProvider>>,
}
impl std::fmt::Debug for IntProviderRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IntProviderRef")
            .field("bounds", &(self.bounds)())
            .field("mod_provider", &self.mod_provider)
            .finish_non_exhaustive()
    }
}
impl IntProviderRef {
    /// Inclusive `[min, max]` bounds of the wrapped provider (`getMinValue`, `getMaxValue`).
    pub fn bounds(&self) -> [i32; 2] {
        (self.bounds)()
    }

    /// Sample the wrapped provider with `random`.
    pub fn sample(&self, random: &mut dyn RandomSource) -> Result<i32, FeatureError> {
        (self.sampler)(random)
    }

    /// The provider as a mod's provider of type `T`, when it is one. Vanilla's
    /// providers and other mod types give `None`.
    pub fn downcast_ref<T: IntProvider>(&self) -> Option<&T> {
        let provider: &dyn Any = self.mod_provider.as_deref()?;
        provider.downcast_ref()
    }
}

/// Construct the handle the game answers nested integer provider decodes with.
// hidden: only the game's adapter builds an int provider handle; mods receive one from decode.
#[doc(hidden)]
pub fn int_provider_ref(
    bounds: Arc<dyn Fn() -> [i32; 2] + Send + Sync>,
    sampler: Arc<dyn Fn(&mut dyn RandomSource) -> Result<i32, FeatureError> + Send + Sync>,
    mod_provider: Option<Arc<dyn IntProvider>>,
) -> IntProviderRef {
    IntProviderRef {
        bounds,
        sampler,
        mod_provider,
    }
}

/// A decoded integer provider of a mod's type: vanilla's `IntProvider`. Runs on
/// worldgen worker threads with no `Host`; a provider driven by live config
/// reads its own atomics.
pub trait IntProvider: Any + Send + Sync + std::fmt::Debug {
    /// `IntProvider.sample(RandomSource)`: draw one integer from `random`.
    fn sample(&self, random: &mut dyn RandomSource) -> i32;

    /// `[IntProvider.getMinValue(), IntProvider.getMaxValue()]`: inclusive
    /// lower and upper bounds checked by bounded codecs (`count`, `offset`,
    /// `cuboid`, `monster_spawn_light_level`, etc.). Must satisfy
    /// `bounds[0] <= bounds[1]`.
    fn bounds(&self) -> [i32; 2];
}

/// A mod's height provider type: the codec of vanilla's `HeightProviderType`
/// (`BuiltInRegistries.HEIGHT_PROVIDER_TYPE`). The game keeps one instance per
/// registered type.
pub trait HeightProviderType: Send + Sync + 'static {
    /// Decode one height provider. `config` is the provider entry converted
    /// from the data pack's JSON to NBT, with `type` included.
    ///
    /// Returning `Err(FeatureError)` fails only the definition naming this
    /// provider (reported, while the rest of the data pack loads on), matching
    /// vanilla's codec failure for an invalid provider.
    fn decode(
        &self,
        context: &dyn HeightProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn HeightProvider>, FeatureError>;
}

/// What [`HeightProviderType::decode`] sees while a feature, carver or
/// structure loads.
pub trait HeightProviderDecodeContext {
    /// Decode a nested height provider of any type, vanilla's or a mod's,
    /// through `HeightProvider.CODEC`.
    fn height_provider(&self, config: &Tag) -> Result<HeightProviderRef, FeatureError>;

    /// Decode a nested integer provider of any type, vanilla's or a mod's,
    /// through `IntProvider.CODEC`.
    fn int_provider(&self, config: &Tag) -> Result<IntProviderRef, FeatureError>;

    /// Decode a vertical anchor (`{"absolute": y}`, `{"above_bottom": n}`,
    /// `{"below_top": n}`, or `{"relative_to_sea_level": n}`) through
    /// `VerticalAnchor.CODEC`.
    fn vertical_anchor(&self, config: &Tag) -> Result<VerticalAnchor, FeatureError>;
}

/// A decoded height provider of any type, vanilla's or a mod's: a handle the
/// game resolves once at decode with no lookup per sample. Clone freely; clones
/// share one provider.
#[derive(Clone)]
#[non_exhaustive]
// no wire: a handle to a height provider the game holds on worldgen workers.
pub struct HeightProviderRef {
    sampler: Arc<
        dyn Fn(&mut dyn RandomSource, WorldGenerationContext) -> Result<i32, FeatureError>
            + Send
            + Sync,
    >,
    mod_provider: Option<Arc<dyn HeightProvider>>,
}
impl std::fmt::Debug for HeightProviderRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeightProviderRef")
            .field("mod_provider", &self.mod_provider)
            .finish_non_exhaustive()
    }
}
impl HeightProviderRef {
    /// Sample the wrapped height provider with `random` and `context`.
    pub fn sample(
        &self,
        random: &mut dyn RandomSource,
        context: WorldGenerationContext,
    ) -> Result<i32, FeatureError> {
        (self.sampler)(random, context)
    }

    /// The provider as a mod's provider of type `T`, when it is one. Vanilla's
    /// providers and other mod types give `None`.
    pub fn downcast_ref<T: HeightProvider>(&self) -> Option<&T> {
        let provider: &dyn Any = self.mod_provider.as_deref()?;
        provider.downcast_ref()
    }
}

/// Construct the handle the game answers nested height provider decodes with.
// hidden: only the game's adapter builds a height provider handle; mods receive one from decode.
#[doc(hidden)]
pub fn height_provider_ref(
    sampler: Arc<
        dyn Fn(&mut dyn RandomSource, WorldGenerationContext) -> Result<i32, FeatureError>
            + Send
            + Sync,
    >,
    mod_provider: Option<Arc<dyn HeightProvider>>,
) -> HeightProviderRef {
    HeightProviderRef {
        sampler,
        mod_provider,
    }
}

/// A decoded height provider of a mod's type: vanilla's `HeightProvider`. Runs
/// on worldgen worker threads with no `Host`; a provider driven by live config
/// reads its own atomics.
pub trait HeightProvider: Any + Send + Sync + std::fmt::Debug {
    /// `HeightProvider.sample(RandomSource, WorldGenerationContext)`: draw one
    /// block Y coordinate from `random` within `context`.
    fn sample(&self, random: &mut dyn RandomSource, context: WorldGenerationContext) -> i32;
}

/// A registered API integer provider type; the game builds its engine adapter
/// at startup.
pub(crate) struct IntProviderTypeInfo {
    pub(crate) id: Box<str>,
    pub(crate) mod_id: &'static str,
    pub(crate) ty: Arc<dyn IntProviderType>,
}

/// A registered API height provider type; the game builds its engine adapter at
/// startup.
pub(crate) struct HeightProviderTypeInfo {
    pub(crate) id: Box<str>,
    pub(crate) mod_id: &'static str,
    pub(crate) ty: Arc<dyn HeightProviderType>,
}

/// Registered integer provider types, for the hidden game integration boundary.
// hidden: the game's startup adapter reads the registered behaviours; mods declare them through the registrar.
#[doc(hidden)]
pub fn int_provider_type_declarations() -> Vec<(String, &'static str, Arc<dyn IntProviderType>)> {
    crate::parts::installed_int_provider_type_list()
        .iter()
        .map(|info| (info.id.to_string(), info.mod_id, info.ty.clone()))
        .collect()
}

/// Registered height provider types, for the hidden game integration boundary.
// hidden: the game's startup adapter reads the registered behaviours; mods declare them through the registrar.
#[doc(hidden)]
pub fn height_provider_type_declarations()
-> Vec<(String, &'static str, Arc<dyn HeightProviderType>)> {
    crate::parts::installed_height_provider_type_list()
        .iter()
        .map(|info| (info.id.to_string(), info.mod_id, info.ty.clone()))
        .collect()
}
