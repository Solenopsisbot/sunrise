//! The `block_entity_update_tag` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `BlockEntity.getUpdateTag` (v3): receives `event.level` and the chunk-send read-only `&dyn Host` (level times, freeze state, `ConfigHost`, and load-owned keys); live-level reads refuse.
    #[hook(
        target = "sunrise_gameplay_common::game::native_hooks::block_entity_update_tag::NativeHookHost<'_>::native_block_entity_update_tag",
        receiver = "read",
        dispatch = "flat",
        side = "server",
        version = 3,
        contract = "replace",
        out = "tag",
        host = "read",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla BlockEntity.getUpdateTag; NeoForge adds no event or extension for it); IBlockEntityExtension.handleUpdateTag is the client half"
    )]
    fn block_entity_update_tag(
        pos: [i32; 3],
        entity: BlockEntityDataView<'_>,
        level: LevelRef,
        tag: &mut Option<Compound>,
    );
}
