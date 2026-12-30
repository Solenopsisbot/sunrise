//! Direct, owner-scoped adapters for the loot and slot-source map-codec registries.
use super::api_values::loot_values::{LootParamRows, loot_params, loot_stack_editor};
#[cfg(test)]
#[path = "loot_types/tests.rs"]
mod tests;
use mod_api::{
    BlockKey, DamageTypeKey, FluidKey, Identifier, ItemKey, ItemStack, ModLootCondition,
    ModLootConditionCodec, ModLootFunction, ModLootFunctionCodec, ModSlotSource,
    ModSlotSourceCodec, SlotSourceContainer, SlotSourceContext, TagKey, TagMembers, Tags,
};
use std::sync::Arc;
use sunrise_core::fast_hash::FxHashMap;
use sunrise_world::loot::{
    self,
    access::{
        LootError, LootParam, LootRegisteredCondition, LootRegisteredFunction,
        LootRegisteredSlotSource, RegisteredCall, RegisteredSlotCopy, SlotSourceCall,
    },
    bind::{DecodedRule, LootRegistry},
    types::{InvalidBound, RollRandom},
};
use sunrise_world::rows::{RegistryRows, RowRegistry, TagMembership};

fn codecs_from(
    functions: Vec<(String, Arc<dyn ModLootFunctionCodec>)>,
    conditions: Vec<(String, Arc<dyn ModLootConditionCodec>)>,
    slot_sources: Vec<(String, Arc<dyn ModSlotSourceCodec>)>,
) -> Codecs {
    Codecs {
        functions: functions
            .into_iter()
            .filter(|(id, _)| !loot::types::is_vanilla_function(id))
            .collect(),
        conditions: conditions
            .into_iter()
            .filter(|(id, _)| {
                !loot::types::is_vanilla_condition(id)
                    && !matches!(
                        id.as_str(),
                        "neoforge:loot_table_id" | "neoforge:can_item_perform_ability"
                    )
            })
            .collect(),
        slot_sources: slot_sources
            .into_iter()
            .filter(|(id, _)| loot::kinds::SlotSourceKind::from_id(id).is_none())
            .collect(),
    }
}

fn codecs() -> Codecs {
    let (functions, conditions) = mod_api::__private::loot_type_declarations();
    codecs_from(
        functions,
        conditions,
        mod_api::__private::slot_source_type_declarations(),
    )
}

/// The same codec table for a K-P1 `LootGeneration::bind`, whose rules run over loot facts and the selected stream.
pub fn registry() -> Arc<dyn LootRegistry> {
    Arc::new(codecs())
}

/// Returns `None` when no non-vanilla mod loot codecs are registered, avoiding map and `Arc` allocations.
pub fn optional_registry() -> Option<Arc<dyn LootRegistry>> {
    let (functions, conditions) = mod_api::__private::loot_type_declarations();
    let slot_sources = mod_api::__private::slot_source_type_declarations();
    if functions.is_empty() && conditions.is_empty() && slot_sources.is_empty() {
        return None;
    }
    let codecs = codecs_from(functions, conditions, slot_sources);
    if codecs.functions.is_empty() && codecs.conditions.is_empty() && codecs.slot_sources.is_empty()
    {
        return None;
    }
    Some(Arc::new(codecs))
}

struct Codecs {
    functions: FxHashMap<String, Arc<dyn ModLootFunctionCodec>>, // LOOKUP
    conditions: FxHashMap<String, Arc<dyn ModLootConditionCodec>>, // LOOKUP
    slot_sources: FxHashMap<String, Arc<dyn ModSlotSourceCodec>>, // LOOKUP
}
impl Codecs {
    fn contains(&self, kind: &str, function: bool) -> bool {
        if function {
            self.functions.contains_key(kind)
        } else {
            self.conditions.contains_key(kind)
        }
    }
    fn conditional(&self, kind: &str) -> bool {
        self.functions
            .get(kind)
            .is_none_or(|codec| codec.conditional())
    }
    fn function(
        &self,
        kind: &str,
        data: &serde_json::Value,
    ) -> Result<Arc<dyn ModLootFunction>, String> {
        let codec = self
            .functions
            .get(kind)
            .ok_or_else(|| format!("unknown loot function type {kind}"))?;
        codec.decode(data)
    }
    fn condition(
        &self,
        kind: &str,
        data: &serde_json::Value,
    ) -> Result<Arc<dyn ModLootCondition>, String> {
        let codec = self
            .conditions
            .get(kind)
            .ok_or_else(|| format!("unknown loot condition type {kind}"))?;
        codec.decode(data)
    }
    fn slot_source(
        &self,
        kind: &str,
        data: &serde_json::Value,
    ) -> Result<Arc<dyn ModSlotSource>, String> {
        let codec = self
            .slot_sources
            .get(kind)
            .ok_or_else(|| format!("unknown slot source type {kind}"))?;
        codec.decode(data)
    }
}
impl LootRegistry for Codecs {
    fn contains(&self, kind: &str, function: bool) -> bool {
        Codecs::contains(self, kind, function)
    }
    fn conditional(&self, kind: &str) -> bool {
        Codecs::conditional(self, kind)
    }
    fn decode_function(
        &self,
        kind: &str,
        data: &serde_json::Value,
    ) -> Result<DecodedRule<dyn LootRegisteredFunction>, String> {
        let rule = self.function(kind, data)?;
        let params = rule.referenced_context_params();
        known_params(&params)?;
        Ok(DecodedRule {
            rule: Arc::new(FactsFunction { rule }),
            referenced_params: referenced(&params),
        })
    }
    fn decode_condition(
        &self,
        kind: &str,
        data: &serde_json::Value,
    ) -> Result<DecodedRule<dyn LootRegisteredCondition>, String> {
        let rule = self.condition(kind, data)?;
        let params = rule.referenced_context_params();
        known_params(&params)?;
        Ok(DecodedRule {
            rule: Arc::new(FactsCondition { rule }),
            referenced_params: referenced(&params),
        })
    }
    fn contains_slot_source(&self, kind: &str) -> bool {
        self.slot_sources.contains_key(kind)
    }
    fn decode_slot_source(
        &self,
        kind: &str,
        data: &serde_json::Value,
    ) -> Result<DecodedRule<dyn LootRegisteredSlotSource>, String> {
        let rule = self.slot_source(kind, data)?;
        let params = rule.referenced_context_params();
        known_params(&params)?;
        Ok(DecodedRule {
            rule: Arc::new(FactsSlotSource { rule }),
            referenced_params: referenced(&params),
        })
    }
}

/// A registered slot source run over K-P1 facts.
/// Loot rolls use this bridge; execute reads the same decode path through [`resolve_registered_slot_source`].
struct FactsSlotSource {
    rule: Arc<dyn ModSlotSource>,
}
impl LootRegisteredSlotSource for FactsSlotSource {
    fn provide(
        &self,
        call: SlotSourceCall<'_>,
    ) -> Result<Vec<Option<RegisteredSlotCopy>>, LootError> {
        let parts = LootParamRows::new(call.facts, call.rows, call.reads)?;
        let mut context = SlotFactsContext {
            parts: &parts,
            facts: call.facts,
            rows: call.rows,
            tags: RowTags(call.rows),
        };
        let stacks = self
            .rule
            .resolve(&mut context)
            .map_err(LootError::Registered)?;
        stacks
            .into_iter()
            .map(|slot| slot.map(slot_copy).transpose())
            .collect()
    }
}

fn slot_copy(stack: ItemStack) -> Result<RegisteredSlotCopy, LootError> {
    let item = mod_api::__private::item_key_id(stack.item())
        .ok_or_else(|| LootError::Registered("slot source named an unknown item".into()))?;
    let count = i32::try_from(stack.count()).map_err(|_| {
        LootError::Registered(format!(
            "slot source count {} does not fit a signed stack count",
            stack.count()
        ))
    })?;
    let damage = i32::try_from(stack.damage()).map_err(|_| {
        LootError::Registered(format!(
            "slot source damage {} does not fit a signed damage value",
            stack.damage()
        ))
    })?;
    let mut components = stack.components().map(|patch| patch.as_nbt().clone());
    if stack.damage_component() == Some(0) {
        // An explicit zero overrides the item's own damage; a plain 0 inherits it.
        components.get_or_insert_default().insert(
            sunrise_core::nbt::JavaString::from("minecraft:damage"),
            sunrise_core::nbt::Tag::Int(0),
        );
    }
    Ok(RegisteredSlotCopy {
        item: item.to_owned(),
        count,
        damage,
        components,
    })
}

/// Decode and resolve a registered slot source for a command read.
/// `None` means the type is not registered. Decode, resolve and count errors name the type.
/// `entity` and `position` are the command source's and `container` is the target, as
/// vanilla's item commands bind them. Commands have no loot params. Command tags are unavailable until the command side lends a live snapshot.
pub fn resolve_registered_slot_source(
    kind: &str,
    data: &serde_json::Value,
    entity: Option<&str>,
    position: (f64, f64, f64),
    container: SlotSourceContainer<'_>,
) -> Result<Option<Vec<Option<RegisteredSlotCopy>>>, String> {
    let canonical = Identifier::parse(kind)
        .map(|id| id.to_string())
        .unwrap_or_else(|_| kind.to_owned());
    let codecs = codecs();
    if !codecs.contains_slot_source(&canonical) {
        return Ok(None);
    }
    let rule = codecs
        .slot_source(&canonical, data)
        .map_err(|reason| format!("slot source type {canonical}: {reason}"))?;
    known_params(&rule.referenced_context_params())
        .map_err(|reason| format!("slot source type {canonical}: {reason}"))?;
    let mut context = CommandSlotContext {
        entity,
        position,
        container,
        tags: UnavailableTags,
    };
    let stacks = rule
        .resolve(&mut context)
        .map_err(|reason| format!("slot source type {canonical}: {reason}"))?;
    stacks
        .into_iter()
        .map(|slot| {
            slot.map(slot_copy)
                .transpose()
                .map_err(|error| format!("slot source type {canonical}: {error}"))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

struct CommandSlotContext<'a> {
    entity: Option<&'a str>,
    position: (f64, f64, f64),
    container: SlotSourceContainer<'a>,
    tags: UnavailableTags,
}
impl SlotSourceContext for CommandSlotContext<'_> {
    fn params(&self) -> Option<mod_api::LootParamsView<'_>> {
        None
    }
    fn entity(&self) -> Option<&str> {
        self.entity
    }
    fn position(&self) -> Option<(f64, f64, f64)> {
        Some(self.position)
    }
    fn container(&self) -> Option<SlotSourceContainer<'_>> {
        Some(self.container)
    }
    fn tags(&self) -> &dyn Tags {
        &self.tags
    }
}

/// Honest unavailable tags for execute: keys resolve, membership is unknown, lists are unavailable.
struct UnavailableTags;
impl Tags for UnavailableTags {
    fn key(&self, id: &Identifier) -> Option<TagKey> {
        mod_api::__private::tag_key(id)
    }
    fn is_in_tag(&self, _item: ItemKey, _tag: TagKey<ItemKey>) -> Option<bool> {
        None
    }
    fn item_tags(&self, _item: ItemKey) -> Option<Vec<Identifier>> {
        None
    }
    fn item_tag_names(&self) -> Option<Vec<Identifier>> {
        None
    }
    fn block_in_tag(&self, _block: BlockKey, _tag: TagKey<BlockKey>) -> Option<bool> {
        None
    }
    fn fluid_in_tag(&self, _fluid: FluidKey, _tag: TagKey<FluidKey>) -> Option<bool> {
        None
    }
    fn items(&self, _tag: TagKey<ItemKey>) -> TagMembers<ItemKey> {
        TagMembers::Unavailable
    }
    fn fluids(&self, _tag: TagKey<FluidKey>) -> TagMembers<FluidKey> {
        TagMembers::Unavailable
    }
    fn blocks(&self, _tag: TagKey<BlockKey>) -> TagMembers<BlockKey> {
        TagMembers::Unavailable
    }
}

struct SlotFactsContext<'c> {
    parts: &'c LootParamRows<'c>,
    facts: &'c loot::access::LootFacts<'c>,
    rows: &'c dyn loot::access::LootRegistries,
    tags: RowTags<'c>,
}
impl SlotSourceContext for SlotFactsContext<'_> {
    fn params(&self) -> Option<mod_api::LootParamsView<'_>> {
        Some(loot_params(self.parts))
    }
    fn entity(&self) -> Option<&str> {
        let this = self.facts.this.as_ref()?;
        self.rows
            .id_of(sunrise_world::rows::RowRegistry::ENTITY_TYPE, this.row.0)
            .map(Identifier::as_str)
    }
    fn position(&self) -> Option<(f64, f64, f64)> {
        self.facts
            .origin
            .map(|origin| (origin.x, origin.y, origin.z))
    }
    fn container(&self) -> Option<SlotSourceContainer<'_>> {
        None
    }
    fn tags(&self) -> &dyn Tags {
        &self.tags
    }
}

fn referenced(params: &[Identifier]) -> Vec<String> {
    params.iter().map(ToString::to_string).collect()
}

/// A name that is no loot context parameter refuses the rule at decode.
fn known_params(params: &[Identifier]) -> Result<(), String> {
    match params
        .iter()
        .find(|param| LootParam::from_id(param.as_str()).is_none())
    {
        Some(param) => Err(format!("references unknown loot context parameter {param}")),
        None => Ok(()),
    }
}

/// A registered function run over K-P1 facts.
struct FactsFunction {
    rule: Arc<dyn ModLootFunction>,
}
impl LootRegisteredFunction for FactsFunction {
    fn apply(
        &self,
        call: RegisteredCall<'_>,
        stack: &mut dyn loot::LootStackEditAccess,
    ) -> Result<(), LootError> {
        let parts = LootParamRows::new(call.facts, call.rows, call.reads)?;
        let mut editor = loot_stack_editor(stack);
        let mut context = FactsContext::new(&parts, call.rows, call.stream);
        let result = self.rule.apply(&mut editor, &mut context);
        context.finish(result)
    }
}

/// A registered condition run over K-P1 facts.
struct FactsCondition {
    rule: Arc<dyn ModLootCondition>,
}
impl LootRegisteredCondition for FactsCondition {
    fn test(&self, call: RegisteredCall<'_>) -> Result<bool, LootError> {
        let parts = LootParamRows::new(call.facts, call.rows, call.reads)?;
        let mut context = FactsContext::new(&parts, call.rows, call.stream);
        let result = self.rule.test(&mut context);
        context.finish(result)
    }
}

struct FactsContext<'c> {
    parts: &'c LootParamRows<'c>,
    random: &'c mut dyn RollRandom,
    tags: RowTags<'c>,
    invalid: Option<InvalidBound>,
}
impl<'c> FactsContext<'c> {
    fn new(
        parts: &'c LootParamRows<'c>,
        rows: &'c dyn RegistryRows,
        random: &'c mut dyn RollRandom,
    ) -> Self {
        Self {
            parts,
            random,
            tags: RowTags(rows),
            invalid: None,
        }
    }
    /// A draw with a bound vanilla's `nextInt` rejects fails the roll with that bound error, whatever the rule returned.
    fn finish<T>(self, result: Result<T, String>) -> Result<T, LootError> {
        match self.invalid {
            Some(error) => Err(LootError::Bound(error)),
            None => result.map_err(LootError::Registered),
        }
    }
}
impl mod_api::LootTypeContext for FactsContext<'_> {
    fn params(&self) -> mod_api::LootParamsView<'_> {
        loot_params(self.parts)
    }
    fn tags(&self) -> &dyn mod_api::Tags {
        &self.tags
    }
    fn random(&mut self) -> &mut dyn mod_api::RandomSource {
        self
    }
}
impl mod_api::RandomSource for FactsContext<'_> {
    fn next_int(&mut self) -> i32 {
        self.random.next_int()
    }
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        self.random.next_int_bound(bound).unwrap_or_else(|error| {
            self.invalid.get_or_insert(error);
            0
        })
    }
    fn next_long(&mut self) -> i64 {
        self.random.next_long()
    }
    fn next_float(&mut self) -> f32 {
        self.random.next_float()
    }
    fn next_double(&mut self) -> f64 {
        self.random.next_double()
    }
    fn next_boolean(&mut self) -> bool {
        self.random.next_boolean()
    }
    fn next_gaussian(&mut self) -> f64 {
        self.random.next_gaussian()
    }
}

/// Tag membership answered by the generation's rows; fluid lists stay unavailable because rows hold no fluid registry.
struct RowTags<'c>(&'c dyn RegistryRows);
impl RowTags<'_> {
    fn members<K, T>(
        &self,
        registry: RowRegistry,
        tag: TagKey<T>,
        mut key: impl FnMut(&str) -> Option<K>,
    ) -> TagMembers<K> {
        mod_api::__private::with_tag_name(tag.untyped(), |name| {
            let Some(tag) = name.and_then(|name| Identifier::parse(name).ok()) else {
                return TagMembers::Unavailable;
            };
            match self.0.tag_members(registry, &tag) {
                TagMembership::Unavailable => TagMembers::Unavailable,
                TagMembership::Missing => TagMembers::Missing,
                TagMembership::Members(ids) => ids
                    .iter()
                    .map(|id| key(id.as_str()))
                    .collect::<Option<Vec<_>>>()
                    .map_or(TagMembers::Unavailable, TagMembers::Members),
            }
        })
    }

    fn member<K>(&self, registry: RowRegistry, id: Option<&str>, tag: TagKey<K>) -> Option<bool> {
        let id = Identifier::parse(id?).ok()?;
        let row = self.0.row(registry, &id)?;
        mod_api::__private::with_tag_name(tag.untyped(), |name| {
            let tag = Identifier::parse(name?).ok()?;
            Some(self.0.has_tag(registry, &tag, row))
        })
    }
}
impl Tags for RowTags<'_> {
    fn key(&self, id: &Identifier) -> Option<TagKey> {
        mod_api::__private::tag_key(id)
    }
    fn is_in_tag(&self, item: ItemKey, tag: TagKey<ItemKey>) -> Option<bool> {
        self.member(
            RowRegistry::ITEM,
            mod_api::__private::item_key_id(item),
            tag,
        )
    }
    fn damage_type_in_tag(&self, damage_type: &str, tag: TagKey<DamageTypeKey>) -> Option<bool> {
        self.member(RowRegistry::DAMAGE_TYPE, Some(damage_type), tag)
    }
    fn item_tags(&self, _item: ItemKey) -> Option<Vec<Identifier>> {
        None
    }
    fn item_tag_names(&self) -> Option<Vec<Identifier>> {
        None
    }
    fn block_in_tag(&self, block: BlockKey, tag: TagKey<BlockKey>) -> Option<bool> {
        self.member(
            RowRegistry::BLOCK,
            mod_api::__private::block_key_id(block),
            tag,
        )
    }
    fn fluid_in_tag(&self, _fluid: FluidKey, _tag: TagKey<FluidKey>) -> Option<bool> {
        None
    }
    fn items(&self, tag: TagKey<ItemKey>) -> TagMembers<ItemKey> {
        self.members(RowRegistry::ITEM, tag, mod_api::__private::item_key)
    }
    fn fluids(&self, _tag: TagKey<FluidKey>) -> TagMembers<FluidKey> {
        TagMembers::Unavailable
    }
    fn blocks(&self, tag: TagKey<BlockKey>) -> TagMembers<BlockKey> {
        self.members(RowRegistry::BLOCK, tag, mod_api::__private::block_key)
    }
    fn damage_types(&self, tag: TagKey<DamageTypeKey>) -> TagMembers<Identifier> {
        self.members(RowRegistry::DAMAGE_TYPE, tag, |id| {
            Identifier::parse(id).ok()
        })
    }
}

#[cfg(test)]
mod registered_facts_tests {
    use mod_api::{
        Hooks, Identifier, LootStackEditor, LootTypeContext, ModEntry, ModLootCondition,
        ModLootConditionCodec, ModLootFunction, ModLootFunctionCodec, Registrar,
        RegistrationContext,
    };
    use serde_json::json;
    use std::sync::Arc;
    use sunrise_core::{
        equipment_slot::EquipmentSlot,
        geometry::Vec3,
        nbt::Tag,
        position::BlockPos,
        random::{LegacyRandom, RandomSource},
    };
    use sunrise_game_data::tags::{RegistrySource, TagGeneration, TagSources};
    use sunrise_items::{
        items::{ItemStack, Items},
        loot_caps::{ItemCaps, ItemRegistries},
    };
    use sunrise_world::loot::{
        LootExplorationView, LootStackAccess, LootToolAccess,
        access::{
            BlockFacts, BlockPropertyKind, ClockLayout, ClockValues, DamageFacts, EffectFacts,
            EntityFlagFacts, EntityKindFacts, EnvAttr, EnvValue, HolderSetRef, LevelFacts,
            LootBlockDefinition, LootEffects, LootEffectsRead, LootEntityFacts, LootEntityReads,
            LootError, LootFacts, LootLevelReads, LootNbtRead, LootOps, LootParam, LootSlotSource,
            LootStreams, MapId, MapSpec, ParamSet, SlotRange, WeatherFacts,
        },
        bind::{GenerationSources, LootGeneration, LootRegistry, NamedFamily, NamedValues},
        eval::roll_root,
        kinds::RegistryKind,
    };
    use sunrise_world::rows::{BlockRow, DamageTypeRow, EntityTypeRow, RegistryRows, RowRegistry};

    const ENTITIES: [&str; 6] = [
        "test:victim",
        "test:mount",
        "test:hunter",
        "test:arrow",
        "test:player",
        "test:visitor",
    ];
    const DAMAGES: [&str; 1] = ["test:spear"];
    const ITEMS: [&str; 1] = ["minecraft:stick"];

    fn ids(names: &[&str]) -> Vec<Identifier> {
        names
            .iter()
            .map(|name| Identifier::parse(name).unwrap())
            .collect()
    }

    /// The production binding: rows given entry by entry, ids answered back by the same generation.
    fn generation() -> TagGeneration {
        let rows = [
            (RowRegistry::ENTITY_TYPE, &ENTITIES[..]),
            (RowRegistry::DAMAGE_TYPE, &DAMAGES[..]),
            (RowRegistry::ITEM, &ITEMS[..]),
        ]
        .into_iter()
        .flat_map(|(registry, names)| {
            names
                .iter()
                .enumerate()
                .map(move |(row, name)| (registry, *name, row as u32))
        });
        let source = |names: &[&str]| RegistrySource {
            ids: ids(names),
            tags: Vec::new(),
        };
        TagGeneration::bind_with_rows(
            rows,
            &TagSources {
                entity_type: source(&ENTITIES),
                damage_type: source(&DAMAGES),
                item: source(&ITEMS),
                ..TagSources::default()
            },
        )
    }

    struct Sources<'a> {
        rows: &'a TagGeneration,
        rules: Arc<dyn LootRegistry>,
    }
    impl GenerationSources for Sources<'_> {
        fn rows(&self) -> &dyn RegistryRows {
            self.rows
        }
        fn has_entry(&self, _registry: RegistryKind, _id: &Identifier) -> bool {
            false
        }
        fn has_tag(&self, _registry: RegistryKind, _tag: &Identifier) -> bool {
            false
        }
        fn has_row_tag(&self, _registry: RowRegistry, _tag: &Identifier) -> bool {
            false
        }
        fn has_param_set(&self, _id: &Identifier) -> bool {
            false
        }
        fn registered(&self) -> Option<&dyn LootRegistry> {
            Some(&*self.rules)
        }
    }

    struct TestStack {
        item: String,
        count: i32,
    }
    impl LootToolAccess for TestStack {
        fn item_id(&self) -> &str {
            &self.item
        }
        fn enchantment_at(&self, _index: usize) -> Option<(&str, i32)> {
            None
        }
    }
    impl LootStackAccess for TestStack {
        fn count(&self) -> i32 {
            self.count
        }
        fn damage(&self) -> i32 {
            0
        }
        fn map(&self) -> bool {
            false
        }
        fn components(&self) -> &[(String, Option<Tag>)] {
            &[]
        }
        fn enchantments(&self) -> &[(String, i32)] {
            &[]
        }
        fn potion(&self) -> Option<&str> {
            None
        }
        fn stew_effects(&self) -> &[(String, i32)] {
            &[]
        }
        fn ominous_amplifier(&self) -> Option<i32> {
            None
        }
        fn exploration(&self) -> Option<LootExplorationView<'_>> {
            None
        }
        fn names(&self) -> &[(String, serde_json::Value)] {
            &[]
        }
    }

    fn stack(item: &str, count: i32) -> TestStack {
        TestStack {
            item: item.to_owned(),
            count,
        }
    }

    struct NoBlock(Identifier);
    impl LootBlockDefinition for NoBlock {
        fn id(&self) -> &Identifier {
            &self.0
        }
        fn property(&self, _name: &str) -> Option<BlockPropertyKind<'_>> {
            None
        }
    }

    struct Reads {
        clocks: ClockValues,
        level: Identifier,
        block: NoBlock,
    }
    impl Reads {
        fn new() -> Self {
            let layout = ClockLayout::builtin();
            let totals: Arc<[i64]> = layout.ids().map(|_| 0).collect();
            Self {
                clocks: ClockValues::new(layout, totals).unwrap(),
                level: Identifier::parse("test:level").unwrap(),
                block: NoBlock(Identifier::parse("minecraft:air").unwrap()),
            }
        }
    }
    impl LootLevelReads for Reads {
        fn level(&self) -> LevelFacts<'_> {
            LevelFacts {
                id: &self.level,
                game_time: 17,
                day_time: -3,
            }
        }
        fn clocks(&self) -> &ClockValues {
            &self.clocks
        }
        fn weather(&self) -> WeatherFacts {
            WeatherFacts {
                raining: true,
                thundering: false,
            }
        }
        fn block(&self, _at: BlockPos) -> BlockFacts<'_> {
            BlockFacts {
                block: BlockRow(0),
                properties: &[],
                definition: &self.block,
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

    struct NoEffects;
    impl LootEffects for NoEffects {
        fn nearest_structure(
            &mut self,
            _tag: HolderSetRef,
            _from: BlockPos,
            _radius: i32,
            _skip_known: bool,
        ) -> Option<BlockPos> {
            None
        }
        fn create_map(&mut self, _spec: MapSpec) -> Result<MapId, LootError> {
            Err(LootError::Effect("no maps".into()))
        }
    }

    struct Quiet;
    impl LootEffectsRead for Quiet {
        fn effect(&self, _id: &Identifier) -> Option<EffectFacts> {
            None
        }
    }
    impl LootSlotSource for Quiet {
        fn stack(&self, _slot: i32) -> Option<&dyn LootStackAccess> {
            None
        }
    }

    /// One entity's owner-side reads: its type-specific facts, held item and mount.
    struct Beast {
        row: EntityTypeRow,
        flags: EntityFlagFacts,
        kind: EntityKindFacts<'static>,
        mainhand: Option<TestStack>,
        mount: Option<Box<Beast>>,
    }
    impl Beast {
        fn new(row: u32) -> Self {
            Self {
                row: EntityTypeRow(row),
                flags: EntityFlagFacts::default(),
                kind: EntityKindFacts {
                    living: true,
                    ..EntityKindFacts::default()
                },
                mainhand: None,
                mount: None,
            }
        }
        fn facts(&self) -> LootEntityFacts<'_> {
            LootEntityFacts {
                row: self.row,
                uuid: [0; 4],
                pos: Vec3::new(0.0, 0.0, 0.0),
                flags: self.flags,
                lazy: self,
            }
        }
    }
    impl LootEntityReads for Beast {
        fn kind_facts(&self) -> EntityKindFacts<'_> {
            self.kind
        }
        fn equipment(&self, slot: EquipmentSlot) -> Option<&dyn LootStackAccess> {
            if slot != EquipmentSlot::MainHand {
                return None;
            }
            self.mainhand
                .as_ref()
                .map(|held| held as &dyn LootStackAccess)
        }
        fn effects(&self) -> &dyn LootEffectsRead {
            &Quiet
        }
        fn vehicle(&self) -> Option<LootEntityFacts<'_>> {
            self.mount.as_deref().map(Beast::facts)
        }
        fn passenger(&self) -> Option<LootEntityFacts<'_>> {
            None
        }
        fn targeted(&self) -> Option<LootEntityFacts<'_>> {
            None
        }
        fn nbt(&self) -> Option<&dyn LootNbtRead> {
            None
        }
        fn slots(&self, _range: SlotRange) -> &dyn LootSlotSource {
            &Quiet
        }
        fn team(&self) -> Option<&str> {
            None
        }
        fn score(&self, _objective: &str) -> Option<i32> {
            None
        }
    }

    /// A killed sheep on a mount, hit by a hunter's arrow, with a player and a visitor in the roll.
    struct Scene {
        victim: Beast,
        hunter: Beast,
        arrow: Beast,
        player: Beast,
        visitor: Beast,
    }
    impl Scene {
        fn new() -> Self {
            let mut victim = Beast::new(0);
            victim.flags.on_fire = true;
            victim.kind.sheep = Some(("red", true));
            victim.mainhand = Some(stack("minecraft:stick", 3));
            victim.mount = Some(Box::new(Beast::new(1)));
            Self {
                victim,
                hunter: Beast::new(2),
                arrow: Beast::new(3),
                player: Beast::new(4),
                visitor: Beast::new(5),
            }
        }
        fn facts(&self, damage_row: u32) -> LootFacts<'_> {
            let set = [
                LootParam::ThisEntity,
                LootParam::LastDamagePlayer,
                LootParam::InteractingEntity,
                LootParam::DamageSource,
                LootParam::Origin,
            ]
            .into_iter()
            .fold(ParamSet::default(), ParamSet::with);
            LootFacts {
                set,
                origin: Some(Vec3::new(1.0, 2.0, 3.0)),
                this: Some(self.victim.facts()),
                interacting: Some(self.visitor.facts()),
                attacker: None,
                direct_attacker: None,
                last_damage_player: Some(self.player.facts()),
                damage: Some(DamageFacts {
                    row: DamageTypeRow(damage_row),
                    direct: Some(self.arrow.facts()),
                    causing: Some(self.hunter.facts()),
                    source_pos: None,
                }),
                tool: None,
                explosion_radius: None,
                block: None,
                enchantment_level: None,
                luck: 1.5,
                target: None,
                tool_extra: None,
                enchantment_active: None,
                container: None,
            }
        }
    }

    const PARAMS: [&str; 5] = [
        "minecraft:this_entity",
        "minecraft:damage_source",
        "minecraft:last_damage_player",
        "minecraft:interacting_entity",
        "minecraft:origin",
    ];

    /// The mod's rules: the condition reads every projected operand, the function draws from the roll's stream.
    #[derive(Clone, Copy)]
    struct Rules;
    #[mod_api::__subscriptions]
    impl Hooks for Rules {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            r.register_loot_function_type(&Identifier::parse("proof:read").unwrap(), Rules);
            r.register_loot_condition_type(&Identifier::parse("proof:spear_hit").unwrap(), Rules);
        }
    }
    impl ModLootFunctionCodec for Rules {
        fn decode(&self, _: &serde_json::Value) -> Result<Arc<dyn ModLootFunction>, String> {
            Ok(Arc::new(Rules))
        }
    }
    impl ModLootConditionCodec for Rules {
        fn decode(&self, _: &serde_json::Value) -> Result<Arc<dyn ModLootCondition>, String> {
            Ok(Arc::new(Rules))
        }
    }
    fn declared() -> Vec<Identifier> {
        PARAMS
            .iter()
            .map(|param| Identifier::parse(param).unwrap())
            .collect()
    }
    impl ModLootCondition for Rules {
        fn referenced_context_params(&self) -> Vec<Identifier> {
            declared()
        }
        fn test(&self, context: &mut dyn LootTypeContext) -> Result<bool, String> {
            let params = context.params();
            let (Some(victim), Some(damage)) = (params.entity(), params.damage()) else {
                return Ok(false);
            };
            let (Some(mount), Some(source), Some(direct), Some(level)) = (
                victim.vehicle(),
                damage.source(),
                damage.direct(),
                params.level(),
            ) else {
                return Ok(false);
            };
            Ok(victim.kind() == "test:victim"
                && victim.living()
                && victim.on_fire()
                && !victim.baby()
                && victim.sheep() == Some(("red", true))
                && victim.equipment_iter().next().map(|(slot, _)| slot) == Some("mainhand")
                && mount.kind() == "test:mount"
                && damage.kind() == "test:spear"
                && source.kind() == "test:hunter"
                && direct.kind() == "test:arrow"
                && params.last_damage_player().map(|player| player.kind()) == Some("test:player")
                && params.interacting_entity().map(|entity| entity.kind()) == Some("test:visitor")
                && params.origin() == Some([1.0, 2.0, 3.0])
                && params.luck() == 1.5
                && (level.dimension(), level.game_time(), level.day_time())
                    == ("test:level", 17, -3)
                && level.raining()
                && !level.thundering())
        }
    }
    impl ModLootFunction for Rules {
        fn referenced_context_params(&self) -> Vec<Identifier> {
            declared()
        }
        fn apply(
            &self,
            stack: &mut LootStackEditor<'_>,
            context: &mut dyn LootTypeContext,
        ) -> Result<(), String> {
            let held = context
                .params()
                .entity()
                .and_then(|victim| victim.equipment("mainhand"))
                .map(|held| held.count())
                .ok_or("the victim holds nothing")?;
            let draw = context.random().next_int_bound(1000);
            stack.set_count(draw + held);
            Ok(())
        }
    }

    fn table() -> serde_json::Value {
        json!({"pools": [{
            "rolls": 1,
            "entries": [{
                "type": "minecraft:item",
                "name": "minecraft:stick",
                "modifier": [{"type": "proof:read", "condition": {"type": "proof:spear_hit"}}]
            }]
        }]})
    }

    /// Binds the mod rules through `registry()` and rolls the root on a `Given` stream seeded with 5, with the mod installed.
    fn roll(facts: &LootFacts<'_>) -> (Result<Vec<ItemStack>, LootError>, LegacyRandom) {
        let mut out = None;
        mod_platform::testing::with_mods(
            vec![ModEntry::new("proof", Box::new(Rules))].into(),
            || {
                mod_platform::__private::part_tests::install_parts_fixture(
                    mod_api::__private::mods(),
                )
                .unwrap();
                let generation = generation();
                let registries = ItemRegistries::bind(&generation);
                let items = Items::for_tests(Default::default());
                let caps = ItemCaps::new(&items, &registries);
                let id = Identifier::parse("proof:table").unwrap();
                let mut named = NamedValues::default();
                named.insert(NamedFamily::Table, &id, table());
                let loot = LootGeneration::bind(
                    &named,
                    &Sources {
                        rows: &generation,
                        rules: super::registry(),
                    },
                )
                .unwrap();
                let reads = Reads::new();
                let mut effects = NoEffects;
                let mut random = LegacyRandom::new(5);
                let rolled = roll_root(
                    &loot,
                    loot.table_id(&id).unwrap(),
                    LootStreams::Given(&mut random),
                    LootOps {
                        facts,
                        reads: &reads,
                        items: &caps,
                        dynamic: None,
                        effects: &mut effects,
                    },
                )
                .map(|root| root.stacks);
                out = Some((rolled, random));
            },
        );
        out.unwrap()
    }

    /// The total stick count, whatever the real item table splits the roll into.
    fn counted(stacks: Vec<ItemStack>) -> i32 {
        assert!(stacks.iter().all(|stack| &*stack.item == "minecraft:stick"));
        stacks.iter().map(|stack| stack.count as i32).sum()
    }

    #[test]
    fn registered_rules_read_entity_damage_and_level_and_draw_from_the_selected_stream() {
        let scene = Scene::new();
        let (rolled, mut random) = roll(&scene.facts(0));
        let mut reference = LegacyRandom::new(5);
        let draw = RandomSource::next_int_bound(&mut reference, 1000).unwrap();
        assert_eq!(counted(rolled.unwrap()), draw + 3);
        assert_eq!(
            RandomSource::next_long(&mut random),
            RandomSource::next_long(&mut reference)
        );
    }

    #[test]
    fn a_registered_condition_sees_an_absent_entity_as_absent_and_draws_nothing() {
        let scene = Scene::new();
        let mut facts = scene.facts(0);
        facts.this = None;
        let (rolled, mut random) = roll(&facts);
        assert_eq!(counted(rolled.unwrap()), 1);
        assert_eq!(
            RandomSource::next_long(&mut random),
            RandomSource::next_long(&mut LegacyRandom::new(5))
        );
    }

    #[test]
    fn a_damage_row_with_no_id_refuses_the_roll_before_the_rule_runs() {
        let scene = Scene::new();
        let (rolled, mut random) = roll(&scene.facts(99));
        assert!(matches!(
            rolled,
            Err(LootError::Registered(ref message)) if message.contains("has no id")
        ));
        assert_eq!(
            RandomSource::next_long(&mut random),
            RandomSource::next_long(&mut LegacyRandom::new(5))
        );
    }
}

#[cfg(test)]
mod slot_source_bridge_tests {
    use super::*;
    use mod_api::{
        Hooks, Identifier, ItemStack, ModEntry, ModSlotSource, ModSlotSourceCodec, Registrar,
        RegistrationContext, SlotSourceContainer, SlotSourceContext,
    };
    use serde_json::json;
    use std::sync::Arc;
    use sunrise_core::{geometry::Vec3, position::BlockPos, random::LegacyRandom};
    use sunrise_game_data::tags::{RegistrySource, TagGeneration, TagSources};
    use sunrise_items::{
        items::Items,
        loot_caps::{ItemCaps, ItemRegistries},
    };
    use sunrise_world::loot::{
        access::{
            BlockFacts, BlockPropertyKind, ClockLayout, ClockValues, EnvAttr, EnvValue,
            HolderSetRef, LevelFacts, LootBlockDefinition, LootEffects, LootEntityFacts,
            LootEntityReads, LootError, LootFacts, LootLevelReads, LootOps, LootStreams, MapId,
            MapSpec, ParamSet, SlotSourceCall, WeatherFacts,
        },
        bind::{GenerationSources, LootGeneration, LootRegistry, NamedFamily, NamedValues},
        eval::roll_root,
        kinds::RegistryKind,
    };
    use sunrise_world::rows::{BlockRow, RegistryRows, RowRegistry};

    struct NetworkCodec;
    struct NetworkSource {
        network: String,
    }
    impl ModSlotSourceCodec for NetworkCodec {
        fn decode(&self, data: &serde_json::Value) -> Result<Arc<dyn ModSlotSource>, String> {
            let network = data["network"]
                .as_str()
                .ok_or_else(|| "missing network".to_owned())?
                .to_owned();
            Ok(Arc::new(NetworkSource { network }))
        }
    }
    impl ModSlotSource for NetworkSource {
        fn resolve(
            &self,
            context: &mut dyn SlotSourceContext,
        ) -> Result<Vec<Option<ItemStack>>, String> {
            if context.entity().is_none() || context.position().is_none() {
                return Ok(Vec::new());
            }
            let key = mod_api::__private::item_key("minecraft:stick")
                .ok_or_else(|| "stick is not resolved".to_owned())?;
            if self.network == "huge" {
                let count = (i32::MAX as u32).saturating_add(1);
                return Ok(vec![ItemStack::new(key, count)]);
            }
            if self.network == "patched" {
                let mut stack = ItemStack::new(key, 2).ok_or_else(|| "stick stack".to_owned())?;
                let mut data = sunrise_core::nbt::Compound::new();
                data.insert(
                    sunrise_core::nbt::JavaString::from("probe"),
                    sunrise_core::nbt::Tag::Int(1),
                );
                let mut patch = sunrise_core::nbt::Compound::new();
                patch.insert(
                    sunrise_core::nbt::JavaString::from("minecraft:custom_data"),
                    sunrise_core::nbt::Tag::Compound(data),
                );
                stack
                    .set_components(patch)
                    .map_err(|error| format!("custom_data: {error:?}"))?;
                return Ok(vec![Some(stack)]);
            }
            if self.network == "container" {
                return Ok(match context.container() {
                    Some(SlotSourceContainer::Block {
                        position: [4, 5, 6],
                        ..
                    }) if context.params().is_none()
                        && context.entity() == Some("test:machine")
                        && context.position() == Some((1.0, 2.0, 3.0)) =>
                    {
                        vec![None]
                    }
                    _ => Vec::new(),
                });
            }
            if self.network != "main" {
                return Ok(Vec::new());
            }
            // The empty test item table has no stick prototype, so the stacks
            // carry their max stack size or the loot splitter caps them at one.
            let stick = |count| {
                let mut stack =
                    ItemStack::new(key, count).ok_or_else(|| "stick stack".to_owned())?;
                let mut patch = sunrise_core::nbt::Compound::new();
                patch.insert(
                    sunrise_core::nbt::JavaString::from("minecraft:max_stack_size"),
                    sunrise_core::nbt::Tag::Int(64),
                );
                stack
                    .set_components(patch)
                    .map_err(|error| format!("max_stack_size: {error:?}"))?;
                Ok::<_, String>(Some(stack))
            };
            Ok(vec![stick(2)?, None, stick(1)?])
        }
    }
    #[mod_api::__subscriptions]
    impl Hooks for NetworkCodec {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            r.item_key("minecraft:stick");
            r.register_slot_source_type(
                &Identifier::parse("example:network_slot").unwrap(),
                NetworkCodec,
            );
        }
    }

    struct NoBlock(Identifier);
    impl LootBlockDefinition for NoBlock {
        fn id(&self) -> &Identifier {
            &self.0
        }
        fn property(&self, _: &str) -> Option<BlockPropertyKind<'_>> {
            None
        }
    }
    struct Reads {
        clocks: ClockValues,
        level: Identifier,
        block: NoBlock,
    }
    impl Reads {
        fn new() -> Self {
            let layout = ClockLayout::builtin();
            let totals: Arc<[i64]> = layout.ids().map(|_| 0).collect();
            Self {
                clocks: ClockValues::new(layout, totals).unwrap(),
                level: Identifier::parse("test:level").unwrap(),
                block: NoBlock(Identifier::parse("minecraft:air").unwrap()),
            }
        }
    }
    impl LootLevelReads for Reads {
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
            WeatherFacts {
                raining: false,
                thundering: false,
            }
        }
        fn block(&self, _: BlockPos) -> BlockFacts<'_> {
            BlockFacts {
                block: BlockRow(0),
                properties: &[],
                definition: &self.block,
                entity: None,
            }
        }
        fn biome_in(&self, _: BlockPos, _: HolderSetRef) -> bool {
            false
        }
        fn env(&self, _: EnvAttr, _: Vec3) -> EnvValue {
            EnvValue::Bool(false)
        }
        fn storage(&self, _: &Identifier) -> Option<&dyn sunrise_world::loot::access::LootNbtRead> {
            None
        }
        fn score(&self, _: &str, _: &str) -> Option<i32> {
            None
        }
    }
    struct NoEffects;
    impl LootEffects for NoEffects {
        fn nearest_structure(
            &mut self,
            _: HolderSetRef,
            _: BlockPos,
            _: i32,
            _: bool,
        ) -> Option<BlockPos> {
            None
        }
        fn create_map(&mut self, _: MapSpec) -> Result<MapId, LootError> {
            Err(LootError::Effect("no maps".into()))
        }
    }
    struct Beast;
    impl LootEntityReads for Beast {
        fn kind_facts(&self) -> sunrise_world::loot::access::EntityKindFacts<'_> {
            Default::default()
        }
        fn equipment(
            &self,
            _: sunrise_core::equipment_slot::EquipmentSlot,
        ) -> Option<&dyn sunrise_world::loot::LootStackAccess> {
            None
        }
        fn effects(&self) -> &dyn sunrise_world::loot::access::LootEffectsRead {
            &Quiet
        }
        fn vehicle(&self) -> Option<LootEntityFacts<'_>> {
            None
        }
        fn passenger(&self) -> Option<LootEntityFacts<'_>> {
            None
        }
        fn targeted(&self) -> Option<LootEntityFacts<'_>> {
            None
        }
        fn nbt(&self) -> Option<&dyn sunrise_world::loot::access::LootNbtRead> {
            None
        }
        fn slots(
            &self,
            _: sunrise_world::loot::access::SlotRange,
        ) -> &dyn sunrise_world::loot::access::LootSlotSource {
            &Quiet
        }
        fn team(&self) -> Option<&str> {
            None
        }
        fn score(&self, _: &str) -> Option<i32> {
            None
        }
    }
    struct Quiet;
    impl sunrise_world::loot::access::LootEffectsRead for Quiet {
        fn effect(&self, _: &Identifier) -> Option<sunrise_world::loot::access::EffectFacts> {
            None
        }
    }
    impl sunrise_world::loot::access::LootSlotSource for Quiet {
        fn stack(&self, _: i32) -> Option<&dyn sunrise_world::loot::LootStackAccess> {
            None
        }
    }

    fn ids(names: &[&str]) -> Vec<Identifier> {
        names
            .iter()
            .map(|name| Identifier::parse(name).unwrap())
            .collect()
    }
    fn generation() -> TagGeneration {
        let entities = ["test:machine"];
        let items = ["minecraft:stick"];
        let rows = [
            (RowRegistry::ENTITY_TYPE, &entities[..]),
            (RowRegistry::ITEM, &items[..]),
        ]
        .into_iter()
        .flat_map(|(registry, names)| {
            names
                .iter()
                .enumerate()
                .map(move |(row, name)| (registry, *name, row as u32))
        });
        let source = |names: &[&str]| RegistrySource {
            ids: ids(names),
            tags: Vec::new(),
        };
        TagGeneration::bind_with_rows(
            rows,
            &TagSources {
                entity_type: source(&entities),
                item: source(&items),
                ..TagSources::default()
            },
        )
    }
    struct Sources<'a> {
        rows: &'a TagGeneration,
        rules: Arc<dyn LootRegistry>,
    }
    impl GenerationSources for Sources<'_> {
        fn rows(&self) -> &dyn RegistryRows {
            self.rows
        }
        fn has_entry(&self, _: RegistryKind, _: &Identifier) -> bool {
            false
        }
        fn has_tag(&self, _: RegistryKind, _: &Identifier) -> bool {
            false
        }
        fn has_row_tag(&self, _: RowRegistry, _: &Identifier) -> bool {
            false
        }
        fn has_param_set(&self, _: &Identifier) -> bool {
            false
        }
        fn registered(&self) -> Option<&dyn LootRegistry> {
            Some(&*self.rules)
        }
    }

    fn facts<'a>(beast: &'a Beast, present: bool) -> LootFacts<'a> {
        LootFacts {
            set: ParamSet::default(),
            origin: present.then_some(Vec3::new(1.0, 2.0, 3.0)),
            this: present.then_some(LootEntityFacts {
                row: sunrise_world::rows::EntityTypeRow(0),
                uuid: [0; 4],
                pos: Vec3::new(1.0, 2.0, 3.0),
                flags: Default::default(),
                lazy: beast,
            }),
            interacting: None,
            attacker: None,
            direct_attacker: None,
            last_damage_player: None,
            damage: None,
            tool: None,
            explosion_radius: None,
            block: None,
            enchantment_level: None,
            luck: 0.0,
            target: None,
            tool_extra: None,
            enchantment_active: None,
            container: None,
        }
    }

    fn with_network<R>(f: impl FnOnce() -> R) -> R {
        let mut out = None;
        mod_platform::testing::with_mods(
            vec![ModEntry::new("example", Box::new(NetworkCodec))].into(),
            || {
                mod_platform::__private::part_tests::install_parts_fixture(
                    mod_api::__private::mods(),
                )
                .unwrap();
                mod_api::__private::resolve_items(["minecraft:stick"]).unwrap();
                out = Some(f());
            },
        );
        out.unwrap()
    }

    fn copies(network: &str, present: bool) -> Vec<Option<(String, i32)>> {
        let decoded = registry()
            .decode_slot_source(
                "example:network_slot",
                &json!({"type":"example:network_slot","network":network}),
            )
            .unwrap();
        let generation = generation();
        let registries = ItemRegistries::bind(&generation);
        let reads = Reads::new();
        let beast = Beast;
        let facts = facts(&beast, present);
        decoded
            .rule
            .provide(SlotSourceCall {
                facts: &facts,
                rows: &registries,
                reads: &reads,
            })
            .unwrap()
            .into_iter()
            .map(|slot| slot.map(|copy| (copy.item, copy.count)))
            .collect()
    }

    #[test]
    fn a_registered_slot_source_decodes_and_resolves_in_stable_order_twice() {
        with_network(|| {
            let first = copies("main", true);
            let second = copies("main", true);
            assert_eq!(
                first,
                vec![
                    Some(("minecraft:stick".into(), 2)),
                    None,
                    Some(("minecraft:stick".into(), 1)),
                ]
            );
            assert_eq!(first, second);
        });
    }

    #[test]
    fn missing_slot_source_context_and_unknown_network_answer_empty() {
        with_network(|| {
            assert!(copies("main", false).is_empty());
            assert!(copies("missing", true).is_empty());
        });
    }

    #[test]
    fn nested_limit_keeps_registered_slot_source_order() {
        with_network(|| {
            let generation = generation();
            let registries = ItemRegistries::bind(&generation);
            let items = Items::for_tests(Default::default());
            let caps = ItemCaps::new(&items, &registries);
            let id = Identifier::parse("example:table").unwrap();
            let mut named = NamedValues::default();
            named.insert(
                NamedFamily::Table,
                &id,
                json!({"pools":[{"rolls":1,"entries":[{
                    "type":"minecraft:slots",
                    "slot_source":{
                        "type":"minecraft:limit_slots",
                        "limit":2,
                        "slot_source":{"type":"example:network_slot","network":"main"}
                    }
                }]}]}),
            );
            let loot = LootGeneration::bind(
                &named,
                &Sources {
                    rows: &generation,
                    rules: registry(),
                },
            )
            .unwrap();
            let reads = Reads::new();
            let mut effects = NoEffects;
            let mut random = LegacyRandom::new(1);
            let beast = Beast;
            let facts = facts(&beast, true);
            let stacks = roll_root(
                &loot,
                loot.table_id(&id).unwrap(),
                LootStreams::Given(&mut random),
                LootOps {
                    facts: &facts,
                    reads: &reads,
                    items: &caps,
                    dynamic: None,
                    effects: &mut effects,
                },
            )
            .unwrap()
            .stacks;
            let counts: Vec<u32> = stacks.iter().map(|stack| stack.count).collect();
            assert_eq!(counts, vec![2]);
        });
    }

    #[test]
    fn unknown_slot_source_type_refuses_bind_naming_the_type() {
        with_network(|| {
            let generation = generation();
            let mut named = NamedValues::default();
            named.insert(
                NamedFamily::SlotSource,
                &Identifier::parse("example:missing").unwrap(),
                json!({"type":"example:missing"}),
            );
            let err = LootGeneration::bind(
                &named,
                &Sources {
                    rows: &generation,
                    rules: registry(),
                },
            )
            .err()
            .expect("unknown slot source type should refuse bind");
            let text = err.to_string();
            assert!(text.contains("example:missing"), "{text}");
        });
    }

    #[test]
    fn decode_error_refuses_naming_the_slot_source_type() {
        with_network(|| {
            let err = registry()
                .decode_slot_source(
                    "example:network_slot",
                    &json!({"type":"example:network_slot"}),
                )
                .err()
                .expect("decode error should refuse naming the slot source type");
            assert!(
                err.contains("missing network") || err.contains("example"),
                "{err}"
            );
        });
    }

    #[test]
    fn a_registered_copy_keeps_the_component_patch_on_the_candidate() {
        with_network(|| {
            let copies = registry()
                .decode_slot_source(
                    "example:network_slot",
                    &json!({"type":"example:network_slot","network":"patched"}),
                )
                .unwrap();
            let generation = generation();
            let registries = ItemRegistries::bind(&generation);
            let reads = Reads::new();
            let beast = Beast;
            let facts = facts(&beast, true);
            let provided = copies
                .rule
                .provide(SlotSourceCall {
                    facts: &facts,
                    rows: &registries,
                    reads: &reads,
                })
                .unwrap();
            let copy = provided[0].as_ref().expect("patched stack");
            let patch = copy.components.as_ref().expect("component patch");
            assert!(
                patch.get_str("minecraft:custom_data").is_some(),
                "{patch:?}"
            );
            let items = Items::for_tests(Default::default());
            let caps = ItemCaps::new(&items, &registries);
            let candidate = sunrise_world::loot::access::LootItems::from_slot_copy(&caps, copy)
                .expect("candidate");
            assert!(
                sunrise_world::loot::LootStackAccess::components(&candidate)
                    .iter()
                    .any(|(id, _)| id == "minecraft:custom_data"),
                "{:?}",
                sunrise_world::loot::LootStackAccess::components(&candidate)
            );
        });
    }

    #[test]
    fn a_slot_copy_keeps_an_explicit_zero_damage() {
        with_network(|| {
            let key = mod_api::__private::item_key("minecraft:stick").unwrap();
            let plain = super::slot_copy(ItemStack::new(key, 1).unwrap()).unwrap();
            assert_eq!(plain.components, None);
            let mut stack = ItemStack::new(key, 1).unwrap();
            stack
                .set_components(sunrise_core::nbt::Compound::from([(
                    "minecraft:damage".into(),
                    sunrise_core::nbt::Tag::Int(0),
                )]))
                .unwrap();
            let copy = super::slot_copy(stack).unwrap();
            assert_eq!(
                copy.components
                    .as_ref()
                    .and_then(|patch| patch.get_str("minecraft:damage")),
                Some(&sunrise_core::nbt::Tag::Int(0))
            );
        });
    }

    #[test]
    fn a_slot_source_count_above_i32_max_refuses_instead_of_wrapping() {
        with_network(|| {
            let decoded = registry()
                .decode_slot_source(
                    "example:network_slot",
                    &json!({"type":"example:network_slot","network":"huge"}),
                )
                .unwrap();
            let generation = generation();
            let registries = ItemRegistries::bind(&generation);
            let reads = Reads::new();
            let beast = Beast;
            let facts = facts(&beast, true);
            let err = decoded
                .rule
                .provide(SlotSourceCall {
                    facts: &facts,
                    rows: &registries,
                    reads: &reads,
                })
                .expect_err("count above i32::MAX should refuse");
            let text = err.to_string();
            assert!(text.contains("count"), "{text}");
        });
    }

    const TARGET: SlotSourceContainer<'static> = SlotSourceContainer::block([4, 5, 6]);

    #[test]
    fn a_command_target_is_the_container_and_a_loot_roll_has_none() {
        with_network(|| {
            let slots = resolve_registered_slot_source(
                "example:network_slot",
                &json!({"type":"example:network_slot","network":"container"}),
                Some("test:machine"),
                (1.0, 2.0, 3.0),
                TARGET,
            )
            .unwrap()
            .expect("registered");
            assert_eq!(slots, vec![None]);
            assert!(copies("container", true).is_empty());
        });
    }

    #[test]
    fn command_resolve_runs_decode_keeps_order_and_names_errors() {
        with_network(|| {
            let data = json!({"type":"example:network_slot","network":"main"});
            let first = resolve_registered_slot_source(
                "example:network_slot",
                &data,
                Some("test:machine"),
                (1.0, 2.0, 3.0),
                TARGET,
            )
            .unwrap()
            .expect("registered");
            let second = resolve_registered_slot_source(
                "example:network_slot",
                &data,
                Some("test:machine"),
                (1.0, 2.0, 3.0),
                TARGET,
            )
            .unwrap()
            .expect("registered");
            assert_eq!(
                first
                    .iter()
                    .map(|slot| slot.as_ref().map(|copy| (copy.item.as_str(), copy.count)))
                    .collect::<Vec<_>>(),
                vec![
                    Some(("minecraft:stick", 2)),
                    None,
                    Some(("minecraft:stick", 1)),
                ]
            );
            assert_eq!(first, second);
            let patched = resolve_registered_slot_source(
                "example:network_slot",
                &json!({"type":"example:network_slot","network":"patched"}),
                Some("test:machine"),
                (1.0, 2.0, 3.0),
                TARGET,
            )
            .unwrap()
            .expect("registered");
            assert!(
                patched[0]
                    .as_ref()
                    .and_then(|copy| copy.components.as_ref())
                    .is_some_and(|patch| patch.get_str("minecraft:custom_data").is_some())
            );
            let decode = resolve_registered_slot_source(
                "example:network_slot",
                &json!({"type":"example:network_slot"}),
                Some("test:machine"),
                (1.0, 2.0, 3.0),
                TARGET,
            )
            .expect_err("missing network");
            assert!(decode.contains("example:network_slot"), "{decode}");
            assert_eq!(
                resolve_registered_slot_source(
                    "example:missing",
                    &json!({"type":"example:missing"}),
                    Some("test:machine"),
                    (1.0, 2.0, 3.0),
                    TARGET,
                )
                .unwrap(),
                None
            );
        });
    }
}
