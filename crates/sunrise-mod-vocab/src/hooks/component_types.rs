//! The `component_types` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Register namespaced NBT component types before content loads. Call
    /// [`ComponentTypesEvent::register`] with each [`crate::ComponentType`] (or explicit
    /// `namespace:path` via `.into()`, such as `"mymod:charge".into()`). Call
    /// [`crate::ComponentType::per_stack_instance_identity`] on a component type whose value is
    /// a per-stack instance identifier (ignored for stack merging, stripped from the new stack on
    /// partial split and slot clone, still synced to clients), and
    /// [`crate::ComponentType::ignore_swap_animation`] on one whose change while the item is held
    /// must leave the first-person hand in place instead of playing the re-equip animation.
    /// Invalid and duplicate IDs,
    /// including IDs already used by built-in components, are refused before the component
    /// registry freezes.
    #[hook(
        target = "sunrise_gameplay_common::game::native_hooks::base::native_component_types",
        receiver = "associated",
        dispatch = "flat",
        side = "both",
        contract = "collect",
        out = "types",
        answered_by = "mod",
        registration_append = "register",
        context = "registration",
        neoforge = "RegisterEvent",
        version = 5
    )]
    fn component_types(types: &mut Vec<Answered<ComponentType>>);
}
