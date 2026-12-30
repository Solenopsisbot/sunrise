use super::*;
use std::collections::{BTreeMap, BTreeSet};
use sunrise_core::random::LegacyRandom;
use sunrise_world::{
    registry::{BlockRegistry, BlockStateId},
    worldgen::{
        anchor::WorldGenerationContext,
        feature::FeatureWorld,
        placement::{PlacementContext, PlacementQueryError},
        state_provider::{
            BlockStateProvider, StateProviderBindings,
            mod_providers::{ModBlockStateProviderTypes, with_test_block_state_provider_types},
        },
    },
};

fn test_registry() -> &'static BlockRegistry {
    mod_platform::__private::part_tests::install_parts_fixture(&[]).unwrap();
    let facts = serde_json::json!({
        "states": [
            ["air", true, false, "", {"id": "minecraft:air", "properties": {}}],
            ["cave_air", true, false, "", {"id": "minecraft:cave_air", "properties": {}}],
            ["void_air", true, false, "", {"id": "minecraft:void_air", "properties": {}}],
            ["stone", false, false, "", {"id": "minecraft:stone", "properties": {}}],
            ["dirt", false, false, "", {"id": "minecraft:dirt", "properties": {}}]
        ],
        "defaults": {
            "minecraft:air": 0,
            "minecraft:cave_air": 1,
            "minecraft:void_air": 2,
            "minecraft:stone": 3,
            "minecraft:dirt": 4
        }
    });
    let registry = BlockRegistry::from_facts_json(facts.to_string().as_bytes()).unwrap();
    crate::game::api_values::resolve_block_definitions(&registry).unwrap();
    Box::leak(Box::new(registry))
}

struct StubWorld {
    registry: &'static BlockRegistry,
}
impl FeatureWorld for StubWorld {
    type Error = PlacementQueryError;
    fn block(&mut self, position: [i32; 3]) -> Result<BlockStateId, PlacementQueryError> {
        self.block_state(position)
    }
    fn set_block(
        &mut self,
        _: [i32; 3],
        _: BlockStateId,
        _: i32,
    ) -> Result<bool, PlacementQueryError> {
        Ok(true)
    }
}
impl PlacementContext for StubWorld {
    fn block_registry(&self) -> Option<&'static BlockRegistry> {
        Some(self.registry)
    }
    fn generation(&self) -> WorldGenerationContext {
        WorldGenerationContext::new(-64, 384, 63)
    }
    fn sea_level(&mut self) -> Result<i32, PlacementQueryError> {
        Ok(63)
    }
    fn min_y(&mut self) -> Result<i32, PlacementQueryError> {
        Ok(-64)
    }
    fn max_y(&mut self) -> Result<i32, PlacementQueryError> {
        Ok(319)
    }
    fn height(
        &mut self,
        _: sunrise_world::heightmap::HeightmapType,
        _: i32,
        _: i32,
    ) -> Result<i32, PlacementQueryError> {
        Err(PlacementQueryError::Unavailable)
    }
    fn block_state(&mut self, _: [i32; 3]) -> Result<BlockStateId, PlacementQueryError> {
        Ok(self.registry.default_state("minecraft:air").unwrap())
    }
}

fn tag_string(tag: &sunrise_core::nbt::Tag) -> Option<String> {
    match tag {
        sunrise_core::nbt::Tag::String(value) => value.to_string().ok(),
        _ => None,
    }
}

#[derive(Debug)]
struct AltitudeProvider {
    threshold: i32,
    above: BlockState,
    below: BlockState,
}
impl ApiBlockStateProvider for AltitudeProvider {
    fn get_state(
        &self,
        _: &mut dyn BlockStateProviderContext,
        _: &mut dyn RandomSource,
        pos: [i32; 3],
    ) -> Result<Option<BlockState>, FeatureError> {
        Ok(Some(if pos[1] >= self.threshold {
            self.above
        } else {
            self.below
        }))
    }
}

struct AltitudeType;
impl BlockStateProviderType for AltitudeType {
    fn decode(
        &self,
        context: &dyn BlockStateProviderDecodeContext,
        config: &sunrise_core::nbt::Tag,
    ) -> Result<Arc<dyn ApiBlockStateProvider>, FeatureError> {
        let refuse = |path: &str, detail: &str| {
            FeatureError::new(std::io::Error::other(format!(
                "block state provider type testmod:altitude: {path}: {detail}"
            )))
        };
        let threshold = config
            .get("threshold")
            .and_then(sunrise_core::nbt::numeric_int)
            .ok_or_else(|| refuse("threshold", "missing integer"))?;
        let above_id = config
            .get("above")
            .and_then(tag_string)
            .ok_or_else(|| refuse("above", "missing block"))?;
        let below_id = config
            .get("below")
            .and_then(tag_string)
            .ok_or_else(|| refuse("below", "missing block"))?;
        let above = context
            .block(&above_id)
            .ok_or_else(|| refuse("above", "undeclared block"))?;
        let below = context
            .block(&below_id)
            .ok_or_else(|| refuse("below", "undeclared block"))?;
        Ok(Arc::new(AltitudeProvider {
            threshold,
            above: context.state(above),
            below: context.state(below),
        }))
    }
}

fn installed(id: &str, inner: Arc<dyn BlockStateProviderType>) -> ModBlockStateProviderTypes {
    let mut types = ModBlockStateProviderTypes::new();
    types.insert(
        id.to_owned(),
        Arc::new(ProviderType::new("testmod", id.to_owned(), inner)),
    );
    types
}

fn installed_altitude() -> ModBlockStateProviderTypes {
    installed("testmod:altitude", Arc::new(AltitudeType))
}

/// A datapack provider JSON naming a mod type decodes through the real
/// `BlockStateProvider` path and evaluates at the threshold.
#[test]
fn mod_block_state_provider_decodes_and_evaluates() {
    let registry = test_registry();
    let bindings = StateProviderBindings::new(registry, BTreeSet::new(), &BTreeMap::new()).unwrap();
    let types = installed_altitude();
    let provider = with_test_block_state_provider_types(&types, || {
        BlockStateProvider::from_json(
            &serde_json::json!({
                "type": "testmod:altitude",
                "threshold": 64,
                "above": "minecraft:stone",
                "below": "minecraft:dirt"
            })
            .to_string(),
            &bindings,
        )
        .unwrap()
    });
    let mut world = StubWorld { registry };
    let mut random = LegacyRandom::new(7);
    let high = provider
        .get_optional_state(&mut world, &mut random, [0, 80, 0])
        .unwrap();
    let low = provider
        .get_optional_state(&mut world, &mut random, [0, 10, 0])
        .unwrap();
    assert_eq!(
        high,
        Some(registry.default_state("minecraft:stone").unwrap())
    );
    assert_eq!(low, Some(registry.default_state("minecraft:dirt").unwrap()));
}

/// An unknown provider type refuses that entry only.
#[test]
fn unknown_block_state_provider_type_refuses_the_entry() {
    let registry = test_registry();
    let bindings = StateProviderBindings::new(registry, BTreeSet::new(), &BTreeMap::new()).unwrap();
    let types = installed_altitude();
    with_test_block_state_provider_types(&types, || {
        assert!(
            BlockStateProvider::from_json(
                &serde_json::json!({"type": "missing:gone"}).to_string(),
                &bindings,
            )
            .is_err()
        );
        assert!(
            BlockStateProvider::from_json(
                &serde_json::json!({"type": "minecraft:simple", "state": {"id": "minecraft:stone"}})
                    .to_string(),
                &bindings,
            )
            .is_ok()
        );
    });
}

/// A config naming an undeclared block refuses at decode.
#[test]
fn undeclared_block_refuses_mod_provider_decode() {
    let registry = test_registry();
    let bindings = StateProviderBindings::new(registry, BTreeSet::new(), &BTreeMap::new()).unwrap();
    let types = installed_altitude();
    with_test_block_state_provider_types(&types, || {
        let error = BlockStateProvider::from_json(
            &serde_json::json!({
                "type": "testmod:altitude",
                "threshold": 64,
                "above": "minecraft:not_a_block",
                "below": "minecraft:dirt"
            })
            .to_string(),
            &bindings,
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("testmod:altitude"), "{message}");
        assert!(message.contains("above"), "{message}");
    });
}

/// A mod's refusal stands though its config also reads as a plain `id` block state.
#[test]
fn a_mod_provider_decode_error_is_not_replaced_by_its_id_state() {
    let registry = test_registry();
    let bindings = StateProviderBindings::new(registry, BTreeSet::new(), &BTreeMap::new()).unwrap();
    with_test_block_state_provider_types(&installed_altitude(), || {
        let error = BlockStateProvider::from_json(
            &serde_json::json!({"type": "testmod:altitude", "id": "minecraft:stone"}).to_string(),
            &bindings,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("threshold: missing integer"), "{error}");
    });
}

/// A panic in `get_state` fails that evaluation, naming the type, and disables the type.
#[test]
fn a_panicking_get_state_is_an_error_and_disables_the_type() {
    use std::sync::atomic::AtomicUsize;
    #[derive(Debug)]
    struct Panics(Arc<AtomicUsize>);
    impl ApiBlockStateProvider for Panics {
        fn get_state(
            &self,
            _: &mut dyn BlockStateProviderContext,
            _: &mut dyn RandomSource,
            _: [i32; 3],
        ) -> Result<Option<BlockState>, FeatureError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            panic!("provider exploded");
        }
    }
    struct PanicsType(Arc<AtomicUsize>);
    impl BlockStateProviderType for PanicsType {
        fn decode(
            &self,
            _: &dyn BlockStateProviderDecodeContext,
            _: &sunrise_core::nbt::Tag,
        ) -> Result<Arc<dyn ApiBlockStateProvider>, FeatureError> {
            Ok(Arc::new(Panics(self.0.clone())))
        }
    }
    let registry = test_registry();
    let bindings = StateProviderBindings::new(registry, BTreeSet::new(), &BTreeMap::new()).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let types = installed("testmod:panics", Arc::new(PanicsType(calls.clone())));
    let provider = with_test_block_state_provider_types(&types, || {
        BlockStateProvider::from_json(r#"{"type":"testmod:panics"}"#, &bindings).unwrap()
    });
    let mut world = StubWorld { registry };
    let mut random = LegacyRandom::new(7);
    let mut evaluate = || {
        provider
            .get_optional_state(&mut world, &mut random, [0, 80, 0])
            .unwrap_err()
            .to_string()
    };
    let first = evaluate();
    assert!(first.contains("testmod:panics"), "{first}");
    assert!(first.contains("provider exploded"), "{first}");
    assert!(evaluate().contains("testmod:panics"));
    assert_eq!(
        calls.load(Ordering::Relaxed),
        1,
        "a disabled type does not run"
    );
}

/// A panic in `decode` refuses the entry, naming the type.
#[test]
fn a_panicking_decode_refuses_the_entry() {
    struct PanicsType;
    impl BlockStateProviderType for PanicsType {
        fn decode(
            &self,
            _: &dyn BlockStateProviderDecodeContext,
            _: &sunrise_core::nbt::Tag,
        ) -> Result<Arc<dyn ApiBlockStateProvider>, FeatureError> {
            panic!("decode exploded");
        }
    }
    let registry = test_registry();
    let bindings = StateProviderBindings::new(registry, BTreeSet::new(), &BTreeMap::new()).unwrap();
    let types = installed("testmod:panics", Arc::new(PanicsType));
    with_test_block_state_provider_types(&types, || {
        let error = BlockStateProvider::from_json(r#"{"type":"testmod:panics"}"#, &bindings)
            .unwrap_err()
            .to_string();
        assert!(error.contains("testmod:panics"), "{error}");
        assert!(error.contains("decode exploded"), "{error}");
    });
}
