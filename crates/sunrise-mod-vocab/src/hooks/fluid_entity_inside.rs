//! The `fluid_entity_inside` hook and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Called once per swept cell whose fluid shape the entity touches, after the cell's block parts, under the declared fluid id for source and flowing states alike. Runs during the server walk for mobs, items, arrows and other projectiles, and players, and on the predicting client for a locally controlled player (never for remote players or replayed client ticks). `LevelRandomSide::Server` lends the level random stream and `LevelRandomSide::Client` lends the read-only client level; both queue effects and `run_before`/`run_after` callbacks into the sweep's shared ordered `InsideEffects` collector, where server callbacks may change the live level and deal damage while the client predicts local entity effects. Flushing stops on death; a panic during collection, a queued callback, or capture disposal is reported under `fluid_entity_inside`, disables only that mod's `fluid_entity_inside` hook for the session, and skips that mod's remaining queued `fluid_entity_inside` callbacks while leaving its `entity_inside` callbacks and other mods' work active. Completed live writes persist unless an existing transaction journals them.
    #[hook(
        side = "both",
        version = 2,
        contract = "collect",
        out = "effects",
        scope = "fluid",
        key = "fluid",
        host = "level_random_side",
        target = "sunrise_gameplay_common::game::native_hooks::fluid_entity_inside::FluidInsideLevel<'_>::native_fluid_entity_inside",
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
