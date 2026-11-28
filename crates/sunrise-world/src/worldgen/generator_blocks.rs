//! Optional block-behavior registries used by feature placement: physical
//! properties, face support, collision and survival rules. Loaded from the
//! bundle's `blocks/` directory (Java-exported, see crates/sunrise-prepare).
use super::generator::GeneratorError;
use crate::{
    block_collision::BlockCollisionRegistry,
    block_properties::BlockPropertiesRegistry,
    block_support::BlockSupportRegistry,
    block_survival::{BlockSurvivalRegistry, SurvivalDefinitions, SurvivalRule},
    collision::CachedCollisionRegistry,
    registry::{BlockRegistry, BlockTableFile},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::Arc,
};

pub(super) struct BlockBehavior {
    pub(super) properties: BlockPropertiesRegistry<'static>,
    pub(super) support: Arc<BlockSupportRegistry<'static>>,
    pub(super) collision: Arc<BlockCollisionRegistry<'static>>,
    pub(super) survival: BlockSurvivalRegistry<'static>,
    pub(super) double_plants: BTreeSet<String>,
    pub(super) mossy_carpets: BTreeSet<String>,
}
fn resource(message: impl Into<String>) -> GeneratorError {
    GeneratorError::Resource(message.into())
}
fn rule(name: &str) -> Option<SurvivalRule> {
    use SurvivalRule::*;
    if let Some(tag) = name.strip_prefix("TagBelow:") {
        return Some(TagBelow(tag.to_owned()));
    }
    Some(match name {
        "CactusFlower" => CactusFlower,
        "Seagrass" => Seagrass,
        "BubbleColumn" => BubbleColumn,
        "RedstoneWire" => RedstoneWire,
        "DoublePlant" => DoublePlant,
        "Door" => Door,
        "BigDripleaf" => BigDripleaf,
        "BigDripleafStem" => BigDripleafStem,
        "Farmland" => Farmland,
        "Cocoa" => Cocoa,
        "Crop" => Crop,
        "GrowingPlant" => GrowingPlant,
        "MangrovePropagule" => MangrovePropagule,
        "Speleothem" => Speleothem,
        "Scaffolding" => Scaffolding,
        "PistonHead" => PistonHead,
        "ChorusPlant" => ChorusPlant,
        "ChorusFlower" => ChorusFlower,
        "PitcherCrop" => PitcherCrop,
        "Multiface" => Multiface,
        "Vine" => Vine,
        "HangingMoss" => HangingMoss,
        "SnowLayer" => SnowLayer,
        "SeaPickle" => SeaPickle,
        "Fire" => Fire,
        "Cactus" => Cactus,
        "Path" => Path,
        "Mushroom" => Mushroom,
        "Bell" => Bell,
        "SugarCane" => SugarCane,
        "LilyPad" => LilyPad,
        "Frogspawn" => Frogspawn,
        "SporeBlossom" => SporeBlossom,
        "SmallDripleaf" => SmallDripleaf,
        "TallSeagrass" => TallSeagrass,
        "Always" => Always,
        "SolidBelow" => SolidBelow,
        "SolidBehind" => SolidBehind,
        "NonAirBelow" => NonAirBelow,
        "MossCarpet" => MossCarpet,
        "CenterBelow" => CenterBelow,
        "Lantern" => Lantern,
        "FullAbove" => FullAbove,
        "FullBehind" => FullBehind,
        "RigidOrCenterBelow" => RigidOrCenterBelow,
        "RigidBelow" => RigidBelow,
        "FullBelow" => FullBelow,
        "CenterAbove" => CenterAbove,
        "FaceAttached" => FaceAttached,
        "SupportsBamboo" => SupportsBamboo,
        _ => return None,
    })
}
/// Decode placement classes at the resource boundary. Mod registration copies
/// the template's class chain into the resolved block-behaviour table.
pub(super) fn double_plant_blocks(behaviours: &Value) -> Result<BTreeSet<String>, GeneratorError> {
    use crate::level::{classes::Class, data::block_class_chain};
    let blocks = behaviours
        .get("blocks")
        .and_then(Value::as_array)
        .ok_or_else(|| resource("missing block-behaviours blocks array"))?;
    let mut out = BTreeSet::new();
    for block in blocks {
        let name = block
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| resource("block without name"))?;
        let chain = block_class_chain(block).map_err(|e| resource(e.to_string()))?;
        if chain
            .into_iter()
            .any(|class_name| Class::from_java(class_name) == Some(Class::DoublePlant))
        {
            out.insert(name.to_owned());
        }
    }
    Ok(out)
}
/// Collect `DoublePlant` block names from already-loaded immutable
/// [`crate::level::BehaviourTables`] instead of re-parsing `block-behaviours.json`.
pub(super) fn double_plant_blocks_from_tables(
    tables: &crate::level::BehaviourTables,
) -> BTreeSet<String> {
    use crate::level::{BlockId, classes::Class};
    (0..tables.table.block_count())
        .map(|i| BlockId(i as u16))
        .filter(|&id| tables.block_data(id).is(Class::DoublePlant))
        .map(|id| tables.table.info(id).name.to_string())
        .collect()
}
impl BlockBehavior {
    /// Files: `block-properties.nbt`, `cached-collision.nbt`,
    /// `cached-support.nbt`, `survival-rules.json`,
    /// `survival-extra-definitions.json` and `placement-definitions.json`.
    pub(super) fn load(
        dir: &Path,
        registry: &'static BlockRegistry,
        tags: &BTreeMap<String, Vec<String>>,
        fluid_tags: &BTreeMap<String, Vec<String>>,
    ) -> Result<Option<Self>, GeneratorError> {
        Self::load_with_behaviours(dir, registry, tags, fluid_tags, None)
    }

    /// Like [`Self::load`]; when `preloaded_tables` is supplied, `DoublePlant`
    /// block classes are read from it instead of re-parsing `block-behaviours.json`.
    pub(super) fn load_with_behaviours(
        dir: &Path,
        registry: &'static BlockRegistry,
        tags: &BTreeMap<String, Vec<String>>,
        fluid_tags: &BTreeMap<String, Vec<String>>,
        preloaded_tables: Option<&crate::level::BehaviourTables>,
    ) -> Result<Option<Self>, GeneratorError> {
        if !dir.join("block-properties.nbt").exists() {
            return Ok(None);
        }
        let read = |name: &str| -> Result<BlockTableFile<'static>, GeneratorError> {
            BlockTableFile::open(&dir.join(name), registry)
                .map_err(|e| resource(format!("{name}: {e}")))
        };
        let json = |name: &str| -> Result<Value, GeneratorError> {
            Ok(serde_json::from_str(&fs::read_to_string(dir.join(name))?)?)
        };
        // The support table reads on its own thread while the collision and
        // property tables (which need the collisions) read on this one.
        let (collisions, properties, support) = std::thread::scope(|scope| {
            let support = scope.spawn(|| -> Result<_, GeneratorError> {
                Ok(BlockSupportRegistry::from_table(
                    read("cached-support.nbt")?.table("support")?,
                )?)
            });
            let collisions = CachedCollisionRegistry::from_table(
                read("cached-collision.nbt")?.table("collision")?,
            )?;
            let properties = BlockPropertiesRegistry::from_table(
                read("block-properties.nbt")?.table("block property")?,
                &collisions,
            )?;
            let support = support
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
            Ok::<_, GeneratorError>((collisions, properties, Arc::new(support)))
        })?;
        let collision = Arc::new(BlockCollisionRegistry::new(Arc::new(collisions))?);
        let rules = json("survival-rules.json")?
            .as_object()
            .ok_or_else(|| resource("survival rules"))?
            .iter()
            .map(|(name, value)| {
                let text = value.as_str().unwrap_or_default();
                rule(text)
                    .map(|rule| (name.clone(), rule))
                    .ok_or_else(|| resource(format!("unknown survival rule {text}")))
            })
            .collect::<Result<_, _>>()?;
        let extra = json("survival-extra-definitions.json")?;
        let definitions = SurvivalDefinitions {
            rules,
            ignition_odds: serde_json::from_value(extra["ignition_odds"].clone())?,
            fence_gates: serde_json::from_value(extra["fence_gates"].clone())?,
        };
        let survival = BlockSurvivalRegistry::new(
            registry,
            &properties,
            support.clone(),
            collision.clone(),
            &definitions,
            tags,
            fluid_tags,
        )?;
        let placement = json("placement-definitions.json")?;
        let double_plants = if let Some(tables) = preloaded_tables {
            double_plant_blocks_from_tables(tables)
        } else {
            // `dir` is <resolved resources>/worldgen/blocks. Class chains live
            // at that resolved root, where mod registration merges its blocks.
            let root = dir
                .parent()
                .and_then(Path::parent)
                .ok_or_else(|| resource("missing worldgen resource root"))?;
            let behaviours: Value =
                serde_json::from_str(&fs::read_to_string(root.join("block-behaviours.json"))?)?;
            double_plant_blocks(&behaviours)?
        };
        Ok(Some(Self {
            double_plants,
            mossy_carpets: serde_json::from_value(placement["mossy_carpets"].clone())?,
            properties,
            support,
            collision,
            survival,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_plant_class_membership_and_malformed_class_chain_validation() {
        use crate::level::{classes::Class, data::block_class_chain};

        let mut behaviours = crate::level::data::inert_support_fixture();
        let plant = behaviours.table.block_by_name("test:plant").unwrap();
        let soil = behaviours.table.block_by_name("test:soil").unwrap();
        // Direct DoublePlant class and inherited DoublePlant subclass (e.g. TallFlowerBlock).
        behaviours.block_data_mut(plant).class = Class::DoublePlant;
        behaviours
            .block_data_mut(soil)
            .classes
            .insert(Class::DoublePlant);

        let expected: BTreeSet<String> = ["test:plant".to_owned(), "test:soil".to_owned()].into();
        let tables = behaviours.shared_tables();
        assert_eq!(double_plant_blocks_from_tables(&tables), expected);

        let valid_json = serde_json::json!({
            "blocks": [
                {"name": "minecraft:stone", "class": ["Block"]},
                {"name": "test:plant", "class": ["DoublePlantBlock", "VegetationBlock"]},
                {"name": "test:soil", "class": ["TallFlowerBlock", "DoublePlantBlock"]}
            ]
        });
        assert_eq!(double_plant_blocks(&valid_json).unwrap(), expected);

        // A class chain containing a non-string entry is rejected by both the
        // standalone JSON path and the shared `Behaviours` loader rule.
        let malformed_entry = serde_json::json!({
            "name": "test:bad",
            "class": ["DoublePlantBlock", 42]
        });
        assert!(block_class_chain(&malformed_entry).is_err());
        let malformed_json = serde_json::json!({ "blocks": [malformed_entry] });
        assert!(double_plant_blocks(&malformed_json).is_err());
    }

    #[test]
    fn detached_behaviours_ignores_live_flammable_map_and_reloads_for_structure_shape_updates() {
        use crate::{
            level::{
                Behaviours, BlockEntityNeighbors, BlockMapValue, BlockMaps, LevelAccess,
                LevelEvent, classes::Class, ticks::Ticks,
            },
            registry::BlockStateId,
        };
        use std::{collections::HashMap, sync::Arc};
        use sunrise_core::{geometry::Direction, position::BlockPos, random::LegacyRandom};

        struct MiniLevel {
            blocks: HashMap<BlockPos, BlockStateId>,
            air: BlockStateId,
            random: LegacyRandom,
        }
        impl BlockEntityNeighbors for MiniLevel {}
        impl LevelAccess for MiniLevel {
            fn block_state(&self, pos: BlockPos) -> BlockStateId {
                self.blocks.get(&pos).copied().unwrap_or(self.air)
            }
            fn set_raw(&mut self, pos: BlockPos, state: BlockStateId) -> Option<BlockStateId> {
                Some(self.blocks.insert(pos, state).unwrap_or(self.air))
            }
            fn is_loaded(&self, _: BlockPos) -> bool {
                true
            }
            fn random(&mut self) -> &mut LegacyRandom {
                &mut self.random
            }
            fn game_time(&self) -> i64 {
                0
            }
            fn block_light(&self, _: BlockPos) -> i32 {
                0
            }
            fn sky_light(&self, _: BlockPos) -> i32 {
                15
            }
            fn emit(&mut self, _: LevelEvent) {}
        }

        let mut live = crate::level::data::inert_support_fixture();
        let fire_block = live.named.fire;
        let fire_data = live.block_data_mut(fire_block);
        fire_data.class = Class::Fire;
        fire_data.chain = vec![Class::Fire, Class::BaseFire];
        fire_data.classes.insert(Class::Fire);
        fire_data.classes.insert(Class::BaseFire);
        let fire = live.default_of(fire_block);
        let air = live.air();
        let soil = live.default_of(live.table.block_by_name("test:soil").unwrap());

        let rank = |name: &str| {
            live.table
                .block_by_name(name)
                .map_or(u32::MAX, |id| u32::from(id.0))
        };
        let flammable_map = Arc::new(BlockMaps::from_values(
            [(
                "test:soil",
                BlockMapValue::Flammable {
                    ignite_odds: 5,
                    burn_odds: 20,
                },
            )],
            rank,
        ));
        live.set_block_maps(Some(flammable_map.clone()));

        // Worldgen receives a detached `Behaviours` over the shared immutable tables.
        let detached = Behaviours::from_shared_tables(live.shared_tables());
        let fire_pos = BlockPos::new(4, 64, 4);
        let neighbour_pos = fire_pos.offset(1, 0, 0);
        let run_shape_update = |behaviours: &Behaviours| {
            let mut level = MiniLevel {
                blocks: HashMap::from([(fire_pos, fire), (neighbour_pos, soil)]),
                air,
                random: LegacyRandom::new(1),
            };
            let mut ticks = Ticks::new(1);
            behaviours.update_shape(
                &mut level,
                &mut ticks,
                fire,
                fire_pos,
                Direction::East,
                neighbour_pos,
                soil,
            )
        };

        // Live server sees `neoforge:flammable` and keeps the fire block alive;
        // the detached preloaded generator table does not, and removes the fire block.
        assert_eq!(run_shape_update(&live), fire);
        assert_eq!(run_shape_update(&detached), air);

        // Reloading the live map after the generator was built still cannot affect it.
        live.set_block_maps(None);
        assert_eq!(run_shape_update(&live), air);
        live.set_block_maps(Some(flammable_map));
        assert_eq!(run_shape_update(&live), fire);
        assert_eq!(run_shape_update(&detached), air);
    }
}
