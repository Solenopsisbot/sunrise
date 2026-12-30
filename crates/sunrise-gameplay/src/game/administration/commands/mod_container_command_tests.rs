//! What Java's `Container` callers do with a mod's `ModContainer`: `setItem` with and without
//! `setChanged()`, slots that are only an item handler, and a level no tick has run in.
use super::Owner;
use crate::game::native_entity_refs::tests::{
    prepare_entity_ticking_neighborhood, run_fresh_cases, with_game_at,
};
use crate::game::server_side::ServerTurn;
use crate::game::server_side::commands_server::clone_writes_tests::run;
use crate::game::server_side::native_menus::tests::watched_guest;
use crate::game::server_side::players::ServerPlayers;
use mod_api::{
    AnalogOutputEvent, Block, BlockEntityPart, BlockPart, BlocksEvent, ContentsChangedEvent,
    HasAnalogOutputEvent, Hooks, ITEMS, LevelHost, LevelRandomHost, MenuPart, MenuSlotChangedEvent,
    ModContainer, ModEntry, Mods, PreRemoveSideEffectsEvent, Registrar, RegistrationContext,
    STORAGE, ServerHost,
};
use std::sync::{Arc, Mutex, PoisonError};
use sunrise_core::nbt::Tag;
use sunrise_core::position::{BlockPos, ChunkPos};
use sunrise_core::ticks::{TickArea, TickTypeId};
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
use sunrise_gameplay_common::game::server_side::native_menus::tests::sent;
use sunrise_gameplay_common::game::{Dim, GameGameExt1 as _, SideGame as _};
use sunrise_gameplay_common::world_biomes;
use sunrise_items::items::ItemStack;
use sunrise_level::chunk::PendingContainerLoot;
use sunrise_level::containers::{BlockEntity, ModMenuType};
use sunrise_protocol::packets::play::Clientbound;
use sunrise_sim::lan::menu::Slots;

type Game<'a> = crate::game::ServerGame<'a>;

const PLAIN: &str = "containerflags:plain";
const SILENT: &str = "containerflags:silent";
const HANDLER: &str = "containerflags:handler";
const MENU: &str = "containerflags:menu";
const TABLE: &str = "minecraft:chests/simple_dungeon";
const COBBLESTONE: &str =
    "loot {pools:[{rolls:1,entries:[{type:\"minecraft:item\",name:\"minecraft:cobblestone\"}]}]}";

const GOLDEN_HORSE_ARMOR: &str = "loot {pools:[{rolls:1,entries:[{type:\"minecraft:item\",name:\"minecraft:golden_horse_armor\"}]}]}";

/// What the fixture's parts heard since the last [`heard`].
#[derive(Debug, PartialEq)]
enum Heard {
    ContentsChanged,
    MenuSlot(usize, Option<(String, u32)>),
    Removed { stacks: usize },
}
static HEARD: Mutex<Vec<Heard>> = Mutex::new(Vec::new());
fn hear(what: Heard) {
    HEARD
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(what);
}
fn heard() -> Vec<Heard> {
    std::mem::take(&mut *HEARD.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Three blocks whose comparator output is the vanilla read of their five slots.
#[derive(Clone)]
struct Machines;
#[mod_api::__subscriptions]
impl Hooks for Machines {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let kind = r
            .block_entity_type("machine")
            .blocks(&[PLAIN, SILENT, HANDLER])
            .build();
        r.block_entity_part(&kind, self.clone()).unwrap();
        r.menu_part(MENU, self.clone());
        let slots = ModContainer {
            slots: 5,
            faces: std::array::from_fn(|_| (0..5).collect()),
            inputs: (0..5).collect(),
            outputs: (0..5).collect(),
            menu: Some("minecraft:hopper".into()),
            ..Default::default()
        };
        for (block, container) in [
            (PLAIN, slots.clone()),
            (SILENT, slots.clone().with_silent_set_item(true)),
            (HANDLER, slots.with_handler_only(true)),
        ] {
            let block = r.block_key(block);
            r.block_container(&block, container);
        }
    }
    fn blocks(&self, _: &RegistrationContext, event: &mut BlocksEvent<'_>) {
        for block in [PLAIN, SILENT, HANDLER] {
            event
                .register(Block::new(block, "minecraft:stone").with_item(false))
                .unwrap();
        }
    }
}
#[mod_api::sunrise_part]
impl BlockEntityPart for Machines {
    fn pre_remove_side_effects(
        &self,
        _: &mut dyn LevelRandomHost,
        event: &mut PreRemoveSideEffectsEvent<'_>,
    ) {
        let slots = 0..event.entity.item_slots() as u32;
        let stacks = slots
            .filter(|&slot| event.entity.item_slot(slot).is_some())
            .count();
        hear(Heard::Removed { stacks });
    }
}
#[mod_api::sunrise_part]
impl MenuPart for Machines {
    fn menu_slot_changed(&self, _: &mut dyn ServerHost, event: &mut MenuSlotChangedEvent<'_>) {
        for change in event.changed {
            let after = change.after.as_ref().map(|stack| {
                let item = mod_api::__private::item_key_id(stack.item()).unwrap();
                (item.to_owned(), stack.count())
            });
            hear(Heard::MenuSlot(change.slot, after));
        }
    }
}
#[mod_api::sunrise_part]
impl BlockPart for Machines {
    fn has_analog_output(&self, _: &dyn LevelHost, event: &mut HasAnalogOutputEvent) {
        event.output = true;
    }
    fn analog_output(&self, host: &mut dyn LevelRandomHost, event: &mut AnalogOutputEvent) {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        event.output = host.container_signal(pos).unwrap();
    }
    fn contents_changed(&self, _: &mut dyn ServerHost, _: &mut ContentsChangedEvent) {
        hear(Heard::ContentsChanged);
    }
}

/// Runs `test` in an opened Overworld with a stone floor at y 63, before any tick. The parts are
/// process-wide, so each test is its own process.
fn with_machines(name: &str, test: impl FnOnce(&mut Game<'_>, &mut ServerTurn)) {
    let path = format!("{}::{name}", module_path!().split_once("::").unwrap().1);
    if run_fresh_cases(&path, "SUNRISE_MOD_CONTAINER_COMMANDS_CHILD", &["run"]) {
        return;
    }
    let mods: Mods = vec![ModEntry::new("containerflags", Box::new(Machines))].into();
    mod_platform::__private::install(mods.clone());
    sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
    let base = crate::prepared_test_root::prepared_root(&[]);
    let root =
        sunrise_gameplay_common::game::mods::content_root(&base, &Default::default()).unwrap();
    with_game_at(root.prepared().to_path_buf(), |game| {
        game.with_turn(|game, lp| {
            game.options.dedicated = Some(Vec::new());
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            game.set_allow_commands(true);
            game.load_server_loot();
            game.build_registries();
            game.native_level_opened(lp, Dim::Overworld);
            ok(game, lp, "fill 0 63 0 15 63 15 minecraft:stone");
            test(game, lp);
        });
    });
}

fn ok(game: &mut Game<'_>, lp: &mut ServerTurn, command: &str) {
    let (worked, said) = run(game, lp, command);
    assert!(worked, "{command}: {said:?}");
}

/// The stack in the first slot of the block at `pos`, whatever Java calls the block entity.
fn first(lp: &ServerTurn, pos: [i32; 3]) -> Option<(String, u32)> {
    let entity = lp.common.lv.world.block_entities.get(&pos.into())?;
    let stack = entity.slots().first()?.as_ref()?;
    Some((stack.item.to_string(), stack.count))
}

fn stack(item: &str, count: u32) -> Option<(String, u32)> {
    Some((item.to_owned(), count))
}

/// A comparator south of the block at `x`, reading it: settled, then whether a write woke it.
struct Comparator(BlockPos);
impl Comparator {
    fn beside(game: &mut Game<'_>, lp: &mut ServerTurn, block: &str, x: i32) -> Self {
        ok(game, lp, &format!("setblock {x} 64 4 {block}"));
        ok(
            game,
            lp,
            &format!("setblock {x} 64 5 minecraft:comparator[facing=north]"),
        );
        let comparator = Self(BlockPos::new(x, 64, 5));
        comparator.tick(game, lp);
        assert!(!comparator.woken(game, lp), "{block}: not settled");
        comparator
    }
    fn woken(&self, game: &Game<'_>, lp: &ServerTurn) -> bool {
        let state = lp.common.lv.world.block(self.0.x, self.0.y, self.0.z);
        let kind = TickTypeId(u32::from(game.res.behaviours().block(state).0));
        lp.common.lv.block_ticks.blocks.has_scheduled(self.0, kind)
    }
    /// Runs the comparator's scheduled tick: its output.
    fn tick(&self, game: &mut Game<'_>, lp: &mut ServerTurn) -> i32 {
        let area = TickArea::new(self.0, self.0);
        lp.common.lv.block_ticks.blocks.clear_area(area);
        game.with_level(lp, |b, level, ticks| {
            b.scheduled_block_tick(level, ticks, self.0)
        });
        let outputs = &lp.common.lv.block_ticks.comparator_outputs;
        outputs.get(&self.0).copied().unwrap_or(0)
    }
}

/// `HopperBlockEntity.setItem` and a mod's like it leave `setChanged()` out, so `/item replace` and
/// `/loot replace` wake no comparator; `LootCommand.blockDistribute` calls `setChanged()` itself.
#[test]
#[ignore = "daily"]
fn a_silent_set_item_wakes_no_comparator() {
    with_machines("a_silent_set_item_wakes_no_comparator", |game, lp| {
        for (x, block, announces) in [
            (2, PLAIN, true),
            (4, SILENT, false),
            (6, "minecraft:hopper", false),
            (8, "minecraft:dropper", true),
        ] {
            let comparator = Comparator::beside(game, lp, block, x);
            let pos = [x, 64, 4];

            lp.common.lv.world.modified.clear();
            let item = format!("item replace block {x} 64 4 container.0 with minecraft:stone 64");
            ok(game, lp, &item);
            assert_eq!(first(lp, pos), stack("minecraft:stone", 64), "{block}");
            assert_eq!(comparator.woken(game, lp), announces, "{block}: /item");
            assert_eq!(
                lp.common.lv.world.modified.contains(&(0, 0)),
                announces,
                "{block}: chunk dirty matches setChanged()"
            );
            comparator.tick(game, lp);

            lp.common.lv.world.modified.clear();
            let loot = format!("loot replace block {x} 64 4 container.0 {COBBLESTONE}");
            ok(game, lp, &loot);
            assert_eq!(first(lp, pos), stack("minecraft:cobblestone", 1), "{block}");
            assert_eq!(
                comparator.woken(game, lp),
                announces,
                "{block}: /loot replace"
            );
            assert_eq!(
                lp.common.lv.world.modified.contains(&(0, 0)),
                announces,
                "{block}: /loot replace dirty matches setChanged()"
            );
            comparator.tick(game, lp);

            // Empty again, so the inserted item changes the comparator's output.
            let empty = format!("item replace block {x} 64 4 container.0 with minecraft:air");
            ok(game, lp, &empty);
            assert_eq!(comparator.tick(game, lp), 0, "{block}");
            lp.common.lv.world.modified.clear();
            ok(game, lp, &format!("loot insert {x} 64 4 {COBBLESTONE}"));
            assert_eq!(first(lp, pos), stack("minecraft:cobblestone", 1), "{block}");
            assert!(comparator.woken(game, lp), "{block}: /loot insert");
            assert!(
                lp.common.lv.world.modified.contains(&(0, 0)),
                "{block}: /loot insert marks chunk dirty"
            );
            assert_eq!(comparator.tick(game, lp), 1, "{block}");
        }
    });
}

/// `BlockItemAccessor.getContainer`, `getRedstoneSignalFromBlockEntity` and `preRemoveSideEffects`
/// ask `instanceof Container`; the menu, `ITEMS`, `STORAGE` and a hopper do not.
#[test]
#[ignore = "daily"]
fn handler_only_slots_are_no_container() {
    with_machines("handler_only_slots_are_no_container", |game, lp| {
        ok(game, lp, "setblock 14 64 14 minecraft:barrel");
        let not_a =
            |role: &str, x: i32| Some(format!("{role} position {x}, 64, 4 is not a container"));
        for (x, block, container) in [
            (2, PLAIN, true),
            (4, HANDLER, false),
            (8, "minecraft:dropper", true),
        ] {
            let comparator = Comparator::beside(game, lp, block, x);
            let at = format!("{x} 64 4");
            for (role, command) in [
                (
                    "Target",
                    format!("item replace block {at} container.0 with minecraft:stone"),
                ),
                (
                    "Target",
                    format!(
                        "item modify block {at} container.0 {{type:\"minecraft:set_count\",count:7}}"
                    ),
                ),
                (
                    "Source",
                    format!("item replace block 14 64 14 container.0 from block {at} container.0"),
                ),
                (
                    "Target",
                    format!("loot replace block {at} container.0 {COBBLESTONE}"),
                ),
                ("Target", format!("loot insert {at} {COBBLESTONE}")),
                (
                    "Source",
                    format!("execute if items block {at} container.0 minecraft:cobblestone"),
                ),
            ] {
                let (worked, said) = run(game, lp, &command);
                assert_eq!(worked, container, "{block}: {command}: {said:?}");
                if !container {
                    assert_eq!(said, not_a(role, x), "{command}");
                }
            }
            assert_eq!(
                first(lp, [x, 64, 4]).is_some(),
                container,
                "{block}: only a container was written"
            );

            // A hopper above gives the block its one item, whether it is a container or a handler.
            ok(
                game,
                lp,
                &format!("setblock {x} 65 4 minecraft:hopper[facing=down]"),
            );
            ok(
                game,
                lp,
                &format!("item replace block {x} 65 4 container.0 with minecraft:diamond"),
            );
            let count = |lp: &ServerTurn| -> u32 {
                let entity = &lp.common.lv.world.block_entities.get(&(x, 64, 4)).unwrap();
                entity.slots().iter().flatten().map(|s| s.count).sum()
            };
            let before = count(lp);
            game.hopper_try_move_items(lp, (x, 65, 4));
            assert_eq!(
                count(lp),
                before + 1,
                "{block}: the hopper reaches the slots"
            );
            ok(game, lp, &format!("setblock {x} 65 4 minecraft:air"));

            let level = game.level(lp, "minecraft:overworld").unwrap();
            {
                let host: &mut dyn ServerHost = &mut game.at(lp);
                let items = level.capability(host, &ITEMS, [x, 64, 4], None).unwrap();
                let held: i64 = (0..items.size(host)).map(|i| items.amount(host, i)).sum();
                assert_eq!(held, i64::from(before) + 1, "{block}: ITEMS");
                assert!(
                    level.capability(host, &STORAGE, [x, 64, 4], None).is_some(),
                    "{block}: STORAGE"
                );
            }
            if block != "minecraft:dropper" {
                let key = (x, 64, 4);
                assert_eq!(
                    game.common.mod_menu_at(&lp.common, key),
                    Some("minecraft:hopper"),
                    "{block}"
                );
                assert!(game.common.open_mod_menu(&mut lp.common, key), "{block}");
                assert_eq!(lp.common.lv.world.container_slot_count(key), Some(5));
            }

            assert_eq!(
                comparator.tick(game, lp) > 0,
                container,
                "{block}: the vanilla comparator read"
            );

            let entities = &mut lp.common.lv.world.block_entities;
            let entity = entities.get_mut(&(x, 64, 4)).unwrap();
            let full = vec![Some(ItemStack::new("minecraft:emerald", 3)); entity.slots().len()];
            entity.replace_slots(&full);
            let emeralds = |lp: &ServerTurn| {
                let items = lp.common.lv.bodies.items.iter();
                items
                    .filter(|(_, item)| &*item.stack.item == "minecraft:emerald")
                    .count()
            };
            let before = emeralds(lp);
            let air = game
                .pack
                .assets
                .registry
                .default_state("minecraft:air")
                .unwrap();
            game.level_set(lp, [x, 64, 4], air).unwrap();
            assert_eq!(
                emeralds(lp) > before,
                container,
                "{block}: only a container scatters its slots"
            );
        }
    });
}

/// `/tick freeze` before the first tick: no block entity pass has run, and `/item` still knows the
/// mod's container.
#[test]
#[ignore = "daily"]
fn a_level_frozen_before_its_first_tick_knows_its_mod_containers() {
    with_machines(
        "a_level_frozen_before_its_first_tick_knows_its_mod_containers",
        |game, lp| {
            ok(game, lp, "tick freeze");
            ok(game, lp, &format!("setblock 2 64 4 {PLAIN}"));
            assert_eq!(
                game.slots_named(lp, &Owner::Block([2, 64, 4]), "container.*")
                    .len(),
                5
            );
            ok(
                game,
                lp,
                "item replace block 2 64 4 container.0 with minecraft:stone",
            );
            assert_eq!(first(lp, [2, 64, 4]), stack("minecraft:stone", 1));
        },
    );
}

/// Whether the chunk of every block here is marked unsaved.
fn unsaved(lp: &ServerTurn) -> bool {
    lp.common.lv.world.modified.contains(&(0, 0))
}

/// Opens the block at `pos` as `MENU` for the watched guest.
fn open_menu(game: &mut Game<'_>, lp: &mut ServerTurn, pos: (i32, i32, i32)) {
    let kind: &'static ModMenuType = Box::leak(Box::new(ModMenuType {
        id: MENU,
        owner: "containerflags",
        slots: 5,
        player_inventory: true,
        player_equipment: false,
        data_slots: 0,
        owned_slots: None,
        results: Vec::new(),
        inputs: Vec::new(),
        crafting: None,
        links: None,
    }));
    let host = game.server.lan.as_mut().unwrap();
    host.hub.open_container(
        &lp.common.lv.world,
        1,
        "minecraft:hopper",
        Tag::String("test".into()),
        pos,
        Slots::Block(pos),
        vec![None; 5],
        None,
        &mut ServerPlayers::new(&mut game.server.players, &mut lp.common.pl, &mut lp.pl),
    );
    host.hub.guests.update(0, |guest| {
        guest.menu.as_mut().unwrap().mod_type = Some(kind);
    });
}

/// `AbstractContainerMenu.broadcastChanges` reads the slots every tick, whether or not `setChanged()` ran.
#[test]
#[ignore = "daily"]
fn an_open_menu_sees_a_silent_set_item() {
    with_machines("an_open_menu_sees_a_silent_set_item", |game, lp| {
        let rx = watched_guest(game, lp);
        for (x, block, announces) in [(2, PLAIN, true), (4, SILENT, false)] {
            let comparator = Comparator::beside(game, lp, block, x);
            open_menu(game, lp, (x, 64, 4));
            for (command, item) in [
                (
                    format!("item replace block {x} 64 4 container.3 with minecraft:stone 64"),
                    ("minecraft:stone".to_owned(), 64),
                ),
                (
                    format!("loot replace block {x} 64 4 container.3 {COBBLESTONE}"),
                    ("minecraft:cobblestone".to_owned(), 1),
                ),
            ] {
                comparator.tick(game, lp);
                lp.common.lv.world.modified.clear();
                heard();
                rx.try_iter().for_each(drop);
                ok(game, lp, &command);
                let mut expected = vec![Heard::MenuSlot(3, Some(item))];
                if announces {
                    expected.insert(0, Heard::ContentsChanged);
                }
                assert_eq!(heard(), expected, "{block}: {command}");
                assert_eq!(comparator.woken(game, lp), announces, "{block}: {command}");
                assert_eq!(unsaved(lp), announces, "{block}: {command}");

                let hub = &mut game.server.lan.as_mut().unwrap().hub;
                let world = &lp.common.lv.world;
                hub.sync_containers(lp.lv.hub_level(), world, &mut game.server.players);
                let packets = sent(&rx).into_iter();
                let sent = packets
                    .filter(|packet| {
                        matches!(packet, Clientbound::ContainerSetSlot(set) if set.slot == 3)
                    })
                    .count();
                assert_eq!(sent, 1, "{block}: {command}: the slot reaches the client");
                assert_eq!(
                    unsaved(lp),
                    announces,
                    "{block}: the broadcast saves nothing"
                );
            }
        }
    });
}

/// `unpackLootTable` calls no `setChanged()` itself, and `LootTable.fill` writes through `setItem`.
#[test]
#[ignore = "daily"]
fn a_silent_set_item_rolls_its_loot_without_an_unsaved_chunk() {
    with_machines(
        "a_silent_set_item_rolls_its_loot_without_an_unsaved_chunk",
        |game, lp| {
            ok(game, lp, "setblock 30 64 4 minecraft:barrel");
            for (x, block, announces) in [
                (2, PLAIN, true),
                (4, SILENT, false),
                (6, "minecraft:hopper", false),
                (8, "minecraft:dropper", true),
            ] {
                let key = (x, 64, 4);
                for command in [
                    format!("item replace block {x} 64 4 container.0 with minecraft:stone"),
                    format!("loot replace block {x} 64 4 container.0 {COBBLESTONE}"),
                    // `getItem` rolls the table as well, and writes nothing else to this block.
                    format!(
                        "item replace block 30 64 4 container.0 from block {x} 64 4 container.0"
                    ),
                ] {
                    run(game, lp, &format!("setblock {x} 64 4 minecraft:air"));
                    ok(
                        game,
                        lp,
                        &format!(
                            "setblock {x} 64 4 {block}{{LootTable:\"{TABLE}\",LootTableSeed:42L}}"
                        ),
                    );
                    assert!(game.block_loot_pending(lp, key), "{block}: a table waits");
                    lp.common.lv.world.modified.clear();
                    ok(game, lp, &command);
                    assert!(!game.block_loot_pending(lp, key), "{block}: {command}");
                    let entity = lp.common.lv.world.block_entities.get(&key).unwrap();
                    let rolled = entity.slots().iter().skip(1).flatten().count();
                    assert!(rolled > 0, "{block}: {command}: the roll fills the slots");
                    assert_eq!(unsaved(lp), announces, "{block}: {command}");
                }
            }
        },
    );
}

/// Only a `RandomizableContainer` has a loot table: slots that are only an item handler never roll one.
#[test]
#[ignore = "daily"]
fn handler_only_slots_never_roll_loot() {
    with_machines("handler_only_slots_never_roll_loot", |game, lp| {
        let air = game
            .pack
            .assets
            .registry
            .default_state("minecraft:air")
            .unwrap();
        for (x, block, container) in [(2, PLAIN, true), (4, HANDLER, false)] {
            let key = (x, 64, 4);
            let place =
                format!("setblock {x} 64 4 {block}{{LootTable:\"{TABLE}\",LootTableSeed:42L}}");
            ok(game, lp, &place);
            assert_eq!(game.block_loot_pending(lp, key), container, "{block}");
            let (_, said) = run(game, lp, &format!("data get block {x} 64 4 LootTable"));
            assert!(
                said.as_ref().is_some_and(|said| said.contains(TABLE)),
                "{block}: the field stays in its data: {said:?}"
            );

            // A table left waiting beside the block, whatever put it there.
            lp.common.lv.world.with_chunk_extras(key, |extras| {
                let table = PendingContainerLoot {
                    table: Tag::String(TABLE.into()),
                    seed: Some(Tag::Long(42)),
                };
                extras.pending_loot.insert(key, table);
            });
            heard();
            game.level_set(lp, [x, 64, 4], air).unwrap();
            let [Heard::Removed { stacks }] = heard()[..] else {
                panic!("{block}: removed once")
            };
            assert_eq!(stacks > 0, container, "{block}: rolled on removal");
            assert!(!game.block_loot_pending(lp, key), "{block}: the table goes");
        }
    });
}

/// Saves the level, drops the chunk and loads it back from its region file.
fn save_and_reload(game: &mut Game<'_>, lp: &mut ServerTurn) {
    game.save_level(lp, true).unwrap();
    let registry = game.pack.assets.registry;
    let mut chunk = lp
        .lv
        .save
        .0
        .load(0, 0, registry, world_biomes!(game))
        .unwrap();
    let world = &mut lp.common.lv.world;
    world.unload_chunk((0, 0)).unwrap();
    world.block_entities.unload_column((0, 0));
    world.install_chunk_block_entities(&mut chunk);
    world.chunks.insert((0, 0), Arc::new(chunk));
}

/// What the block at `pos` holds: `slot item count` for each stack, or the table and seed it still waits for.
fn held(lp: &ServerTurn, pos: (i32, i32, i32)) -> String {
    let chunk = lp.common.lv.world.chunks.get(&(pos.0 >> 4, pos.2 >> 4));
    let saved = chunk.and_then(|chunk| chunk.saved.as_ref());
    if let Some(waiting) = saved.and_then(|saved| saved.pending_loot.get(&pos)) {
        return table_waits(&waiting.table, waiting.seed.as_ref());
    }
    let slots = lp.common.lv.world.block_entities.get(&pos).unwrap().slots();
    let stacks = slots.iter().enumerate().filter_map(|(slot, stack)| {
        let stack = stack.as_ref()?;
        let item = stack.item.trim_start_matches("minecraft:");
        Some(format!("{slot} {item} {}", stack.count))
    });
    stacks.collect::<Vec<_>>().join(", ")
}
fn table_waits(table: &Tag, seed: Option<&Tag>) -> String {
    format!("LootTable {table:?} LootTableSeed {seed:?}")
}

/// The vanilla rows are what a Java 26.3 server answered, held, and held again after `save-all`,
/// `stop` and a restart; a mod's container is the vanilla one whose `setItem` it shares.
#[test]
#[ignore = "daily"]
fn a_silent_set_item_is_lost_with_an_unchanged_chunk() {
    with_machines(
        "a_silent_set_item_is_lost_with_an_unchanged_chunk",
        |game, lp| {
            const DIRT: (&str, i64) = ("minecraft:blocks/dirt", 42);
            const NO_ARMOR: (&str, i64) = (TABLE, 42);
            const ARMOR: (&str, i64) = (TABLE, 11);
            const REPLACED: &str = "Replaced 1 slot(s) at 2, 64, 4 with [Diamond]";
            const DROPPED: &str = "Dropped 1 [Cobblestone]";
            const ARMOR_ROLL: &str =
                "0 bread 1, 1 gunpowder 5, 2 string 3, 3 golden_horse_armor 1, 4 rotten_flesh 8";
            let item = "item replace block 2 64 4 container.0 with minecraft:diamond 3";
            let loot = format!("loot replace block 2 64 4 container.0 {COBBLESTONE}");
            let insert = format!("loot insert 2 64 4 {COBBLESTONE}");
            let (item, loot, insert) = (
                (item, REPLACED),
                (loot.as_str(), DROPPED),
                (insert.as_str(), DROPPED),
            );
            let full = (insert.0, "Dropped 0 items");
            let armor = format!("loot insert 2 64 4 {GOLDEN_HORSE_ARMOR}");
            let matching = (armor.as_str(), "Dropped 1 [Golden Horse Armor]");
            let key = (2, 64, 4);
            // Block, table, command and answer, what it then holds, and whether a restart keeps that.
            for (block, table, (command, answer), holds, kept) in [
                ("minecraft:hopper", None, item, "0 diamond 3", false),
                ("minecraft:hopper", None, loot, "0 cobblestone 1", false),
                ("minecraft:hopper", None, insert, "0 cobblestone 1", true),
                ("minecraft:chest", None, item, "0 diamond 3", true),
                ("minecraft:chest", None, loot, "0 cobblestone 1", true),
                ("minecraft:chest", None, insert, "0 cobblestone 1", true),
                ("minecraft:dispenser", None, item, "0 diamond 3", true),
                ("minecraft:dispenser", None, loot, "0 cobblestone 1", true),
                ("minecraft:dispenser", None, insert, "0 cobblestone 1", true),
                (SILENT, None, item, "0 diamond 3", false),
                (SILENT, None, loot, "0 cobblestone 1", false),
                (SILENT, None, insert, "0 cobblestone 1", true),
                (PLAIN, None, item, "0 diamond 3", true),
                (PLAIN, None, loot, "0 cobblestone 1", true),
                (PLAIN, None, insert, "0 cobblestone 1", true),
                // The write rolls the table first; a hopper's roll is lost along with the write.
                ("minecraft:hopper", Some(DIRT), item, "0 diamond 3", false),
                (
                    "minecraft:hopper",
                    Some(DIRT),
                    loot,
                    "0 cobblestone 1",
                    false,
                ),
                (
                    "minecraft:hopper",
                    Some(DIRT),
                    insert,
                    "0 dirt 1, 1 cobblestone 1",
                    true,
                ),
                (
                    "minecraft:chest",
                    Some(DIRT),
                    item,
                    "0 diamond 3, 17 dirt 1",
                    true,
                ),
                (
                    "minecraft:chest",
                    Some(DIRT),
                    loot,
                    "0 cobblestone 1, 17 dirt 1",
                    true,
                ),
                (
                    "minecraft:chest",
                    Some(DIRT),
                    insert,
                    "0 cobblestone 1, 17 dirt 1",
                    true,
                ),
                (
                    "minecraft:dispenser",
                    Some(DIRT),
                    item,
                    "0 diamond 3, 8 dirt 1",
                    true,
                ),
                (
                    "minecraft:dispenser",
                    Some(DIRT),
                    loot,
                    "0 cobblestone 1, 8 dirt 1",
                    true,
                ),
                (
                    "minecraft:dispenser",
                    Some(DIRT),
                    insert,
                    "0 cobblestone 1, 8 dirt 1",
                    true,
                ),
                (SILENT, Some(DIRT), item, "0 diamond 3", false),
                (SILENT, Some(DIRT), loot, "0 cobblestone 1", false),
                (
                    SILENT,
                    Some(DIRT),
                    insert,
                    "0 dirt 1, 1 cobblestone 1",
                    true,
                ),
                (PLAIN, Some(DIRT), item, "0 diamond 3", true),
                (PLAIN, Some(DIRT), loot, "0 cobblestone 1", true),
                (PLAIN, Some(DIRT), insert, "0 dirt 1, 1 cobblestone 1", true),
                // The roll leaves no room, so `/loot insert` places nothing and calls no `setChanged()`.
                (
                    "minecraft:hopper",
                    Some(NO_ARMOR),
                    full,
                    "0 name_tag 1, 1 coal 4, 2 gunpowder 3, 3 leather 5, 4 rotten_flesh 3",
                    false,
                ),
                (
                    "minecraft:dispenser",
                    Some(NO_ARMOR),
                    full,
                    "0 wheat 3, 1 string 4, 2 rotten_flesh 2, 3 gunpowder 3, 4 leather 1, 5 leather 5, 6 rotten_flesh 1, 7 name_tag 1, 8 coal 4",
                    true,
                ),
                // The roll leaves no room but holds the same item in a full stack: `canMergeItems` counts it.
                ("minecraft:hopper", Some(ARMOR), matching, ARMOR_ROLL, true),
                (SILENT, Some(ARMOR), matching, ARMOR_ROLL, true),
            ] {
                let case = format!("{block} {table:?}: {command}");
                run(game, lp, "setblock 2 64 4 minecraft:air");
                let data = table.map_or(String::new(), |(table, seed)| {
                    format!("{{LootTable:\"{table}\",LootTableSeed:{seed}L}}")
                });
                // An unpowered hopper's tick would roll its table, but no tick runs in this test.
                ok(game, lp, &format!("setblock 2 64 4 {block}{data}"));
                save_and_reload(game, lp);
                assert!(!unsaved(lp), "{case}: saved");
                let before = held(lp, key);
                let waits = table.map_or(String::new(), |(table, seed)| {
                    table_waits(&Tag::String(table.into()), Some(&Tag::Long(seed)))
                });
                assert_eq!(before, waits, "{case}: placed");

                let (_, said) = run(game, lp, command);
                assert_eq!(said.as_deref(), Some(answer), "{case}");
                assert_eq!(held(lp, key), holds, "{case}");
                save_and_reload(game, lp);
                let after = if kept { holds } else { &before };
                assert_eq!(held(lp, key), after, "{case}: after the reload");
                let entity = lp.common.lv.world.block_entities.get(&key);
                let modded = !block.starts_with("minecraft:");
                assert_eq!(
                    matches!(entity, Some(BlockEntity::Mod(_))),
                    modded,
                    "{case}"
                );
            }
        },
    );
}
