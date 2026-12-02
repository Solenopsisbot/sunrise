//! Custom NBT data component type registrations (`Hooks::component_types`).

/// A custom NBT data component type registered by a mod in [`crate::Hooks::component_types`].
///
/// Use [`ComponentType::new`] (or `id.into()`) for an ordinary component type,
/// [`ComponentType::per_stack_instance_identity`] when the component carries a per-stack
/// instance identifier that must not prevent stacking or duplicate across split/clone copies, and
/// [`ComponentType::ignore_swap_animation`] when a change to its value must leave the held item in
/// place instead of lowering and raising the first-person hand.
#[derive(Clone, Debug, PartialEq, Eq, sunrise_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct ComponentType {
    /// Explicit `namespace:path` component ID (such as `"mymod:charge"`).
    pub id: String,
    /// Opt-in per-stack instance identity semantics:
    /// - **Stacking:** ignored by stack-merging equality (`ItemStack.isSameItemSameComponents`),
    ///   so a stack carrying this component merges with an otherwise identical stack with or
    ///   without one; damage and ordinary component differences still prevent merging.
    /// - **Copying:** preserved on whole-stack moves, ordinary copies, saves and network round
    ///   trips, and stripped only from the newly created stack on a partial split
    ///   (`ItemStack.split`) or creative middle-click clone (`Slot.safeClone`).
    /// - **Sync:** still compared by container slot listeners, remote slots, equipment change
    ///   sync and hashed-stack verification so an ID assigned without a count change reaches
    ///   the client.
    pub per_stack_instance_identity: bool,
    /// Opt-in swap-animation opt-out (`DataComponentType.Builder.ignoreSwapAnimation`): a stack
    /// whose value for this component changed while the hand holds it is replaced in place, with
    /// no re-equip animation, exactly as `minecraft:damage` changes already are. The comparison is
    /// `ItemStack.matchesIgnoringComponents`, so the stack still re-equips when its count, item or
    /// any other component differs, and an `ItemPart` answering
    /// `should_cause_reequip_animation` still has the last word.
    pub ignore_swap_animation: bool,
}

impl ComponentType {
    /// Create an ordinary custom component type registration for `id`.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            per_stack_instance_identity: false,
            ignore_swap_animation: false,
        }
    }

    /// Mark this component type as a per-stack instance identity.
    pub fn per_stack_instance_identity(mut self) -> Self {
        self.per_stack_instance_identity = true;
        self
    }

    /// Leave the held item in place when only this component's value changes.
    pub fn ignore_swap_animation(mut self) -> Self {
        self.ignore_swap_animation = true;
        self
    }
}

impl From<String> for ComponentType {
    fn from(id: String) -> Self {
        Self::new(id)
    }
}

impl From<&str> for ComponentType {
    fn from(id: &str) -> Self {
        Self::new(id)
    }
}
