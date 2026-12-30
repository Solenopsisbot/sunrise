mod loot_types;
pub use loot_types::{
    LootTypeContext, ModLootCondition, ModLootConditionCodec, ModLootFunction,
    ModLootFunctionCodec, ModSlotSource, ModSlotSourceCodec, SlotSourceContainer,
    SlotSourceContext,
};
mod __private {
    pub use crate::parts::{loot_type_declarations, slot_source_type_declarations};
}
