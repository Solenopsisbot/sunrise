//! Configured and placed features for a live level: what vanilla block
//! behaviour reaches through `Feature.place(level, generator, random, pos)`
//! on a `ServerLevel` (sapling and fungus growth, bone meal on grass, nylium,
//! moss, huge mushrooms). Definitions are decoded lazily by name from the same
//! worldgen bundle as decoration and cached.
use super::{
    biome::BiomeId,
    biome_weather::BiomeWeatherBindings,
    block_feature::FeatureBlockBindings,
    feature::{FeatureBlocks, FeatureWorld},
    feature_catalog::{BiomePlacedFeature, FeatureCatalog},
    feature_graph::{FeatureDefinition, PlacedFeatureDefinition},
    feature_sort::{FeatureIdentity, has_feature_bit, set_feature_bit},
    generator::{FlatSettings, GeneratorData, GeneratorError},
    generator_decoration::{FLAT_LAKES, FlatDecoration},
    placed_key::PlacedFeatureKey,
    placement::PlacementContext,
    state_provider::StateProviderCatalog,
    tags::TagDefinitions,
};
use crate::heightmap::HeightmapType;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock},
};
use sunrise_core::fast_hash::FxHashMap;
use sunrise_core::random::RandomSource;

type Cache<T> = Mutex<FxHashMap<String, Option<Arc<T>>>>; // LOOKUP

/// How the active chunk generator adjusts biome generation settings (`ChunkGenerator.getBiomeGenerationSettings`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum GeneratorBiomeSettings {
    /// Vanilla `ChunkGenerator` default: each biome uses its own `Biome.getGenerationSettings`.
    #[default]
    Raw,
    /// `FlatLevelSource` (`FlatLevelGeneratorSettings.adjustGenerationSettings`) for its fixed biome.
    Flat {
        settings: FlatSettings,
        level_height: i32,
    },
}

/// Sentinel identity for a top feature absent from every biome's generation settings.
const ABSENT_FEATURE: FeatureIdentity = FeatureIdentity(u32::MAX);

#[derive(Default)]
struct PlacedFeatureIndex {
    /// Canonical `PlacedFeature` value -> assigned `FeatureIdentity`.
    keys: FxHashMap<PlacedFeatureKey, FeatureIdentity>,
    /// Named `minecraft:worldgen/placed_feature` id -> its value identity.
    by_name: FxHashMap<String, FeatureIdentity>,
    /// Cached `FlatLevelGeneratorSettings.adjustGenerationSettings` bitset per `(FlatSettings, level_height)`.
    flat_biomes: FxHashMap<(FlatSettings, i32), (BiomeId, Arc<Vec<u64>>)>,
}

impl PlacedFeatureIndex {
    fn intern(&mut self, key: PlacedFeatureKey) -> FeatureIdentity {
        if let Some(&id) = self.keys.get(&key) {
            return id;
        }
        let id = FeatureIdentity(self.keys.len() as u32);
        self.keys.insert(key, id);
        id
    }
}

pub struct LiveFeatures {
    data: Arc<GeneratorData>,
    catalog: FeatureCatalog,
    bindings: FeatureBlockBindings<'static>,
    blocks: FeatureBlocks,
    pub(crate) weather: Option<BiomeWeatherBindings>,
    configured: Cache<FeatureDefinition>,
    placed: Cache<PlacedFeatureDefinition>,
    configured_ids: OnceLock<BTreeSet<String>>, // LOOKUP
    placed_ids: OnceLock<BTreeSet<String>>,     // LOOKUP
    provider_ids: OnceLock<BTreeSet<String>>,   // LOOKUP
    configured_tags: OnceLock<BTreeMap<String, Vec<String>>>, // LOOKUP
    placed_tags: OnceLock<BTreeMap<String, Vec<String>>>, // LOOKUP
    /// `BiomeGenerationSettings.getBoneMealFeatures` per biome, in vanilla order.
    bone_meal: Vec<Vec<String>>,
    /// Value-based `PlacedFeature` identities and cached flat-generator overrides (`BiomeGenerationSettings.hasFeature`).
    placed_index: Mutex<PlacedFeatureIndex>,
    /// Each biome's raw placed-feature identities per decoration step, for generator adjustments.
    biome_step_identities: Vec<Vec<Vec<FeatureIdentity>>>,
    /// Each biome's raw placed-feature identity bitset (`BiomeFilter`).
    biome_placed: Vec<Vec<u64>>,
    /// Temperature settings per biome (`Biome.getTemperature`).
    temperatures: Vec<super::biome_temperature::BiomeTemperatureSettings>,
}

/// `ConfiguredFeature.getFeatures`: nested configured-feature references of a
/// feature JSON, depth first (each reference followed by its own children).
fn nested_features(
    json: &Value,
    features: &std::collections::BTreeMap<String, String>, // LOOKUP
    depth: usize,
    out: &mut Vec<String>,
) {
    if depth > 64 {
        return;
    }
    match json {
        Value::Object(map) => {
            for (key, value) in map {
                if key == "feature"
                    && let Some(name) = value.as_str()
                {
                    let name = super::tags::identifier(name).unwrap_or_else(|_| name.to_owned());
                    out.push(name.clone());
                    if let Some(child) = features
                        .get(&name)
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                    {
                        nested_features(&child, features, depth + 1, out);
                    }
                } else {
                    nested_features(value, features, depth + 1, out);
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                nested_features(value, features, depth + 1, out);
            }
        }
        _ => {}
    }
}

impl LiveFeatures {
    /// The numeric block registry the features' states are of.
    pub fn registry(&self) -> &'static crate::registry::BlockRegistry {
        self.data.registry()
    }
    /// None when the bundle carries no feature resources.
    pub fn new(data: &Arc<GeneratorData>) -> Result<Option<Self>, GeneratorError> {
        let Some(resources) = &data.feature_resources else {
            return Ok(None);
        };
        let registry = data.registry();
        let catalog = FeatureCatalog::from_resources(
            &resources.features,
            &resources.placed,
            &resources.placed_tags,
        )?;
        let bindings = data.geometry_feature_bindings(resources)?;
        // Configured-feature tag membership (feature_tags names configured features).
        let mut bone_meal_tag = BTreeSet::new(); // LOOKUP
        if let Some(json) = resources
            .feature_tags
            .get("minecraft:can_spawn_from_bone_meal")
        {
            let value: Value = serde_json::from_str(json)?;
            for entry in value["values"].as_array().into_iter().flatten() {
                if let Some(name) = entry.as_str() {
                    bone_meal_tag.insert(super::tags::identifier(name)?);
                }
            }
        }
        let mut bone_meal = Vec::with_capacity(data.biome_names().len());
        let mut placed_cache = FxHashMap::default(); // LOOKUP
        let mut placed_index = PlacedFeatureIndex::default();
        let mut biome_step_identities = Vec::with_capacity(data.biome_names().len());
        let mut biome_placed = Vec::with_capacity(data.biome_names().len());
        for i in 0..data.biome_names().len() {
            let mut list = Vec::new();
            let mut identities = Vec::new();
            let raw_steps = data.biome_feature_steps(BiomeId(i as u32), &catalog)?;
            let mut step_identities = Vec::with_capacity(raw_steps.len());
            for step in raw_steps {
                let mut step_ids = Vec::with_capacity(step.len());
                for (holder, decoded) in step {
                    let (source, named) = match holder {
                        BiomePlacedFeature::Named(name) => {
                            if let Some(decoded) = decoded {
                                placed_cache.insert(name.clone(), Some(decoded));
                            }
                            (catalog.placed_source(&name)?.to_owned(), Some(name))
                        }
                        BiomePlacedFeature::Direct(json) => (json, None),
                    };
                    let identity = match named.as_deref().and_then(|n| placed_index.by_name.get(n))
                    {
                        Some(&id) => id,
                        None => {
                            let id = placed_index
                                .intern(PlacedFeatureKey::from_json(&source, &bindings)?);
                            if let Some(name) = named {
                                placed_index.by_name.insert(name, id);
                            }
                            id
                        }
                    };
                    set_feature_bit(&mut identities, identity);
                    step_ids.push(identity);
                    let placed: Value = serde_json::from_str(&source)?;
                    // PlacedFeature.getFeatures: its feature, then that feature's children.
                    let mut found = Vec::new();
                    match &placed["feature"] {
                        Value::String(feature) => {
                            let feature = super::tags::identifier(feature)?;
                            found.push(feature.clone());
                            if let Some(child) = resources
                                .features
                                .get(&feature)
                                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                            {
                                nested_features(&child, &resources.features, 0, &mut found);
                            }
                        }
                        inline => nested_features(inline, &resources.features, 0, &mut found),
                    }
                    list.extend(found.into_iter().filter(|f| bone_meal_tag.contains(f)));
                }
                step_identities.push(step_ids);
            }
            bone_meal.push(list);
            biome_step_identities.push(step_identities);
            biome_placed.push(identities);
        }
        let temperatures = (0..data.biome_names().len())
            .map(|i| {
                super::biome_temperature::BiomeTemperatureSettings::from_json(
                    data.biome_json(BiomeId(i as u32)),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(Self {
            temperatures,
            data: data.clone(),
            catalog,
            weather: BiomeWeatherBindings::new(&bindings).ok(),
            bindings,
            blocks: FeatureBlocks::from_registry(registry)?,
            configured: Mutex::new(FxHashMap::default()),
            placed: Mutex::new(placed_cache),
            configured_ids: OnceLock::new(),
            placed_ids: OnceLock::new(),
            provider_ids: OnceLock::new(),
            configured_tags: OnceLock::new(),
            placed_tags: OnceLock::new(),
            bone_meal,
            placed_index: Mutex::new(placed_index),
            biome_step_identities,
            biome_placed,
        }))
    }
    pub fn data(&self) -> &Arc<GeneratorData> {
        &self.data
    }
    /// The named block-state provider catalog (`worldgen/block_state_provider`), when present.
    pub fn state_provider_catalog(&self) -> Option<&StateProviderCatalog> {
        self.bindings
            .simple_blocks
            .as_ref()
            .map(|(_, catalog, _)| catalog)
    }
    /// Registry identities are admitted by the same codecs used for live placement,
    /// not by the presence of source JSON in the worldgen bundle.
    pub fn registry_ids(&self, registry: &str) -> Option<&BTreeSet<String>> {
        Some(match registry {
            "minecraft:worldgen/feature" => self.configured_ids.get_or_init(|| {
                self.catalog
                    .feature_names()
                    .filter(|name| self.configured(name).is_some())
                    .map(str::to_owned)
                    .collect()
            }),
            "minecraft:worldgen/placed_feature" => self.placed_ids.get_or_init(|| {
                self.catalog
                    .placed_names()
                    .filter(|name| self.placed(name).is_some())
                    .map(str::to_owned)
                    .collect()
            }),
            "minecraft:worldgen/block_state_provider" => self.provider_ids.get_or_init(|| {
                let Some((bindings, catalog, _)) = &self.bindings.simple_blocks else {
                    return BTreeSet::new();
                };
                catalog
                    .names()
                    .filter(|name| {
                        catalog
                            .provider(&Value::from(*name).to_string(), bindings)
                            .is_ok()
                    })
                    .map(str::to_owned)
                    .collect()
            }),
            _ => return None,
        })
    }
    pub fn registry_contains(&self, registry: &str, id: &str) -> Option<bool> {
        Some(self.registry_ids(registry)?.contains(id))
    }
    pub fn registry_tag_contains(&self, registry: &str, id: &str, tag: &str) -> Option<bool> {
        let ids = self.registry_ids(registry)?;
        if !ids.contains(id) {
            return None;
        }
        let resources = self
            .data
            .feature_resources
            .as_ref()
            .expect("live features have feature resources");
        let lookup = |name: &str, _| ids.contains(name).then(|| name.to_owned());
        let tags = match registry {
            "minecraft:worldgen/placed_feature" => self.placed_tags.get_or_init(|| {
                // The catalog uses source references to decode features. Only the
                // decoded holders may bind the tag exposed by the registry owner.
                resources.placed_tags.bind(lookup).tags
            }),
            "minecraft:worldgen/feature" => self.configured_tags.get_or_init(|| {
                let mut definitions = TagDefinitions::default();
                for (name, json) in &resources.feature_tags {
                    let _ = definitions.apply_json(name, "live features", json);
                }
                definitions.bind(lookup).tags
            }),
            _ => return Some(false),
        };
        Some(
            tags.get(tag)
                .is_some_and(|members| members.iter().any(|member| member == id)),
        )
    }
    /// The structure templates and processor lists of this bundle, for the
    /// pieces a level places live (`/place structure`).
    pub(crate) fn structures(&self) -> Option<&super::structure::StructureResources> {
        self.bindings.structures.as_deref()
    }
    /// `BlockState.isSolidRender` facts, which legacy structure pieces ask of
    /// the blocks around them.
    pub(crate) fn tree_blocks(&self) -> Option<Arc<super::tree_blocks::TreeBlocks>> {
        self.bindings.tree_blocks().ok()
    }
    pub fn biome_id(&self, name: &str) -> Option<BiomeId> {
        self.data.biome_id(name)
    }
    /// Raw JSON of a configured feature (for configuration values such as a
    /// trunk placer's base height).
    pub(crate) fn configured_json(&self, name: &str) -> Option<Value> {
        let resources = self.data.feature_resources.as_ref()?;
        serde_json::from_str(resources.features.get(name)?).ok()
    }
    /// The structure templates and processor lists features place from.
    pub fn structure_resources(&self) -> Option<Arc<super::structure::StructureResources>> {
        self.bindings.structures.clone()
    }
    pub fn configured(&self, name: &str) -> Option<Arc<FeatureDefinition>> {
        let mut cache = self.configured.lock().unwrap();
        cache
            .entry(name.to_owned())
            .or_insert_with(|| {
                match self
                    .catalog
                    .feature_with_blocks(&Value::from(name).to_string(), &self.bindings)
                {
                    Ok(f) => Some(Arc::new(f)),
                    Err(e) => {
                        eprintln!("Sunrise: feature {name} cannot be placed: {e}");
                        None
                    }
                }
            })
            .clone()
    }
    pub fn placed(&self, name: &str) -> Option<Arc<PlacedFeatureDefinition>> {
        let mut cache = self.placed.lock().unwrap();
        cache
            .entry(name.to_owned())
            .or_insert_with(|| {
                match self
                    .catalog
                    .placed_feature_with_blocks(&Value::from(name).to_string(), &self.bindings)
                {
                    Ok(f) => Some(Arc::new(f)),
                    Err(e) => {
                        eprintln!("Sunrise: placed feature {name} cannot be placed: {e}");
                        None
                    }
                }
            })
            .clone()
    }
    /// `ConfiguredFeature.place`. Unknown or unsupported features and
    /// execution errors report failure.
    pub(crate) fn place_configured<W: FeatureWorld + PlacementContext>(
        &self,
        name: &str,
        world: &mut W,
        random: &mut impl RandomSource,
        origin: [i32; 3],
    ) -> bool
    where
        W::Error: std::fmt::Display,
    {
        let Some(feature) = self.configured(name) else {
            return false;
        };
        self.place_definition(&feature, name, world, random, origin)
    }
    /// An inline feature value (`ResourceOrHolderArgument`), decoded by the
    /// same codec as a named feature; it is not cached. `None` when it does
    /// not decode.
    pub(crate) fn configured_inline(&self, json: &str) -> Option<FeatureDefinition> {
        match self.decode_inline(json) {
            Ok(feature) => Some(feature),
            Err(e) => {
                eprintln!("Sunrise: inline feature cannot be placed: {e}");
                None
            }
        }
    }
    /// The `ConfiguredFeature` codec on an inline value, over the same
    /// catalog and block bindings as [`Self::configured_inline`]: nothing is
    /// placed, logged or cached.
    pub fn decode_inline(
        &self,
        json: &str,
    ) -> Result<FeatureDefinition, crate::worldgen::DecodeError> {
        self.catalog.feature_with_blocks(json, &self.bindings)
    }
    /// `Feature.place` for a decoded feature; `label` names it in errors.
    /// Execution errors report failure.
    pub(crate) fn place_definition<W: FeatureWorld + PlacementContext>(
        &self,
        feature: &FeatureDefinition,
        label: &str,
        world: &mut W,
        random: &mut impl RandomSource,
        origin: [i32; 3],
    ) -> bool
    where
        W::Error: std::fmt::Display,
    {
        match feature.place(world, random, origin, self.blocks) {
            Ok(placed) => placed,
            Err(e) => {
                eprintln!("Sunrise: placing {label} failed: {e}");
                false
            }
        }
    }
    /// `PlacedFeature.place` (modifiers then feature) with `top` as the biome filter's top feature.
    /// A reached biome filter without a top feature is returned distinctly; other
    /// execution errors retain the live placement failure result.
    pub(crate) fn place_placed<W: FeatureWorld + PlacementContext>(
        &self,
        name: &str,
        world: &mut W,
        random: &mut impl RandomSource,
        origin: [i32; 3],
        top: Option<FeatureIdentity>,
    ) -> Result<bool, super::placement::PlacementQueryError>
    where
        W::Error: std::fmt::Display,
    {
        use super::{feature_graph::FeatureExecutionError, placement::PlacementQueryError};
        let Some(feature) = self.placed(name) else {
            return Ok(false);
        };
        match feature.place(world, random, origin, self.blocks, top) {
            Ok(placed) => Ok(placed),
            Err(FeatureExecutionError::Query(PlacementQueryError::MissingTopFeature)) => {
                Err(PlacementQueryError::MissingTopFeature)
            }
            Err(e) => {
                eprintln!("Sunrise: placing {name} failed: {e}");
                Ok(false)
            }
        }
    }
    /// A structure piece's feature: [`Self::place_configured`] or
    /// [`Self::place_placed`]. An unknown id, and any placement error,
    /// report failure.
    pub(crate) fn place_for_piece<W: FeatureWorld + PlacementContext>(
        &self,
        feature: super::structure::jigsaw::FeatureKey<'_>,
        world: &mut W,
        random: &mut impl RandomSource,
        origin: [i32; 3],
    ) -> bool
    where
        W::Error: std::fmt::Display,
    {
        use super::structure::jigsaw::FeatureKey;
        match feature {
            FeatureKey::Configured(name) => self.place_configured(name, world, random, origin),
            FeatureKey::Placed(name) => self
                .place_placed(name, world, random, origin, None)
                .unwrap_or(false),
        }
    }
    /// Temperature settings of a biome.
    pub fn biome_temperature(
        &self,
        biome: BiomeId,
    ) -> Option<super::biome_temperature::BiomeTemperatureSettings> {
        self.temperatures.get(biome.0 as usize).copied()
    }
    /// Whether the named biome is in a biome tag (`minecraft:...`).
    pub fn biome_in_tag(&self, biome: &str, tag: &str) -> bool {
        self.data
            .biome_tags
            .get(tag)
            .is_some_and(|members| members.iter().any(|m| m == biome))
    }
    /// A block tag's members in registry tag order (for `getRandomElementOf`).
    pub(crate) fn block_tag_entries(&self, tag: &str) -> &[String] {
        self.data.block_tags.get(tag).map_or(&[], Vec::as_slice)
    }
    /// `BiomeGenerationSettings.getBoneMealFeatures` of a biome.
    pub(crate) fn bone_meal_features(&self, biome: BiomeId) -> &[String] {
        self.bone_meal
            .get(biome.0 as usize)
            .map_or(&[], Vec::as_slice)
    }
    /// Value identity of placed feature `name` (`BiomeGenerationSettings.hasFeature`); `ABSENT_FEATURE` if unknown.
    pub(crate) fn placed_identity(&self, name: &str) -> FeatureIdentity {
        let mut index = self.placed_index.lock().unwrap();
        self.intern_named_locked(&mut index, name)
    }
    fn intern_named_locked(&self, index: &mut PlacedFeatureIndex, name: &str) -> FeatureIdentity {
        if let Some(&id) = index.by_name.get(name) {
            return id;
        }
        let Ok(source) = self.catalog.placed_source(name) else {
            return ABSENT_FEATURE;
        };
        let Ok(key) = PlacedFeatureKey::from_json(source, &self.bindings) else {
            return ABSENT_FEATURE;
        };
        let id = index.intern(key);
        index.by_name.insert(name.to_owned(), id);
        id
    }
    /// Adjusted feature bitset for a `FlatLevelSource` biome (`FlatLevelGeneratorSettings.adjustGenerationSettings`).
    pub(crate) fn flat_biome_override(
        &self,
        settings: &GeneratorBiomeSettings,
    ) -> Option<(BiomeId, Arc<Vec<u64>>)> {
        let GeneratorBiomeSettings::Flat {
            settings,
            level_height,
        } = settings
        else {
            return None;
        };
        let mut index = self.placed_index.lock().unwrap();
        let cache_key = (settings.clone(), *level_height);
        if let Some(entry) = index.flat_biomes.get(&cache_key) {
            return Some(entry.clone());
        }
        // `Biome.CODEC.lenientOptionalFieldOf("biome")`: unknown biome falls back to plains.
        let biome_name = if self.data.biome_id(&settings.biome).is_some() {
            settings.biome.as_str()
        } else {
            "minecraft:plains"
        };
        let biome_id = self.data.biome_id(biome_name)?;
        let registry = self.data.registry();
        let mut states = Vec::new();
        let mut null = Vec::new();
        for (block, height) in &settings.layers {
            if let Some(id) = registry.default_state(block) {
                let hole = !HeightmapType::MotionBlocking.is_opaque(self.data.states.get(id));
                for _ in 0..(*height).max(0) {
                    states.push(id);
                    null.push(hole);
                }
            }
        }
        let air = registry.default_state("minecraft:air");
        let void_gen = states.iter().all(|&id| Some(id) == air);
        states.truncate((*level_height).max(0) as usize);
        null.truncate(states.len());
        let adjust = FlatDecoration::new(
            settings.features,
            settings.lakes,
            void_gen,
            biome_name == "minecraft:the_void",
        );
        let mut bits = Vec::new();
        if adjust.lakes {
            for lake in FLAT_LAKES {
                let id = self.intern_named_locked(&mut index, lake);
                if id != ABSENT_FEATURE {
                    set_feature_bit(&mut bits, id);
                }
            }
        }
        if let Some(steps) = self.biome_step_identities.get(biome_id.0 as usize) {
            for (step_idx, step_ids) in steps.iter().enumerate() {
                if adjust.keeps_biome_step(step_idx) {
                    for &id in step_ids {
                        set_feature_bit(&mut bits, id);
                    }
                }
            }
        }
        for (layer_y, (&hole, &state)) in null.iter().zip(&states).enumerate() {
            if hole {
                let id = index.intern(PlacedFeatureKey::fill_layer(layer_y as i32, state));
                set_feature_bit(&mut bits, id);
            }
        }
        let entry = (biome_id, Arc::new(bits));
        index.flat_biomes.insert(cache_key, entry.clone());
        Some(entry)
    }
    /// `BiomeFilter`: whether biome `biome`'s raw generation settings contain placed feature value `feature`.
    pub(crate) fn biome_allows_placed(&self, biome: BiomeId, feature: FeatureIdentity) -> bool {
        feature != ABSENT_FEATURE
            && self
                .biome_placed
                .get(biome.0 as usize)
                .is_some_and(|bits| has_feature_bit(bits, feature))
    }
}
