//! Integer provider (`BuiltInRegistries.INT_PROVIDER_TYPE`) and height
//! provider (`BuiltInRegistries.HEIGHT_PROVIDER_TYPE`) types a mod registers,
//! handed over once at startup and looked up while features, carvers,
//! structures, dimension types and datapack entries decode, after vanilla's
//! built-in types.
//!
//! Resolved types become [`IntProvider::Mod`](super::value_provider::IntProvider::Mod)
//! and [`HeightProvider::Mod`](super::height_provider::HeightProvider::Mod)
//! directly, with no per-chunk decode or mod lookup. Both run on worldgen
//! worker threads, so values are `Send + Sync` and carry no `Host`.
use super::DecodeError;
use super::anchor::{VerticalAnchor, WorldGenerationContext};
use super::height_provider::HeightProvider;
use super::mod_random::ApiRandom;
use super::value_provider::IntProvider;
use serde_json::value::RawValue;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use sunrise_core::nbt::Tag;
use sunrise_core::random::InvalidBound;

/// Decode-time context passed to [`ModIntProviderType::decode`] and
/// [`ModHeightProviderType::decode`]: enforces shared depth and node budgets
/// across nested provider decodes.
pub struct ProviderDecodeScope {
    depth: usize,
    remaining: Cell<usize>,
}
impl ProviderDecodeScope {
    pub(super) fn new(depth: usize, remaining: usize) -> Self {
        Self {
            depth,
            remaining: Cell::new(remaining),
        }
    }
    pub(super) fn remaining(&self) -> usize {
        self.remaining.get()
    }
    /// Decode a nested integer provider of any type, vanilla's or a mod's.
    pub fn decode_int_provider(&self, json: &str) -> Result<IntProvider, DecodeError> {
        let raw: Box<RawValue> = serde_json::from_str(json)?;
        let mut remaining = self.remaining.get();
        let provider = IntProvider::decode(&raw, self.depth + 1, &mut remaining);
        self.remaining.set(remaining);
        provider
    }
    /// Decode a nested height provider of any type, vanilla's or a mod's.
    pub fn decode_height_provider(&self, json: &str) -> Result<HeightProvider, DecodeError> {
        let mut remaining = self.remaining.get();
        let provider = HeightProvider::decode(json, self.depth + 1, &mut remaining);
        self.remaining.set(remaining);
        provider
    }
    /// Decode a vertical anchor (`VerticalAnchor.CODEC`).
    pub fn decode_vertical_anchor(&self, json: &str) -> Result<VerticalAnchor, DecodeError> {
        VerticalAnchor::from_json(json)
    }
}

/// An integer provider type's engine side: the codec of vanilla's
/// `IntProviderType`, as the executable's adapter sees it.
pub trait ModIntProviderType: Send + Sync {
    /// Decode one integer provider from its JSON object (`type` included).
    /// An error fails only the definition naming this provider.
    fn decode(
        &self,
        config: &serde_json::Value,
        scope: &ProviderDecodeScope,
    ) -> Result<Arc<dyn ModIntProvider>, String>;
}

/// A decoded integer provider of a mod's type: vanilla's `IntProvider`.
/// `Send + Sync` because chunks generate concurrently on worker threads.
pub trait ModIntProvider: Send + Sync + std::fmt::Debug + std::any::Any {
    /// `IntProvider.sample(RandomSource)`.
    fn sample(&self, random: &mut dyn mod_api::RandomSource) -> i32;
    /// `[IntProvider.getMinValue(), IntProvider.getMaxValue()]`.
    fn bounds(&self) -> [i32; 2];
    /// NBT form of this provider's decoded config, for dimension-type registry sync.
    fn to_nbt(&self) -> Tag;
}

/// A height provider type's engine side: the codec of vanilla's
/// `HeightProviderType`, as the executable's adapter sees it.
pub trait ModHeightProviderType: Send + Sync {
    /// Decode one height provider from its JSON object (`type` included).
    /// An error fails only the definition naming this provider.
    fn decode(
        &self,
        config: &serde_json::Value,
        scope: &ProviderDecodeScope,
    ) -> Result<Arc<dyn ModHeightProvider>, String>;
}

/// A decoded height provider of a mod's type: vanilla's `HeightProvider`.
/// `Send + Sync` because chunks generate concurrently on worker threads.
pub trait ModHeightProvider: Send + Sync + std::fmt::Debug + std::any::Any {
    /// `HeightProvider.sample(RandomSource, WorldGenerationContext)`.
    fn sample(
        &self,
        random: &mut dyn mod_api::RandomSource,
        context: WorldGenerationContext,
    ) -> i32;
}

/// Sample an engine [`IntProvider`] with a mod API [`RandomSource`](mod_api::RandomSource).
pub fn sample_int_provider(
    provider: &IntProvider,
    random: &mut dyn mod_api::RandomSource,
) -> Result<i32, InvalidBound> {
    let mut random = ApiRandom::Borrowed(random);
    provider.sample(&mut random)
}

/// Sample an engine [`HeightProvider`] with a mod API [`RandomSource`](mod_api::RandomSource).
pub fn sample_height_provider(
    provider: &HeightProvider,
    random: &mut dyn mod_api::RandomSource,
    context: WorldGenerationContext,
) -> Result<i32, InvalidBound> {
    let mut random = ApiRandom::Borrowed(random);
    provider.sample(&mut random, context)
}

/// The installed integer provider types, `modid:configurable` → type. Set once
/// before any world opens and read while definitions decode.
pub type ModIntProviderTypes = BTreeMap<String, Arc<dyn ModIntProviderType>>;

/// The installed height provider types, `modid:configurable` → type. Set once
/// before any world opens and read while definitions decode.
pub type ModHeightProviderTypes = BTreeMap<String, Arc<dyn ModHeightProviderType>>;

static MOD_INT_TYPES: OnceLock<ModIntProviderTypes> = OnceLock::new();
static MOD_HEIGHT_TYPES: OnceLock<ModHeightProviderTypes> = OnceLock::new();

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// The integer provider types a test installs, in place of the process-wide table.
    static TEST_INT_TYPES: std::cell::RefCell<Option<ModIntProviderTypes>> =
        const { std::cell::RefCell::new(None) };
    /// The height provider types a test installs, in place of the process-wide table.
    static TEST_HEIGHT_TYPES: std::cell::RefCell<Option<ModHeightProviderTypes>> =
        const { std::cell::RefCell::new(None) };
}

/// Install the process-wide integer provider type table once; a second
/// installation keeps the first and hands its own types back.
pub fn install_mod_int_provider_types(
    types: ModIntProviderTypes,
) -> Result<(), ModIntProviderTypes> {
    MOD_INT_TYPES.set(types)
}

/// Install the process-wide height provider type table once; a second
/// installation keeps the first and hands its own types back.
pub fn install_mod_height_provider_types(
    types: ModHeightProviderTypes,
) -> Result<(), ModHeightProviderTypes> {
    MOD_HEIGHT_TYPES.set(types)
}

/// The installed integer provider type `id`: none until the executable
/// installs the mods', and a test's own while one is installed.
pub fn mod_int_provider_type(id: &str) -> Option<Arc<dyn ModIntProviderType>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(found) =
        TEST_INT_TYPES.with(|cell| cell.borrow().as_ref().map(|types| types.get(id).cloned()))
    {
        return found;
    }
    MOD_INT_TYPES.get()?.get(id).cloned()
}

/// The installed height provider type `id`: none until the executable
/// installs the mods', and a test's own while one is installed.
pub fn mod_height_provider_type(id: &str) -> Option<Arc<dyn ModHeightProviderType>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(found) =
        TEST_HEIGHT_TYPES.with(|cell| cell.borrow().as_ref().map(|types| types.get(id).cloned()))
    {
        return found;
    }
    MOD_HEIGHT_TYPES.get()?.get(id).cloned()
}

/// Runs `with` over a test's own integer provider types, as decoding reads
/// them. Restores the previous scoped table even if `with` panics.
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

/// Runs `with` over a test's own height provider types, as decoding reads
/// them. Restores the previous scoped table even if `with` panics.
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
