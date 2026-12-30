//! Block state provider types a mod registers (vanilla's
//! `BlockStateProviderType` with its own `BlockStateProvider`), handed over
//! once at startup and looked up while a provider decodes, after the vanilla
//! provider types. A decoded provider is
//! [`Node::Mod`](super::Node::Mod): evaluation runs
//! [`ModBlockStateProvider::get_state`]. Runs on worldgen worker threads, so a
//! provider keeps no mutable state and its contexts carry no `Host`.
use super::{BlockStateProvider, DecodeError, StateProviderBindings, StateProviderCatalog};
use crate::heightmap::HeightmapType;
use crate::registry::{BlockRegistry, BlockStateId};
use crate::worldgen::feature::FeatureWorld;
use crate::worldgen::placement::PlacementContext;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

/// Decode-time context passed to [`ModBlockStateProviderType::decode`]: carries
/// the block bindings and enforces depth and node budgets across nested
/// provider decodes.
pub struct ProviderDecodeScope<'a, 'r> {
    depth: usize,
    remaining: Cell<usize>,
    bindings: &'a StateProviderBindings<'r>,
    catalog: Option<&'a StateProviderCatalog>,
}
impl<'a, 'r> ProviderDecodeScope<'a, 'r> {
    pub(super) fn new(
        depth: usize,
        remaining: usize,
        bindings: &'a StateProviderBindings<'r>,
        catalog: Option<&'a StateProviderCatalog>,
    ) -> Self {
        Self {
            depth,
            remaining: Cell::new(remaining),
            bindings,
            catalog,
        }
    }
    pub(super) fn remaining(&self) -> usize {
        self.remaining.get()
    }
    /// The numeric block registry from the active bindings.
    pub fn block_registry(&self) -> &'r BlockRegistry {
        self.bindings.registry()
    }
    /// Decode a nested block state provider of any type, vanilla's or a mod's.
    pub fn decode_provider(&self, json: &str) -> Result<BlockStateProvider, DecodeError> {
        let mut remaining = self.remaining.get();
        let provider = BlockStateProvider::decode_holder(
            json,
            self.bindings,
            self.depth + 1,
            &mut remaining,
            self.catalog,
        );
        self.remaining.set(remaining);
        provider
    }
}

/// A block state provider type's engine side: the codec of vanilla's
/// `BlockStateProviderType`, as the executable's adapter sees it.
pub trait ModBlockStateProviderType: Send + Sync {
    /// Decode one block state provider from its JSON object (`type` included).
    /// An error fails that entry's decode.
    fn decode(
        &self,
        config: &serde_json::Value,
        scope: &ProviderDecodeScope<'_, '_>,
    ) -> Result<Arc<dyn ModBlockStateProvider>, String>;
}

/// A decoded block state provider of a mod's type: vanilla's
/// `BlockStateProvider`. `Send + Sync` because neighbouring chunks decorate at
/// once on worker threads; the same random gives the same state.
pub trait ModBlockStateProvider: Send + Sync + std::fmt::Debug + std::any::Any {
    /// `BlockStateProvider.getOptionalState`: the state to place, or `None`.
    fn get_state(
        &self,
        context: &mut dyn ModBlockStateProviderContext,
        random: &mut dyn mod_api::RandomSource,
        pos: [i32; 3],
    ) -> Result<Option<BlockStateId>, String>;
}

/// Read-only world and nested-provider queries available to
/// [`ModBlockStateProvider::get_state`].
pub trait ModBlockStateProviderContext {
    fn block_registry(&self) -> Option<&'static BlockRegistry>;
    fn world_seed(&mut self) -> Option<i64>;
    fn min_y(&mut self) -> Option<i32>;
    fn max_y(&mut self) -> Option<i32>;
    fn sea_level(&mut self) -> Option<i32>;
    fn block(&mut self, pos: [i32; 3]) -> Option<BlockStateId>;
    fn block_in_tag(&mut self, pos: [i32; 3], tag: &str) -> Option<bool>;
    fn height(&mut self, kind: HeightmapType, x: i32, z: i32) -> Option<i32>;
    fn biome(&mut self, pos: [i32; 3]) -> Option<mod_api::BiomeKey>;
    /// Evaluate a decoded nested provider at `pos`, sharing `random`.
    fn apply_provider(
        &mut self,
        provider: &BlockStateProvider,
        random: &mut dyn mod_api::RandomSource,
        pos: [i32; 3],
    ) -> Result<Option<BlockStateId>, String>;
}

pub(super) struct ProviderRunContext<'a, W> {
    world: &'a mut W,
}
impl<'a, W> ProviderRunContext<'a, W> {
    pub(super) fn new(world: &'a mut W) -> Self {
        Self { world }
    }
}
impl<W: FeatureWorld + PlacementContext> ModBlockStateProviderContext
    for ProviderRunContext<'_, W>
{
    fn block_registry(&self) -> Option<&'static BlockRegistry> {
        self.world.block_registry()
    }
    fn world_seed(&mut self) -> Option<i64> {
        self.world.world_seed().ok()
    }
    fn min_y(&mut self) -> Option<i32> {
        self.world.min_y().ok()
    }
    fn max_y(&mut self) -> Option<i32> {
        self.world.max_y().ok()
    }
    fn sea_level(&mut self) -> Option<i32> {
        self.world.sea_level().ok()
    }
    fn block(&mut self, pos: [i32; 3]) -> Option<BlockStateId> {
        self.world.block_state(pos).ok()
    }
    fn block_in_tag(&mut self, pos: [i32; 3], tag: &str) -> Option<bool> {
        self.world.block_matches_tag(pos, tag).ok()
    }
    fn height(&mut self, kind: HeightmapType, x: i32, z: i32) -> Option<i32> {
        self.world.height(kind, x, z).ok()
    }
    fn biome(&mut self, pos: [i32; 3]) -> Option<mod_api::BiomeKey> {
        self.world.biome_key(pos).ok()
    }
    fn apply_provider(
        &mut self,
        provider: &BlockStateProvider,
        random: &mut dyn mod_api::RandomSource,
        pos: [i32; 3],
    ) -> Result<Option<BlockStateId>, String> {
        let mut random = crate::worldgen::mod_random::ApiRandom::Borrowed(random);
        provider
            .get_optional_state(self.world, &mut random, pos)
            .map_err(|e| format!("{e:?}"))
    }
}

/// The installed types, `modid:altitude` → type. Set once, before any world
/// opens (the executable hands the mods' registrations over), and read while
/// providers decode.
pub type ModBlockStateProviderTypes = BTreeMap<String, Arc<dyn ModBlockStateProviderType>>;

static MOD_TYPES: OnceLock<ModBlockStateProviderTypes> = OnceLock::new();

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// The types a test installs, in place of the process-wide table.
    static TEST_TYPES: std::cell::RefCell<Option<ModBlockStateProviderTypes>> =
        const { std::cell::RefCell::new(None) };
}

/// Install the process-wide table once; a second installation keeps the first
/// and hands its own types back.
pub fn install_mod_block_state_provider_types(
    types: ModBlockStateProviderTypes,
) -> Result<(), ModBlockStateProviderTypes> {
    MOD_TYPES.set(types)
}

/// The installed block state provider type `id`: none until the executable
/// installs the mods', and a test's own while one is installed.
pub fn mod_block_state_provider_type(id: &str) -> Option<Arc<dyn ModBlockStateProviderType>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(found) =
        TEST_TYPES.with(|cell| cell.borrow().as_ref().map(|types| types.get(id).cloned()))
    {
        return found;
    }
    MOD_TYPES.get()?.get(id).cloned()
}

/// Runs `with` over a test's own block state provider types, as decoding reads
/// them. Restores the previous scoped table even if `with` panics.
#[cfg(any(test, feature = "test-support"))]
pub fn with_test_block_state_provider_types<T>(
    types: &ModBlockStateProviderTypes,
    with: impl FnOnce() -> T,
) -> T {
    struct Guard(Option<ModBlockStateProviderTypes>);
    impl Drop for Guard {
        fn drop(&mut self) {
            TEST_TYPES.with(|cell| *cell.borrow_mut() = self.0.take());
        }
    }
    let prev = TEST_TYPES.with(|cell| cell.borrow_mut().replace(types.clone()));
    let _guard = Guard(prev);
    with()
}
