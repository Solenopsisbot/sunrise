//! Static, unsynced loot function, condition and slot-source map-codec registries.
use crate::{Identifier, ItemStack, LootParamsView, LootStackEditor, RandomSource, Tags};
use std::sync::Arc;
#[path = "loot_types/owned.rs"]
pub(crate) mod owned;

/// Facts, tags and the actual random of one active loot evaluation.
/// This borrow cannot be retained by a codec or bound rule. Reading parameters consumes no random.
pub trait LootTypeContext {
    /// Optional parameters, level facts, luck and the set-once queried table id.
    fn params(&self) -> LootParamsView<'_>;
    /// Authoritative merged tags of this evaluation.
    fn tags(&self) -> &dyn Tags;
    /// Every draw advances the evaluator's selected random, in call order.
    fn random(&mut self) -> &mut dyn RandomSource;
}

/// A map codec in `Registries.LOOT_FUNCTION_TYPE`, registered before data loads.
/// Decodes each resource JSON object once at load time into a bound [`ModLootFunction`] rule.
pub trait ModLootFunctionCodec: Send + Sync + 'static {
    /// Decode one inline loot function object once at load time, not roll time.
    /// Unknown fields are retained for this codec. A failure refuses the candidate generation.
    fn decode(&self, data: &serde_json::Value) -> Result<Arc<dyn ModLootFunction>, String>;
    /// Whether the engine evaluates the optional `condition` before this function's body.
    /// Defaults to `true` (vanilla `LootItemConditionalFunction`); return `false` for a direct
    /// function codec that owns `condition` itself.
    fn conditional(&self) -> bool {
        true
    }
}

/// A decoded, immutable loot function rule bound to one resource entry.
/// Shared between rolls; do not retain random state.
pub trait ModLootFunction: Send + Sync + 'static {
    /// Parameters this decoded rule reads (`LootContextUser.getReferencedContextParams`).
    /// Missing parameters warn at load and stay absent at runtime.
    fn referenced_context_params(&self) -> Vec<Identifier> {
        Vec::new()
    }
    /// Edit the current candidate stack in place. Signed, empty and over-max counts remain
    /// intact until splitting. Earlier valid edits and random draws are retained if a later
    /// write or the callback fails; a refused resource call is reported by type, never
    /// silently substituted.
    fn apply(
        &self,
        stack: &mut LootStackEditor<'_>,
        context: &mut dyn LootTypeContext,
    ) -> Result<(), String>;
}

/// A map codec in `Registries.LOOT_CONDITION_TYPE`, registered before data loads.
/// Decodes each predicate JSON object once at load time into a bound [`ModLootCondition`] rule.
pub trait ModLootConditionCodec: Send + Sync + 'static {
    /// Decode one loot condition object once at load time; failures refuse the candidate
    /// generation and leave the previous loot data active.
    fn decode(&self, data: &serde_json::Value) -> Result<Arc<dyn ModLootCondition>, String>;
}

/// A decoded, immutable loot condition rule bound to one resource entry.
/// Terms run in order and short-circuit; a skipped term draws no random.
pub trait ModLootCondition: Send + Sync + 'static {
    /// Parameters this decoded rule reads (`LootContextUser.getReferencedContextParams`).
    /// Absent parameters must be handled at runtime.
    fn referenced_context_params(&self) -> Vec<Identifier> {
        Vec::new()
    }
    /// Test this decoded rule using only its context's random source.
    fn test(&self, context: &mut dyn LootTypeContext) -> Result<bool, String>;
}

/// A map codec in `Registries.SLOT_SOURCE_TYPE`, registered before data loads.
/// Decodes each slot source JSON object once at load time into a bound [`ModSlotSource`].
/// The same registration serves loot tables, item modifiers, and execute reads.
pub trait ModSlotSourceCodec: Send + Sync + 'static {
    /// Decode one slot source object once at load/bind time, not resolve time.
    /// Unknown fields are retained for this codec. A failure refuses the candidate
    /// generation naming the type; previous loot data stays active.
    fn decode(&self, data: &serde_json::Value) -> Result<Arc<dyn ModSlotSource>, String>;
}

/// A decoded, immutable slot source bound to one resource entry.
/// Shared between rolls and commands; do not retain random state.
pub trait ModSlotSource: Send + Sync + 'static {
    /// Parameters this decoded source reads (`LootContextUser.getReferencedContextParams`).
    /// Missing parameters warn at load and stay absent at runtime.
    fn referenced_context_params(&self) -> Vec<Identifier> {
        Vec::new()
    }
    /// Answer the addressed stacks in stable order across calls so filter/limit
    /// composition stays deterministic. Empty means no stacks, not an error.
    /// Missing entity, position, or other context the source needs answers empty,
    /// not an error. Unknown network or storage answers empty.
    fn resolve(
        &self,
        context: &mut dyn SlotSourceContext,
    ) -> Result<Vec<Option<ItemStack>>, String>;
}

/// The entity or block whose slots a command reads (`LootContextParams.CONTAINER`).
// no wire: borrows the command's target for one resolve call.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum SlotSourceContainer<'a> {
    /// A targeted entity.
    #[non_exhaustive]
    Entity {
        /// Entity type id.
        kind: &'a str,
        /// Entity position.
        position: (f64, f64, f64),
    },
    /// A targeted container block, in the command's level.
    #[non_exhaustive]
    Block {
        /// Block position.
        position: [i32; 3],
    },
}

impl<'a> SlotSourceContainer<'a> {
    /// A targeted entity: its type id and position.
    pub const fn entity(kind: &'a str, position: (f64, f64, f64)) -> Self {
        Self::Entity { kind, position }
    }
    /// A targeted container block.
    pub const fn block(position: [i32; 3]) -> Self {
        Self::Block { position }
    }
}

/// Facts a bound slot source may read while resolving.
/// This borrow cannot be retained. A loot roll supplies loot params. A command
/// (`/item` reading a slot source) supplies the command source's entity and
/// position, and the entity or block it targets as the container.
pub trait SlotSourceContext {
    /// Loot parameters when this resolution is a loot roll; `None` for a command.
    fn params(&self) -> Option<LootParamsView<'_>>;
    /// Entity type id of `THIS_ENTITY`: the roll's, or the entity that runs the command.
    /// Missing answers empty at resolve.
    fn entity(&self) -> Option<&str>;
    /// `ORIGIN`: the roll's, or the command source's position. Missing answers empty at resolve.
    fn position(&self) -> Option<(f64, f64, f64)>;
    /// `CONTAINER`: what a command reads slots from; `None` for a loot roll.
    fn container(&self) -> Option<SlotSourceContainer<'_>>;
    /// Authoritative merged tags of this evaluation.
    fn tags(&self) -> &dyn Tags;
}
