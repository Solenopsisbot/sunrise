//! `Entity.spawnSprintParticle`: the block-dust crumb a runner throws back.
pub trait Hooks {
    /// The block under the runner's feet is asked on either logical side before
    /// `Entity.spawnSprintParticle` checks its render shape. Return `Flow::Cancel`
    /// to skip the crumb and its two entity-random draws. On the server the
    /// vanilla particle sink is inert. Use `level.with_random` for level-random
    /// draws. On the client, an explicit `entity.sprint_particles` from this
    /// callback draws the vanilla crumb without re-entering the hook.
    #[hook(
        side = "both",
        dispatch = "flat",
        contract = "cancel",
        out = "cancel",
        scope = "block",
        key = "state",
        target = "sunrise_gameplay_common::game::native_hooks::base::GameHooks::native_add_running_effects",
        neoforge = "IBlockExtension.addRunningEffects"
    )]
    fn add_running_effects(
        level: LevelRef,
        state: BlockState,
        pos: BlockPos,
        entity: EntityRef,
        cancel: &mut bool,
    );
}
