//! Mod integer and height provider types through the executable's adapters: decoding from the
//! value's JSON as NBT, nesting through the context, and sampling on the caller's random.
use super::*;
use sunrise_core::nbt::{Tag, numeric_int};
use sunrise_core::random::LegacyRandom;
use sunrise_world::worldgen::anchor::WorldGenerationContext;
use sunrise_world::worldgen::height_provider::HeightProvider;
use sunrise_world::worldgen::mod_providers::{
    ModHeightProviderTypes, with_test_height_provider_types, with_test_int_provider_types,
};
use sunrise_world::worldgen::placement::PlacementModifier;
use sunrise_world::worldgen::value_provider::IntProvider;

fn field(config: &Tag, name: &str) -> i32 {
    config
        .get(name)
        .and_then(numeric_int)
        .unwrap_or_else(|| panic!("missing {name}"))
}

/// A mod provider answering its configured value.
#[derive(Debug)]
struct Constant(i32);
impl mod_api::IntProviderBody for Constant {
    fn sample(&self, _: &mut dyn mod_api::RandomSource) -> i32 {
        self.0
    }
    fn bounds(&self) -> [i32; 2] {
        [self.0; 2]
    }
}
struct ConstantType;
impl mod_api::IntProviderType for ConstantType {
    fn decode(
        &self,
        _: &dyn mod_api::IntProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn mod_api::IntProviderBody>, mod_api::FeatureError> {
        let value = config
            .get("value")
            .and_then(numeric_int)
            .ok_or_else(|| mod_api::FeatureError::new(std::io::Error::other("missing value")))?;
        Ok(Arc::new(Constant(value)))
    }
}

/// A mod provider wrapping another of any type, decoded once through the context.
#[derive(Debug)]
struct Doubled(Arc<dyn mod_api::IntProviderBody>);
impl mod_api::IntProviderBody for Doubled {
    fn sample(&self, random: &mut dyn mod_api::RandomSource) -> i32 {
        self.0.sample(random).wrapping_mul(2)
    }
    fn bounds(&self) -> [i32; 2] {
        let [min, max] = self.0.bounds();
        [min.wrapping_mul(2), max.wrapping_mul(2)]
    }
}
struct DoubledType;
impl mod_api::IntProviderType for DoubledType {
    fn decode(
        &self,
        context: &dyn mod_api::IntProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn mod_api::IntProviderBody>, mod_api::FeatureError> {
        let inner = config
            .get("source")
            .ok_or_else(|| mod_api::FeatureError::new(std::io::Error::other("missing source")))?;
        let inner = context.int_provider(inner)?;
        Ok(Arc::new(Doubled(inner)))
    }
}

/// A mod height provider counting up from the generation's lowest block.
#[derive(Debug)]
struct AboveBottom {
    min: i32,
    max: i32,
}
impl mod_api::HeightProviderBody for AboveBottom {
    fn sample(
        &self,
        random: &mut dyn mod_api::RandomSource,
        context: mod_api::WorldGenerationContext,
    ) -> i32 {
        context
            .min_y
            .wrapping_add(random.next_int_between_inclusive(self.min, self.max))
    }
}
struct AboveBottomType;
impl mod_api::HeightProviderType for AboveBottomType {
    fn decode(
        &self,
        _: &dyn mod_api::HeightProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn mod_api::HeightProviderBody>, mod_api::FeatureError> {
        Ok(Arc::new(AboveBottom {
            min: field(config, "min_inclusive"),
            max: field(config, "max_inclusive"),
        }))
    }
}

fn int_types() -> ModIntProviderTypes {
    [
        (
            "example:constant",
            Arc::new(IntType {
                inner: Arc::new(ConstantType),
            }) as Arc<dyn ModIntProviderType>,
        ),
        (
            "example:doubled",
            Arc::new(IntType {
                inner: Arc::new(DoubledType),
            }),
        ),
    ]
    .into_iter()
    .map(|(id, ty)| (id.to_owned(), ty))
    .collect()
}

/// A placed feature's count decodes and samples a mod provider through the adapter, and a mod
/// provider can wrap the game's own.
#[test]
fn a_mod_int_provider_counts_attempts_through_the_adapter() {
    let types = int_types();
    with_test_int_provider_types(&types, || {
        let placed = sunset_placed_feature(
            r#"{"type": "minecraft:count", "count": {"type": "example:constant", "value": 3}}"#,
        );
        let mut random = LegacyRandom::new(7);
        assert_eq!(placed.repetitions(&mut random, [0, 4, 0]).unwrap(), Some(3));

        let mut attempts = 0;
        placed
            .modify(
                WorldGenerationContext::new(0, 16, 8),
                &mut random,
                [0, 4, 0],
                |_, pos| {
                    assert_eq!(pos, [0, 4, 0]);
                    attempts += 1;
                    Ok::<(), std::convert::Infallible>(())
                },
            )
            .unwrap();
        assert_eq!(attempts, 3);

        let nested = IntProvider::from_json(
            r#"{"type": "example:doubled", "source": {"type": "minecraft:constant", "value": 4}}"#,
        )
        .unwrap();
        assert_eq!(nested.bounds(), [8, 8]);
        assert_eq!(nested.sample(&mut random).unwrap(), 8);
    });
}

/// A placed feature's `height_range` samples a mod height provider through the adapter with the
/// generation bounds it was given.
#[test]
fn a_mod_height_provider_samples_through_the_adapter() {
    let mut types = ModHeightProviderTypes::new();
    types.insert(
        "example:above_bottom".to_owned(),
        Arc::new(HeightType {
            inner: Arc::new(AboveBottomType),
        }),
    );
    with_test_height_provider_types(&types, || {
        let provider = HeightProvider::from_json(
            r#"{"type": "example:above_bottom", "min_inclusive": 5, "max_inclusive": 12}"#,
        )
        .unwrap();
        let mut random = LegacyRandom::new(3);
        for _ in 0..64 {
            let y = provider
                .sample(&mut random, WorldGenerationContext::new(-64, 384, 63))
                .unwrap();
            assert!((-59..=-52).contains(&y), "{y}");
        }

        let placed = sunset_placed_feature(
            r#"{"type": "minecraft:height_range", "height": {"type": "example:above_bottom", "min_inclusive": 5, "max_inclusive": 12}}"#,
        );
        let mut ys = Vec::new();
        placed
            .modify(
                WorldGenerationContext::new(0, 16, 8),
                &mut random,
                [0, 0, 0],
                |_, [_, y, _]| {
                    ys.push(y);
                    Ok::<(), std::convert::Infallible>(())
                },
            )
            .unwrap();
        assert_eq!(ys.len(), 1);
        assert!((5..=12).contains(&ys[0]), "{ys:?}");
    });
}

/// The placed feature's first (and only) placement modifier, decoded from its JSON with the
/// adapters installed.
fn sunset_placed_feature(placement: &str) -> PlacementModifier {
    let json =
        format!(r#"{{"feature": {{"type": "minecraft:no_op"}}, "placement": [{placement}]}}"#);
    let placed =
        sunrise_world::worldgen::feature_graph::PlacedFeatureDefinition::from_json(&json).unwrap();
    placed.placement.into_iter().next().unwrap()
}

/// A refused mod decode fails only that value, and the vanilla types beside it still decode.
#[test]
fn a_refused_mod_provider_fails_only_its_decode() {
    let types = int_types();
    with_test_int_provider_types(&types, || {
        assert!(IntProvider::from_json(r#"{"type": "example:constant"}"#).is_err());
        assert!(IntProvider::from_json(r#"{"type": "example:missing"}"#).is_err());
        let vanilla = IntProvider::from_json(
            r#"{"type": "minecraft:uniform", "min_inclusive": 2, "max_inclusive": 2}"#,
        )
        .unwrap();
        assert_eq!(vanilla.sample(&mut LegacyRandom::new(0)).unwrap(), 2);
    });
}
