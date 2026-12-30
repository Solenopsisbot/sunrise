//! Vanilla's 7-or-8-tick transfer cooldown rule (`HopperBlockEntity.tryMoveInItem`) when a mod's
//! hopper inserts into a vanilla hopper through `ITEMS` (`insert_from_hopper` /
//! `insert_at_from_hopper`), a wrapped `ITEMS` handler or `STORAGE` (`insert_from_hopper`), and
//! the tick a vanilla hopper tells a mod's hopper it pushes into.
use super::*;
use crate::game::game_tests::tests::{TestServerGame, server_game};
use mod_api::{
    BlockEntityRef, ENTITY_AUTOMATION, Hooks, HostTransaction as _, ITEMS, ItemResource,
    ItemStorage, ModEntry, Mods, Overanswered, Registrar, RegistrationContext, ResourceHandler,
    STORAGE, ServerHost, SnapshotJournal, TransactionContext, TransactionError,
    resource_util::{CombinedResourceHandler, RangedResourceHandler},
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use sunrise_core::{geometry::Vec3, position::BlockPos};
use sunrise_gameplay_common::game::{
    GameGameExt1 as _, Resources, SideGame as _, chat_common::ChatCommonGameExt1 as _,
    native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _,
};
use sunrise_gameplay_common::hoppers::HopperState;
use sunrise_level::{
    chunk::Chunk,
    containers::{BlockEntity, ModBlockEntity, ModContainer},
};
use sunrise_sim::motion::PlayerMotion;

const DEST: [i32; 3] = [4, 64, 4];
const DEST_KEY: (i32, i32, i32) = (4, 64, 4);

fn hopper_game<'a>(resources: &'a mut Option<Arc<Resources>>) -> TestServerGame<'a> {
    let mut fixture = server_game(resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        game.build_registries();
        game.set_allow_commands(true);
        for x in -1..=1 {
            for z in -1..=1 {
                let mut chunk = Chunk::empty(x, z);
                chunk.lit = true;
                lp.common.lv.world.chunks.insert((x, z), Arc::new(chunk));
                lp.common
                    .lv
                    .block_ticks
                    .add_empty_chunk(BlockPos::new(x * 16, 0, z * 16).chunk())
                    .unwrap();
            }
        }
        game.hold_console_body(
            lp,
            Box::new(PlayerMotion::new(game.motion, Vec3::new(8.5, 64.0, 8.5))),
        );
        for command in [
            "forceload add 0 0",
            "fill 0 63 0 15 63 15 stone",
            "setblock 4 64 4 minecraft:hopper[facing=down,enabled=true]",
        ] {
            assert!(game.run_command(lp, command), "{command}");
        }
        game.update_chunk_tickets(lp);
    });
    fixture
}

fn stick_resource() -> ItemResource {
    let stack = mod_api::ItemStack::new(
        mod_api::__private::item_key("minecraft:stick").expect("minecraft:stick"),
        1,
    )
    .unwrap();
    ItemResource::of(&stack)
}

fn reset_dest_hopper(
    lp: &mut crate::game::server_side::ServerTurn,
    slot0: Option<ItemStack>,
    cooldown: i32,
    ticked: i64,
) {
    reset_slots(lp, slot0);
    lp.lv
        .hoppers
        .insert(DEST_KEY, HopperState { cooldown, ticked });
}

fn reset_slots(lp: &mut crate::game::server_side::ServerTurn, slot0: Option<ItemStack>) {
    let mut slots = vec![None; 5];
    slots[0] = slot0;
    lp.common
        .lv
        .world
        .block_entities
        .insert(DEST_KEY, BlockEntity::Chest(slots));
}

#[test]
#[ignore = "daily"]
fn hopper_source_insert_sets_seven_or_eight_tick_cooldown_by_build_order() {
    let mut resources = None;
    let mut fixture = hopper_game(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        let level = game.level(lp, "minecraft:overworld").unwrap();
        let stick = stick_resource();

        // Build order 1: target hopper already ticked at tick 100 (dest.ticked >= src.ticked) -> 7.
        reset_dest_hopper(lp, None, 0, 100);
        let items = level
            .capability(&mut game.at(lp), &ITEMS, DEST, None)
            .unwrap();
        let moved = (&mut game.at(lp) as &mut dyn ServerHost)
            .transaction(|host, tx| items.insert_from_hopper(host, tx, &stick, 1, 100));
        assert_eq!(moved, Ok(1));
        assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 7);

        // Build order 2: source hopper ticked at tick 100 before target hopper (dest.ticked == 99) -> 8.
        reset_dest_hopper(lp, None, 0, 99);
        let items = level
            .capability(&mut game.at(lp), &ITEMS, DEST, None)
            .unwrap();
        let moved = (&mut game.at(lp) as &mut dyn ServerHost)
            .transaction(|host, tx| items.insert_from_hopper(host, tx, &stick, 1, 100));
        assert_eq!(moved, Ok(1));
        assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 8);

        // Slot-addressed insert_at_from_hopper follows the exact same 7-vs-8 rule.
        reset_dest_hopper(lp, None, 0, 100);
        let items = level
            .capability(&mut game.at(lp), &ITEMS, DEST, None)
            .unwrap();
        let moved = (&mut game.at(lp) as &mut dyn ServerHost)
            .transaction(|host, tx| items.insert_at_from_hopper(host, tx, 2, &stick, 1, 100));
        assert_eq!(moved, Ok(1));
        assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 7);

        reset_dest_hopper(lp, None, 0, 99);
        let items = level
            .capability(&mut game.at(lp), &ITEMS, DEST, None)
            .unwrap();
        let moved = (&mut game.at(lp) as &mut dyn ServerHost)
            .transaction(|host, tx| items.insert_at_from_hopper(host, tx, 2, &stick, 1, 100));
        assert_eq!(moved, Ok(1));
        assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 8);

        // STORAGE::insert_from_hopper follows the exact same 7-vs-8 rule.
        reset_dest_hopper(lp, None, 0, 100);
        let storage = level
            .capability(&mut game.at(lp), &STORAGE, DEST, None)
            .unwrap();
        let moved = (&mut game.at(lp) as &mut dyn ServerHost)
            .transaction(|host, tx| storage.insert_from_hopper(host, tx, &stick, 1, 100));
        assert_eq!(moved, Ok(1));
        assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 7);

        reset_dest_hopper(lp, None, 0, 99);
        let storage = level
            .capability(&mut game.at(lp), &STORAGE, DEST, None)
            .unwrap();
        let moved = (&mut game.at(lp) as &mut dyn ServerHost)
            .transaction(|host, tx| storage.insert_from_hopper(host, tx, &stick, 1, 100));
        assert_eq!(moved, Ok(1));
        assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 8);

        // Ordinary insert without hopper source always sets 8 even when dest already ticked.
        reset_dest_hopper(lp, None, 0, 100);
        let items = level
            .capability(&mut game.at(lp), &ITEMS, DEST, None)
            .unwrap();
        let moved = (&mut game.at(lp) as &mut dyn ServerHost)
            .transaction(|host, tx| items.insert(host, tx, &stick, 1));
        assert_eq!(moved, Ok(1));
        assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 8);
    });
}

#[test]
#[ignore = "daily"]
fn hopper_source_insert_leaves_filled_or_custom_cooldown_and_rolls_back() {
    let mut resources = None;
    let mut fixture = hopper_game(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        let level = game.level(lp, "minecraft:overworld").unwrap();
        let stick = stick_resource();

        // Non-empty target hopper keeps its existing cooldown in both build orders.
        for (dest_ticked, src_ticked) in [(100, 100), (99, 100)] {
            reset_dest_hopper(
                lp,
                Some(ItemStack::new("minecraft:stick", 1)),
                3,
                dest_ticked,
            );
            let items = level
                .capability(&mut game.at(lp), &ITEMS, DEST, None)
                .unwrap();
            let moved = (&mut game.at(lp) as &mut dyn ServerHost)
                .transaction(|host, tx| items.insert_from_hopper(host, tx, &stick, 1, src_ticked));
            assert_eq!(moved, Ok(1));
            assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 3);
        }

        // Empty target hopper on a custom cooldown (> 8) keeps its custom cooldown.
        reset_dest_hopper(lp, None, 20, 100);
        let items = level
            .capability(&mut game.at(lp), &ITEMS, DEST, None)
            .unwrap();
        let moved = (&mut game.at(lp) as &mut dyn ServerHost)
            .transaction(|host, tx| items.insert_from_hopper(host, tx, &stick, 1, 100));
        assert_eq!(moved, Ok(1));
        assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 20);

        // Aborting the transaction rolls back both the inserted item and the 7-tick cooldown.
        reset_dest_hopper(lp, None, 0, 100);
        let items = level
            .capability(&mut game.at(lp), &ITEMS, DEST, None)
            .unwrap();
        let aborted = (&mut game.at(lp) as &mut dyn ServerHost).transaction(|host, tx| {
            assert_eq!(items.insert_from_hopper(host, tx, &stick, 1, 100), Ok(1));
            Err::<(), ()>(())
        });
        assert!(aborted.is_err());
        assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 0);
        assert!(
            lp.common
                .lv
                .world
                .block_entities
                .get(&DEST_KEY)
                .unwrap()
                .slots()
                .iter()
                .all(Option::is_none)
        );
    });
}

#[test]
#[ignore = "daily"]
fn hopper_source_insert_keeps_its_cooldown_rule_through_wrapped_handlers() {
    let mut resources = None;
    let mut fixture = hopper_game(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        let level = game.level(lp, "minecraft:overworld").unwrap();
        let stick = stick_resource();
        type Wrap = fn(&mut dyn ServerHost, Items) -> Items;
        type Items = Box<dyn ResourceHandler<ItemResource>>;
        let wraps: [(&str, Wrap); 3] = [
            ("combined", |host, items| {
                Box::new(CombinedResourceHandler::new(host, vec![items]))
            }),
            ("ranged", |host, items| {
                Box::new(RangedResourceHandler::of(host, items, 1..4).unwrap())
            }),
            ("ranged over combined", |host, items| {
                let combined = CombinedResourceHandler::new(host, vec![items]);
                Box::new(RangedResourceHandler::of(host, Box::new(combined), 1..4).unwrap())
            }),
        ];
        for (name, wrap) in wraps {
            // The target hopper ticked at or after the source -> 7, before it -> 8.
            for (dest_ticked, cooldown) in [(100, 7), (99, 8)] {
                for slot in [None, Some(2)] {
                    reset_dest_hopper(lp, None, 0, dest_ticked);
                    let items = level
                        .capability(&mut game.at(lp), &ITEMS, DEST, None)
                        .unwrap();
                    let wrapped = wrap(&mut game.at(lp), Box::new(items));
                    let moved = (&mut game.at(lp) as &mut dyn ServerHost).transaction(
                        |host, tx| match slot {
                            Some(slot) => {
                                wrapped.insert_at_from_hopper(host, tx, slot, &stick, 1, 100)
                            }
                            None => wrapped.insert_from_hopper(host, tx, &stick, 1, 100),
                        },
                    );
                    assert_eq!(moved, Ok(1), "{name}, slot {slot:?}");
                    assert_eq!(
                        game.hopper_cooldown(lp, DEST_KEY),
                        cooldown,
                        "{name}, slot {slot:?}, target ticked at {dest_ticked}"
                    );
                }
            }
        }
    });
}

/// Below the vanilla hopper or dropper at `DEST`.
const UNDER: [i32; 3] = [4, 63, 4];
const UNDER_KEY: (i32, i32, i32) = (4, 63, 4);

/// A mod's hopper: one slot, a transfer cooldown and the tick it last ticked.
#[derive(Clone, Debug, Default, PartialEq)]
struct ModHopperState {
    held: Option<mod_api::ItemStack>,
    cooldown: i32,
    ticked: i64,
}

/// The mod hopper's journaled store. `told` keeps each insert's source tick, aborted ones too.
#[derive(Default)]
struct ModHopper {
    state: Mutex<ModHopperState>,
    told: Mutex<Vec<Option<i64>>>,
    overanswers: AtomicBool,
}

impl SnapshotJournal for ModHopper {
    type Snapshot = ModHopperState;
    fn create_snapshot(&self) -> ModHopperState {
        self.state.lock().unwrap().clone()
    }
    fn revert_to_snapshot(&self, snapshot: ModHopperState) {
        *self.state.lock().unwrap() = snapshot;
    }
}

/// The mod hopper's `ITEMS` handler. It takes sticks alone, into its block entity's container
/// slot where `slot` names one, else into its own store.
struct ModHopperItems {
    hopper: Arc<ModHopper>,
    slot: Option<BlockEntityRef>,
}

impl ModHopperItems {
    fn held(&self, host: &dyn ServerHost) -> Option<mod_api::ItemStack> {
        match self.slot {
            Some(entity) => entity.item_slot(host, 0).unwrap(),
            None => self.hopper.state.lock().unwrap().held.clone(),
        }
    }
    fn take_in(
        &self,
        host: &mut dyn ServerHost,
        tx: &TransactionContext,
        resource: &ItemResource,
        amount: u32,
        source_ticked: Option<i64>,
    ) -> Result<u32, TransactionError<Overanswered>> {
        self.hopper.told.lock().unwrap().push(source_ticked);
        if mod_api::__private::item_key_id(resource.item()) != Some("minecraft:stick") {
            return Ok(0);
        }
        self.hopper.update_snapshots(host, tx)?;
        let held = self.held(host);
        let filled = resource.to_stack(held.as_ref().map_or(0, |stack| stack.count()) + amount);
        if let Some(entity) = self.slot {
            entity.set_item_slot(host, tx, 0, filled.clone()).unwrap();
        }
        let mut state = self.hopper.state.lock().unwrap();
        state.held = filled;
        if held.is_none() {
            let ticked = state.ticked;
            state.cooldown = 8 - i32::from(source_ticked.is_some_and(|source| ticked >= source));
        }
        Ok(amount + u32::from(self.hopper.overanswers.load(Ordering::Relaxed)))
    }
}

impl ResourceHandler<ItemResource> for ModHopperItems {
    fn size(&self, _: &mut dyn ServerHost) -> usize {
        1
    }
    fn resource(&self, host: &mut dyn ServerHost, _: usize) -> Option<ItemResource> {
        self.held(host).as_ref().map(ItemResource::of)
    }
    fn amount(&self, host: &mut dyn ServerHost, _: usize) -> i64 {
        self.held(host).map_or(0, |stack| i64::from(stack.count()))
    }
    fn capacity(&self, _: &mut dyn ServerHost, _: usize, _: Option<&ItemResource>) -> i64 {
        64
    }
    fn insert_at(
        &self,
        host: &mut dyn ServerHost,
        tx: &TransactionContext,
        _: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        self.take_in(host, tx, resource, amount, None)
    }
    fn insert_from_hopper(
        &self,
        host: &mut dyn ServerHost,
        tx: &TransactionContext,
        resource: &ItemResource,
        amount: u32,
        source_ticked_game_time: i64,
    ) -> Result<u32, TransactionError<Overanswered>> {
        self.take_in(host, tx, resource, amount, Some(source_ticked_game_time))
    }
    fn extract_at(
        &self,
        _: &mut dyn ServerHost,
        _: &TransactionContext,
        _: usize,
        _: &ItemResource,
        _: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        Ok(0)
    }
}

/// Answers for the mod hopper as a lodestone with no container, a barrel with a mod container
/// and a pig.
struct ModHopperMod(Arc<ModHopper>);

#[mod_api::__subscriptions]
impl Hooks for ModHopperMod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let (lodestone, barrel) = (
            r.block_key("minecraft:lodestone"),
            r.block_key("minecraft:barrel"),
        );
        let hopper = Arc::clone(&self.0);
        r.block_capability(&ITEMS, &lodestone, move |_, _, _, _, offer| {
            let hopper = Arc::clone(&hopper);
            offer.offer(|| Box::new(ModHopperItems { hopper, slot: None }));
        });
        let hopper = Arc::clone(&self.0);
        r.block_capability_before_game(&ITEMS, &barrel, move |_, _, _, slot, offer| {
            let hopper = Arc::clone(&hopper);
            offer.offer(|| Box::new(ModHopperItems { hopper, slot }));
        });
        let hopper = Arc::clone(&self.0);
        r.entity_capability(&ENTITY_AUTOMATION, "minecraft:pig", move |_, _, _| {
            let hopper = Arc::clone(&hopper);
            Some(Box::new(ModHopperItems { hopper, slot: None }))
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ModTarget {
    Items,
    Container,
    Entity,
}

/// Runs `test` for each of `targets`, a mod hopper under a vanilla hopper at `DEST` facing down.
/// The pig stays, so `Entity` goes last.
fn with_mod_hopper(
    targets: &[ModTarget],
    test: impl Fn(
        ModTarget,
        &mut crate::game::ServerGame<'_>,
        &mut crate::game::server_side::ServerTurn,
        &ModHopper,
    ),
) {
    let hopper = Arc::new(ModHopper::default());
    let mods: Mods = vec![ModEntry::new(
        "mod_hopper",
        Box::new(ModHopperMod(Arc::clone(&hopper))),
    )]
    .into();
    sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
    mod_platform::testing::with_mods(mods, || {
        let mut resources = None;
        let mut fixture = hopper_game(&mut resources);
        fixture.game_mut().with_turn(|game, lp| {
            for &target in targets {
                hopper.overanswers.store(false, Ordering::Relaxed);
                lp.common.lv.world.block_entities.remove(&UNDER_KEY);
                let block = match target {
                    ModTarget::Items => "minecraft:lodestone",
                    ModTarget::Container => "minecraft:barrel",
                    ModTarget::Entity => "minecraft:air",
                };
                let state = game.pack.assets.registry.default_state(block).unwrap();
                lp.common
                    .lv
                    .world
                    .set(UNDER[0], UNDER[1], UNDER[2], state)
                    .unwrap();
                match target {
                    ModTarget::Items => {}
                    ModTarget::Container => {
                        let container = ModContainer {
                            slots: 1,
                            faces: std::array::from_fn(|_| vec![0]),
                            inputs: vec![0],
                            ..Default::default()
                        };
                        lp.common.lv.world.block_entities.set_mod_containers(
                            [(state.0, Arc::new(container))].into_iter().collect(),
                        );
                        let mut entity =
                            ModBlockEntity::new("mod_hopper:hopper".into(), Default::default());
                        entity.items = vec![None];
                        lp.common
                            .lv
                            .world
                            .block_entities
                            .insert(UNDER_KEY, BlockEntity::Mod(Box::new(entity)));
                    }
                    ModTarget::Entity => {
                        assert!(game.run_command(lp, "summon minecraft:pig 4.5 63 4.5 {NoAI:1b}"));
                    }
                }
                test(target, game, lp, &hopper);
            }
        });
    });
}

impl ModHopper {
    fn reset(&self, ticked: i64) {
        *self.state.lock().unwrap() = ModHopperState {
            ticked,
            ..Default::default()
        };
        self.told.lock().unwrap().clear();
    }
    fn cooldown(&self) -> i32 {
        self.state.lock().unwrap().cooldown
    }
    fn count(&self) -> u32 {
        let state = self.state.lock().unwrap();
        state.held.as_ref().map_or(0, |stack| stack.count())
    }
    fn told(&self) -> Vec<Option<i64>> {
        std::mem::take(&mut self.told.lock().unwrap())
    }
}

fn dest_slots(lp: &crate::game::server_side::ServerTurn) -> Vec<Option<ItemStack>> {
    let entities = &lp.common.lv.world.block_entities;
    entities.get(&DEST_KEY).unwrap().slots().to_vec()
}

fn empty_mod_container(lp: &mut crate::game::server_side::ServerTurn) {
    if let Some(BlockEntity::Mod(entity)) = lp.common.lv.world.block_entities.get_mut(&UNDER_KEY) {
        entity.items = vec![None];
    }
}

#[test]
#[ignore = "daily"]
fn vanilla_hopper_push_tells_a_mod_hopper_its_last_tick() {
    with_mod_hopper(
        &[ModTarget::Items, ModTarget::Container, ModTarget::Entity],
        |target, game, lp, hopper| {
            // The mod hopper ticked at or after the source -> 7, before it -> 8.
            for (dest_ticked, cooldown) in [(100, 7), (99, 8)] {
                hopper.reset(dest_ticked);
                empty_mod_container(lp);
                reset_dest_hopper(lp, Some(ItemStack::new("minecraft:stick", 2)), 1, 99);
                game.level_data.game_time = 100;
                game.tick_hopper(lp, DEST_KEY);
                assert_eq!(hopper.told(), [Some(100)], "{target:?}");
                assert_eq!(
                    (hopper.count(), hopper.cooldown()),
                    (1, cooldown),
                    "{target:?}"
                );
                assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 8);

                // A filled mod hopper is told the tick too, and keeps its cooldown.
                game.level_data.game_time = 108;
                lp.lv.hoppers.get_mut(&DEST_KEY).unwrap().cooldown = 1;
                game.tick_hopper(lp, DEST_KEY);
                assert_eq!(hopper.told(), [Some(108)], "{target:?}");
                assert_eq!(
                    (hopper.count(), hopper.cooldown()),
                    (2, cooldown),
                    "{target:?}"
                );
                assert!(dest_slots(lp).iter().all(Option::is_none));
            }
            if target == ModTarget::Container {
                let entity = lp.common.lv.world.block_entities.get(&UNDER_KEY).unwrap();
                assert_eq!(entity.slots(), [Some(ItemStack::new("minecraft:stick", 2))]);
            }

            // A sleeping hopper's tick is current when it wakes; one that never ticked tells 0.
            hopper.reset(200);
            empty_mod_container(lp);
            reset_dest_hopper(lp, None, 0, 100);
            game.level_data.game_time = 200;
            game.tick_sleeping_hopper(lp, DEST_KEY);
            let stick = Some(ItemStack::new("minecraft:stick", 1));
            reset_slots(lp, stick.clone());
            game.hopper_try_move_items(lp, DEST_KEY);
            assert_eq!((hopper.told(), hopper.cooldown()), (vec![Some(200)], 7));
            hopper.reset(0);
            empty_mod_container(lp);
            reset_slots(lp, stick);
            lp.lv.hoppers.remove(&DEST_KEY);
            game.hopper_try_move_items(lp, DEST_KEY);
            assert_eq!((hopper.told(), hopper.cooldown()), (vec![Some(0)], 7));
        },
    );
}

#[test]
#[ignore = "daily"]
fn vanilla_hopper_push_tells_its_tick_past_a_refusal_and_rolls_back() {
    with_mod_hopper(
        &[ModTarget::Items, ModTarget::Container],
        |target, game, lp, hopper| {
            let stone = Some(ItemStack::new("minecraft:stone", 3));
            let stick = Some(ItemStack::new("minecraft:stick", 1));

            // The refused stone stays, and the stick after it goes in with the same tick.
            hopper.reset(100);
            reset_dest_hopper(lp, stone.clone(), 0, 100);
            *lp.common
                .lv
                .world
                .block_entities
                .get_mut(&DEST_KEY)
                .and_then(|entity| entity.slot_mut(1))
                .unwrap() = stick.clone();
            game.hopper_try_move_items(lp, DEST_KEY);
            assert_eq!(hopper.told(), [Some(100), Some(100)], "{target:?}");
            assert_eq!((hopper.count(), hopper.cooldown()), (1, 7), "{target:?}");
            assert_eq!(dest_slots(lp), [stone, None, None, None, None]);

            // An answer beyond the offer undoes the item and the cooldown.
            hopper.reset(100);
            empty_mod_container(lp);
            hopper.overanswers.store(true, Ordering::Relaxed);
            reset_dest_hopper(lp, stick.clone(), 0, 100);
            game.hopper_try_move_items(lp, DEST_KEY);
            assert_eq!(hopper.told(), [Some(100)], "{target:?}");
            assert_eq!((hopper.count(), hopper.cooldown()), (0, 0), "{target:?}");
            assert_eq!(dest_slots(lp), [stick, None, None, None, None]);
            assert_eq!(game.hopper_cooldown(lp, DEST_KEY), 0);
            if let Some(entity) = lp.common.lv.world.block_entities.get(&UNDER_KEY) {
                assert_eq!(entity.slots(), [None]);
            }
        },
    );
}

#[test]
#[ignore = "daily"]
fn dropper_push_tells_a_mod_hopper_no_tick() {
    with_mod_hopper(
        &[ModTarget::Items, ModTarget::Container, ModTarget::Entity],
        |target, game, lp, hopper| {
            hopper.reset(100);
            let properties = [("facing".to_owned(), "down".to_owned())];
            let dropper = sunrise_world::chunk::BlockState {
                name: "minecraft:dropper".to_owned(),
                properties: properties.into_iter().collect(),
            };
            let dropper = game.pack.assets.registry.resolve(&dropper).unwrap();
            lp.common
                .lv
                .world
                .set(DEST[0], DEST[1], DEST[2], dropper)
                .unwrap();
            let mut slots = vec![None; 9];
            slots[0] = Some(ItemStack::new("minecraft:stick", 1));
            lp.common
                .lv
                .world
                .block_entities
                .insert(DEST_KEY, BlockEntity::Chest(slots));
            // A tick left behind by an earlier hopper there is not the dropper's.
            let state = HopperState {
                cooldown: 0,
                ticked: 100,
            };
            lp.lv.hoppers.insert(DEST_KEY, state);
            let pos = BlockPos::new(DEST[0], DEST[1], DEST[2]);
            game.dispense_from(lp, pos, dropper).unwrap();
            assert_eq!(hopper.told(), [None], "{target:?}");
            assert_eq!((hopper.count(), hopper.cooldown()), (1, 8), "{target:?}");
            assert!(dest_slots(lp).iter().all(Option::is_none));
        },
    );
}
