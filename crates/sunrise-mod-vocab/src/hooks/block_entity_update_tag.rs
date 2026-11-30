//! The `block_entity_update_tag` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// What clients get of the block entity at `pos` when its `id` is
    /// yours (`BlockEntity.getUpdateTag`): set `tag` to it, read from
    /// `entity` alone. Asked on the server whenever a chunk holding it is
    /// sent and whenever its block changes, on the server thread; a client's copy of the block
    /// entity (made by `block_entity` there) merges it into its `nbt`.
    /// Leave it unset to send no tag of yours. A block change puts the one-shot fields of
    /// `BlockEntityView::set_client_update_fields` over it, and sends them alone when it is unset.
    ///
    /// `level` is the handle of the level the block entity is in, and `host` the read-only host
    /// of that moment: the send boundary runs below the game's own level host, so the host
    /// answers the level's identity and the values the pass holds of it —
    /// `level.in_place(host)`, `level.game_time(host)`, `level.day_time(host)` and
    /// `host.tick_rate_is_frozen()` — the load-owned item, block, effect and fluid keys and their
    /// canonical ids, so `stack.to_nbt(host)` and `key.id(host)` answer — and every read that
    /// needs the level's live host answers its typed refusal. The values are refreshed before
    /// every send pass, so they are the pass's, not the ones the chunk first went out with. The
    /// chunk encoder sends each level in its own pass, so `level` is that block entity's level,
    /// parked dimensions included; it is not always the dimension the owner stands in.
    /// Version 3 adds `level` and the read-only host.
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
