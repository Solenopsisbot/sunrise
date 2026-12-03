//! The `fluid_entity_inside` hook and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Called once for each swept cell whose fluid shape the entity touches, after the block's
    /// parts at that cell. Both source and flowing states use the declared fluid id.
    /// Mobs, items, projectiles and players run this during their server walk. A locally
    /// controlled player also runs it on the predicting client. Remote players and replayed
    /// client ticks do not dispatch it.
    ///
    /// `LevelRandomSide::Server` lends the level's random stream. `LevelRandomSide::Client`
    /// lends the client's read-only level. Both sides collect effects in the same ordered
    /// slots as that sweep's block parts and built-ins. `run_before` and `run_after` receive
    /// the swept entity at flush time. Server callbacks can change its live level and deal
    /// damage. The client predicts local entity effects and leaves world writes and damage
    /// to the server.
    ///
    /// Flushing stops on death. A panic during collection drops the part's staged work and
    /// disables that mod's fluid hook for the session. The shared collector reports a panic
    /// in a queued callback under `entity_inside` and skips that mod's remaining queued
    /// callbacks. Completed live writes persist unless an existing transaction journals them.
    /// Other mods' callbacks and built-in effects continue while the entity is alive.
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
