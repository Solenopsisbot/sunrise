//! The `set_removed` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The live block entity instance at `pos` has left its level for good.
    ///
    /// `block_entity` is the handle of the departing *instance*: the one
    /// [`BlockEntitiesHost::block_entity`](crate::BlockEntitiesHost::block_entity) gave
    /// while it was resident, equal by equality to it and to any copy you kept. A fresh
    /// instance at the same position later gets a new handle, so a map keyed by the old
    /// one never mistakes the newcomer for it. `kind` is the type it was declared as.
    ///
    /// It fires once per instance, when the instance goes and is not put back, on an
    /// authoritative server: a block replaced by another one (with or without the update
    /// flag that suppresses `pre_remove_side_effects`), and an explicit
    /// `BlockEntityRef::remove` that leaves the block as it is. It does not fire when the
    /// chunk unloads, where vanilla does call `setRemoved` (use `on_chunk_unloaded`), when the world closes, or when a
    /// transaction that removed it is rolled back. Retire what your mod keeps for the
    /// instance here.
    #[notes = r#"### When a block entity instance is removed

`set_removed` is vanilla's `BlockEntity.setRemoved`, the point at which an instance has left the level and can never
come back: `LevelChunk.removeBlockEntity` (a block replaced by another, with or without flag 256) and an explicit
`BlockEntityRef::remove` (`Level.removeBlockEntity`) that leaves the block as it is. NeoForge patches the same method
to invalidate capabilities; it has no event or extension for it.

`event.block_entity` is the departing instance's handle, equal to the one `host.block_entity` returned while it was
resident, so a map keyed by it retires the entry that belongs to that instance and no other. The old instance's data is
already out of the level when the callback runs: reads and writes through the handle (`block_entity_data`,
`block_entity_position`, attachments, item slots) find nothing and answer `None`, `Stale` or an empty result. Do not
look the block entity up again at `event.pos` either, since a replacement can stand there already or soon after; the
event carries what identifies the instance, and the mod keeps the rest. `event.pos` is where it stood and `event.kind`
the type it was declared as, which is also how the Part was selected.

The two removal paths share this one moment: a replaced block (ordinary, and a write under the flag that suppresses
`preRemoveSideEffects`), and `BlockEntityRef::remove`. Removing an instance more than once removes it once, so its Part
hears one notice. A removal inside a transaction is told at the root commit, once the removal holds; an abort puts the
instance back with no notice. Nothing is told for a chunk that unloads (`on_chunk_unloaded` keeps that moment for a
copy that leaves the level with its chunk), for a level or world closing (`level_unload`, `server_stopping`,
`server_stopped`), or for a vanilla block entity, which has no Parts.

Chunk unload is the one difference from vanilla to plan for: `LevelChunk.clearAllBlockEntities` calls `setRemoved` on
every block entity of the unloading chunk, and Sunrise does not fire `set_removed` there. A mod that relies on vanilla's
call to drop per-instance state has to do it in `on_chunk_unloaded` as well.

The host is the level's: it reads the level, lends its random stream and its attachments. Removing a mod block entity
whose type has no Part subscribed costs one type check and calls nothing; another type's Part is not called."#]
    #[hook(
        dispatch = "flat",
        side = "server",
        contract = "listen",
        scope = "block_entity",
        key = "kind",
        target = "sunrise_gameplay_common::game::native_hooks::set_removed::GameLevel<'_>::native_set_removed",
        neoforge = "none (vanilla BlockEntity.setRemoved, which NeoForge patches to invalidate capabilities; it adds no event or extension for the moment)"
    )]
    fn set_removed(kind: mod_api::BlockEntityTypeKey, pos: BlockPos, block_entity: BlockEntityRef);
}
