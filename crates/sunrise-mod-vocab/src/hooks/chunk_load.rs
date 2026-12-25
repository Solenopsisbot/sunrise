//! The `chunk_load` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `chunk` came into the world (NeoForge's `ChunkEvent.Load`): `new` when it
    /// was just generated, false when read from the save. `chunk.level()` is the
    /// dimension's handle and `chunk.pos()` its `[x, z]` in chunks, the same
    /// handle `LevelRef::chunk_ref` gives. A flat world's chunk that leaves
    /// before it's first lit isn't saved, so it's generated, and new, again; one
    /// generated as the players left is new when it next comes, unless the
    /// server restarts first, or the level closes for being empty, which drops
    /// its memory of what never saved. Its blocks and block entities are there,
    /// but its saved entities join afterwards and its light may not be ready:
    /// change the world from a later tick. The chunks around the spawn come
    /// before `server_started`. Not told of a chunk a client receives.
    /// A freshly generated chunk has no disk record, so `chunk_data_load` does
    /// not fire for it; this is the moment that knows it's new, and the host is
    /// a server host, so the chunk's own saved data can be written here
    /// (`AttachmentKey::set` on `Holder::Chunk(chunk.pos())`), through the
    /// ordinary write path. A save taken after it, including the one that
    /// unloads the chunk, keeps the write. The chunks already copied for this
    /// tick's save are the ones leaving in it: a write made here to one of them
    /// (a neighbour's block entity, say) is not in that copy, and is dropped
    /// with the chunk.
    /// Server-side.
    #[hook(
        target = "sunrise_gameplay::game::native_hooks::base::ServerGame<'_>::native_chunk_load",
        dispatch = "flat",
        side = "server",
        contract = "listen",
        neoforge = "ChunkEvent.Load",
        paper = "ChunkLoadEvent"
    )]
    fn chunk_load(chunk: ChunkRef, new: bool);
}
