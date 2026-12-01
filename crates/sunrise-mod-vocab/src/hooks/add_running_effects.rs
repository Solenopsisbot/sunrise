//! `Entity.spawnSprintParticle`: the block-dust crumb a runner throws back.
pub trait Hooks {
    /// Asked on the client for the state under a runner's feet (`Entity.getOnPosLegacy`), before
    /// vanilla's `RenderShape.INVISIBLE` test, for every runner the client moves: its own player,
    /// the other players and the golems it sees, a rabbit's hop, and an explicit
    /// `EntityRef::sprint_particles`. Return `Flow::Cancel` to replace or omit the crumb, or
    /// `Flow::Continue` for the normal one, which a state with an invisible render shape still
    /// suppresses. `entity` is the runner; `random` is the client level's random, while vanilla's
    /// own crumb draws its offsets from the entity's. Client-only, which departs from NeoForge's
    /// `IBlockExtension.addRunningEffects` javadoc: vanilla's server call spawns nothing because
    /// `Level.addParticle` draws only on the client and Sunrise runs no sprint-particle step on the
    /// server. Calling `EntityRef::sprint_particles` from this callback draws vanilla's crumb
    /// without asking the parts again.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "cancel",
        scope = "block",
        key = "state",
        target = "sunrise_client_gameplay::game::native_hooks::block_particle_effects::ClientGame<'_>::native_add_running_effects",
        neoforge = "IBlockExtension.addRunningEffects"
    )]
    fn add_running_effects(
        level: LevelRef,
        state: BlockState,
        pos: BlockPos,
        entity: EntityRef,
        random: &mut dyn RandomSource,
        cancel: &mut bool,
    );
}
