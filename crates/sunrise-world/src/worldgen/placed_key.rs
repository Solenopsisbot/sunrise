//! Value-based `PlacedFeature` identity matching vanilla 26.3 `BiomeGenerationSettings.hasFeature`.
use super::{
    DecodeError, Object,
    anchor::VerticalAnchor,
    biome::BiomeId,
    block_feature::{FeatureBlockBindings, FillLayerFeature},
    block_predicate::BlockPredicate,
    density::identifier,
    height_provider::HeightProvider,
    placement::PlacementModifier,
    required,
    value_provider::IntProvider,
};
use crate::{heightmap::HeightmapType, registry::BlockStateId};
use serde_json::{Value, value::RawValue};
use std::collections::{BTreeMap, BTreeSet};
use sunrise_core::geometry::Direction;

/// Canonical `PlacedFeature` value (`Holder<ConfiguredFeature>` + `Vec<PlacementModifier>`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PlacedFeatureKey {
    feature: FeatureHolderKey,
    placement: Vec<PlacementModifierKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum FeatureHolderKey {
    /// Named configured-feature holder (`Holder.Reference` identity by canonical registry id).
    Named(String),
    /// Inline `minecraft:fill_layer` configured feature (`FlatLevelGeneratorSettings` layers).
    FillLayer { height: i32, state: BlockStateId },
    /// Any other inline configured-feature holder (`Holder.Direct` by canonical JSON value).
    Direct(CanonicalJson),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum PlacementModifierKey {
    Biome,
    BlockPredicate(BlockPredicateKey),
    EnvironmentScan {
        upwards: bool,
        target: BlockPredicateKey,
        allowed: BlockPredicateKey,
        max_steps: i32,
    },
    Heightmap(HeightmapType),
    SurfaceRelative {
        heightmap: HeightmapType,
        min: i32,
        max: i32,
    },
    SurfaceWaterDepth(i32),
    Count(IntProviderKey),
    CountOnEveryLayer(IntProviderKey),
    NoiseBasedCount {
        ratio: i32,
        factor: u64,
        offset: u64,
    },
    NoiseThresholdCount {
        level: u64,
        below: i32,
        above: i32,
    },
    InSquare,
    Cuboid {
        xz_size: IntProviderKey,
        y_size: IntProviderKey,
        include_edges: bool,
        include_interior: bool,
    },
    Offset([IntProviderKey; 3]),
    HeightRange(HeightProviderKey),
    Rarity(i32),
    RandomChance(u32),
    Fixed(Vec<[i32; 3]>),
    RandomlySelected(Vec<Self>),
    Json(CanonicalJson),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum BlockPredicateKey {
    True,
    Unobstructed,
    WouldSurvive {
        state: BlockStateId,
        offset: [i32; 3],
    },
    HasSturdyFace {
        direction: Direction,
        offset: [i32; 3],
    },
    Property {
        mask: u8,
        offset: [i32; 3],
    },
    MatchingBiomes(BTreeSet<BiomeId>),
    MatchingFluids {
        fluids: Vec<u32>,
        offset: [i32; 3],
    },
    MatchingBlocks {
        states: BTreeSet<BlockStateId>,
        offset: [i32; 3],
    },
    MatchingBlockTag {
        tag: String,
        offset: [i32; 3],
    },
    HeightRange {
        min: VerticalAnchor,
        max: VerticalAnchor,
    },
    Volume {
        min: [i32; 3],
        max: [i32; 3],
        predicate: Box<Self>,
    },
    Not(Box<Self>),
    All(Vec<Self>),
    Any(Vec<Self>),
    InsideWorldBounds([i32; 3]),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum IntProviderKey {
    Weighted(Vec<(Self, i32)>),
    Constant(i32),
    Uniform {
        min: i32,
        max: i32,
    },
    BiasedToBottom {
        min: i32,
        max: i32,
    },
    VeryBiasedToBottom {
        min: i32,
        max: i32,
    },
    Trapezoid {
        min: i32,
        max: i32,
        plateau: i32,
    },
    Clamped {
        source: Box<Self>,
        min: i32,
        max: i32,
    },
    ClampedNormal {
        mean: u32,
        deviation: u32,
        min: i32,
        max: i32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum HeightProviderKey {
    Weighted(Vec<(Self, i32)>),
    Constant(VerticalAnchor),
    Uniform {
        min: VerticalAnchor,
        max: VerticalAnchor,
    },
    BiasedToBottom {
        min: VerticalAnchor,
        max: VerticalAnchor,
        inner: i32,
    },
    VeryBiasedToBottom {
        min: VerticalAnchor,
        max: VerticalAnchor,
        inner: i32,
    },
    Trapezoid {
        min: VerticalAnchor,
        max: VerticalAnchor,
        plateau: i32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum CanonicalJson {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(u64),
    String(String),
    Array(Vec<Self>),
    Object(BTreeMap<String, Self>),
}

impl CanonicalJson {
    fn from_value(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(b) => Self::Bool(*b),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Self::Int(i)
                } else if let Some(u) = n.as_u64() {
                    Self::Uint(u)
                } else {
                    Self::Float(f64_bits(n.as_f64().unwrap_or(0.0)))
                }
            }
            Value::String(s) => Self::String(s.clone()),
            Value::Array(items) => Self::Array(items.iter().map(Self::from_value).collect()),
            Value::Object(map) => Self::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), Self::from_value(v)))
                    .collect(),
            ),
        }
    }

    fn from_typed_json(json: &str) -> Result<Self, DecodeError> {
        let mut value: Value = serde_json::from_str(json)?;
        if let Some(kind) = value
            .as_object()
            .and_then(|map| map.get("type"))
            .and_then(Value::as_str)
            .and_then(|kind| identifier(kind).ok())
            && let Some(map) = value.as_object_mut()
        {
            map.insert("type".into(), Value::String(kind));
        }
        Ok(Self::from_value(&value))
    }
}

// Java record equality canonicalizes NaNs but distinguishes +0.0 and -0.0 for both float and double fields.
fn f32_bits(value: f32) -> u32 {
    if value.is_nan() {
        f32::NAN.to_bits()
    } else {
        value.to_bits()
    }
}

fn f64_bits(value: f64) -> u64 {
    if value.is_nan() {
        f64::NAN.to_bits()
    } else {
        value.to_bits()
    }
}

impl BlockPredicateKey {
    fn from_predicate(predicate: &BlockPredicate) -> Self {
        match predicate {
            BlockPredicate::True => Self::True,
            BlockPredicate::Unobstructed => Self::Unobstructed,
            BlockPredicate::WouldSurvive { state, offset } => Self::WouldSurvive {
                state: *state,
                offset: *offset,
            },
            BlockPredicate::HasSturdyFace { direction, offset } => Self::HasSturdyFace {
                direction: *direction,
                offset: *offset,
            },
            BlockPredicate::Property { property, offset } => Self::Property {
                mask: property.mask(),
                offset: *offset,
            },
            BlockPredicate::MatchingBiomes(biomes) => Self::MatchingBiomes((**biomes).clone()),
            BlockPredicate::MatchingFluids { fluids, offset } => Self::MatchingFluids {
                fluids: fluids.indices(),
                offset: *offset,
            },
            BlockPredicate::MatchingBlocks { states, offset } => Self::MatchingBlocks {
                states: (**states).clone(),
                offset: *offset,
            },
            BlockPredicate::MatchingBlockTag { tag, offset } => Self::MatchingBlockTag {
                tag: tag.clone(),
                offset: *offset,
            },
            BlockPredicate::HeightRange { min, max } => Self::HeightRange {
                min: *min,
                max: *max,
            },
            BlockPredicate::Volume {
                min,
                max,
                predicate,
            } => Self::Volume {
                min: *min,
                max: *max,
                predicate: Box::new(Self::from_predicate(predicate)),
            },
            BlockPredicate::Not(inner) => Self::Not(Box::new(Self::from_predicate(inner))),
            BlockPredicate::All(items) => {
                Self::All(items.iter().map(Self::from_predicate).collect())
            }
            BlockPredicate::Any(items) => {
                Self::Any(items.iter().map(Self::from_predicate).collect())
            }
            BlockPredicate::InsideWorldBounds(offset) => Self::InsideWorldBounds(*offset),
        }
    }
}

impl IntProviderKey {
    fn from_provider(provider: &IntProvider) -> Option<Self> {
        Some(match provider {
            IntProvider::Mod(_) => return None,
            IntProvider::Weighted(list) => Self::Weighted(
                list.entries()
                    .iter()
                    .map(|(entry, weight)| Some((Self::from_provider(entry)?, *weight)))
                    .collect::<Option<_>>()?,
            ),
            IntProvider::Constant(value) => Self::Constant(*value),
            IntProvider::Uniform { min, max } => Self::Uniform {
                min: *min,
                max: *max,
            },
            IntProvider::BiasedToBottom { min, max } => Self::BiasedToBottom {
                min: *min,
                max: *max,
            },
            IntProvider::VeryBiasedToBottom { min, max } => Self::VeryBiasedToBottom {
                min: *min,
                max: *max,
            },
            IntProvider::Trapezoid { min, max, plateau } => Self::Trapezoid {
                min: *min,
                max: *max,
                plateau: *plateau,
            },
            IntProvider::Clamped { source, min, max } => Self::Clamped {
                source: Box::new(Self::from_provider(source)?),
                min: *min,
                max: *max,
            },
            IntProvider::ClampedNormal {
                mean,
                deviation,
                min,
                max,
            } => Self::ClampedNormal {
                mean: f32_bits(*mean),
                deviation: f32_bits(*deviation),
                min: *min,
                max: *max,
            },
        })
    }
}

impl HeightProviderKey {
    fn from_provider(provider: &HeightProvider) -> Option<Self> {
        Some(match provider {
            HeightProvider::Mod(_) => return None,
            HeightProvider::Weighted(list) => Self::Weighted(
                list.entries()
                    .iter()
                    .map(|(entry, weight)| Some((Self::from_provider(entry)?, *weight)))
                    .collect::<Option<_>>()?,
            ),
            HeightProvider::Constant(anchor) => Self::Constant(*anchor),
            HeightProvider::Uniform { min, max } => Self::Uniform {
                min: *min,
                max: *max,
            },
            HeightProvider::BiasedToBottom { min, max, inner } => Self::BiasedToBottom {
                min: *min,
                max: *max,
                inner: *inner,
            },
            HeightProvider::VeryBiasedToBottom { min, max, inner } => Self::VeryBiasedToBottom {
                min: *min,
                max: *max,
                inner: *inner,
            },
            HeightProvider::Trapezoid { min, max, plateau } => Self::Trapezoid {
                min: *min,
                max: *max,
                plateau: *plateau,
            },
        })
    }
}

impl PlacementModifierKey {
    fn from_modifier(modifier: &PlacementModifier) -> Option<Self> {
        Some(match modifier {
            PlacementModifier::Biome => Self::Biome,
            PlacementModifier::BlockPredicate(p) => {
                Self::BlockPredicate(BlockPredicateKey::from_predicate(p))
            }
            PlacementModifier::EnvironmentScan {
                upwards,
                target,
                allowed,
                max_steps,
            } => Self::EnvironmentScan {
                upwards: *upwards,
                target: BlockPredicateKey::from_predicate(target),
                allowed: BlockPredicateKey::from_predicate(allowed),
                max_steps: *max_steps,
            },
            PlacementModifier::Heightmap(kind) => Self::Heightmap(*kind),
            PlacementModifier::SurfaceRelative {
                heightmap,
                min,
                max,
            } => Self::SurfaceRelative {
                heightmap: *heightmap,
                min: *min,
                max: *max,
            },
            PlacementModifier::SurfaceWaterDepth(depth) => Self::SurfaceWaterDepth(*depth),
            PlacementModifier::Count(provider) => {
                Self::Count(IntProviderKey::from_provider(provider)?)
            }
            PlacementModifier::CountOnEveryLayer(provider) => {
                Self::CountOnEveryLayer(IntProviderKey::from_provider(provider)?)
            }
            PlacementModifier::NoiseBasedCount {
                ratio,
                factor,
                offset,
            } => Self::NoiseBasedCount {
                ratio: *ratio,
                factor: f64_bits(*factor),
                offset: f64_bits(*offset),
            },
            PlacementModifier::NoiseThresholdCount {
                level,
                below,
                above,
            } => Self::NoiseThresholdCount {
                level: f64_bits(*level),
                below: *below,
                above: *above,
            },
            PlacementModifier::InSquare => Self::InSquare,
            PlacementModifier::Cuboid {
                xz_size,
                y_size,
                include_edges,
                include_interior,
            } => Self::Cuboid {
                xz_size: IntProviderKey::from_provider(xz_size)?,
                y_size: IntProviderKey::from_provider(y_size)?,
                include_edges: *include_edges,
                include_interior: *include_interior,
            },
            PlacementModifier::Offset([x, y, z]) => Self::Offset([
                IntProviderKey::from_provider(x)?,
                IntProviderKey::from_provider(y)?,
                IntProviderKey::from_provider(z)?,
            ]),
            PlacementModifier::HeightRange(provider) => {
                Self::HeightRange(HeightProviderKey::from_provider(provider)?)
            }
            PlacementModifier::Rarity(chance) => Self::Rarity(*chance),
            PlacementModifier::RandomChance(chance) => Self::RandomChance(f32_bits(*chance)),
            PlacementModifier::Fixed(positions) => Self::Fixed(positions.clone()),
            PlacementModifier::RandomlySelected(modifiers) => Self::RandomlySelected(
                modifiers
                    .iter()
                    .map(Self::from_modifier)
                    .collect::<Option<Vec<_>>>()?,
            ),
            PlacementModifier::Mod(_) => return None,
        })
    }
}

impl PlacedFeatureKey {
    /// Synthetic `PlacementUtils.inlinePlaced(Feature.FILL_LAYER, LayerConfiguration(height, state))`.
    pub(crate) fn fill_layer(height: i32, state: BlockStateId) -> Self {
        Self {
            feature: FeatureHolderKey::FillLayer { height, state },
            placement: Vec::new(),
        }
    }

    /// Parse a placed-feature JSON object into its canonical value key.
    pub(crate) fn from_json(
        json: &str,
        bindings: &FeatureBlockBindings<'_>,
    ) -> Result<Self, DecodeError> {
        let object: Object = serde_json::from_str(json)?;
        let feature_raw = required(&object, "feature")?;
        let feature = if let Ok(name) = serde_json::from_str::<String>(feature_raw.get()) {
            FeatureHolderKey::Named(identifier(&name)?)
        } else if let Ok(fill) = FillLayerFeature::from_json(feature_raw.get(), bindings) {
            FeatureHolderKey::FillLayer {
                height: fill.height(),
                state: fill.state(),
            }
        } else {
            FeatureHolderKey::Direct(CanonicalJson::from_typed_json(feature_raw.get())?)
        };
        let values: Vec<Box<RawValue>> =
            serde_json::from_str(required(&object, "placement")?.get())?;
        let mut placement = Vec::with_capacity(values.len());
        for raw in values {
            let mut remaining = 65536;
            let key = match PlacementModifier::decode_with_blocks(
                raw.get(),
                0,
                &mut remaining,
                Some(bindings),
            ) {
                Ok(modifier) => match PlacementModifierKey::from_modifier(&modifier) {
                    Some(key) => key,
                    None => PlacementModifierKey::Json(CanonicalJson::from_typed_json(raw.get())?),
                },
                Err(_) => PlacementModifierKey::Json(CanonicalJson::from_typed_json(raw.get())?),
            };
            placement.push(key);
        }
        Ok(Self { feature, placement })
    }
}
