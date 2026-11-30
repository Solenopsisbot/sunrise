//! The `outline_shape` Part method (vanilla `BlockBehaviour.getShape` with a scoped read host).
use super::LevelView;
use crate::game::{
    api_values::{TryIntoApi, TryIntoEngine, block_state},
    mod_api_host::SidedLevel,
    native_level_signals::ReadLevel,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::Arc,
};
use sunrise_core::{geometry::VoxelShape, position::BlockPos};
use sunrise_level::{collisions::PowderSnowSubject, world::World};
use sunrise_world::{
    collision_context::{CollisionContext, EntityContextKind},
    registry::BlockStateId,
};

#[derive(Default)]
struct OutlineNameCache {
    dimensions: HashMap<String, Arc<str>>,
    items: HashMap<String, Arc<str>>,
    fluids: Vec<(&'static [&'static str], Arc<[Arc<str>]>)>,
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

    fn standable(&mut self, names: &'static [&'static str]) -> Arc<[Arc<str>]> {
        match self.fluids.iter().find(|(known, _)| *known == names) {
            Some((_, shared)) => Arc::clone(shared),
            None => {
                let shared: Arc<[Arc<str>]> = names.iter().map(|name| Arc::from(*name)).collect();
                self.fluids.push((names, Arc::clone(&shared)));
                shared
            }
        }
    }
}

thread_local! {
    /// True while an `outline_shape` callback is active on this thread.
    static OUTLINE_BUSY: Cell<bool> = const { Cell::new(false) };
    /// Interned dimension, item, and standable-fluid strings for `outline_shape` queries.
    static OUTLINE_NAMES: RefCell<OutlineNameCache> = RefCell::default();
}

/// Whether this thread is currently inside a `BlockPart::outline_shape` callback.
pub(in crate::game) fn outline_shape_busy() -> bool {
    OUTLINE_BUSY.get()
}

/// Scoped read-only level host for `BlockPart::outline_shape`, delegating handle reads to `ReadLevel`.
pub struct OutlineReadLevel<'v, 'g, G: crate::game::SideGame<'g>> {
    game: &'v G,
    level: Option<mod_api::LevelRef>,
    world: &'v World,
    dim: crate::game::Dim,
    resource: std::marker::PhantomData<&'g ()>,
}

impl<'v, 'g, G: crate::game::SideGame<'g>> OutlineReadLevel<'v, 'g, G> {
    pub fn new(
        game: &'v G,
        level: Option<mod_api::LevelRef>,
        world: &'v World,
        dimension: &str,
    ) -> Self {
        Self {
            game,
            level,
            world,
            dim: crate::game::Dim::from_id(dimension),
            resource: std::marker::PhantomData,
        }
    }

    #[inline]
    fn read_level(&self) -> Option<ReadLevel<'v, 'g, G>> {
        self.level
            .map(|level| ReadLevel::new(self.game, level, self.world))
    }
}

crate::game::native_tags::impl_tags!(
    OutlineReadLevel<'_, 'g, G>,
    level,
    level.game.native_tag_items(),
    level.game.loaded_biome_keys(),
    level.game.side_custom_tag_source();
    generics('g, G: crate::game::SideGame<'g>)
);

impl<'g, G: crate::game::SideGame<'g>> SidedLevel for OutlineReadLevel<'_, 'g, G> {
    #[inline]
    fn client_side(&self) -> bool {
        !self.game.is_logical_server()
    }
}

impl<'g, G: crate::game::SideGame<'g>> mod_api::LevelHost for OutlineReadLevel<'_, 'g, G> {
    #[inline]
    fn block_states(&self) -> mod_api::BlockStates<'_> {
        mod_api::BlockStates::of(<G::State as crate::game::Side>::as_block_states_backend(
            self.game,
        ))
    }
    #[inline]
    fn block_face_sturdy(
        &self,
        pos: [i32; 3],
        face: mod_api::BlockFace,
        support: mod_api::SupportType,
    ) -> Option<bool> {
        self.read_level()
            .and_then(|r| mod_api::LevelHost::block_face_sturdy(&r, pos, face, support))
    }
    #[inline]
    fn can_see_sky(&self, pos: [i32; 3]) -> Option<bool> {
        Some(crate::game::native_world_read_common::can_see_sky(
            self.world, pos,
        ))
    }
    #[inline]
    fn block_entity(&self, pos: [i32; 3]) -> Option<mod_api::BlockEntityRef> {
        self.read_level()
            .and_then(|r| mod_api::LevelHost::block_entity(&r, pos))
    }
    #[inline]
    fn has_item_capability(&self, pos: [i32; 3], side: Option<mod_api::Direction>) -> Option<bool> {
        self.read_level()
            .and_then(|r| mod_api::LevelHost::has_item_capability(&r, pos, side))
    }
    #[inline]
    fn has_energy_capability(
        &self,
        pos: [i32; 3],
        side: Option<mod_api::Direction>,
    ) -> Option<bool> {
        self.read_level()
            .and_then(|r| mod_api::LevelHost::has_energy_capability(&r, pos, side))
    }
    #[inline]
    fn container_size(&self, at: mod_api::BlockSide) -> Option<usize> {
        self.read_level()
            .and_then(|r| mod_api::LevelHost::container_size(&r, at))
    }
    #[inline]
    fn lend_container_stack(
        &self,
        at: mod_api::BlockSide,
        slot: usize,
        read: &mut dyn for<'a> FnMut(mod_api::ItemStackView<'a>),
    ) {
        if let Some(r) = self.read_level() {
            mod_api::LevelHost::lend_container_stack(&r, at, slot, read);
        }
    }
    #[inline]
    fn attachment_read_scope(&self) -> mod_api::AttachmentReadScope<'_> {
        self.game.attachment_frame_borrow()
    }
    #[inline]
    fn block_entity_part_snapshot(
        &self,
        entity: mod_api::BlockEntityRef,
        namespace: &str,
        name: &str,
    ) -> Result<mod_api::AttachmentBatch, mod_api::PartStateError> {
        match self.read_level() {
            Some(r) => mod_api::LevelHost::block_entity_part_snapshot(&r, entity, namespace, name),
            None => Err(mod_api::PartStateError::Stale),
        }
    }
    #[inline]
    fn block_entity_data(&self, entity: mod_api::BlockEntityRef) -> Option<mod_api::Compound> {
        self.read_level()
            .and_then(|r| mod_api::LevelHost::block_entity_data(&r, entity))
    }
    #[inline]
    fn block_state(&self, [x, y, z]: [i32; 3]) -> Option<mod_api::BlockState> {
        self.world.block(x, y, z).try_into_api().ok()
    }
    #[inline]
    fn state_block(&self, state: mod_api::BlockState) -> Option<&str> {
        self.game
            .pack
            .assets
            .registry
            .state(state.try_into_engine(&()).ok()?)
            .map(|s| &*s.name)
    }
    #[inline]
    fn block_state_id(&self, name: &str) -> Option<mod_api::BlockState> {
        self.game.block_state_id(name)?.try_into_api().ok()
    }
    #[inline]
    fn block_state_default(&self, block: mod_api::BlockKey) -> Option<mod_api::BlockState> {
        self.game.block_state_default(block)?.try_into_api().ok()
    }
    #[inline]
    fn state_string(&self, state: mod_api::BlockState) -> Option<String> {
        self.game
            .block_state_string(state.try_into_engine(&()).ok()?)
    }
    #[inline]
    fn min_y(&self) -> i32 {
        self.world.shape.min_y
    }
    #[inline]
    fn height(&self) -> i32 {
        self.world.shape.height
    }
    #[inline]
    fn tags(&self) -> &dyn mod_api::Tags {
        self
    }
    #[inline]
    fn fluid_state(&self, [x, y, z]: [i32; 3]) -> Option<mod_api::FluidState> {
        self.world
            .is_loaded_at(x, y, z)
            .then(|| self.world.block(x, y, z))
            .and_then(|state| {
                crate::game::native_block_tables::BlockTables::of(self.game.common())
                    .block_state_fluid_state(state)
                    .ok()
                    .flatten()
            })
    }
    #[inline]
    fn state_with_property(
        &self,
        state: mod_api::BlockState,
        key: &str,
        value: &str,
    ) -> Option<mod_api::BlockState> {
        crate::game::native_hooks::with_property(
            self.game.pack.assets.registry,
            state.try_into_engine(&()).ok()?,
            key,
            value,
        )?
        .try_into_api()
        .ok()
    }
    #[inline]
    fn brightness(&self, layer: mod_api::LightLayer, pos: [i32; 3]) -> i32 {
        crate::game::native_world_read_common::world_brightness(self.world, layer, pos)
    }
    #[inline]
    fn raw_brightness(&self, pos: [i32; 3], sky_darken: i32) -> i32 {
        self.brightness(mod_api::LightLayer::Block, pos).max(
            self.brightness(mod_api::LightLayer::Sky, pos)
                .wrapping_sub(sky_darken),
        )
    }
    #[inline]
    fn is_loaded(&self, [x, y, z]: [i32; 3]) -> bool {
        self.world.is_loaded_at(x, y, z)
    }
    #[inline]
    fn is_raining_at(&self, pos: [i32; 3]) -> bool {
        self.read_level()
            .is_some_and(|r| mod_api::LevelHost::is_raining_at(&r, pos))
    }
    #[inline]
    fn is_raining(&self) -> Option<bool> {
        self.read_level()
            .and_then(|r| mod_api::LevelHost::is_raining(&r))
    }
    #[inline]
    fn sky_darken(&self) -> Option<i32> {
        self.read_level()
            .and_then(|r| mod_api::LevelHost::sky_darken(&r))
    }
    #[inline]
    fn dimension(&self) -> Option<mod_api::DimensionKey> {
        Some(self.level.map_or_else(|| self.dim.key(), |l| l.dimension()))
    }
    #[inline]
    fn game_time(&self) -> Option<i64> {
        Some(self.game.common().world.game_time)
    }
    #[inline]
    fn enabled_features(&self) -> mod_api::FeatureFlags {
        mod_api::FeatureFlags::new(self.game.enabled_feature_ids().clone())
    }
}

impl LevelView<'_> {
    /// Dispatches `BlockPart::outline_shape` with a scoped read host and re-entry/fault isolation.
    #[inline(never)]
    pub fn native_outline_shape(
        &self,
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
            crate::game::mod_api_host::level_side(self),
            pos,
            api_state,
            query,
            &mut answer,
        );
        *shape = answer.map(mod_api::__private::voxel_shape_into_core);
    }
}

/// Builds a [`mod_api::CollisionQuery`] for an `outline_shape` query from captured entity fields.
pub fn outline_query_from_parts(
    entity: Option<u32>,
    kind: EntityContextKind,
    bottom: Option<f64>,
    descending: bool,
    held_item: Option<&str>,
    dimension: &str,
    standable: Option<&'static [&'static str]>,
) -> mod_api::CollisionQuery {
    let (dimension, held_item, standable) = OUTLINE_NAMES.with_borrow_mut(|cache| {
        (
            cache.dimension(dimension),
            held_item.map(|item| cache.item(item)),
            standable.map(|names| cache.standable(names)),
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
    if let Some(fluids) = standable {
        query = query.with_standable_fluids(fluids);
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
        None,
    )
}

/// Asks `BlockPart::outline_shape` for `state` at `pos` under `level`, `collision_context` and `subject`.
pub(in crate::game) fn ask_outline_shape_with_context(
    level: &dyn SidedLevel,
    world: &World,
    dimension: &str,
    pos: BlockPos,
    state: BlockStateId,
    collision_context: &CollisionContext<'_>,
    subject: Option<PowderSnowSubject<'_>>,
) -> Option<VoxelShape> {
    if !block_state::block_listens(mod_api::HookId::OutlineShape, state) || OUTLINE_BUSY.get() {
        return None;
    }
    let entity = collision_context
        .entity()
        .map_or(0, |entity| entity.0 as u32);
    let standable = (collision_context.living_entity().is_some()
        && subject.is_some_and(|s| s.lava_walker))
    .then_some(&["minecraft:lava"][..]);
    let (dimension, held_item, standable) = OUTLINE_NAMES.with_borrow_mut(|cache| {
        (
            cache.dimension(dimension),
            collision_context.held_item().map(|item| cache.item(item)),
            standable.map(|names| cache.standable(names)),
        )
    });
    let query = sunrise_sim::collision_parts::collision_query(
        collision_context,
        entity,
        held_item,
        Some(dimension),
        standable,
    );
    let mut answer = None;
    LevelView::new(level, world).native_outline_shape(pos, state, &query, &mut answer);
    answer
}

#[cfg(test)]
pub(in crate::game) fn with_outline_busy_for_test<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            OUTLINE_BUSY.set(self.0);
        }
    }
    let previous = OUTLINE_BUSY.replace(true);
    let _reset = Reset(previous);
    f()
}

use crate::game::side_ops::modapi_modding::ModapiModdingSideGameExt as _;
use crate::game::tables::WorldTablesExt as _;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use sunrise_world::collision_context::CollisionEntity;
    use sunrise_world::entity_obstruction::EntityIdentity;

    struct StubLevel {
        client: bool,
        neighbor_state: mod_api::BlockState,
    }

    impl SidedLevel for StubLevel {
        fn client_side(&self) -> bool {
            self.client
        }
    }

    impl mod_api::LevelHost for StubLevel {
        fn block_entity_data(&self, _: mod_api::BlockEntityRef) -> Option<mod_api::Compound> {
            None
        }
        fn block_state(&self, pos: [i32; 3]) -> Option<mod_api::BlockState> {
            (pos == [1, 65, 1]).then_some(self.neighbor_state)
        }
    }

    #[test]
    fn an_outline_shape_part_reads_live_level_isolates_faults_guards_reentry_and_carries_fluids() {
        let calls: Vec<_> = (0..6).map(|_| Arc::new(AtomicUsize::new(0))).collect();
        let reentry_seen = Arc::new(AtomicBool::new(false));
        let lava_seen = Arc::new(AtomicBool::new(false));
        let client_side_seen = Arc::new(AtomicBool::new(false));
        #[derive(Clone, Copy)]
        enum OutlineMode {
            Answer,
            Panic,
            Refuse,
            Observe,
            Reentrant,
            Strider,
        }
        struct OutlinePart<const MOD: u8> {
            mode: OutlineMode,
            calls: Arc<AtomicUsize>,
            flag: Arc<AtomicBool>,
            client_seen: Arc<AtomicBool>,
        }
        #[mod_api::sunrise_part]
        impl<const MOD: u8> mod_api::BlockPart for OutlinePart<MOD> {
            fn outline_shape(
                &self,
                level: mod_api::LevelSide<'_>,
                event: &mut mod_api::OutlineShapeEvent<'_>,
            ) {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let (is_client, host) = match level {
                    mod_api::LevelSide::Client(host) => (true, host),
                    mod_api::LevelSide::Server(host) => (false, host),
                };
                self.client_seen.store(is_client, Ordering::SeqCst);
                let part_box = [[0.25, 0.25, 0.25, 0.75, 0.75, 0.75]];
                let powered_box = [[0.0, 0.0, 0.0, 1.0, 0.25, 1.0]];
                let final_box = [[0.0, 0.0, 0.0, 0.5, 0.5, 0.5]];
                match self.mode {
                    OutlineMode::Answer => {
                        let neighbor_is_dirt = host.block_state([1, 65, 1])
                            == Some(BlockStateId(1).try_into_api().unwrap());
                        if neighbor_is_dirt {
                            *event.shape =
                                Some(mod_api::VoxelShape::try_from_boxes(&powered_box).unwrap());
                        } else if event.query.is_holding_item("test:configurator") {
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
                        if host.block_state([1, 65, 1])
                            == Some(BlockStateId(1).try_into_api().unwrap())
                        {
                            assert!(event.shape.as_ref().unwrap().boxes().eq(powered_box));
                        } else if event.query.is_holding_item("test:configurator") {
                            assert!(event.shape.as_ref().unwrap().boxes().eq(part_box));
                            *event.shape =
                                Some(mod_api::VoxelShape::try_from_boxes(&final_box).unwrap());
                        } else {
                            assert!(event.shape.is_none());
                        }
                    }
                    OutlineMode::Reentrant => {
                        let stub = StubLevel {
                            client: is_client,
                            neighbor_state: BlockStateId(3).try_into_api().unwrap(),
                        };
                        let world = World::new(BlockStateId(3), 0);
                        let mut nested = None;
                        LevelView::new(&stub, &world).native_outline_shape(
                            BlockPos::new(1, 64, 1),
                            BlockStateId(2),
                            event.query,
                            &mut nested,
                        );
                        assert!(nested.is_none(), "nested query gets empty fallback");
                        self.flag.store(true, Ordering::SeqCst);
                        *event.shape =
                            Some(mod_api::VoxelShape::try_from_boxes(&part_box).unwrap());
                    }
                    OutlineMode::Strider => {
                        let stands = event
                            .query
                            .can_stand_on_fluid("minecraft:empty", "minecraft:lava");
                        self.flag.store(stands, Ordering::SeqCst);
                        if stands {
                            *event.shape =
                                Some(mod_api::VoxelShape::try_from_boxes(&part_box).unwrap());
                        }
                    }
                }
            }
        }
        struct Listener {
            mode: OutlineMode,
            calls: Arc<AtomicUsize>,
            flag: Arc<AtomicBool>,
            client_seen: Arc<AtomicBool>,
        }
        #[mod_api::__subscriptions]
        impl mod_api::Hooks for Listener {
            fn register(
                &self,
                registrar: &mut dyn mod_api::Registrar,
                _: &mod_api::RegistrationContext,
            ) {
                let stone = registrar.block_key("minecraft:stone");
                let gravel = registrar.block_key("minecraft:gravel");
                let sand = registrar.block_key("minecraft:sand");
                let part = |calls, flag, client_seen| (self.mode, calls, flag, client_seen);
                let (mode, calls, flag, client_seen) = part(
                    Arc::clone(&self.calls),
                    Arc::clone(&self.flag),
                    Arc::clone(&self.client_seen),
                );
                match mode {
                    OutlineMode::Answer => registrar.block_part(
                        stone,
                        OutlinePart::<0> {
                            mode,
                            calls,
                            flag,
                            client_seen,
                        },
                    ),
                    OutlineMode::Panic => registrar.block_part(
                        stone,
                        OutlinePart::<1> {
                            mode,
                            calls,
                            flag,
                            client_seen,
                        },
                    ),
                    OutlineMode::Refuse => registrar.block_part(
                        stone,
                        OutlinePart::<2> {
                            mode,
                            calls,
                            flag,
                            client_seen,
                        },
                    ),
                    OutlineMode::Observe => registrar.block_part(
                        stone,
                        OutlinePart::<3> {
                            mode,
                            calls,
                            flag,
                            client_seen,
                        },
                    ),
                    OutlineMode::Reentrant => registrar.block_part(
                        gravel,
                        OutlinePart::<4> {
                            mode,
                            calls,
                            flag,
                            client_seen,
                        },
                    ),
                    OutlineMode::Strider => registrar.block_part(
                        sand,
                        OutlinePart::<5> {
                            mode,
                            calls,
                            flag,
                            client_seen,
                        },
                    ),
                }
            }
        }
        let mods: mod_api::Mods = [
            ("outline_a", OutlineMode::Answer, Arc::clone(&reentry_seen)),
            ("outline_b", OutlineMode::Panic, Arc::clone(&reentry_seen)),
            ("outline_c", OutlineMode::Refuse, Arc::clone(&reentry_seen)),
            ("outline_d", OutlineMode::Observe, Arc::clone(&reentry_seen)),
            (
                "outline_e",
                OutlineMode::Reentrant,
                Arc::clone(&reentry_seen),
            ),
            ("outline_f", OutlineMode::Strider, Arc::clone(&lava_seen)),
        ]
        .into_iter()
        .zip(&calls)
        .map(|((id, mode, flag), calls)| {
            mod_api::ModEntry::new(
                id,
                Box::new(Listener {
                    mode,
                    calls: Arc::clone(calls),
                    flag,
                    client_seen: Arc::clone(&client_side_seen),
                }),
            )
        })
        .collect::<Vec<_>>()
        .into();
        mod_platform::testing::with_mods(mods.clone(), || {
            mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
            let facts = r#"{"defaults":{"minecraft:air":4,"minecraft:stone":0,"minecraft:dirt":1,"minecraft:gravel":2,"minecraft:sand":3},"states":[["s",false,false,"","minecraft:stone"],["d",false,false,"","minecraft:dirt"],["g",false,false,"","minecraft:gravel"],["n",false,false,"","minecraft:sand"],["a",true,false,"","minecraft:air"]]}"#;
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
            let world = World::new(BlockStateId(4), 0);
            let ask = |client: bool, neighbor: u32, state: u32, held: Option<&str>| {
                let stub = StubLevel {
                    client,
                    neighbor_state: BlockStateId(neighbor).try_into_api().unwrap(),
                };
                let query = outline_query_from_parts(
                    Some(7),
                    EntityContextKind::Player,
                    Some(64.0),
                    false,
                    held,
                    "minecraft:overworld",
                    None,
                );
                let mut shape = None;
                LevelView::new(&stub, &world).native_outline_shape(
                    BlockPos::new(1, 64, 1),
                    BlockStateId(state),
                    &query,
                    &mut shape,
                );
                shape
            };
            // Unsubscribed block (dirt, state 1) costs zero calls and returns None.
            assert!(ask(false, 4, 1, Some("test:configurator")).is_none());
            for count in &calls {
                assert_eq!(count.load(Ordering::SeqCst), 0);
            }
            // Configurator held: Answer -> Panic (discarded, not disabled) -> Refuse -> Observe.
            for client in [false, true] {
                let shape = ask(client, 4, 0, Some("test:configurator")).expect("part answered");
                assert_eq!(client_side_seen.load(Ordering::SeqCst), client);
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
            // Live level read: dirt neighbor at (1, 65, 1) drives shape even without configurator.
            let neighbor_shape = ask(true, 1, 0, None).expect("neighbor read answered");
            let min = neighbor_shape.boxes()[0].min_position();
            let max = neighbor_shape.boxes()[0].max_position();
            assert_eq!(
                [min.x, min.y, min.z, max.x, max.y, max.z],
                [0.0, 0.0, 0.0, 1.0, 0.25, 1.0]
            );
            // Another item held with air neighbor declines and keeps fallback (None).
            assert!(ask(false, 4, 0, Some("minecraft:stick")).is_none());
            // Re-entrant query on gravel (state 2) does not recurse; outside query runs normally.
            assert!(ask(false, 4, 2, None).is_some());
            assert!(reentry_seen.load(Ordering::SeqCst));
            assert_eq!(calls[4].load(Ordering::SeqCst), 1);
            assert!(ask(false, 4, 2, None).is_some());
            assert_eq!(calls[4].load(Ordering::SeqCst), 2);
            // Living strider subject advertises lava as a standable fluid.
            let stub = StubLevel {
                client: false,
                neighbor_state: BlockStateId(4).try_into_api().unwrap(),
            };
            let strider_ctx = CollisionContext::for_entity(
                CollisionEntity {
                    identity: EntityIdentity(9),
                    kind: EntityContextKind::Living,
                    y: 64.0,
                    descending: false,
                    main_hand: Some(sunrise_world::collision_context::CollisionItem::EMPTY),
                },
                false,
            );
            let strider_shape = ask_outline_shape_with_context(
                &stub,
                &world,
                "minecraft:the_nether",
                BlockPos::new(1, 64, 1),
                BlockStateId(3),
                &strider_ctx,
                Some(PowderSnowSubject {
                    lava_walker: true,
                    ..Default::default()
                }),
            );
            assert!(strider_shape.is_some());
            assert!(lava_seen.load(Ordering::SeqCst));
            let ordinary_shape = ask_outline_shape_with_context(
                &stub,
                &world,
                "minecraft:the_nether",
                BlockPos::new(1, 64, 1),
                BlockStateId(3),
                &strider_ctx,
                Some(PowderSnowSubject::default()),
            );
            assert!(ordinary_shape.is_none());
            assert!(!lava_seen.load(Ordering::SeqCst));
        });
    }
}
