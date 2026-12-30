//! `/item`, `execute if items|slots` and `/loot replace` on a container minecart,
//! a chest boat and a chest raft. `ContainerEntity.getChestVehicleSlot` answers
//! every slot id below `getContainerSize` (5 for a hopper minecart, 27 for the
//! rest), and `SlotRanges` gives `contents` id 0, `container.N` and `hotbar.N`
//! id N and `inventory.N` id 9 + N.
use crate::game::ServerGame;
use crate::game::server_side::ServerTurn;
use sunrise_core::geometry::Vec3;
use sunrise_gameplay_common::game::minecarts::{CART_KEY_Y, CartKind};
use sunrise_items::items::ItemStack;
use sunrise_level::containers::BlockEntity;

const HOPPER: &str = "@e[type=hopper_minecart,limit=1]";
const CHEST: &str = "@e[type=chest_minecart,limit=1]";
const BOAT: &str = "@e[type=oak_chest_boat,limit=1]";
const RAFT: &str = "@e[type=bamboo_chest_raft,limit=1]";

fn game_with_player<'a>(
    resources: &'a mut Option<std::sync::Arc<sunrise_gameplay_common::game::Resources>>,
) -> crate::game::game_tests::tests::TestServerGame<'a> {
    let mut fixture = crate::game::game_tests::tests::server_game(resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        game.hold_console_body(
            lp,
            Box::new(sunrise_sim::motion::PlayerMotion::new(
                game.motion,
                Vec3::new(4.5, 200.0, 4.5),
            )),
        );
        game.build_registries();
        game.set_allow_commands(true);
        assert!(game.run_command(lp, "forceload add 0 0"));
        assert!(game.run_command(lp, "scoreboard objectives add seen dummy"));
    });
    fixture
}

fn run(game: &mut ServerGame<'_>, lp: &mut ServerTurn, command: &str) {
    assert!(game.run_command(lp, command), "{command}");
}

fn refused(game: &mut ServerGame<'_>, lp: &mut ServerTurn, command: &str) {
    assert!(!game.run_command(lp, command), "{command}");
}

/// What `execute <condition>` returns: the matching items or slots, 0 when it fails.
fn counted(game: &mut ServerGame<'_>, lp: &mut ServerTurn, condition: &str) -> i32 {
    run(game, lp, "scoreboard players set #n seen -1");
    game.run_command(
        lp,
        &format!("execute store result score #n seen run execute {condition}"),
    );
    game.score.board.score("#n", "seen").unwrap().value
}

fn filled(items: &[Option<ItemStack>]) -> Vec<(usize, String, u32)> {
    items
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.as_ref().map(|s| (i, (*s.item).to_owned(), s.count)))
        .collect()
}

fn slot(i: usize, item: &str, count: u32) -> (usize, String, u32) {
    (i, format!("minecraft:{item}"), count)
}

fn cart(lp: &ServerTurn, kind: CartKind) -> Vec<(usize, String, u32)> {
    let mut carts = lp.common.lv.bodies.carts.iter();
    let (_, cart) = carts.find(|(_, c)| c.kind == kind).unwrap();
    filled(&cart.items)
}

fn boat(lp: &ServerTurn, wood: &str) -> Vec<(usize, String, u32)> {
    let mut boats = lp.common.lv.bodies.boats.iter();
    let (_, boat) = boats.find(|(_, b)| b.chest && &*b.wood == wood).unwrap();
    filled(&boat.items)
}

#[test]
#[ignore = "daily"]
fn a_container_minecart_answers_every_slot_name_below_its_size() {
    let mut resources = None;
    let mut fixture = game_with_player(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        run(
            game,
            lp,
            "summon hopper_minecart 2.5 200 2.5 {NoGravity:1b}",
        );
        run(game, lp, "summon chest_minecart 6.5 200 2.5 {NoGravity:1b}");
        run(game, lp, "summon minecart 10.5 200 2.5 {NoGravity:1b}");

        run(
            game,
            lp,
            &format!("item replace entity {HOPPER} contents with stone 3"),
        );
        run(
            game,
            lp,
            &format!("item replace entity {HOPPER} hotbar.2 with dirt 2"),
        );
        run(
            game,
            lp,
            &format!("item replace entity {HOPPER} container.4 with apple"),
        );
        refused(
            game,
            lp,
            &format!("item replace entity {HOPPER} hotbar.6 with stick"),
        );
        refused(
            game,
            lp,
            &format!("item replace entity {HOPPER} inventory.0 with stick"),
        );
        refused(
            game,
            lp,
            &format!("item replace entity {HOPPER} weapon with stick"),
        );
        assert_eq!(
            cart(lp, CartKind::Hopper),
            [slot(0, "stone", 3), slot(2, "dirt", 2), slot(4, "apple", 1)]
        );
        let held = |name: &str| format!("if items entity {HOPPER} {name}");
        assert_eq!(counted(game, lp, &held("contents stone")), 3);
        assert_eq!(counted(game, lp, &held("hotbar.2 dirt")), 2);
        assert_eq!(counted(game, lp, &held("hotbar.* *")), 6);
        assert_eq!(counted(game, lp, &held("hotbar.6 *")), 0);
        assert_eq!(
            counted(game, lp, &format!("if slots entity {HOPPER} hotbar.*")),
            5
        );
        assert_eq!(
            counted(game, lp, &format!("if slots entity {HOPPER} inventory.*")),
            0
        );
        run(
            game,
            lp,
            &format!(
                "item modify entity {HOPPER} hotbar.2 {{type:\"minecraft:set_count\",count:7}}"
            ),
        );
        assert_eq!(cart(lp, CartKind::Hopper)[1], slot(2, "dirt", 7));

        run(
            game,
            lp,
            &format!("item replace entity {CHEST} inventory.0 with stick"),
        );
        run(
            game,
            lp,
            &format!("item replace entity {CHEST} inventory.17 with bone"),
        );
        refused(
            game,
            lp,
            &format!("item replace entity {CHEST} inventory.18 with stone"),
        );
        refused(
            game,
            lp,
            &format!("item replace entity {CHEST} container.27 with stone"),
        );
        run(
            game,
            lp,
            &format!("item replace entity {CHEST} contents from entity {HOPPER} hotbar.2"),
        );
        assert_eq!(
            cart(lp, CartKind::Chest),
            [slot(0, "dirt", 7), slot(9, "stick", 1), slot(26, "bone", 1)]
        );
        for (name, slots) in [
            ("contents", 1),
            ("hotbar.*", 9),
            ("inventory.*", 18),
            ("container.*", 27),
        ] {
            let condition = format!("if slots entity {CHEST} {name}");
            assert_eq!(counted(game, lp, &condition), slots, "{name}");
        }

        // A cart without a chest or hopper has no slots.
        refused(
            game,
            lp,
            "item replace entity @e[type=minecart] contents with stone",
        );
        refused(
            game,
            lp,
            "item replace entity @e[type=minecart] container.0 with stone",
        );
        assert_eq!(
            counted(game, lp, "if slots entity @e[type=minecart] container.*"),
            0
        );
    });
}

#[test]
#[ignore = "daily"]
fn a_chest_boat_and_a_chest_raft_answer_container_slots() {
    let mut resources = None;
    let mut fixture = game_with_player(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        run(game, lp, "summon oak_chest_boat 2.5 200 2.5 {NoGravity:1b}");
        run(
            game,
            lp,
            "summon bamboo_chest_raft 6.5 200 2.5 {NoGravity:1b}",
        );
        run(game, lp, "summon oak_boat 10.5 200 2.5 {NoGravity:1b}");

        for (vehicle, wood) in [(BOAT, "oak"), (RAFT, "bamboo")] {
            run(
                game,
                lp,
                &format!("item replace entity {vehicle} contents with stone 3"),
            );
            run(
                game,
                lp,
                &format!("item replace entity {vehicle} hotbar.2 with dirt 2"),
            );
            run(
                game,
                lp,
                &format!("item replace entity {vehicle} container.26 with apple"),
            );
            refused(
                game,
                lp,
                &format!("item replace entity {vehicle} container.27 with stick"),
            );
            refused(
                game,
                lp,
                &format!("item replace entity {vehicle} armor.head with stick"),
            );
            assert_eq!(
                boat(lp, wood),
                [
                    slot(0, "stone", 3),
                    slot(2, "dirt", 2),
                    slot(26, "apple", 1)
                ],
                "{wood}"
            );
            let held = |name: &str| format!("if items entity {vehicle} {name}");
            assert_eq!(counted(game, lp, &held("container.0 stone")), 3);
            assert_eq!(counted(game, lp, &held("container.* *")), 6);
            assert_eq!(counted(game, lp, &held("container.27 *")), 0);
            assert_eq!(
                counted(game, lp, &format!("if slots entity {vehicle} container.*")),
                27
            );
            run(
                game,
                lp,
                &format!(
                    "item modify entity {vehicle} hotbar.2 {{type:\"minecraft:set_count\",count:7}}"
                ),
            );
            assert_eq!(boat(lp, wood)[1], slot(2, "dirt", 7), "{wood}");
        }

        // While the menu is open the slots are its copy.
        let (key, id) = {
            let mut boats = lp.common.lv.bodies.boats.iter();
            let (key, _) = boats.find(|(_, b)| b.chest && &*b.wood == "oak").unwrap();
            (key, lp.common.lv.store.base(key).unwrap().id.get() as i32)
        };
        game.open_chest_boat_container(lp, key);
        run(
            game,
            lp,
            &format!("item replace entity {BOAT} container.5 with bone"),
        );
        let open = lp
            .common
            .lv
            .world
            .block_entities
            .get(&(i32::MAX - 15, CART_KEY_Y, id));
        let Some(BlockEntity::Chest(open)) = open else {
            panic!("the open boat has its menu copy");
        };
        assert!(filled(open).contains(&slot(5, "bone", 1)));
        assert_eq!(
            counted(
                game,
                lp,
                &format!("if items entity {BOAT} container.5 bone")
            ),
            1
        );

        // A boat without a chest has no slots.
        refused(
            game,
            lp,
            "item replace entity @e[type=oak_boat] contents with stone",
        );
        refused(
            game,
            lp,
            "item replace entity @e[type=oak_boat] container.0 with stone",
        );
        assert_eq!(
            counted(game, lp, "if slots entity @e[type=oak_boat] container.*"),
            0
        );
    });
}

/// `getChestVehicleItem` and `setChestVehicleItem` unpack the loot table first.
#[test]
#[ignore = "daily"]
fn a_command_unpacks_a_chest_boats_loot_table_before_writing() {
    let mut resources = None;
    let mut fixture = game_with_player(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        run(
            game,
            lp,
            "summon oak_chest_boat 2.5 200 2.5 {NoGravity:1b,LootTable:\"minecraft:chests/simple_dungeon\",LootTableSeed:5L}",
        );
        assert!(boat(lp, "oak").is_empty(), "the table is still pending");
        run(game, lp, &format!("item replace entity {BOAT} contents with elytra"));
        let slots = boat(lp, "oak");
        assert_eq!(slots[0], slot(0, "elytra", 1));
        assert!(slots.len() > 1, "the table filled the boat: {slots:?}");
    });
}

/// `LootCommand.setSlots` asks `getSlot(slot + i)`: the ids run on past the
/// last name of the range the command started in.
#[test]
#[ignore = "daily"]
fn loot_replace_counts_up_a_vehicles_slot_ids() {
    let mut resources = None;
    let mut fixture = game_with_player(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        run(game, lp, "summon chest_minecart 2.5 200 2.5 {NoGravity:1b}");
        run(
            game,
            lp,
            "summon hopper_minecart 6.5 200 2.5 {NoGravity:1b}",
        );
        run(
            game,
            lp,
            "summon oak_chest_boat 10.5 200 2.5 {NoGravity:1b}",
        );
        const THREE: &str = "loot {pools:[\
            {rolls:1,entries:[{type:\"minecraft:item\",name:\"minecraft:stone\"}]},\
            {rolls:1,entries:[{type:\"minecraft:item\",name:\"minecraft:dirt\"}]},\
            {rolls:1,entries:[{type:\"minecraft:item\",name:\"minecraft:apple\"}]}]}";
        let three = |first: usize| {
            [
                slot(first, "stone", 1),
                slot(first + 1, "dirt", 1),
                slot(first + 2, "apple", 1),
            ]
        };

        run(
            game,
            lp,
            &format!("loot replace entity {CHEST} hotbar.7 {THREE}"),
        );
        assert_eq!(cart(lp, CartKind::Chest), three(7));
        run(
            game,
            lp,
            &format!("loot replace entity {BOAT} contents {THREE}"),
        );
        assert_eq!(boat(lp, "oak"), three(0));
        // Ids 5 and up are not a hopper minecart's: the apple goes nowhere.
        run(
            game,
            lp,
            &format!("loot replace entity {HOPPER} hotbar.3 {THREE}"),
        );
        assert_eq!(cart(lp, CartKind::Hopper), three(3)[..2]);
        // A start past the last slot changes nothing.
        game.run_command(
            lp,
            &format!("loot replace entity {HOPPER} hotbar.5 {THREE}"),
        );
        assert_eq!(cart(lp, CartKind::Hopper), three(3)[..2]);
    });
}

/// `LootCommand.entityReplace` on a mixed selection: a boat without a chest has no slot to set
/// and stops neither the chest boat before it nor the one after it.
#[test]
#[ignore = "daily"]
fn loot_replace_passes_over_a_boat_without_a_chest() {
    let mut resources = None;
    let mut fixture = game_with_player(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        for (x, vehicle) in [
            (2, "oak_chest_boat"),
            (6, "oak_boat"),
            (10, "bamboo_chest_raft"),
        ] {
            run(
                game,
                lp,
                &format!("summon {vehicle} {x}.5 200 2.5 {{NoGravity:1b,Tags:[\"mixed\"]}}"),
            );
        }
        run(game, lp, "scoreboard players set #n seen -1");
        run(
            game,
            lp,
            "execute store result score #n seen run loot replace entity @e[tag=mixed] container.3 \
             loot {pools:[{rolls:1,entries:[{type:\"minecraft:item\",name:\"minecraft:stone\"}]}]}",
        );
        assert_eq!(game.score.board.score("#n", "seen").unwrap().value, 2);
        assert_eq!(boat(lp, "oak"), [slot(3, "stone", 1)]);
        assert_eq!(boat(lp, "bamboo"), [slot(3, "stone", 1)]);
        let mut boats = lp.common.lv.bodies.boats.iter();
        let (_, plain) = boats.find(|(_, b)| !b.chest).unwrap();
        assert!(filled(&plain.items).is_empty());
    });
}

use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
