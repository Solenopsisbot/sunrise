//! Stack-valued requests for the item particle types.
use super::particle_types::TypedParticleOptions;
use crate::{ItemStack, ParticleKey, ParticleOptions};
impl ParticleOptions {
    /// Vanilla `ItemParticleOption(type, stack)` for server delivery.
    /// The receiving client resolves the stack's ground model with seed 0,
    /// using the same path as `ClientHost::item_particle_options`.
    /// A send refuses unknown, invalid or oversized stacks and returns false.
    ///
    /// With a registered type's key (a `ParticleType<ItemStack>` bound with
    /// `ParticleProviders::register_special_item`), the stack is that type's value: `ty.options(stack)`
    /// and this constructor both carry it through the type's own stream codec, and the client draws
    /// it with vanilla's item-fragment particle under the registered key. A key with no registered
    /// type is refused instead of sending a particle without its stack.
    pub fn item_stack(ty: ParticleKey, stack: ItemStack) -> Self {
        let mut options = Self::simple(ty);
        options.item_stack = Some(stack);
        options
    }
}

/// Pair a registered type's slot with the stack vanilla's item-stack option carries.
// hidden: the game's conversion boundary turns vanilla's item-stack option into the registered value.
#[doc(hidden)]
pub fn item_stack_value(key: ParticleKey, stack: ItemStack) -> TypedParticleOptions {
    TypedParticleOptions::new(key, stack)
}

/// The stack a registered item-fragment type's value carries, when that is what the value is.
// hidden: the renderer reads the stack whose crumbs an item-fragment type draws.
#[doc(hidden)]
pub fn item_stack_of(value: &TypedParticleOptions) -> Option<ItemStack> {
    value.value::<ItemStack>().cloned()
}
