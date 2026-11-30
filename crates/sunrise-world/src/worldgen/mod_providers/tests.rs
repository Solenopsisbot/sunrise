//! Mod integer and height provider types through the engine: decoding, bounds, the caller's
//! random, the generation bounds, nesting, and the vanilla types beside them.
use super::*;
use crate::worldgen::anchor::WorldGenerationContext as EngineContext;
use crate::worldgen::feature_graph::PlacedFeatureDefinition;
use crate::worldgen::value_provider::IntProvider;
use std::sync::Arc;
use sunrise_core::json_nbt::parse_json_tag;
use sunrise_core::random::{LegacyRandom, RandomSource};

fn tag(config: &str) -> Tag {
    parse_json_tag(config).unwrap()
}

fn field(config: &str, name: &str) -> i32 {
    let config = tag(config);
    let Some(value) = config.get(name) else {
        panic!("missing {name} in {config:?}");
    };
    sunrise_core::nbt::numeric_int(value).unwrap_or_else(|| panic!("{name} is not a number"))
}

/// A provider that always answers its decoded value.
#[derive(Debug)]
struct Constant(i32);
impl ModIntProvider for Constant {
    fn sample(&self, _: &mut dyn mod_api::RandomSource) -> i32 {
        self.0
    }
    fn bounds(&self) -> [i32; 2] {
        [self.0; 2]
    }
}
struct ConstantType;
impl ModIntProviderType for ConstantType {
    fn decode(
        &self,
        _: &dyn mod_api::IntProviderDecodeContext,
        config: &str,
    ) -> Result<Arc<dyn ModIntProvider>, String> {
        Ok(Arc::new(Constant(field(config, "value"))))
    }
}

/// A provider drawing an inclusive range from the caller's stream, as `minecraft:uniform`
/// does.
#[derive(Debug)]
struct Range {
    min: i32,
    max: i32,
}
impl ModIntProvider for Range {
    fn sample(&self, random: &mut dyn mod_api::RandomSource) -> i32 {
        random.next_int_between_inclusive(self.min, self.max)
    }
    fn bounds(&self) -> [i32; 2] {
        [self.min, self.max]
    }
}
struct RangeType;
impl ModIntProviderType for RangeType {
    fn decode(
        &self,
        _: &dyn mod_api::IntProviderDecodeContext,
        config: &str,
    ) -> Result<Arc<dyn ModIntProvider>, String> {
        Ok(Arc::new(Range {
            min: field(config, "min_inclusive"),
            max: field(config, "max_inclusive"),
        }))
    }
}

/// A provider wrapping another of any type, decoded through the context once.
#[derive(Debug)]
struct Doubled(Arc<dyn mod_api::IntProviderBody>);
impl ModIntProvider for Doubled {
    fn sample(&self, random: &mut dyn mod_api::RandomSource) -> i32 {
        self.0.sample(random).wrapping_mul(2)
    }
    fn bounds(&self) -> [i32; 2] {
        let [min, max] = self.0.bounds();
        [min.wrapping_mul(2), max.wrapping_mul(2)]
    }
}
struct DoubledType;
impl ModIntProviderType for DoubledType {
    fn decode(
        &self,
        context: &dyn mod_api::IntProviderDecodeContext,
        config: &str,
    ) -> Result<Arc<dyn ModIntProvider>, String> {
        let config = tag(config);
        let inner = config.get("source").ok_or("missing source")?.clone();
        let inner = context.int_provider(&inner).map_err(|e| e.to_string())?;
        Ok(Arc::new(Doubled(inner)))
    }
}

fn int_types() -> ModIntProviderTypes {
    [
        (
            "example:constant",
            Arc::new(ConstantType) as Arc<dyn ModIntProviderType>,
        ),
        ("example:range", Arc::new(RangeType)),
        ("example:doubled", Arc::new(DoubledType)),
    ]
    .into_iter()
    .map(|(id, ty)| (id.to_owned(), ty))
    .collect()
}

/// A height provider whose configured band is counted up from the generation's lowest block,
/// so its answers follow the context it is given.
#[derive(Debug)]
struct AboveBottom {
    min: i32,
    max: i32,
}
impl ModHeightProvider for AboveBottom {
    fn sample(&self, random: &mut dyn mod_api::RandomSource, context: EngineContext) -> i32 {
        context
            .min_y
            .wrapping_add(random.next_int_between_inclusive(self.min, self.max))
    }
}
struct AboveBottomType;
impl ModHeightProviderType for AboveBottomType {
    fn decode(
        &self,
        _: &dyn mod_api::HeightProviderDecodeContext,
        config: &str,
    ) -> Result<Arc<dyn ModHeightProvider>, String> {
        Ok(Arc::new(AboveBottom {
            min: field(config, "min_inclusive"),
            max: field(config, "max_inclusive"),
        }))
    }
}

/// A height provider that reads the generation's height alone, proving the whole context is
/// passed.
#[derive(Debug)]
struct Top;
impl ModHeightProvider for Top {
    fn sample(&self, _: &mut dyn mod_api::RandomSource, context: EngineContext) -> i32 {
        context.min_y + context.height
    }
}
struct TopType;
impl ModHeightProviderType for TopType {
    fn decode(
        &self,
        _: &dyn mod_api::HeightProviderDecodeContext,
        _: &str,
    ) -> Result<Arc<dyn ModHeightProvider>, String> {
        Ok(Arc::new(Top))
    }
}

fn height_types() -> ModHeightProviderTypes {
    [
        (
            "example:above_bottom",
            Arc::new(AboveBottomType) as Arc<dyn ModHeightProviderType>,
        ),
        ("example:top", Arc::new(TopType)),
    ]
    .into_iter()
    .map(|(id, ty)| (id.to_owned(), ty))
    .collect()
}

/// A placed feature whose count is a mod provider decodes once at load and produces that many
/// attempts, each inside the provider's bounds.
#[test]
fn a_mod_int_provider_counts_a_placed_features_attempts() {
    let types = int_types();
    with_test_int_provider_types(&types, || {
        let placed = PlacedFeatureDefinition::from_json(
            r#"{
                "feature": {"type": "minecraft:no_op"},
                "placement": [
                    {"type": "minecraft:count", "count": {"type": "example:constant", "value": 3}}
                ]
            }"#,
        )
        .unwrap();
        let mut random = LegacyRandom::new(7);
        assert_eq!(
            placed.placement[0]
                .repetitions(&mut random, [0, 4, 0])
                .unwrap(),
            Some(3)
        );

        let mut attempts = 0;
        placed.placement[0]
            .modify(
                EngineContext::new(0, 16, 8),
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

        let provider =
            IntProvider::from_json(r#"{"type": "example:constant", "value": 3}"#).unwrap();
        assert_eq!(provider.bounds(), [3, 3]);
        assert_eq!(provider.sample(&mut random).unwrap(), 3);
        assert_eq!(
            provider.to_nbt().get("type"),
            Some(&Tag::String("example:constant".into()))
        );
    });
}

/// A mod provider draws from the caller's own stream, in the order vanilla's uniform provider
/// would.
#[test]
fn a_mod_int_provider_draws_from_the_callers_stream() {
    let types = int_types();
    with_test_int_provider_types(&types, || {
        let mine = IntProvider::from_json(
            r#"{"type": "example:range", "min_inclusive": 1, "max_inclusive": 6}"#,
        )
        .unwrap();
        let vanilla = IntProvider::from_json(
            r#"{"type": "minecraft:uniform", "min_inclusive": 1, "max_inclusive": 6}"#,
        )
        .unwrap();
        assert_eq!(mine.bounds(), vanilla.bounds());
        let mut mine_random = LegacyRandom::new(0);
        let mut vanilla_random = LegacyRandom::new(0);
        for _ in 0..16 {
            assert_eq!(
                mine.sample(&mut mine_random).unwrap(),
                vanilla.sample(&mut vanilla_random).unwrap()
            );
        }
        assert_eq!(
            mine_random.next_int_bound(16).unwrap(),
            vanilla_random.next_int_bound(16).unwrap()
        );
    });
}

/// A mod height provider samples in the generation bounds it is handed, and a placed feature's
/// `height_range` runs it with the context the placer was given.
#[test]
fn a_mod_height_provider_samples_in_the_generation_context() {
    let types = height_types();
    with_test_height_provider_types(&types, || {
        let provider = crate::worldgen::height_provider::HeightProvider::from_json(
            r#"{"type": "example:above_bottom", "min_inclusive": 5, "max_inclusive": 12}"#,
        )
        .unwrap();
        let mut random = LegacyRandom::new(3);
        for _ in 0..64 {
            let y = provider
                .sample(&mut random, EngineContext::new(-64, 384, 63))
                .unwrap();
            assert!((-59..=-52).contains(&y), "{y}");
        }
        let top = crate::worldgen::height_provider::HeightProvider::from_json(
            r#"{"type": "example:top"}"#,
        )
        .unwrap();
        assert_eq!(
            top.sample(&mut random, EngineContext::new(-64, 384, 63))
                .unwrap(),
            320
        );

        let placed = PlacedFeatureDefinition::from_json(
            r#"{
                "feature": {"type": "minecraft:no_op"},
                "placement": [
                    {"type": "minecraft:height_range", "height": {"type": "example:above_bottom", "min_inclusive": 5, "max_inclusive": 12}}
                ]
            }"#,
        )
        .unwrap();
        let mut ys = Vec::new();
        placed.placement[0]
            .modify(
                EngineContext::new(0, 16, 8),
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

/// A mod provider wraps another of any type, vanilla's or a mod's, decoded once through the
/// context.
#[test]
fn a_nested_provider_decodes_through_the_context() {
    let types = int_types();
    with_test_int_provider_types(&types, || {
        let provider = IntProvider::from_json(
            r#"{"type": "example:doubled", "source": {"type": "minecraft:constant", "value": 4}}"#,
        )
        .unwrap();
        assert_eq!(provider.bounds(), [8, 8]);
        assert_eq!(provider.sample(&mut LegacyRandom::new(0)).unwrap(), 8);

        let nested = IntProvider::from_json(
            r#"{"type": "example:doubled", "source": {"type": "example:constant", "value": 5}}"#,
        )
        .unwrap();
        assert_eq!(nested.sample(&mut LegacyRandom::new(0)).unwrap(), 10);

        let unknown = IntProvider::from_json(
            r#"{"type": "example:doubled", "source": {"type": "example:missing"}}"#,
        );
        assert!(unknown.is_err());
    });
}

/// An unknown or refused provider type fails only its own decode, and vanilla providers decode
/// and sample as they did with no mod type installed.
#[test]
fn unknown_and_vanilla_providers_decode_beside_mod_types() {
    let types = int_types();
    with_test_int_provider_types(&types, || {
        assert!(IntProvider::from_json(r#"{"type": "example:missing"}"#).is_err());
        assert!(
            crate::worldgen::height_provider::HeightProvider::from_json(
                r#"{"type": "example:missing"}"#
            )
            .is_err()
        );
        let placed = PlacedFeatureDefinition::from_json(
            r#"{
                "feature": {"type": "minecraft:no_op"},
                "placement": [
                    {"type": "minecraft:count", "count": {"type": "example:missing"}},
                    {"type": "minecraft:count", "count": 2}
                ]
            }"#,
        );
        assert!(placed.is_err());

        let vanilla = PlacedFeatureDefinition::from_json(
            r#"{
                "feature": {"type": "minecraft:no_op"},
                "placement": [
                    {"type": "minecraft:count", "count": {"type": "minecraft:biased_to_bottom", "min_inclusive": 1, "max_inclusive": 4}},
                    {"type": "minecraft:count", "count": 2}
                ]
            }"#,
        )
        .unwrap();
        let mut random = LegacyRandom::new(1);
        assert_eq!(
            vanilla.placement[1]
                .repetitions(&mut random, [0, 0, 0])
                .unwrap(),
            Some(2)
        );
        let repeat = vanilla.placement[0]
            .repetitions(&mut random, [0, 0, 0])
            .unwrap()
            .unwrap();
        assert!((1..=4).contains(&repeat), "{repeat}");
    });

    // Without the installed types the same ids are the unknown types they were.
    let none = ModIntProviderTypes::new();
    with_test_int_provider_types(&none, || {
        assert!(IntProvider::from_json(r#"{"type": "example:constant", "value": 3}"#).is_err());
        let vanilla = IntProvider::from_json(
            r#"{"type": "minecraft:weighted_list", "distribution": [{"weight": 1, "data": 5}]}"#,
        )
        .unwrap();
        assert_eq!(vanilla.sample(&mut LegacyRandom::new(0)).unwrap(), 5);
    });
}
