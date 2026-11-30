//! The `outline_shape` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The selection outline shape of the block state `state` at `pos` is being read for the
    /// query `query` (vanilla's `BlockBehaviour.getShape(state, level, pos, context)`), by a
    /// player's selection ray trace, the drawn block highlight outline, a server-side selection
    /// check, or an outline ray clip. `query` is vanilla's `EntityCollisionContext`, captured
    /// when the query was made: the entity's id and class, descending, placement, always-fluid,
    /// the main-hand item (`is_holding_item`), `is_above`, `can_stand_on_fluid` and `dimension`.
    /// `shape` starts as `None`, which keeps the outline the block would otherwise have (its
    /// block-entity-published outline, a context-keyed one, or its declared outline); a part that
    /// answers `Some(shape)` replaces it for this query with a block-local [`VoxelShape`]. Build
    /// it with `VoxelShape::try_from_boxes`, which rejects invalid geometry rather than imposing a
    /// box count. A Part that panics or traps loses only its answer without being disabled; the
    /// previously accepted shape stands, and later Parts can still answer. It is given the loop
    /// `context` of the side that runs the query and takes no `Host`: the part answers from
    /// `query` and the state it keeps itself, keyed by the entity's id or by `pos` and
    /// `query.dimension()` and synced to the client. An outline query made inside the callback
    /// gets the empty-context answer, never a nested call. Cancelling the highlight draw stays on
    /// `block_highlight`; interaction shapes, camera-clip visual shapes, and collision sweeps keep
    /// their own rules and never ask this hook.
    /// Diverges from upstream: new hook.
    #[notes = r#"## Selection outline shape by the querying entity

- **Block Part method `outline_shape(context, event)`.** Set `*event.shape = Some(shape)` to override the selection outline shape for this query (`BlockBehaviour.BlockStateBase.getShape`; NeoForge adds no event here). Construct a block-local `VoxelShape` with `VoxelShape::try_from_boxes` (or `VoxelShape::empty()` to make the block untargetable for this query); if construction fails, leave the answer unchanged. `None` keeps the block's published, context-keyed, or declared outline. If a Part panics, only that invocation's answer is discarded without disabling the Part; earlier answers stand and later Parts still run.
- **Who asks, and when.** Selection ray traces (`clip_ray` on client and server, client view raycast), the drawn block highlight outline (before `block_highlight` can cancel drawing it), and `LevelRef::clip` with `ClipBlock::Outline`. An outline query made inside the callback gets the empty-context answer, never a nested call.
- **Why there is no `Host`.** Selection queries read world geometry without lending a `Host`, as for `collision_shape`. The part answers from `event.query` (`CollisionQuery`, carrying `entity()`, `kind()`, `is_holding_item(item)`, `is_descending()`, `is_above(...)`, and `dimension()`) and from state it keeps itself, synced to the client so client targeting and server validation agree.
- **What stays unchanged.** Cancelling the highlight draw stays on `block_highlight` (this hook answers the shape, not the drawing). Interaction shapes (`interaction_shapes`) and camera-clip / visual shapes (`ClipBlock::Visual`) keep their current rules, and collision sweeps never ask `outline_shape` (those ask `BlockPart::collision_shape`).
- **Cost.** A block with no part that answers costs nothing. An opted-in block costs one call per selection query (never per entity movement sweep). Diverges from upstream: new hook."#]
    #[hook(
        receiver = "associated",
        dispatch = "direct",
        side = "both",
        contract = "listen",
        context = "loop",
        scope = "block",
        key = "state",
        cancellable = false,
        target = "sunrise_gameplay_common::game::native_hooks::outline_shape::native_outline_shape",
        neoforge = "none (vanilla BlockBehaviour.getShape with its CollisionContext; NeoForge adds no event or extension for it)"
    )]
    fn outline_shape(
        pos: BlockPos,
        state: BlockState,
        query: &CollisionQuery,
        shape: &mut Option<VoxelShape>,
    );
}
