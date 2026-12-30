//! A spectator's click on a mod container (`ServerPlayerGameMode.useItemOn` and
//! `ServerGamePacketListenerImpl.handleContainerClick`). The menu fixture registers a menu type
//! in the process's table, so each test runs in a fresh process.
use super::tests::with_mod_menu_game;
use mod_api::{Flow, Hooks, ModContainerViewersEvent, ModEntry, ServerHost, VanillaGameEventEvent};
use std::sync::{Arc, Mutex, mpsc::Receiver};
use sunrise_core::{game_mode::GameMode, nbt::Tag};
use sunrise_gameplay::game::{
    ServerGame,
    server_side::{PlayerRecord, ServerTurn, native_menus::tests::mod_menu_guest},
};
use sunrise_gameplay_common::game::{
    lan_actions::MenuOpen,
    server_side::native_menus::tests::{MOD_MENU, sent},
    test_fixtures::run_fresh_cases,
};
use sunrise_items::items::ItemStack;
use sunrise_level::{
    chunk::{Chunk, PendingContainerLoot},
    containers::{BlockEntity, ModBlockEntity, ModBlockEntityFields, ModContainer},
};
use sunrise_protocol::packets::play::{self, Clientbound as C, Serverbound as S};
use sunrise_sim::lan::{Out, menu::input};

const KEY: (i32, i32, i32) = (3, 64, 4);
/// Guest 1 of `mod_menu_guest`.
const CONN: u32 = 1;

/// The openers a container counted and the game events it posted.
#[derive(Clone, Default)]
struct Opened(Arc<Mutex<Vec<String>>>);

#[mod_api::__subscriptions]
impl Hooks for Opened {
    fn mod_container_viewers(&self, _: &mut dyn ServerHost, e: &mut ModContainerViewersEvent) {
        let line = format!("viewers {} -> {}", e.previous, e.viewers);
        self.0.lock().unwrap().push(line);
    }
    fn vanilla_game_event(&self, _: &mut dyn ServerHost, e: &mut VanillaGameEventEvent) -> Flow {
        if e.event.starts_with("minecraft:container_") {
            self.0.lock().unwrap().push(e.event.to_owned());
        }
        Flow::Continue
    }
}

impl Opened {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

/// A spectator in reach of the empty column at `KEY`.
fn with_spectator(
    test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn, &Receiver<Out>, &Opened),
) {
    let opened = Opened::default();
    let mods = vec![ModEntry::new("spectated", Box::new(opened.clone()))].into();
    mod_platform::testing::with_mods(mods, || {
        with_mod_menu_game(|game| {
            game.with_turn(|game, lp| {
                let (rx, _) = mod_menu_guest(game, lp);
                let mut chunk = Chunk::empty(0, 0);
                chunk.lit = true;
                lp.common.lv.world.chunks.insert((0, 0), Arc::new(chunk));
                record(game).body_parts().seed([3.0, 64.0, 5.0]);
                set_mode(game, GameMode::Spectator);
                test(game, lp, &rx, &opened);
            });
        });
    });
}

fn record<'a>(game: &'a mut ServerGame<'_>) -> &'a mut PlayerRecord {
    let key = game.server.lan.as_ref().unwrap().hub.guests[0].player;
    game.server.players.get_mut(key).unwrap()
}

fn set_mode(game: &mut ServerGame<'_>, mode: GameMode) {
    record(game).mode_parts().set_mode(mode);
}

/// Sets a block at `KEY`, declared as a mod container with `menu`.
fn place_mod_block(
    game: &ServerGame<'_>,
    lp: &mut ServerTurn,
    items: Vec<Option<ItemStack>>,
    menu: Option<&str>,
) {
    let state = game
        .pack
        .assets
        .registry
        .default_state("minecraft:stone")
        .unwrap();
    let world = &mut lp.common.lv.world;
    world.set(KEY.0, KEY.1, KEY.2, state).unwrap();
    let container = ModContainer {
        slots: items.len(),
        menu: menu.map(Into::into),
        ..Default::default()
    };
    world
        .block_entities
        .set_mod_containers([(state.0, Arc::new(container))].into_iter().collect());
    world.block_entities.insert(
        KEY,
        BlockEntity::Mod(Box::new(ModBlockEntity::new(
            "spectated:box".into(),
            ModBlockEntityFields {
                items,
                ..Default::default()
            },
        ))),
    );
}

/// The guest's right click on the block at `KEY`.
fn right_click(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    game.lan_guest_packet(
        lp,
        CONN,
        S::UseItemOn(play::UseItemOn {
            hand: 0,
            pos: [KEY.0, KEY.1, KEY.2],
            face: 1,
            cursor: [0.5, 1.0, 0.5],
            inside: false,
            world_border: false,
            sequence: 1,
        }),
    );
}

/// The window and the menu type of the guest's open menu.
fn open_menu(game: &ServerGame<'_>) -> Option<(i32, String)> {
    let guest = game.server.lan.as_ref().unwrap().hub.guest(CONN).unwrap();
    let menu = guest.menu.as_ref()?;
    Some((menu.window, menu.registry_id.to_string()))
}

fn click(game: &mut ServerGame<'_>, lp: &mut ServerTurn, slot: i16, input: i32) {
    let (container, _) = open_menu(game).unwrap();
    game.lan_guest_packet(
        lp,
        CONN,
        S::ContainerClick(play::ContainerClick {
            container,
            state: 0,
            slot,
            button: 0,
            input,
            changed: Vec::new(),
            carried: None,
        }),
    );
}

fn fresh(test: &str) -> bool {
    let name = format!("{}::{test}", module_path!());
    let name = name.split_once("::").unwrap().1;
    run_fresh_cases(name, "SUNRISE_SPECTATOR_CONTAINER_CHILD", &["spectator"])
}

#[test]
#[ignore = "daily"]
fn a_spectator_looks_into_a_mod_container_and_changes_nothing() {
    if fresh("a_spectator_looks_into_a_mod_container_and_changes_nothing") {
        return;
    }
    with_spectator(|game, lp, rx, opened| {
        let mut items = vec![None; 9];
        items[0] = Some(ItemStack::new("minecraft:diamond", 5));
        place_mod_block(game, lp, items.clone(), Some(MOD_MENU));
        record(game).common.inventory[0] = Some(ItemStack::new("minecraft:apple", 3));
        let inventory = record(game).common.inventory.clone();
        // LockCode.canUnlock: a spectator needs no key.
        let lock = Tag::compound([(
            "lock",
            Tag::compound([("items", Tag::String("minecraft:emerald".into()))]),
        )]);
        lp.common.lv.world.set_block_lock(KEY, &lock);
        sent(rx);

        right_click(game, lp);
        assert_eq!(open_menu(game).unwrap().1, MOD_MENU);
        let shown = |packets: &[C]| {
            packets.iter().any(|packet| {
                matches!(packet, C::ContainerSetContent(content)
                    if content.items[0].as_ref().is_some_and(|stack| stack.count == 5))
            })
        };
        assert!(shown(&sent(rx)), "the spectator sees the contents");

        // Slot 0 is the container's, slot 36 the first of the hotbar.
        for slot in [0, 36] {
            for input in [input::PICKUP, input::QUICK_MOVE, input::SWAP, input::THROW] {
                click(game, lp, slot, input);
                assert!(shown(&sent(rx)), "click {input} on {slot} is taken back");
                let world = &lp.common.lv.world;
                assert_eq!(world.block_entities[&KEY].slots(), items.as_slice());
                assert_eq!(record(game).common.inventory, inventory);
                assert_eq!(record(game).common.carried, None);
                assert!(lp.common.lv.bodies.items.is_empty());
            }
        }
        game.guest_close_all(lp, CONN);
        assert_eq!(opened.take(), [""; 0], "a spectator is no opener");

        // A survival player's open does count, and their click does take.
        lp.common
            .lv
            .world
            .set_block_lock(KEY, &Tag::Compound(Default::default()));
        set_mode(game, GameMode::Survival);
        assert_eq!(game.open_block_menu(lp, CONN, KEY), MenuOpen::Opened);
        assert_eq!(
            opened.take(),
            ["minecraft:container_open", "viewers 0 -> 1"]
        );
        click(game, lp, 0, input::PICKUP);
        assert_eq!(record(game).common.carried, items[0]);
        assert_eq!(lp.common.lv.world.block_entities[&KEY].slots()[0], None);
    });
}

#[test]
#[ignore = "daily"]
fn a_spectators_click_opens_only_a_block_that_provides_a_menu() {
    if fresh("a_spectators_click_opens_only_a_block_that_provides_a_menu") {
        return;
    }
    with_spectator(|game, lp, rx, opened| {
        // A mod block entity whose container declares no menu.
        place_mod_block(game, lp, vec![None; 9], None);
        right_click(game, lp);
        assert_eq!(open_menu(game), None);
        // A mod block with no container at all.
        let world = &mut lp.common.lv.world;
        world
            .block_entities
            .set_mod_containers(std::iter::empty().collect());
        right_click(game, lp);
        assert_eq!(open_menu(game), None);
        let packets = sent(rx);
        assert!(!packets.iter().any(|p| matches!(p, C::OpenScreen(_))));

        // RandomizableContainerBlockEntity.canOpen: not while a loot table waits.
        place_mod_block(game, lp, vec![None; 9], Some(MOD_MENU));
        lp.common.lv.world.with_chunk_extras(KEY, |extras| {
            let table = Tag::String("test:waiting".into());
            extras
                .pending_loot
                .insert(KEY, PendingContainerLoot { table, seed: None });
        });
        right_click(game, lp);
        assert_eq!(open_menu(game), None);
        assert!(game.block_loot_pending(lp, KEY));
        lp.common.lv.world.with_chunk_extras(KEY, |extras| {
            extras.pending_loot.clear();
        });

        // A vanilla barrel: its menu, with no stat, no opener and its lid shut.
        let barrel = game
            .pack
            .assets
            .registry
            .default_state("minecraft:barrel")
            .unwrap();
        lp.common.lv.world.block_entities.remove(&KEY);
        lp.common.lv.world.set(KEY.0, KEY.1, KEY.2, barrel).unwrap();
        right_click(game, lp);
        assert_eq!(open_menu(game).unwrap().1, "minecraft:generic_9x3");
        assert_eq!(lp.common.lv.world.block(KEY.0, KEY.1, KEY.2), barrel);
        let stats = &record(game).common.stats;
        assert_eq!(stats.get("custom", "minecraft:open_barrel"), 0);
        assert_eq!(opened.take(), [""; 0]);
    });
}
