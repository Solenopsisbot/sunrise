//! Block state providers (`minecraft:worldgen/block_state_provider`). A trait
//! mod registers a block state provider type with
//! [`Registrar::register_block_state_provider_type`](crate::Registrar::register_block_state_provider_type)
//! (NeoForge's registry `BLOCK_STATE_PROVIDER_TYPE`, vanilla's
//! `BlockStateProviderType`). A provider JSON with `"type": "modid:altitude"`
//! is then decoded by the mod's code wherever a `BlockStateProvider` is
//! accepted: feature configs, placed features, and
//! `data/<namespace>/worldgen/block_state_provider/` entries.
//!
//! As with feature and placement modifier types, there is no `Host` here.
//! Providers are decoded once at load and run on the worldgen worker threads,
//! so a provider is a pure function of the position and the supplied random.
use super::feature_type::FeatureError;
use super::structure_type::HeightmapType;
use crate::{BiomeKey, BlockKey, BlockMetadata, BlockState, RandomSource};
use std::any::Any;
use std::sync::Arc;
use sunrise_core::nbt::Tag;

/// A mod's block state provider type: the codec of vanilla's
/// `BlockStateProviderType`. The game keeps one instance per registered type.
/// It must be deterministic and stateless. A panic here or in a provider it
/// decoded fails that call and disables the type for the session, with a log
/// naming the type.
pub trait BlockStateProviderType: Send + Sync + 'static {
    /// Decode one block state provider. `config` is the provider JSON converted
    /// to NBT, with `type` included. A typed error fails that entry's decode
    /// (reported, and the rest of the data pack loads on), matching vanilla's
    /// codec failure for an invalid block state provider.
    fn decode(
        &self,
        context: &dyn BlockStateProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn BlockStateProvider>, FeatureError>;
}

/// What [`BlockStateProviderType::decode`] sees while a block state provider
/// loads.
pub trait BlockStateProviderDecodeContext {
    /// Immutable, load-owned block metadata.
    fn metadata(&self) -> &dyn BlockMetadata;
    /// The block's default state; resolve once at decode rather than per call.
    fn state(&self, block: BlockKey) -> BlockState;
    /// A block state with partial properties; missing properties keep defaults.
    fn state_with(&self, block: BlockKey, properties: &[(&str, &str)]) -> BlockState;
    /// Resolve a named block. `None` when the id is undeclared, so a config
    /// naming an undeclared block can refuse at decode naming the provider
    /// type and config path.
    fn block(&self, id: &str) -> Option<BlockKey>;
    /// Decode a nested block state provider of any type, vanilla's or a mod's,
    /// through `BlockStateProvider.CODEC`. This is how a provider that wraps
    /// another holds it.
    fn provider(&self, config: &Tag) -> Result<BlockStateProviderRef, FeatureError>;
}

/// A decoded block state provider of any type, vanilla's or a mod's: a handle
/// the game resolves with no lookup per call. Clone freely; clones share one
/// provider.
#[derive(Clone)]
#[non_exhaustive]
// no wire: a handle to a block state provider the game holds on the worldgen workers.
pub struct BlockStateProviderRef {
    engine: Arc<dyn Any + Send + Sync>,
    mod_provider: Option<Arc<dyn BlockStateProvider>>,
}
impl std::fmt::Debug for BlockStateProviderRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockStateProviderRef")
            .field("mod_provider", &self.mod_provider)
            .finish_non_exhaustive()
    }
}
impl BlockStateProviderRef {
    /// The provider as a mod's provider of type `T`, when it is one. Vanilla's
    /// providers and other mod types give `None`.
    pub fn downcast_ref<T: BlockStateProvider>(&self) -> Option<&T> {
        let provider: &dyn Any = self.mod_provider.as_deref()?;
        provider.downcast_ref()
    }
}

/// Construct the handle the game answers nested block state provider decodes with.
// hidden: only the game's adapter builds a block state provider handle; mods receive one from decode.
#[doc(hidden)]
pub fn block_state_provider_ref(
    engine: Arc<dyn Any + Send + Sync>,
    mod_provider: Option<Arc<dyn BlockStateProvider>>,
) -> BlockStateProviderRef {
    BlockStateProviderRef {
        engine,
        mod_provider,
    }
}

/// The game's own block state provider behind a handle.
// hidden: only the game's adapter reads its block state provider back from a handle.
#[doc(hidden)]
pub fn block_state_provider_payload(
    provider: &BlockStateProviderRef,
) -> &Arc<dyn Any + Send + Sync> {
    &provider.engine
}

/// A decoded block state provider of a mod's type: vanilla's
/// `BlockStateProvider`. Runs on worldgen worker threads, so it must be a
/// pure function of the position and the supplied random: no interior state
/// changing between calls, may read the level via `context`, may not write.
pub trait BlockStateProvider: Any + Send + Sync + std::fmt::Debug {
    /// `BlockStateProvider.getOptionalState(level, random, pos)`: the state to
    /// place, or `None` when this provider places nothing. The same position
    /// and the same random sequence must give the same result. An error fails
    /// that placement, matching vanilla's codec or evaluation failure.
    fn get_state(
        &self,
        context: &mut dyn BlockStateProviderContext,
        random: &mut dyn RandomSource,
        pos: [i32; 3],
    ) -> Result<Option<BlockState>, FeatureError>;
}

/// Level and generation queries available to
/// [`BlockStateProvider::get_state`], mirroring vanilla's `WorldGenLevel`
/// reads a provider may make. No write methods.
pub trait BlockStateProviderContext {
    /// Immutable, load-owned block metadata.
    fn metadata(&self) -> &dyn BlockMetadata;
    /// The block's default state.
    fn state(&self, block: BlockKey) -> BlockState;
    /// A block state with partial properties; missing properties keep defaults.
    fn state_with(&self, block: BlockKey, properties: &[(&str, &str)]) -> BlockState;
    /// `BlockState.isAir`.
    fn is_air(&self, state: BlockState) -> bool;
    /// World seed (`WorldGenLevel.getSeed`), or `None` when unavailable.
    fn world_seed(&mut self) -> Option<i64>;
    /// Minimum build height Y, or `None` when unavailable.
    fn min_y(&mut self) -> Option<i32>;
    /// Maximum build height Y, or `None` when unavailable.
    fn max_y(&mut self) -> Option<i32>;
    /// World sea level, or `None` when unavailable.
    fn sea_level(&mut self) -> Option<i32>;
    /// The world block at `pos`, or `None` where unreadable.
    fn block(&mut self, pos: [i32; 3]) -> Option<BlockState>;
    /// Whether the world block at `pos` is in block tag `tag`.
    fn block_in_tag(&mut self, pos: [i32; 3], tag: &str) -> Option<bool>;
    /// Height at `(x, z)` for `kind`, or `None` where unavailable.
    fn height(&mut self, kind: HeightmapType, x: i32, z: i32) -> Option<i32>;
    /// `WorldGenLevel.getBiome(pos)`, or `None` where unavailable.
    fn biome(&mut self, pos: [i32; 3]) -> Option<BiomeKey>;
    /// Evaluate a decoded nested block state provider at `pos`, sharing
    /// `random` and this provider context.
    fn apply_provider(
        &mut self,
        provider: &BlockStateProviderRef,
        random: &mut dyn RandomSource,
        pos: [i32; 3],
    ) -> Result<Option<BlockState>, FeatureError>;
}

/// A registered API behaviour; the game builds its engine adapter at startup.
pub(crate) struct BlockStateProviderTypeInfo {
    pub(crate) id: Box<str>,
    pub(crate) mod_id: &'static str,
    pub(crate) ty: Arc<dyn BlockStateProviderType>,
}

/// Registered block state provider types, for the hidden game integration
/// boundary.
// hidden: the game's startup adapter reads the registered behaviours; mods declare them through the registrar.
#[doc(hidden)]
pub fn block_state_provider_type_declarations()
-> Vec<(String, &'static str, Arc<dyn BlockStateProviderType>)> {
    crate::parts::installed_block_state_provider_type_list()
        .iter()
        .map(|info| (info.id.to_string(), info.mod_id, info.ty.clone()))
        .collect()
}
