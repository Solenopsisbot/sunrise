//! Per-block experience before enchantments.
pub trait Hooks {
    /// Experience before enchantments (NeoForge `IBlockExtension.getExpDrop` / `BlockState.getExpDrop`), lending `Level.getRandom` after item-drop positions and before enchantments; first answer replaces vanilla sampling, negative clamps to 0, an explicit `break_block` override bypasses it. A panic is contained: the part is disabled for the session, its answer is dropped and the draws it made stand.
    ///
    /// `block_entity` is the original break subject's resident handle, never a replacement. If the
    /// original was already removed (every player break) or was stored only in the chunk,
    /// `block_entity_data` lends its read-only payload, including `CustomName` but not identity or
    /// position, as `block_drops` does.
    #[notes = r##"### Experience from the level's random

`exp_drop` is NeoForge's `IBlockExtension.getExpDrop` (`BlockState.getExpDrop`) for a mod's block: the experience a break awards before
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
answers without drawing skips that one draw. A panic is contained: the part is disabled for the
session, its answer is dropped and the draws it made stand.

A player's break asks after the block is gone, so its block entity arrives as
`event.block_entity_data`, not as a handle. A part that pays by contents reads whichever is there:

```rust
fn exp_drop(&self, level: &dyn LevelHost, event: &mut ExpDropEvent<'_>) -> Option<i32> {
    let resident = event.block_entity.and_then(|entity| level.block_entity_data(entity));
    let data = resident.as_ref().or(event.block_entity_data)?;
    // ... pay for what `data` holds
}
```"##]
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
        block_entity_data: Option<&Compound>,
        breaker: Option<EntityRef>,
        tool: Option<&ItemStack>,
        random: &mut dyn RandomSource,
        experience: &mut Option<i32>,
    );
}
