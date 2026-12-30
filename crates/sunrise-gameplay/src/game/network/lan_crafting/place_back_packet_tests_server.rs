//! `Inventory.placeItemBackInInventory` sends each filled slot before the menu's next sync.

use super::*;
use std::sync::mpsc::Receiver;
use sunrise_protocol::buf::Reader;
use sunrise_protocol::packets::play::{ContainerClose, Serverbound};
use sunrise_sim::lan::Out;

const TABLE: (i32, i32, i32) = (0, 80, 1);

fn packets(rx: &Receiver<Out>) -> Vec<C> {
    rx.try_iter()
        .flat_map(|out| match out {
            Out::Packet(body) => vec![body],
            Out::Packets(bodies) => bodies,
            _ => Vec::new(),
        })
        .map(|body| {
            let mut read = Reader::new(&body);
            C::decode(read.varint().unwrap(), read.rest()).unwrap()
        })
        .collect()
}

/// Closes a crafting table with `grid` in its first input and `carried` on the cursor.
fn close_table(
    inventory: &[(usize, &str, u32)],
    carried: (&str, u32),
    grid: (&str, u32),
    check: impl FnOnce(Vec<(i32, Option<(i32, i32)>)>, &dyn Fn(&str) -> i32, u32),
) {
    let mut resources = None;
    let mut fixture = crate::game::game_tests::tests::server_game(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        let rx = crate::game::server_side::lan::world_spawn_sync_tests::host_for(game, lp);
        lp.common.lv.world.chunks.insert(
            (0, 0),
            std::sync::Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)),
        );
        let state = game
            .pack
            .assets
            .registry
            .default_state("minecraft:crafting_table")
            .unwrap();
        lp.common
            .lv
            .world
            .set(TABLE.0, TABLE.1, TABLE.2, state)
            .unwrap();
        let host = game.server.lan.as_mut().expect("a LAN host");
        host.hub.guests.update(0, |g| {
            g.dimension = "minecraft:overworld".into();
        });
        let key = host.hub.guests[0].player;
        {
            let player = game.server.players.get_mut(key).unwrap().parts();
            for &(slot, item, count) in inventory {
                let stack = Some(ItemStack::new(item, count));
                match slot {
                    40 => *player.items.offhand = stack,
                    _ => player.items.inventory[slot] = stack,
                }
            }
        }
        game.lan_open_crafting(lp, 1, [TABLE.0, TABLE.1, TABLE.2]);
        let (window, state, mut menu, pos) = game
            .guest_menus_mut(lp, 1)
            .and_then(|menus| menus.crafting.table.take())
            .expect("the crafting table opened");
        game.guest_menu_op(lp, 0, &mut menu, |menu, env| {
            menu.set_slot(env, 1, Some(ItemStack::new(grid.0, grid.1)));
            menu.carried = Some(ItemStack::new(carried.0, carried.1));
        })
        .expect("the menu edit");
        if let Some(menus) = game.guest_menus_mut(lp, 1) {
            *menus.crafting.table = Some((window, state, menu, pos));
        }
        let _ = packets(&rx);

        game.lan_guest_packet(
            lp,
            1,
            Serverbound::ContainerClose(ContainerClose { container: window }),
        );
        let level = lp.lv.hub_level();
        game.server.lan.as_mut().unwrap().hub.sync_guest_after_tick(
            level,
            1,
            &mut ServerPlayers::new(&mut game.server.players, &mut lp.common.pl, &mut lp.pl),
        );

        let sent = packets(&rx);
        let first_sync = sent
            .iter()
            .position(|p| matches!(p, C::ContainerSetSlot(_) | C::ContainerSetContent(_)));
        let last_placed = sent
            .iter()
            .rposition(|p| matches!(p, C::SetPlayerInventory(_)))
            .expect("a placed slot is sent");
        assert!(
            last_placed < first_sync.expect("the menu syncs after the close"),
            "slot packets lead the menu sync"
        );
        let placed = sent
            .iter()
            .filter_map(|p| match p {
                C::SetPlayerInventory(p) => {
                    Some((p.slot, p.item.as_ref().map(|s| (s.item, s.count))))
                }
                _ => None,
            })
            .collect();
        let items = game.server.lan.as_ref().unwrap().hub.sync_data();
        let id = |name: &str| {
            items
                .builtin
                .get("minecraft:item")
                .unwrap()
                .id(name)
                .unwrap()
        };
        let dropped = lp
            .common
            .lv
            .bodies
            .items
            .iter()
            .filter(|(_, entity)| &*entity.stack.item == grid.0)
            .map(|(_, entity)| entity.stack.count)
            .sum();
        check(placed, &id, dropped);
    });
}

#[test]
#[ignore = "daily"]
fn closing_a_table_sends_the_cursor_slot_then_the_grid_slot() {
    close_table(
        &[],
        ("minecraft:stone", 5),
        ("minecraft:oak_log", 3),
        |placed, id, dropped| {
            assert_eq!(
                placed,
                [
                    (0, Some((id("minecraft:stone"), 5))),
                    (1, Some((id("minecraft:oak_log"), 3))),
                ]
            );
            assert_eq!(dropped, 0);
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_split_stack_sends_each_slot_and_the_overflow_sends_none() {
    let mut inventory: Vec<_> = (0..36)
        .filter(|&slot| slot != 7)
        .map(|slot| (slot, "minecraft:dirt", 64))
        .collect();
    inventory.push((5, "minecraft:cobblestone", 63));
    inventory.push((40, "minecraft:cobblestone", 60));
    close_table(
        &inventory,
        ("minecraft:cobblestone", 10),
        ("minecraft:stick", 4),
        |placed, id, dropped| {
            let cobblestone = id("minecraft:cobblestone");
            assert_eq!(
                placed,
                [
                    (40, Some((cobblestone, 64))),
                    (5, Some((cobblestone, 64))),
                    (7, Some((cobblestone, 5))),
                ]
            );
            assert_eq!(dropped, 4, "the sticks have no room");
        },
    );
}
