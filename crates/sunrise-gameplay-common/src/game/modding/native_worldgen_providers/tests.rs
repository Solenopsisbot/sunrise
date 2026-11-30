use super::*;
use std::sync::atomic::{AtomicI32, Ordering};
use sunrise_core::random::LegacyRandom;
use sunrise_world::worldgen::{
    anchor::WorldGenerationContext,
    height_provider::HeightProvider,
    mod_providers::{with_test_height_provider_types, with_test_int_provider_types},
    placement::{FeaturePlacer, PlacementModifier},
    value_provider::IntProvider,
};

#[derive(Debug)]
struct ExampleConstant(i32);
impl ApiIntProvider for ExampleConstant {
    fn sample(&self, _: &mut dyn RandomSource) -> i32 {
        self.0
    }
    fn bounds(&self) -> [i32; 2] {
        [self.0, self.0]
    }
}
struct ExampleConstantType;
impl IntProviderType for ExampleConstantType {
    fn decode(
        &self,
        _: &dyn IntProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn ApiIntProvider>, FeatureError> {
        let value = match config.get("value") {
            Some(Tag::Byte(v)) => i32::from(*v),
            Some(Tag::Short(v)) => i32::from(*v),
            Some(Tag::Int(v)) => *v,
            Some(Tag::Long(v)) => i32::try_from(*v)
                .map_err(|_| FeatureError::new(std::io::Error::other("value out of i32 range")))?,
            _ => {
                return Err(FeatureError::new(std::io::Error::other(
                    "missing integer field value",
                )));
            }
        };
        Ok(Arc::new(ExampleConstant(value)))
    }
}

#[derive(Debug)]
struct ConfigurableBandHeight {
    min_anchor: ApiVerticalAnchor,
    band_height: Arc<AtomicI32>,
}
impl ApiHeightProvider for ConfigurableBandHeight {
    fn sample(&self, random: &mut dyn RandomSource, context: ApiWorldGenerationContext) -> i32 {
        let base = self.min_anchor.resolve(context);
        let span = self.band_height.load(Ordering::Relaxed).max(1);
        base + random.next_int_bound(span)
    }
}
struct ConfigurableBandHeightType {
    band_height: Arc<AtomicI32>,
}
impl HeightProviderType for ConfigurableBandHeightType {
    fn decode(
        &self,
        context: &dyn HeightProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn ApiHeightProvider>, FeatureError> {
        let Some(anchor_tag) = config.get("min_inclusive") else {
            return Err(FeatureError::new(std::io::Error::other(
                "missing min_inclusive anchor",
            )));
        };
        let min_anchor = context.vertical_anchor(anchor_tag)?;
        Ok(Arc::new(ConfigurableBandHeight {
            min_anchor,
            band_height: self.band_height.clone(),
        }))
    }
}

/// A placed feature using mod-registered int and height providers (`example:constant`
/// in `minecraft:count` and `example:configurable` in `minecraft:height_range`)
/// places the exact attempt count in the configured vertical band, and live atomic
/// config updates take effect without re-decoding.
#[test]
fn mod_int_and_height_providers_drive_placed_feature_count_and_height_range() {
    let band_height = Arc::new(AtomicI32::new(8));

    let mut int_types = ModIntProviderTypes::new();
    int_types.insert(
        "example:constant".to_owned(),
        Arc::new(IntProviderTypeAdapter {
            mod_id: "example",
            type_id: "example:constant".to_owned(),
            inner: Arc::new(ExampleConstantType),
        }),
    );

    let mut height_types = ModHeightProviderTypes::new();
    height_types.insert(
        "example:configurable".to_owned(),
        Arc::new(HeightProviderTypeAdapter {
            mod_id: "example",
            type_id: "example:configurable".to_owned(),
            inner: Arc::new(ConfigurableBandHeightType {
                band_height: band_height.clone(),
            }),
        }),
    );

    let chain = with_test_int_provider_types(&int_types, || {
        with_test_height_provider_types(&height_types, || {
            let count = PlacementModifier::from_json(
                &serde_json::json!({
                    "type": "minecraft:count",
                    "count": {"type": "example:constant", "value": 3}
                })
                .to_string(),
            )
            .unwrap();
            let height = PlacementModifier::from_json(
                &serde_json::json!({
                    "type": "minecraft:height_range",
                    "height": {
                        "type": "example:configurable",
                        "min_inclusive": {"above_bottom": 10}
                    }
                })
                .to_string(),
            )
            .unwrap();
            vec![count, height]
        })
    });

    // World min_y = -64, height = 384, sea_level = 63 => above_bottom(10) = -54.
    let mut context = WorldGenerationContext::new(-64, 384, 63);
    let mut random = LegacyRandom::new(42);
    let mut placed = Vec::new();
    FeaturePlacer::new()
        .place_in(&chain, &mut context, &mut random, [16, 0, 32], |_, pos| {
            placed.push(pos);
            Ok::<bool, std::convert::Infallible>(true)
        })
        .unwrap();

    assert_eq!(placed.len(), 3);
    for pos in &placed {
        assert_eq!([pos[0], pos[2]], [16, 32]);
        assert!(
            (-54..-46).contains(&pos[1]),
            "expected Y in [-54, -46), got {}",
            pos[1]
        );
    }

    // Live config update via atomic narrows the band to 1 block (exact Y = -54).
    band_height.store(1, Ordering::Relaxed);
    placed.clear();
    FeaturePlacer::new()
        .place_in(&chain, &mut context, &mut random, [16, 0, 32], |_, pos| {
            placed.push(pos);
            Ok::<bool, std::convert::Infallible>(true)
        })
        .unwrap();
    assert_eq!(placed, vec![[16, -54, 32], [16, -54, 32], [16, -54, 32]]);
}

#[derive(Debug)]
struct DoubledInt(IntProviderRef);
impl ApiIntProvider for DoubledInt {
    fn sample(&self, random: &mut dyn RandomSource) -> i32 {
        self.0.sample(random).unwrap_or(0) * 2
    }
    fn bounds(&self) -> [i32; 2] {
        let [lo, hi] = self.0.bounds();
        [lo * 2, hi * 2]
    }
}
struct DoubledIntType;
impl IntProviderType for DoubledIntType {
    fn decode(
        &self,
        context: &dyn IntProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn ApiIntProvider>, FeatureError> {
        let Some(source) = config.get("source") else {
            return Err(FeatureError::new(std::io::Error::other("missing source")));
        };
        let inner = context.int_provider(source)?;
        Ok(Arc::new(DoubledInt(inner)))
    }
}

#[derive(Debug)]
struct OffsetHeight {
    base: HeightProviderRef,
    delta: IntProviderRef,
}
impl ApiHeightProvider for OffsetHeight {
    fn sample(&self, random: &mut dyn RandomSource, context: ApiWorldGenerationContext) -> i32 {
        self.base.sample(random, context).unwrap_or(0) + self.delta.sample(random).unwrap_or(0)
    }
}
struct OffsetHeightType;
impl HeightProviderType for OffsetHeightType {
    fn decode(
        &self,
        context: &dyn HeightProviderDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn ApiHeightProvider>, FeatureError> {
        let base = context.height_provider(
            config
                .get("base")
                .ok_or_else(|| FeatureError::new(std::io::Error::other("missing base")))?,
        )?;
        let delta = context.int_provider(
            config
                .get("delta")
                .ok_or_else(|| FeatureError::new(std::io::Error::other("missing delta")))?,
        )?;
        Ok(Arc::new(OffsetHeight { base, delta }))
    }
}

/// Vanilla wrappers (`minecraft:clamped`) compose with mod int providers, and mod
/// providers decode and sample nested vanilla or mod providers via their decode
/// contexts, including `downcast_ref`.
#[test]
fn nested_vanilla_and_mod_providers_compose_and_downcast() {
    let mut int_types = ModIntProviderTypes::new();
    int_types.insert(
        "example:constant".to_owned(),
        Arc::new(IntProviderTypeAdapter {
            mod_id: "example",
            type_id: "example:constant".to_owned(),
            inner: Arc::new(ExampleConstantType),
        }),
    );
    int_types.insert(
        "example:doubled".to_owned(),
        Arc::new(IntProviderTypeAdapter {
            mod_id: "example",
            type_id: "example:doubled".to_owned(),
            inner: Arc::new(DoubledIntType),
        }),
    );

    let mut height_types = ModHeightProviderTypes::new();
    height_types.insert(
        "example:offset".to_owned(),
        Arc::new(HeightProviderTypeAdapter {
            mod_id: "example",
            type_id: "example:offset".to_owned(),
            inner: Arc::new(OffsetHeightType),
        }),
    );

    let (clamped, offset_height) = with_test_int_provider_types(&int_types, || {
        with_test_height_provider_types(&height_types, || {
            let clamped = IntProvider::from_json(
                &serde_json::json!({
                    "type": "minecraft:clamped",
                    "min_inclusive": 0,
                    "max_inclusive": 5,
                    "source": {
                        "type": "example:doubled",
                        "source": {"type": "example:constant", "value": 4}
                    }
                })
                .to_string(),
            )
            .unwrap();
            let offset_height = HeightProvider::from_json(
                &serde_json::json!({
                    "type": "example:offset",
                    "base": {"relative_to_sea_level": 0},
                    "delta": {"type": "example:doubled", "source": 5}
                })
                .to_string(),
            )
            .unwrap();
            (clamped, offset_height)
        })
    });

    assert_eq!(clamped.bounds(), [8, 5]);
    let mut rng = LegacyRandom::new(1);
    assert_eq!(clamped.sample(&mut rng).unwrap(), 5);
    assert_eq!(
        offset_height
            .sample(&mut rng, WorldGenerationContext::new(-64, 384, 63))
            .unwrap(),
        73
    );

    let inner_ref = offset_height
        .as_mod()
        .and_then(|m| (&**m as &dyn Any).downcast_ref::<ModHeightAdapter>())
        .and_then(|a| (&*a.inner as &dyn Any).downcast_ref::<OffsetHeight>())
        .expect("outer height provider adapter");
    assert!(inner_ref.delta.downcast_ref::<DoubledInt>().is_some());
    assert!(inner_ref.base.downcast_ref::<OffsetHeight>().is_none());
}

#[derive(Debug)]
struct InvertedBounds;
impl ApiIntProvider for InvertedBounds {
    fn sample(&self, _: &mut dyn RandomSource) -> i32 {
        0
    }
    fn bounds(&self) -> [i32; 2] {
        [10, 5]
    }
}
struct InvertedBoundsType;
impl IntProviderType for InvertedBoundsType {
    fn decode(
        &self,
        _: &dyn IntProviderDecodeContext,
        _: &Tag,
    ) -> Result<Arc<dyn ApiIntProvider>, FeatureError> {
        Ok(Arc::new(InvertedBounds))
    }
}

struct PanickingHeightType;
impl HeightProviderType for PanickingHeightType {
    fn decode(
        &self,
        _: &dyn HeightProviderDecodeContext,
        _: &Tag,
    ) -> Result<Arc<dyn ApiHeightProvider>, FeatureError> {
        panic!("bad height config")
    }
}

/// Unknown provider types, invalid configs, inverted or out-of-range bounds and
/// decoder panics fail only that feature's decode cleanly.
#[test]
fn unknown_invalid_or_out_of_bounds_provider_fails_decode_cleanly() {
    let mut int_types = ModIntProviderTypes::new();
    int_types.insert(
        "example:constant".to_owned(),
        Arc::new(IntProviderTypeAdapter {
            mod_id: "example",
            type_id: "example:constant".to_owned(),
            inner: Arc::new(ExampleConstantType),
        }),
    );
    int_types.insert(
        "example:inverted".to_owned(),
        Arc::new(IntProviderTypeAdapter {
            mod_id: "example",
            type_id: "example:inverted".to_owned(),
            inner: Arc::new(InvertedBoundsType),
        }),
    );
    let mut height_types = ModHeightProviderTypes::new();
    height_types.insert(
        "example:panic".to_owned(),
        Arc::new(HeightProviderTypeAdapter {
            mod_id: "example",
            type_id: "example:panic".to_owned(),
            inner: Arc::new(PanickingHeightType),
        }),
    );

    with_test_int_provider_types(&int_types, || {
        with_test_height_provider_types(&height_types, || {
            assert!(IntProvider::from_json(r#"{"type": "example:missing"}"#).is_err());
            assert!(HeightProvider::from_json(r#"{"type": "example:missing"}"#).is_err());
            assert!(IntProvider::from_json(r#"{"type": "example:constant"}"#).is_err());
            assert!(IntProvider::from_json(r#"{"type": "example:inverted"}"#).is_err());
            // Exceeds minecraft:count's [0, 4096] bounds.
            assert!(
                PlacementModifier::from_json(
                    r#"{"type": "minecraft:count", "count": {"type": "example:constant", "value": 5000}}"#
                )
                .is_err()
            );
            // Panic in mod height provider decoder names the mod and type.
            let err = HeightProvider::from_json(r#"{"type": "example:panic"}"#)
                .unwrap_err()
                .to_string();
            assert!(err.contains("example"), "{err}");
            assert!(err.contains("example:panic"), "{err}");
            // Other providers still decode normally.
            assert_eq!(
                IntProvider::from_json(r#"{"type": "example:constant", "value": 3}"#)
                    .unwrap()
                    .bounds(),
                [3, 3]
            );
        });
    });
}
