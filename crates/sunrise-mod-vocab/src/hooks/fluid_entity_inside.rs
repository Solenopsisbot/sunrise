//! The `fluid_entity_inside` hook and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// An entity's block sweep crossed the non-empty fluid state of a fluid this part is attached to (a mod's fluid `FluidState.entityInside`), and the part is told mid-sweep, after the parts of the block state that hosts the fluid. `fluid` is the id the mod declared the fluid with, for both its source and its flowing form, so one part answers every cell the fluid fills whatever block it shares the cell with. It runs inside the entity's move on the level random host (`&mut dyn LevelRandomHost`): it reads blocks and draws the level's random in vanilla's order, interleaved with the vanilla fluids and blocks the same walk visits. `event.apply` queues one of the five `InsideBlockEffectType`s into the same collector as `BlockPart::entity_inside`, so built-in effects, block parts and fluid parts share one ordered slot list; `event.run_before`/`event.run_after` queue owned callbacks around an effect slot. When the sweep flushes (`InsideBlockEffectApplier.StepBasedCollector.applyAndClear`), each callback is lent an `&mut InsideEntityView<'_>` over the swept entity and its live level, stopping as soon as the entity dies. Level writes (`set_block`, `destroy_block`) apply directly to the live level with no touched-block state-unchanged skip or sibling-write rollback, and `hurt_with_source` resolves optional source handles directly without exposing a `Taken` refusal. A panic in the part call drops its staged work; a panic in a queued callback leaves completed live writes in place unless an existing transaction journals them. Either panic disables that mod's `fluid_entity_inside` callback for the session, logs the mod's ID, and queues a client error toast. Other mods' callbacks and built-in effects continue while the entity is alive. Only a fluid a part listens for and only a non-empty cell fires it. Fires for mobs, items and projectiles on the shared walk inside their own tick or batch, at every cell whose fluid shape the move touched; players' own walk models the block contact only, so a player's fluid contact does not fire it yet. A mod world fluid is the only kind that reaches a part: vanilla water and lava have no fluid part.
    #[hook(
        side = "server",
        contract = "collect",
        out = "effects",
        scope = "fluid",
        key = "fluid",
        host = "level",
        target = "sunrise_gameplay_common::game::native_hooks::fluid_entity_inside::HitLevel<'_>::native_fluid_entity_inside",
        neoforge = "none (BaseFlowingFluid.entityInside is an override on the fluid; NeoForge adds no event or extension for it)"
    )]
    fn fluid_entity_inside(
        dimension: &str,
        entity: i32,
        kind: &str,
        fluid: &str,
        pos: BlockPos,
        effects: &mut InsideEffects,
    );
}
