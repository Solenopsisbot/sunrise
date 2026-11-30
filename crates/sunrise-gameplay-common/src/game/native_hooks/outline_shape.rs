//! The `outline_shape` Part method (vanilla's `BlockBehaviour.getShape` with its
//! `CollisionContext`). Only states whose block has a subscribing part are converted, a nested
//! query made inside a callback gets the empty-context fallback, and a part that faults loses
//! only its invocation's answer without being disabled.
use crate::game::api_values::{TryIntoApi, block_state};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::Arc,
};
use sunrise_core::{geometry::VoxelShape, position::BlockPos};
use sunrise_world::{
    collision_context::{CollisionContext, EntityContextKind},
    native_load_context::LoopContext,
    registry::BlockStateId,
};

#[derive(Default)]
struct OutlineNameCache {
    dimensions: HashMap<String, Arc<str>>,
    items: HashMap<String, Arc<str>>,
}

impl OutlineNameCache {
    fn intern(map: &mut HashMap<String, Arc<str>>, name: &str) -> Arc<str> {
        match map.get(name) {
            Some(shared) => Arc::clone(shared),
            None => Arc::clone(map.entry(name.to_owned()).or_insert_with(|| name.into())),
        }
    }

    fn dimension(&mut self, dimension: &str) -> Arc<str> {
        Self::intern(&mut self.dimensions, dimension)
    }

    fn item(&mut self, item: &str) -> Arc<str> {
        Self::intern(&mut self.items, item)
    }
}

thread_local! {
    /// Whether an `outline_shape` part is running: a nested outline query gets the empty-context
    /// fallback, never a nested callback.
    static OUTLINE_BUSY: Cell<bool> = const { Cell::new(false) };
    /// Shared dimension and item names for `outline_shape` queries on this thread.
    static OUTLINE_NAMES: RefCell<OutlineNameCache> = RefCell::default();
}

/// Whether this thread is currently inside a `BlockPart::outline_shape` callback.
pub(in crate::game) fn outline_shape_busy() -> bool {
    OUTLINE_BUSY.get()
}

/// Dispatches `BlockPart::outline_shape` through the shared Part dispatcher, which restores only
/// the failed invocation's output on unwind without disabling the Part. A nested query made inside
/// a callback leaves `shape` as `None`.
#[inline(never)]
pub fn native_outline_shape(
    context: &LoopContext,
    pos: BlockPos,
    state: BlockStateId,
    query: &mod_api::CollisionQuery,
    shape: &mut Option<VoxelShape>,
) {
    if !block_state::block_listens(mod_api::HookId::OutlineShape, state) || OUTLINE_BUSY.get() {
        return;
    }
    let Ok(api_state) = state.try_into_api() else {
        return;
    };
    struct Running;
    impl Drop for Running {
        fn drop(&mut self) {
            OUTLINE_BUSY.set(false);
        }
    }
    OUTLINE_BUSY.set(true);
    let _running = Running;
    let mut answer = None;
    mod_api::dispatch_outline_shape(
        &sunrise_level::api_context::LoopReader(context).context(),
        pos,
        api_state,
        query,
        &mut answer,
    );
    *shape = answer.map(mod_api::__private::voxel_shape_into_core);
}

/// Builds a [`mod_api::CollisionQuery`] for an `outline_shape` query from captured entity fields,
/// sharing dimension and item names across queries on this thread.
pub fn outline_query_from_parts(
    entity: Option<u32>,
    kind: EntityContextKind,
    bottom: Option<f64>,
    descending: bool,
    held_item: Option<&str>,
    dimension: &str,
) -> mod_api::CollisionQuery {
    let (dimension, held_item) = OUTLINE_NAMES.with_borrow_mut(|cache| {
        (
            cache.dimension(dimension),
            held_item.map(|item| cache.item(item)),
        )
    });
    let mut query = mod_api::CollisionQuery::new(
        entity.filter(|&id| id != 0),
        sunrise_sim::collision_parts::collision_entity_kind(kind),
        bottom,
    )
    .with_descending(descending)
    .with_dimension(dimension);
    if let Some(item) = held_item {
        query = query.with_held_item(item);
    }
    query
}

/// An empty-context [`mod_api::CollisionQuery`] naming `dimension`.
pub fn empty_outline_query(dimension: &str) -> mod_api::CollisionQuery {
    let dimension = OUTLINE_NAMES.with_borrow_mut(|cache| cache.dimension(dimension));
    mod_api::CollisionQuery::default().with_dimension(dimension)
}

/// Builds a [`mod_api::CollisionQuery`] for the acting player in `common`.
pub fn player_outline_query(
    common: &crate::game::CommonGame<'_>,
    own_entity_id: i32,
    dimension: &str,
) -> mod_api::CollisionQuery {
    let entity = common
        .player
        .as_ref()
        .map(|p| p.entity_id as u32)
        .filter(|&id| id != 0)
        .or_else(|| (own_entity_id != 0).then_some(own_entity_id as u32));
    let bottom = common.player.as_ref().map(|p| p.position.y);
    let descending = common.player.as_ref().is_some_and(|p| p.shift_key_down);
    let held_item = common
        .inventory
        .get(common.selected)
        .and_then(Option::as_ref)
        .filter(|stack| stack.count > 0)
        .map(|stack| &*stack.item);
    outline_query_from_parts(
        entity,
        EntityContextKind::Player,
        bottom,
        descending,
        held_item,
        dimension,
    )
}

/// Asks `BlockPart::outline_shape` for `state` at `pos` under `collision_context` and `dimension`.
/// Returns `None` immediately when no part subscribes to `state` or a callback is already active.
pub(in crate::game) fn ask_outline_shape_with_context(
    context: &LoopContext,
    dimension: &str,
    pos: BlockPos,
    state: BlockStateId,
    collision_context: &CollisionContext<'_>,
) -> Option<VoxelShape> {
    if !block_state::block_listens(mod_api::HookId::OutlineShape, state) || OUTLINE_BUSY.get() {
        return None;
    }
    let entity = collision_context
        .entity()
        .map_or(0, |entity| entity.0 as u32);
    let (dimension, held_item) = OUTLINE_NAMES.with_borrow_mut(|cache| {
        (
            cache.dimension(dimension),
            collision_context.held_item().map(|item| cache.item(item)),
        )
    });
    let query = sunrise_sim::collision_parts::collision_query(
        collision_context,
        entity,
        held_item,
        Some(dimension),
        None,
    );
    let mut answer = None;
    native_outline_shape(context, pos, state, &query, &mut answer);
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use sunrise_world::native_load_context::{DataLoadOrigin, LoadContext, LoadInputs, LoopSide};

    #[test]
    fn an_outline_shape_part_isolates_faults_guards_reentry_and_skips_unsubscribed_blocks() {
        let calls: Vec<_> = (0..5).map(|_| Arc::new(AtomicUsize::new(0))).collect();
        #[derive(Clone, Copy)]
        enum OutlineMode {
            Answer,
            Panic,
            Refuse,
            Observe,
            Reentrant,
        }
        struct OutlinePart<const MOD: u8>(OutlineMode, Arc<AtomicUsize>, Option<Arc<LoopContext>>);
        #[mod_api::sunrise_part]
        impl<const MOD: u8> mod_api::BlockPart for OutlinePart<MOD> {
            fn outline_shape(
                &self,
                _: &dyn mod_api::LoopContext,
                event: &mut mod_api::OutlineShapeEvent<'_>,
            ) {
                self.1.fetch_add(1, Ordering::SeqCst);
                let part_box = [[0.25, 0.25, 0.25, 0.75, 0.75, 0.75]];
                let final_box = [[0.0, 0.0, 0.0, 0.5, 0.5, 0.5]];
                match self.0 {
                    OutlineMode::Answer => {
                        if event.query.is_holding_item("test:configurator") {
                            *event.shape =
                                Some(mod_api::VoxelShape::try_from_boxes(&part_box).unwrap());
                        }
                    }
                    OutlineMode::Panic => {
                        *event.shape = Some(mod_api::VoxelShape::empty());
                        panic!("an outline part that faults");
                    }
                    OutlineMode::Refuse => {
                        if let Ok(shape) = mod_api::VoxelShape::try_from_boxes(&[[f64::NAN; 6]]) {
                            *event.shape = Some(shape);
                        }
                    }
                    OutlineMode::Observe => {
                        if event.query.is_holding_item("test:configurator") {
                            assert!(event.shape.as_ref().unwrap().boxes().eq(part_box));
                            *event.shape =
                                Some(mod_api::VoxelShape::try_from_boxes(&final_box).unwrap());
                        } else {
                            assert!(event.shape.is_none());
                        }
                    }
                    OutlineMode::Reentrant => {
                        let mut nested = None;
                        native_outline_shape(
                            self.2.as_ref().unwrap(),
                            BlockPos::new(1, 64, 1),
                            BlockStateId(2),
                            event.query,
                            &mut nested,
                        );
                        assert!(nested.is_none(), "nested query gets empty fallback");
                        *event.shape =
                            Some(mod_api::VoxelShape::try_from_boxes(&part_box).unwrap());
                    }
                }
            }
        }
        struct Listener(OutlineMode, Arc<AtomicUsize>, Option<Arc<LoopContext>>);
        #[mod_api::__subscriptions]
        impl mod_api::Hooks for Listener {
            fn register(
                &self,
                registrar: &mut dyn mod_api::Registrar,
                _: &mod_api::RegistrationContext,
            ) {
                let stone = registrar.block_key("minecraft:stone");
                let gravel = registrar.block_key("minecraft:gravel");
                let calls = self.1.clone();
                let ctx = self.2.clone();
                match self.0 {
                    OutlineMode::Answer => {
                        registrar.block_part(stone, OutlinePart::<0>(self.0, calls, ctx))
                    }
                    OutlineMode::Panic => {
                        registrar.block_part(stone, OutlinePart::<1>(self.0, calls, ctx))
                    }
                    OutlineMode::Refuse => {
                        registrar.block_part(stone, OutlinePart::<2>(self.0, calls, ctx))
                    }
                    OutlineMode::Observe => {
                        registrar.block_part(stone, OutlinePart::<3>(self.0, calls, ctx))
                    }
                    OutlineMode::Reentrant => {
                        registrar.block_part(gravel, OutlinePart::<4>(self.0, calls, ctx))
                    }
                }
            }
        }
        let inputs = Arc::new(LoadInputs::new(Default::default(), std::env::temp_dir()));
        let context = Arc::new(
            LoadContext::new(DataLoadOrigin::ServerDataLoad, inputs, [])
                .loop_context(LoopSide::Server, [] as [&str; 0]),
        );
        let mods: mod_api::Mods = [
            ("outline_a", OutlineMode::Answer),
            ("outline_b", OutlineMode::Panic),
            ("outline_c", OutlineMode::Refuse),
            ("outline_d", OutlineMode::Observe),
            ("outline_e", OutlineMode::Reentrant),
        ]
        .into_iter()
        .zip(&calls)
        .map(|((id, mode), calls)| {
            let ctx = matches!(mode, OutlineMode::Reentrant).then(|| Arc::clone(&context));
            mod_api::ModEntry::new(id, Box::new(Listener(mode, calls.clone(), ctx)))
        })
        .collect::<Vec<_>>()
        .into();
        mod_platform::testing::with_mods(mods.clone(), || {
            mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
            let facts = r#"{"defaults":{"minecraft:air":3,"minecraft:stone":0,"minecraft:dirt":1,"minecraft:gravel":2},"states":[["s",false,false,"","minecraft:stone"],["d",false,false,"","minecraft:dirt"],["g",false,false,"","minecraft:gravel"],["a",true,false,"","minecraft:air"]]}"#;
            let registry =
                sunrise_world::registry::BlockRegistry::from_facts_json(facts.as_bytes()).unwrap();
            crate::game::api_values::resolve_block_definitions(&registry).unwrap();
            mod_api::__private::resolve_parts(
                &Default::default(),
                &Default::default(),
                mod_api::__private::KnownIds {
                    block: &|_| true,
                    item: &|_| false,
                },
            )
            .unwrap();
            let ask = |state: u32, held: Option<&str>| {
                let query = outline_query_from_parts(
                    Some(7),
                    EntityContextKind::Player,
                    Some(64.0),
                    false,
                    held,
                    "minecraft:overworld",
                );
                let mut shape = None;
                native_outline_shape(
                    &context,
                    BlockPos::new(1, 64, 1),
                    BlockStateId(state),
                    &query,
                    &mut shape,
                );
                shape
            };
            // Unsubscribed block (dirt, state 1) costs zero calls and returns None.
            assert!(ask(1, Some("test:configurator")).is_none());
            for count in &calls {
                assert_eq!(count.load(Ordering::SeqCst), 0);
            }
            // Configurator held: Answer -> Panic (discarded, not disabled) -> Refuse -> Observe.
            for _ in 0..2 {
                let shape = ask(0, Some("test:configurator")).expect("part answered");
                let boxes: Vec<_> = shape
                    .boxes()
                    .iter()
                    .map(|b| {
                        let min = b.min_position();
                        let max = b.max_position();
                        [min.x, min.y, min.z, max.x, max.y, max.z]
                    })
                    .collect();
                assert_eq!(boxes, vec![[0.0, 0.0, 0.0, 0.5, 0.5, 0.5]]);
            }
            for count in &calls[..4] {
                assert_eq!(count.load(Ordering::SeqCst), 2);
            }
            // Another item held: parts decline and keep fallback (None).
            assert!(ask(0, Some("minecraft:stick")).is_none());
            assert!(ask(0, None).is_none());
            // Re-entrant query on gravel (state 2) does not recurse; outside query runs normally.
            assert!(ask(2, None).is_some());
            assert_eq!(calls[4].load(Ordering::SeqCst), 1);
            assert!(ask(2, None).is_some());
            assert_eq!(calls[4].load(Ordering::SeqCst), 2);
        });
    }
}
