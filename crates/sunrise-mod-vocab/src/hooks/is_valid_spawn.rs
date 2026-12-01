//! The `is_valid_spawn` hook: declaration the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `BlockState.isValidSpawn`: may a mob of `entity_type` spawn on top of the block `state`
    /// at `pos`? Asked on each vanilla `BlockState.isValidSpawn` evaluation for the block under
    /// the spawn position: `SpawnPlacements.isSpawnPositionOk` for ground-standing spawns,
    /// `Mob.checkMobSpawnRules` inside `SpawnPlacements.checkSpawnRules` (except when
    /// `SpawnReason::Spawner` or `SpawnReason::TrialSpawner` bypasses `isValidSpawn` as in
    /// vanilla), live creature packs placed on the server thread for freshly lit chunks,
    /// patrols, village sieges, built-in custom spawners (wandering traders, cats), zombie
    /// reinforcements, raid ravager placement, and the nether portal's zombified piglin.
    /// `spawnable` arrives with the answer the block already declares
    /// (`BlockProperties::spawn_rule`'s `Default`, `Always`, `Never` or `OcelotOrParrot`, in
    /// the exported per-state flags); change it for your own block to answer from where the
    /// block stands. `level` is the level the mob would spawn in, read-only, and reaches its
    /// other blocks: a multiblock's formed shape is read through `level` and the host's own
    /// data, never written here.
    ///
    /// Dispatch is per block-predicate evaluation, not once per spawn attempt: a natural
    /// monster attempt (or zombie reinforcement attempt) evaluates the supporting block in
    /// `SpawnPlacements.isSpawnPositionOk` (`ON_GROUND`) and again in
    /// `Monster.checkMonsterSpawnRules` -> `Mob.checkMobSpawnRules` when earlier checks pass,
    /// while refusing on an earlier check short-circuits later ones. Parts should therefore be
    /// pure and side-effect-free.
    ///
    /// Runs on the authoritative server only and allocates nothing. When no mod subscribes to
    /// `is_valid_spawn`, or no part is attached to `state`'s block, the check stops at the
    /// authority and subscription/table lookup without resolving a level handle or entity-type
    /// key, and the declared answer stands. If the queried entity type has no registered
    /// `EntityTypeKey`, the hook is not called and the declared answer stands. A panicking
    /// part is contained with a warning and its answer discarded: the declared rule, or the
    /// answer the part before it gave, stands. The hook is not asked by
    /// `BlockStates::is_valid_spawn`, which has no position to give it, nor by background
    /// terrain-generation workers.
    ///
    /// A mod that only needs a constant keeps the declared rule: `Never` and `Always` answer
    /// every entity type at every position without any part.
    #[notes = r#"## May a mob spawn on this block here

`is_valid_spawn` is vanilla's `BlockState.isValidSpawn(BlockGetter, BlockPos, EntityType)`, the per-block half of
`SpawnPlacements.isSpawnPositionOk` and `Mob.checkMobSpawnRules`: the block a ground-standing spawn would rest on
answers whether a mob of that type may stand on it. NeoForge mods declare the predicate with
`BlockBehaviour.Properties.isValidSpawn(StateArgumentPredicate<EntityType<?>>)`, which gets the state, a reader,
the position and the type; there is no event for it, so this is a Part method only.

The declared rule stays the fast path. A block's `spawn_rule` (`Default`, `Always`, `Never`, `OcelotOrParrot`)
is folded into the exported per-state flags at resource load, so a block that answers the same way everywhere
needs no part at all. On the authoritative server, when no mod subscribes to `is_valid_spawn` or no part is
attached to `state`'s block, the check stops at the subscription/table lookup before resolving any level handle
or entity-type key, with no allocation. If the queried entity type has no registered `EntityTypeKey`, the hook
is skipped and the declared rule stands.

Dispatch follows each vanilla `BlockState.isValidSpawn` evaluation rather than firing once per spawn attempt.
A natural monster spawn attempt (and a zombie reinforcement attempt) checks the supporting block first in
`SpawnPlacements.isSpawnPositionOk` (`ON_GROUND`) and again in `Monster.checkMonsterSpawnRules` ->
`Mob.checkMobSpawnRules` when the first check and intermediate predicates pass; refusing on an earlier check
short-circuits the later one. Keep your part's answer pure and side-effect-free.

The answer is position-dependent, which is what a formed multiblock needs: its cells are ordinary blocks while
the structure is unformed and refuse spawning inside it once it is formed. `event.level` is the level the mob
would join, read-only, and reads its blocks through the host; the membership itself is the mod's own data.

Where vanilla asks it: natural spawning for the type a spawn list selected, live creature packs placed on the
server thread once a freshly generated chunk is lit, patrols, village sieges, raid ravager placement, the
built-in custom spawners (wandering traders, cats), zombie reinforcements, and the nether portal's zombified
piglin. Matching vanilla `Mob.checkMobSpawnRules`, `SpawnReason::Spawner` and `SpawnReason::TrialSpawner`
bypass `is_valid_spawn` inside `check_spawn_rules`. `BlockStates::is_valid_spawn` answers the declared rule
alone since it has no position, and background terrain-generation workers ask no mod.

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
