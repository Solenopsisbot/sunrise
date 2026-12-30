//! `EnderChestBlockEntity` is not a `Container`, so `HopperBlockEntity.getContainerAt`
//! finds nothing at an ender chest: its block entity's slots only size the menu of the
//! player's own ender inventory. Each test runs the same steps on a chest as the control.
use sunrise_core::geometry::{Direction, Vec3};
use sunrise_core::position::BlockPos;
use sunrise_gameplay::game::ServerGame;
use sunrise_gameplay::game::game_tests::tests::server_game;
use sunrise_gameplay::game::server_side::ServerTurn;
use sunrise_gameplay_common::game::GameGameExt1;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_gameplay_common::hoppers::Pos;
use sunrise_items::items::ItemStack;
use sunrise_sim::motion::PlayerMotion;
use sunrise_world::level::LevelAccess;

fn with_floor(test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn)) {
    let mut resources = None;
    let mut fixture = server_game(&mut resources);
    fixture.game_mut().with_turn(|game, lp| {
        game.build_registries();
        game.set_allow_commands(true);
        lp.common
            .lv
            .block_ticks
            .add_empty_chunk(BlockPos::new(0, 0, 0).chunk())
            .unwrap();
        assert!(game.run_command(lp, "fill 0 198 0 15 198 15 stone"));
        test(game, lp);
    });
}

/// How many items the block entity at `pos` holds in its slots, reachable or not.
fn held(lp: &ServerTurn, pos: Pos) -> u32 {
    let entity = lp.common.lv.world.block_entities.get(&pos);
    let slots = entity.expect("a block entity").slots();
    slots.iter().flatten().map(|stack| stack.count).sum()
}

/// Puts `count` stone straight into the first slot, past every container rule.
fn stow(lp: &mut ServerTurn, pos: Pos, count: u32) {
    let entity = lp.common.lv.world.block_entities.get_mut(&pos);
    entity.expect("a block entity").slots_mut()[0] = Some(ItemStack::new("minecraft:stone", count));
}

fn tick_hoppers(game: &mut ServerGame<'_>, lp: &mut ServerTurn, hoppers: [Pos; 2]) {
    for _ in 0..40 {
        game.level_data.game_time += 1;
        for hopper in hoppers {
            game.tick_hopper(lp, hopper);
        }
    }
}

#[test]
#[ignore = "daily"]
fn a_hopper_keeps_its_items_above_an_ender_chest() {
    with_floor(|game, lp| {
        for (x, target) in [(4, "ender_chest"), (8, "chest")] {
            assert!(game.run_command(lp, &format!("setblock {x} 199 8 {target}")));
            assert!(game.run_command(
                lp,
                &format!(
                    "setblock {x} 200 8 hopper[facing=down]{{Items:[{{Slot:0b,id:\"minecraft:stone\",count:4}}]}}"
                )
            ));
        }
        tick_hoppers(game, lp, [(4, 200, 8), (8, 200, 8)]);
        assert_eq!((held(lp, (4, 200, 8)), held(lp, (4, 199, 8))), (4, 0));
        assert_eq!((held(lp, (8, 200, 8)), held(lp, (8, 199, 8))), (0, 4));
    });
}

#[test]
#[ignore = "daily"]
fn a_hopper_pulls_nothing_from_an_ender_chest() {
    with_floor(|game, lp| {
        for (x, source) in [(4, "ender_chest"), (8, "chest")] {
            assert!(game.run_command(lp, &format!("setblock {x} 199 8 hopper[facing=down]")));
            assert!(game.run_command(lp, &format!("setblock {x} 200 8 {source}")));
            stow(lp, (x, 200, 8), 4);
        }
        tick_hoppers(game, lp, [(4, 199, 8), (8, 199, 8)]);
        assert_eq!((held(lp, (4, 199, 8)), held(lp, (4, 200, 8))), (0, 4));
        assert_eq!((held(lp, (8, 199, 8)), held(lp, (8, 200, 8))), (4, 0));
    });
}

/// `DropperBlock.dispenseFrom`: no container in front, so the default dispense behaviour
/// throws one item into the world.
#[test]
#[ignore = "daily"]
fn a_dropper_throws_its_item_in_front_of_an_ender_chest() {
    with_floor(|game, lp| {
        for (z, target, stored, thrown) in [(4, "ender_chest", 0, 1), (8, "chest", 1, 0)] {
            assert!(game.run_command(lp, &format!("setblock 5 199 {z} {target}")));
            assert!(game.run_command(
                lp,
                &format!(
                    "setblock 4 199 {z} dropper[facing=east]{{Items:[{{Slot:0b,id:\"minecraft:stone\",count:4}}]}}"
                )
            ));
            let items = lp.common.lv.bodies.items.iter().len();
            let dropper = lp.common.lv.world.block(4, 199, z);
            game.dispense_from(lp, BlockPos::new(4, 199, z), dropper)
                .unwrap();
            assert_eq!(held(lp, (4, 199, z)), 3, "{target}");
            assert_eq!(held(lp, (5, 199, z)), stored, "{target}");
            assert_eq!(
                lp.common.lv.bodies.items.iter().len() - items,
                thrown,
                "{target}"
            );
        }
    });
}

/// `BlockItemAccessor.getContainer` and `getRedstoneSignalFromBlockEntity` both ask for a
/// `Container`; the player's own `enderchest.N` slots are no block's.
#[test]
#[ignore = "daily"]
fn commands_and_comparators_find_no_container_in_an_ender_chest() {
    with_floor(|game, lp| {
        for (x, block, container) in [(4, "ender_chest", false), (8, "chest", true)] {
            assert!(game.run_command(lp, &format!("setblock {x} 199 8 {block}")));
            for command in [
                format!("item replace block {x} 199 8 container.0 with stone 4"),
                format!("loot insert {x} 199 8 mine {x} 198 8 diamond_pickaxe"),
            ] {
                assert_eq!(game.run_command(lp, &command), container, "{command}");
            }
            assert_eq!(held(lp, (x, 199, 8)) > 0, container, "{block}");
            stow(lp, (x, 199, 8), 64);
            let state = lp.common.lv.world.block(x, 199, 8);
            let signal = game.with_level(lp, |_, level, _| {
                level.block_entity_analog_signal(BlockPos::new(x, 199, 8), state, Direction::West)
            });
            assert_eq!(signal > 0, container, "{block}");
        }
        let motion = PlayerMotion::new(game.motion, Vec3::new(12.5, 199.0, 8.5));
        game.hold_console_body(lp, Box::new(motion));
        assert!(game.run_command(lp, "item replace entity @s enderchest.0 with diamond 3"));
        assert!(game.run_command(lp, "execute if items entity @s enderchest.0 diamond"));
    });
}

/// `EnderChestBlockEntity` reads neither `Items` nor a loot table.
#[test]
#[ignore = "daily"]
fn an_ender_chest_placed_with_items_or_loot_holds_nothing() {
    with_floor(|game, lp| {
        assert!(game.run_command(
            lp,
            "setblock 4 199 8 ender_chest{Items:[{Slot:0b,id:\"minecraft:stone\",count:4}]}"
        ));
        assert_eq!(held(lp, (4, 199, 8)), 0);
        assert!(game.run_command(
            lp,
            "setblock 5 199 8 ender_chest{LootTable:\"minecraft:chests/simple_dungeon\"}"
        ));
        let chunk = lp.common.lv.world.chunks.get(&(0, 0)).unwrap();
        let extras = chunk.saved.as_ref();
        assert!(extras.is_none_or(|extras| !extras.pending_loot.contains_key(&(5, 199, 8))));
    });
}
