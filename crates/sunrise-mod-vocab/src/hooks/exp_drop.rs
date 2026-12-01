//! Per-block experience before enchantments.
pub trait Hooks {
    /// Experience before enchantments (`IBlockExtension.getExpDrop`). First answer
    /// replaces vanilla sampling; the global break_block event may override it.
    /// Negative answers are clamped to 0; positive values are awarded as given.
    /// `random` is the level's own stream (`Level.getRandom`) at the point vanilla samples the
    /// block's experience, so a part keeps Java's odds and every later draw of the break lands
    /// where a vanilla game's does: `random.next_int_bound(4)` is `Mth.nextInt(random, 0, 3)`.
    /// A part that does not draw leaves the stream untouched. A panic unwinds before the answer
    /// is applied, with the draws it made kept.
    #[notes = r##"### Experience from the level's random

`exp_drop` is vanilla's `BlockState.getExpDrop` for a mod's block: the experience a break awards before
the tool's `minecraft:block_experience` enchantments, and it draws from the level's random where
vanilla's own sample would. A part that samples, such as an ore whose experience is a range, keeps
Java's odds and its place in the tick's draws:

```rust
fn exp_drop(&self, _: &dyn LevelHost, event: &mut ExpDropEvent<'_>) -> Option<i32> {
    // Mth.nextInt(level.getRandom(), 3, 7)
    Some(event.random.next_int_between_inclusive(3, 7))
}
```

`event.random` is the level's live stream, not a fork: the part's draws and the game's own during
the call advance one sequence. The break's drop positions were drawn before the hook, and the
enchantments' draws come after it, as vanilla runs them, so a part that draws leaves every later draw
of the tick one place further, exactly as vanilla's block would. Answering `None` leaves the sample to
another attached part and then to vanilla. An answer replaces vanilla's own sample, so a part that
answers without drawing skips that one draw. A panic unwinds before the engine applies the answer;
the draws it made stand."##]
    #[hook(
        receiver = "read",
        side = "server",
        contract = "replace",
        out = "experience",
        scope = "block",
        key = "state",
        target = "sunrise_gameplay_common::game::native_hooks::exp_drop::GameLevel<'_>::native_exp_drop",
        neoforge = "IBlockExtension.getExpDrop",
        version = 3
    )]
    fn exp_drop(
        dimension: LevelDimension,
        pos: BlockPos,
        state: BlockState,
        block_entity: Option<BlockEntityRef>,
        breaker: Option<EntityRef>,
        tool: Option<&ItemStack>,
        random: &mut dyn RandomSource,
        experience: &mut Option<i32>,
    );
}
