//! `ClearInventoryCommands.clearInventory` passes `inventoryMenu.getCraftSlots()` to
//! `Inventory.clearOrCountMatchingItems`, which visits the inventory, the 2x2 grid, then the
//! carried stack; `InventoryMenu.slotsChanged` then makes the grid's result again.

use super::*;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

const LOG: &str = "minecraft:oak_log";
const PLANKS: &str = "minecraft:oak_planks";

/// Runs `test` with a guest who holds 2 logs in slot 0, 3 in the first cell of the 2x2 grid, whose
/// result is 4 planks, and 5 on the cursor.
fn with_logs(
    test: impl FnOnce(
        &mut crate::game::ServerGame<'_>,
        &mut crate::game::server_side::ServerTurn,
        u32,
        PlayerKey,
    ),
) {
    let mut resources = None;
    let mut fixture = crate::game::game_tests::tests::server_game(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        let _rx = crate::game::server_side::lan::world_spawn_sync_tests::host_for(game, lp);
        game.build_registries();
        game.set_allow_commands(true);
        let guest = &game.server.lan.as_ref().expect("a LAN host").hub.guests[0];
        let (conn, key) = (guest.conn, guest.player);
        let record = game.server.players.get_mut(key).unwrap();
        *record.mode_parts().permission = 2;
        record.common.inventory[0] = Some(ItemStack::new(LOG, 2));
        record.server.craft2[0] = Some(ItemStack::new(LOG, 3));
        record.common.carried = Some(ItemStack::new(LOG, 5));
        game.guest_craft_result(lp, conn);
        assert_eq!(state(game, key), ([2, 3, 5], 4));
        test(game, lp, conn, key);
    });
}

/// The logs in slot 0, in the grid and on the cursor, and the planks in the grid's result.
fn state(game: &crate::game::ServerGame<'_>, key: PlayerKey) -> ([u32; 3], u32) {
    let record = game.server.players.get(key).unwrap();
    let count = |stack: &Option<ItemStack>, item: &str| {
        stack.as_ref().map_or(0, |stack| {
            assert_eq!(&*stack.item, item);
            stack.count
        })
    };
    (
        [
            count(&record.common.inventory[0], LOG),
            count(&record.server.craft2[0], LOG),
            count(&record.common.carried, LOG),
        ],
        count(&record.server.craft2_result, PLANKS),
    )
}

/// What `/clear @s oak_log [max]`, run by the guest, returns.
fn clear(
    game: &mut crate::game::ServerGame<'_>,
    lp: &mut crate::game::server_side::ServerTurn,
    conn: u32,
    max: &str,
) -> i32 {
    game.as_player(lp, conn, |game, lp| {
        assert!(game.run_command(lp, "scoreboard objectives add cleared dummy"));
        assert!(game.run_command(
            lp,
            format!("execute store result score logs cleared run clear @s {LOG} {max}").trim_end()
        ));
        let score = game.common.score.board.score("logs", "cleared");
        score.expect("the stored result").value
    })
    .expect("the guest's turn")
}

#[test]
#[ignore = "daily"]
fn clear_counts_the_crafting_grid_and_takes_nothing_when_max_count_is_0() {
    with_logs(|game, lp, conn, key| {
        assert_eq!(clear(game, lp, conn, "0"), 10);
        assert_eq!(state(game, key), ([2, 3, 5], 4));
    });
}

#[test]
#[ignore = "daily"]
fn clear_takes_from_the_crafting_grid_before_the_cursor_and_makes_its_result_again() {
    for (max, taken, left) in [
        ("4", 4, ([0, 1, 5], 4)),
        ("5", 5, ([0, 0, 5], 0)),
        ("", 10, ([0, 0, 0], 0)),
    ] {
        with_logs(|game, lp, conn, key| {
            assert_eq!(clear(game, lp, conn, max), taken, "clear {max}");
            assert_eq!(state(game, key), left, "clear {max}");
        });
    }
}
