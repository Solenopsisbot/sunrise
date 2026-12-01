//! The `is_valid_spawn` hook: declaration the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `BlockState.isValidSpawn`: may a mob of `entity_type` spawn on top of the block `state`
    /// at `pos`? Asked by `SpawnPlacements.isSpawnPositionOk` for a type that stands on the
    /// ground, for the block under the spawn position, wherever vanilla asks it: natural
    /// spawning (for the type the selected spawn list names), chunk-generation packs, patrols,
    /// village sieges, the custom spawners (wandering traders, cats), zombie reinforcements,
    /// and the nether portal's zombified piglin. `spawnable` arrives with the answer the block
    /// already declares (`BlockProperties::spawn_rule`'s `Default`, `Always`, `Never` or
    /// `OcelotOrParrot`, in the exported per-state flags); change it for your own block to
    /// answer from where the block stands. `level` is the level the mob would spawn in,
    /// read-only, and reaches its other blocks: a multiblock's formed shape is read through
    /// `level` and the host's own data, never written here.
    ///
    /// Only parts attached to the block of `state` are asked, so a block without one costs
    /// the spawn check one table lookup and the declared answer stands. It is asked once per
    /// spawn attempt, on the authoritative server only, and allocates nothing. A panicking
    /// part is contained with a warning and its answer discarded: the declared rule, or the
    /// answer the part before it gave, stands. The hook is not asked by
    /// `BlockStates::is_valid_spawn`, which has no position to give it, nor during world
    /// generation.
    ///
    /// A mod that only needs a constant keeps the declared rule: `Never` and `Always` answer
    /// every entity type at every position without any part.
    #[notes = r#"## May a mob spawn on this block here

`is_valid_spawn` is vanilla's `BlockState.isValidSpawn(BlockGetter, BlockPos, EntityType)`, the per-block half of
`SpawnPlacements.isSpawnPositionOk`: the block a ground-standing spawn would rest on answers whether a mob of
that type may stand on it. NeoForge mods declare the predicate with
`BlockBehaviour.Properties.isValidSpawn(StateArgumentPredicate<EntityType<?>>)`, which gets the state, a reader,
the position and the type; there is no event for it, so this is a Part method only.

The declared rule stays the fast path. A block's `spawn_rule` (`Default`, `Always`, `Never`, `OcelotOrParrot`)
is folded into the exported per-state flags at resource load, so a block that answers the same way everywhere
needs no part at all. The hook is asked after that answer, for the state's own block only, once per spawn
attempt, with no allocation; a block with no part answering costs one table lookup.

The answer is position-dependent, which is what a formed multiblock needs: its cells are ordinary blocks while
the structure is unformed and refuse spawning inside it once it is formed. `event.level` is the level the mob
would join, read-only, and reads its blocks through the host; the membership itself is the mod's own data.

Where vanilla asks it: natural spawning for the type a spawn list selected, chunk-generation packs, patrols,
village sieges, the built-in custom spawners (wandering traders, cats), zombie reinforcements, and the nether
portal's zombified piglin. `BlockStates::is_valid_spawn` answers the declared rule alone, since it has no
position, and world generation asks no mod.

A panicking part is contained with a warning and its answer discarded: the declared rule, or the answer of the
part asked before it, stands."#]
    #[hook(
        receiver = "read",
        side = "server",
        contract = "collect",
        out = "spawnable",
        scope = "block",
        key = "state",
        host = "read",
        neoforge = "none (vanilla BlockState.isValidSpawn; NeoForge declares the predicate on BlockBehaviour.Properties.isValidSpawn instead of sending an event)"
    )]
    fn is_valid_spawn(
        level: LevelRef,
        pos: BlockPos,
        state: BlockState,
        entity_type: EntityTypeKey,
        spawnable: &mut bool,
    );
}
