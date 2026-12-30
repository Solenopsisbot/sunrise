//! `VillagerTrade.givenItemModifier`: a trade's item modifier, run by the loot engine.
use super::Trades;
use crate::fast_hash::FxHashMap;
use crate::items::{ItemStack, Items};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use sunrise_core::geometry::Vec3;
use sunrise_core::identifier::Identifier;
use sunrise_core::nbt::Tag;
use sunrise_core::position::BlockPos;
use sunrise_game_data::tags::TagGeneration;
use sunrise_items::items::CatalogSources;
use sunrise_items::loot_caps::{ItemCaps, ItemRegistries};
use sunrise_world::loot::access::{
    BlockFacts, BlockPropertyKind, ClockLayout, ClockValues, EnvAttr, EnvValue, HolderSetRef,
    LevelFacts, LootBlockDefinition, LootCx, LootEffects, LootError, LootFacts, LootItems,
    LootLevelReads, LootNbtRead, LootOps, LootParam, MapId, MapSpec, ParamSet, WeatherFacts,
};
use sunrise_world::loot::bind::{
    BindError, GenerationSources, LootGeneration, LootReadNeeds, LootRegistry,
};
use sunrise_world::loot::eval::apply_function;
use sunrise_world::loot::kinds::RegistryKind;
use sunrise_world::loot::roll_random::RollRandom;
use sunrise_world::loot::tree::{FunctionId, HolderSetNode};
use sunrise_world::loot::visit::VisitStack;
use sunrise_world::rows::{BlockRow, RegistryRows, RowRegistry};

/// The tags that reloads dropped, with what they held last (`MappedRegistry.prepareTagReload` binds
/// only the tags it reads, so a holder set already handed out keeps its entries).
#[derive(Default)]
pub struct HeldTags(FxHashMap<(RegistryKind, String), Box<[Identifier]>>); // LOOKUP

impl HeldTags {
    /// The tags of `previous` that `items` lack, and those `before` still lacks.
    pub(super) fn after(before: Option<&Self>, previous: &Items, items: &Items) -> Self {
        let mut held = Self::default();
        for (kind, old, new) in [
            (
                RegistryKind::Enchantment,
                &previous.enchantment_tag_order,
                &items.enchantment_tag_order,
            ),
            (
                RegistryKind::Structure,
                &previous.structure_tag_order,
                &items.structure_tag_order,
            ),
        ] {
            let gone = |tag: &str| !new.contains_key(tag);
            // ORDER-FREE: inserted by key
            for ((registry, tag), ids) in before.iter().flat_map(|before| &before.0) {
                if *registry == kind && gone(tag) {
                    held.0.insert((kind, tag.clone()), ids.clone());
                }
            }
            // ORDER-FREE: inserted by key
            for (tag, ids) in old.iter().filter(|(tag, _)| gone(tag)) {
                let ids = ids.iter().filter_map(|id| Identifier::parse(id).ok());
                held.0.insert((kind, tag.clone()), ids.collect());
            }
        }
        held
    }
}

/// The names of a reload, for trades that were accepted before it.
struct KeptSources<'a> {
    sources: &'a dyn GenerationSources,
    held: &'a HeldTags,
}

impl GenerationSources for KeptSources<'_> {
    fn rows(&self) -> &dyn RegistryRows {
        self.sources.rows()
    }
    fn has_entry(&self, registry: RegistryKind, id: &Identifier) -> bool {
        self.sources.has_entry(registry, id)
    }
    fn has_tag(&self, _registry: RegistryKind, _tag: &Identifier) -> bool {
        true
    }
    fn has_row_tag(&self, _registry: RowRegistry, _tag: &Identifier) -> bool {
        true
    }
    fn has_param_set(&self, id: &Identifier) -> bool {
        self.sources.has_param_set(id)
    }
    fn registered(&self) -> Option<&dyn LootRegistry> {
        self.sources.registered()
    }
    fn held_tag(&self, registry: RegistryKind, tag: &Identifier) -> Option<&[Identifier]> {
        let held = self.held.0.get(&(registry, tag.to_string()))?;
        Some(held)
    }
    fn lists_every_registry(&self) -> bool {
        self.sources.lists_every_registry()
    }
}

/// The modifiers of the loaded trades, bound once for each load.
pub struct TradeModifiers {
    generation: LootGeneration,
    of_trade: FxHashMap<String, FunctionId>, // LOOKUP
    needs: LootReadNeeds,
}

impl TradeModifiers {
    pub(super) fn bind(
        trades: &BTreeMap<String, Value>, // ORDER: by id
        parent: &LootGeneration,
        sources: &dyn GenerationSources,
    ) -> Result<Self, BindError> {
        let written = trades.iter().filter_map(|(id, trade)| {
            let modifier = trade.get("given_item_modifier")?;
            Some((id.as_str(), modifier))
        });
        let (generation, bound) = parent.bind_modifiers(written, sources)?;
        let needs = bound.iter().fold(LootReadNeeds::NONE, |needs, (_, id)| {
            needs.union(generation.modifier_read_needs(*id))
        });
        Ok(Self {
            of_trade: bound
                .into_iter()
                .map(|(trade, id)| (trade.to_owned(), id))
                .collect(),
            generation,
            needs,
        })
    }
}

/// What the loot context of an offer reads (`LootContextParamSets.VILLAGER_TRADE`).
pub struct TradeOperands<'a, 'c> {
    pub items: &'a ItemCaps<'c>,
    pub facts: &'a LootFacts<'a>,
    pub reads: &'a dyn LootLevelReads,
    /// Finds structures for exploration maps; None finds nothing.
    pub maps: Option<&'a dyn MapMaker>,
}

/// The world a merchant is in, asked only when its offers are made.
pub trait TradeLoot {
    fn lend(&self, run: &mut dyn FnMut(&TradeOperands<'_, '_>));
}

/// `ExplorationMapFunction`: `ServerLevel.findNearestMapStructure` and the
/// map it makes, for the world the merchant is in.
pub trait MapMaker {
    /// Stage maps and id reservations with a menu edit.
    fn with_staged(&self, edit: &mut dyn FnMut(&dyn MapMaker) -> bool) -> bool;
    /// The nearest structure of `destination` within `radius` chunks of `from`.
    fn nearest_structure(
        &self,
        destination: &HolderSetNode,
        from: [i32; 3],
        radius: i32,
        skip_known: bool,
    ) -> Option<[i32; 3]>;
    /// A new map centred on `centre`: its id.
    fn create_map(&self, centre: [i32; 3], zoom: u8, decoration: &str) -> i32;
}

struct TradeEffects<'a> {
    maps: Option<&'a dyn MapMaker>,
    generation: &'a LootGeneration,
}

impl LootEffects for TradeEffects<'_> {
    fn nearest_structure(
        &mut self,
        tag: HolderSetRef,
        from: BlockPos,
        radius: i32,
        skip_known: bool,
    ) -> Option<BlockPos> {
        let destination = self.generation.holder_set(tag);
        self.maps?
            .nearest_structure(destination, [from.x, from.y, from.z], radius, skip_known)
            .map(|[x, y, z]| BlockPos::new(x, y, z))
    }

    fn create_map(&mut self, spec: MapSpec) -> Result<MapId, LootError> {
        let maps = self
            .maps
            .ok_or_else(|| LootError::Effect("a trade has no level to make a map in".into()))?;
        let BlockPos { x, y, z } = spec.centre;
        Ok(MapId(maps.create_map(
            [x, y, z],
            spec.zoom,
            spec.decoration.as_str(),
        )))
    }
}

const ADDITIONAL_TRADE_COST: &str = "minecraft:additional_trade_cost";

/// `ItemStack.remove(ADDITIONAL_TRADE_COST)`, 0 without one.
fn take_additional_cost(stack: &mut ItemStack) -> i32 {
    let Some(Tag::Int(cost)) = stack
        .data()
        .and_then(|data| data.other(ADDITIONAL_TRADE_COST))
        .cloned()
    else {
        return 0;
    };
    stack.data_mut().set_other(ADDITIONAL_TRADE_COST, None);
    stack.tidy();
    cost
}

impl Trades {
    /// Binds every trade's modifier; the trades of a load are bound once.
    pub fn bind_modifiers(
        &self,
        parent: &LootGeneration,
        sources: &dyn GenerationSources,
    ) -> Result<(), BindError> {
        if self.modifiers.get().is_none() {
            let kept = self.held.as_ref().map(|held| KeptSources { sources, held });
            let sources = kept.as_ref().map_or(sources, |kept| kept as _);
            let bound = TradeModifiers::bind(&self.trades, parent, sources)?;
            let _ = self.modifiers.set(bound);
        }
        Ok(())
    }

    /// What the modifiers read past the merchant's live facts.
    pub fn read_needs(&self) -> LootReadNeeds {
        self.modifiers
            .get()
            .map_or(LootReadNeeds::NONE, |modifiers| modifiers.needs)
    }

    /// The stack of `trade` past its modifier and the price that asks on top; None when nothing is left.
    pub(super) fn modified(
        &self,
        ops: &TradeOperands<'_, '_>,
        trade: &str,
        stack: ItemStack,
        random: &mut dyn RollRandom,
    ) -> Option<(ItemStack, i32)> {
        let modifiers = self.modifiers.get();
        let Some((modifiers, id)) =
            modifiers.and_then(|bound| Some((bound, *bound.of_trade.get(trade)?)))
        else {
            debug_assert!(
                modifiers.is_some() || self.trades[trade].get("given_item_modifier").is_none(),
                "the modifier of {trade} is not bound"
            );
            return Some((stack, 0));
        };
        let mut cx = LootCx {
            ops: LootOps {
                facts: ops.facts,
                reads: ops.reads,
                items: ops.items,
                dynamic: None,
                effects: &mut TradeEffects {
                    maps: ops.maps,
                    generation: &modifiers.generation,
                },
            },
            stream: random,
        };
        let candidate = ops.items.from_stack(stack);
        let mut visit = VisitStack::default();
        match apply_function(&modifiers.generation, id, candidate, &mut cx, &mut visit) {
            Ok(candidate) => {
                let mut stack = ops.items.into_stack(candidate);
                let cost = take_additional_cost(&mut stack);
                (!stack.is_empty()).then_some((stack, cost))
            }
            Err(error) => {
                log::error!("the trade {trade} was not offered: {error}");
                None
            }
        }
    }
}

/// The parameters every offer has, for a merchant at `origin`.
pub fn trade_facts(origin: [f64; 3]) -> LootFacts<'static> {
    LootFacts {
        set: ParamSet::default()
            .with(LootParam::Origin)
            .with(LootParam::AdditionalCostComponentAllowed),
        origin: Some(Vec3::new(origin[0], origin[1], origin[2])),
        this: None,
        interacting: None,
        target: None,
        attacker: None,
        direct_attacker: None,
        last_damage_player: None,
        damage: None,
        tool: None,
        tool_extra: None,
        explosion_radius: None,
        block: None,
        enchantment_level: None,
        enchantment_active: None,
        container: None,
        luck: 0.0,
    }
}

/// Offers with no level around them: a preview has the item tables, no merchant and no maps.
pub struct DetachedLoot<'a> {
    items: &'a Items,
    tags: TagGeneration,
    origin: [f64; 3],
    level: Identifier,
    clocks: ClockValues,
}

impl<'a> DetachedLoot<'a> {
    /// Binds the modifiers of `trades` over `items` when no load did.
    pub fn new(items: &'a Items, trades: &Trades, origin: [f64; 3]) -> Result<Self, BindError> {
        let sources = CatalogSources::of(items);
        trades.bind_modifiers(items.loot_generation(), &sources)?;
        let layout = ClockLayout::builtin();
        let totals: Arc<[i64]> = layout.ids().map(|_| 0).collect();
        Ok(Self {
            items,
            tags: sources.tag_generation(items),
            origin,
            level: Identifier::parse("minecraft:overworld").expect("a level id"),
            clocks: ClockValues::new(layout, totals).expect("the builtin clocks"),
        })
    }

    /// The next offers' place.
    pub fn move_to(&mut self, origin: [f64; 3]) {
        self.origin = origin;
    }
}

impl TradeLoot for DetachedLoot<'_> {
    fn lend(&self, run: &mut dyn FnMut(&TradeOperands<'_, '_>)) {
        let registries = ItemRegistries::bind(&self.tags);
        run(&TradeOperands {
            items: &ItemCaps::new(self.items, &registries),
            facts: &trade_facts(self.origin),
            reads: self,
            maps: None,
        });
    }
}

struct Air;

impl LootBlockDefinition for Air {
    fn id(&self) -> &Identifier {
        static AIR: std::sync::OnceLock<Identifier> = std::sync::OnceLock::new();
        AIR.get_or_init(|| Identifier::parse("minecraft:air").expect("a block id"))
    }

    fn property(&self, _name: &str) -> Option<BlockPropertyKind<'_>> {
        None
    }
}

impl LootLevelReads for DetachedLoot<'_> {
    fn level(&self) -> LevelFacts<'_> {
        LevelFacts {
            id: &self.level,
            game_time: 0,
            day_time: 0,
        }
    }

    fn clocks(&self) -> &ClockValues {
        &self.clocks
    }

    fn weather(&self) -> WeatherFacts {
        WeatherFacts::default()
    }

    fn block(&self, _at: BlockPos) -> BlockFacts<'_> {
        BlockFacts {
            block: BlockRow(0),
            properties: &[],
            definition: &Air,
            entity: None,
        }
    }

    fn biome_in(&self, _at: BlockPos, _set: HolderSetRef) -> bool {
        false
    }

    fn env(&self, _attr: EnvAttr, _at: Vec3) -> EnvValue {
        EnvValue::Bool(false)
    }

    fn storage(&self, _id: &Identifier) -> Option<&dyn LootNbtRead> {
        None
    }

    fn score(&self, _holder: &str, _objective: &str) -> Option<i32> {
        None
    }
}
