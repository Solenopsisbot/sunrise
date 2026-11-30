//! Integer and height provider types a mod registers (vanilla's `IntProviderType` and
//! `HeightProviderType` with their own `IntProvider`/`HeightProvider`), handed over once at
//! startup and looked up while a provider decodes, after the vanilla provider types. A decoded
//! provider is [`IntProvider::Mod`] or [`HeightProvider::Mod`](super::height_provider::HeightProvider::Mod):
//! every site that reads a provider (a placed feature's `count` and `height_range`, a carver,
//! a block column, a structure's start height, a dimension type's spawn light) then samples by
//! the mod's code. Runs on worldgen worker threads, so a provider keeps no mutable state and
//! its contexts carry no `Host`.
use super::DecodeError;
use super::anchor::WorldGenerationContext;
use super::height_provider::HeightProvider;
use super::mod_random;
use super::value_provider::IntProvider;
use mod_api::FeatureError;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use sunrise_core::json_nbt;
use sunrise_core::nbt::Tag;

/// Decode-time budget for nested provider decodes: they share the definition's depth and node
/// count, as the engine's own decode does.
struct ProviderDecodeScope {
    depth: usize,
    remaining: Cell<usize>,
}

impl ProviderDecodeScope {
    fn new(depth: usize, remaining: usize) -> Self {
        Self {
            depth,
            remaining: Cell::new(remaining),
        }
    }
    fn int_provider(&self, json: &str) -> Result<IntProvider, DecodeError> {
        let mut remaining = self.remaining.get();
        let provider = IntProvider::decode_json(json, self.depth + 1, &mut remaining);
        self.remaining.set(remaining);
        provider
    }
    fn height_provider(&self, json: &str) -> Result<HeightProvider, DecodeError> {
        let mut remaining = self.remaining.get();
        let provider = HeightProvider::decode(json, self.depth + 1, &mut remaining);
        self.remaining.set(remaining);
        provider
    }
}

/// A provider type's engine side: the codec of vanilla's `IntProviderType`, as the executable's
/// adapter sees it. `decode` receives the decoded context for nested providers and the value's
/// JSON (`type` included); an error fails the definition's decode.
pub trait ModIntProviderType: Send + Sync {
    fn decode(
        &self,
        context: &dyn mod_api::IntProviderDecodeContext,
        config: &str,
    ) -> Result<Arc<dyn ModIntProvider>, String>;
}

/// A decoded integer provider of a mod's type: vanilla's `IntProvider`. `Send + Sync` because
/// neighbouring chunks generate at once on worker threads.
pub trait ModIntProvider: Send + Sync + std::fmt::Debug {
    /// `IntProvider.sample(RandomSource)`: one value inside
    /// [`bounds`](Self::bounds), drawing from `random` in vanilla's order.
    fn sample(&self, random: &mut dyn mod_api::RandomSource) -> i32;
    /// `IntProvider.minInclusive` and `maxInclusive`, as the engine's own providers report
    /// them.
    fn bounds(&self) -> [i32; 2];
}

/// A provider type's engine side: the codec of vanilla's `HeightProviderType`, as the
/// executable's adapter sees it. `decode` receives the decoded context for nested providers and
/// the value's JSON (`type` included); an error fails the definition's decode.
pub trait ModHeightProviderType: Send + Sync {
    fn decode(
        &self,
        context: &dyn mod_api::HeightProviderDecodeContext,
        config: &str,
    ) -> Result<Arc<dyn ModHeightProvider>, String>;
}

/// A decoded height provider of a mod's type: vanilla's `HeightProvider`. `Send + Sync` because
/// neighbouring chunks generate at once on worker threads.
pub trait ModHeightProvider: Send + Sync + std::fmt::Debug {
    /// `HeightProvider.sample(RandomSource, WorldGenerationContext)`: a block Y, drawing from
    /// `random` in vanilla's order and resolving anchors against `context`.
    fn sample(
        &self,
        random: &mut dyn mod_api::RandomSource,
        context: WorldGenerationContext,
    ) -> i32;
}

/// The decode context the game answers nested provider decodes with: one scope per provider
/// being decoded, or a provider's own scope once decoding has finished.
struct Decoding<'a> {
    scope: &'a ProviderDecodeScope,
}

/// A nested integer provider handed to a mod as a decoded body: the engine's own provider,
/// sampled through the mod's random.
#[derive(Debug)]
struct NestedIntProvider(IntProvider);

impl mod_api::IntProviderBody for NestedIntProvider {
    fn sample(&self, random: &mut dyn mod_api::RandomSource) -> i32 {
        self.0
            .sample(&mut mod_random::ApiRandom::Borrowed(random))
            .unwrap_or(0)
    }
    fn bounds(&self) -> [i32; 2] {
        self.0.bounds()
    }
}

/// A nested height provider handed to a mod as a decoded body: the engine's own provider,
/// sampled through the mod's random.
#[derive(Debug)]
struct NestedHeightProvider(HeightProvider);

impl mod_api::HeightProviderBody for NestedHeightProvider {
    fn sample(
        &self,
        random: &mut dyn mod_api::RandomSource,
        context: mod_api::WorldGenerationContext,
    ) -> i32 {
        let engine = WorldGenerationContext::new(context.min_y, context.height, context.sea_level);
        self.0
            .sample(&mut mod_random::ApiRandom::Borrowed(random), engine)
            .unwrap_or(context.min_y)
    }
}

fn refusal(error: impl std::fmt::Display) -> FeatureError {
    FeatureError::new(std::io::Error::other(error.to_string()))
}

impl mod_api::IntProviderDecodeContext for Decoding<'_> {
    fn int_provider(
        &self,
        config: &Tag,
    ) -> Result<Arc<dyn mod_api::IntProviderBody>, FeatureError> {
        let json = json_nbt::tag_to_json(config).map_err(refusal)?.to_string();
        let provider = self.scope.int_provider(&json).map_err(refusal)?;
        Ok(Arc::new(NestedIntProvider(provider)))
    }
}

impl mod_api::HeightProviderDecodeContext for Decoding<'_> {
    fn height_provider(
        &self,
        config: &Tag,
    ) -> Result<Arc<dyn mod_api::HeightProviderBody>, FeatureError> {
        let json = json_nbt::tag_to_json(config).map_err(refusal)?.to_string();
        let provider = self.scope.height_provider(&json).map_err(refusal)?;
        Ok(Arc::new(NestedHeightProvider(provider)))
    }
}

/// The installed integer provider types, `modid:constant` → type. Set once, before any world
/// opens (the executable hands the mods' registrations over), and read while providers decode.
pub type ModIntProviderTypes = BTreeMap<String, Arc<dyn ModIntProviderType>>;

/// The installed height provider types, `modid:band` → type. Set once, before any world opens
/// (the executable hands the mods' registrations over), and read while providers decode.
pub type ModHeightProviderTypes = BTreeMap<String, Arc<dyn ModHeightProviderType>>;

static INT_TYPES: OnceLock<ModIntProviderTypes> = OnceLock::new();
static HEIGHT_TYPES: OnceLock<ModHeightProviderTypes> = OnceLock::new();

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// The integer provider types a test installs, in place of the process-wide table.
    static TEST_INT_TYPES: std::cell::RefCell<Option<ModIntProviderTypes>> =
        const { std::cell::RefCell::new(None) };
    /// The height provider types a test installs, in place of the process-wide table.
    static TEST_HEIGHT_TYPES: std::cell::RefCell<Option<ModHeightProviderTypes>> =
        const { std::cell::RefCell::new(None) };
}

/// Install the process-wide integer provider table once; a second installation keeps the first
/// and hands its own types back.
pub fn install_mod_int_provider_types(
    types: ModIntProviderTypes,
) -> Result<(), ModIntProviderTypes> {
    INT_TYPES.set(types)
}

/// Install the process-wide height provider table once; a second installation keeps the first
/// and hands its own types back.
pub fn install_mod_height_provider_types(
    types: ModHeightProviderTypes,
) -> Result<(), ModHeightProviderTypes> {
    HEIGHT_TYPES.set(types)
}

/// The installed integer provider type `id`: none until the executable installs the mods', and
/// a test's own while one is installed.
pub fn mod_int_provider_type(id: &str) -> Option<Arc<dyn ModIntProviderType>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(found) =
        TEST_INT_TYPES.with(|cell| cell.borrow().as_ref().map(|types| types.get(id).cloned()))
    {
        return found;
    }
    INT_TYPES.get()?.get(id).cloned()
}

/// The installed height provider type `id`: none until the executable installs the mods', and a
/// test's own while one is installed.
pub fn mod_height_provider_type(id: &str) -> Option<Arc<dyn ModHeightProviderType>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(found) =
        TEST_HEIGHT_TYPES.with(|cell| cell.borrow().as_ref().map(|types| types.get(id).cloned()))
    {
        return found;
    }
    HEIGHT_TYPES.get()?.get(id).cloned()
}

/// Runs `with` over a test's own integer provider types, as decoding reads them. Restores the
/// previous scoped table even if `with` panics.
#[cfg(any(test, feature = "test-support"))]
pub fn with_test_int_provider_types<T>(types: &ModIntProviderTypes, with: impl FnOnce() -> T) -> T {
    struct Guard(Option<ModIntProviderTypes>);
    impl Drop for Guard {
        fn drop(&mut self) {
            TEST_INT_TYPES.with(|cell| *cell.borrow_mut() = self.0.take());
        }
    }
    let prev = TEST_INT_TYPES.with(|cell| cell.borrow_mut().replace(types.clone()));
    let _guard = Guard(prev);
    with()
}

/// Runs `with` over a test's own height provider types, as decoding reads them. Restores the
/// previous scoped table even if `with` panics.
#[cfg(any(test, feature = "test-support"))]
pub fn with_test_height_provider_types<T>(
    types: &ModHeightProviderTypes,
    with: impl FnOnce() -> T,
) -> T {
    struct Guard(Option<ModHeightProviderTypes>);
    impl Drop for Guard {
        fn drop(&mut self) {
            TEST_HEIGHT_TYPES.with(|cell| *cell.borrow_mut() = self.0.take());
        }
    }
    let prev = TEST_HEIGHT_TYPES.with(|cell| cell.borrow_mut().replace(types.clone()));
    let _guard = Guard(prev);
    with()
}

/// Decode the integer provider type `kind` (a full `namespace:path`, `type` included) with its
/// config `json`, through the mod type the executable installed. `None` when `kind` is not a
/// mod's.
pub(super) fn decode_int_provider(
    kind: &str,
    json: &str,
    depth: usize,
    remaining: &mut usize,
) -> Option<Result<IntProvider, DecodeError>> {
    let ty = mod_int_provider_type(kind)?;
    Some(decode_int_provider_with(ty, json, depth, remaining))
}

fn decode_int_provider_with(
    ty: Arc<dyn ModIntProviderType>,
    json: &str,
    depth: usize,
    remaining: &mut usize,
) -> Result<IntProvider, DecodeError> {
    let config =
        json_nbt::parse_json_tag(json).map_err(|e| DecodeError::Registry(e.to_string()))?;
    let scope = ProviderDecodeScope::new(depth, *remaining);
    let provider = ty.decode(&Decoding { scope: &scope }, json);
    *remaining = scope.remaining.get();
    provider
        .map(|provider| IntProvider::mod_provider(provider, config))
        .map_err(DecodeError::Registry)
}

/// Decode the height provider type `kind` (a full `namespace:path`, `type` included) with its
/// config `json`, through the mod type the executable installed. `None` when `kind` is not a
/// mod's.
pub(super) fn decode_height_provider(
    kind: &str,
    json: &str,
    depth: usize,
    remaining: &mut usize,
) -> Option<Result<HeightProvider, DecodeError>> {
    let ty = mod_height_provider_type(kind)?;
    let scope = ProviderDecodeScope::new(depth, *remaining);
    let provider = ty.decode(&Decoding { scope: &scope }, json);
    *remaining = scope.remaining.get();
    Some(
        provider
            .map(HeightProvider::mod_provider)
            .map_err(DecodeError::Registry),
    )
}

#[cfg(test)]
#[path = "mod_providers/tests.rs"]
mod tests;
