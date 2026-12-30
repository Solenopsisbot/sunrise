//! `PlayerRef::place_item_back` against real LAN guests and the host's own body.

use crate::game::native_guest_turn_tests::{add_fixture_guest_listening, place_host, with_guests};
use crate::game::server_side::{ServerAt, ServerAtRef, ServerPlayers};
use mod_api::{Host, HostTransaction, ItemStack, PlayerDataRefusal, PlayerRef, StackWriteError};
use std::sync::{Arc, Mutex, mpsc::Receiver};
use sunrise_items::items::ItemStack as EngineStack;
use sunrise_protocol::{buf::Reader, packets::play::Clientbound as C};
use sunrise_sim::lan::Out;

type Game<'g> = crate::game::ServerGame<'g>;
type Turn = crate::game::server_side::ServerTurn;

const GUEST: u32 = 14;

fn stack(game: &Game<'_>, lp: &Turn, item: &str, count: u32) -> ItemStack {
    let host: &dyn Host = &ServerAtRef { g: game, lp };
    host.item_from_snbt(&format!(r#"{{id:"minecraft:{item}",count:{count}}}"#))
        .unwrap()
}

/// Runs `test` with guest [`GUEST`] and what is sent to them.
fn with_listening_guest(test: impl FnOnce(&mut Game<'_>, &mut Turn, PlayerRef, &Receiver<Out>)) {
    with_guests(|game| {
        game.with_turn(|game, lp| {
            let rx = add_fixture_guest_listening(game, GUEST);
            let player = game.player(lp, u128::from(GUEST)).unwrap();
            test(game, lp, player, &rx);
        });
    });
}

fn record<'a>(game: &'a mut Game<'_>) -> &'a mut crate::game::server_side::PlayerRecord {
    let host = game.server.lan.as_ref().unwrap();
    game.server.players.by_conn_mut(host, GUEST).unwrap()
}

/// Cobblestone room in the offhand and slot 5, an empty slot 7, and dirt everywhere else.
fn split_inventory(game: &mut Game<'_>) {
    let common = &mut record(game).common;
    common
        .inventory
        .fill(Some(EngineStack::new("minecraft:dirt", 64)));
    common.inventory[5] = Some(EngineStack::new("minecraft:cobblestone", 63));
    common.inventory[7] = None;
    common.offhand = Some(EngineStack::new("minecraft:cobblestone", 60));
}

fn held(game: &mut Game<'_>, slot: usize) -> Option<(String, u32)> {
    let common = &record(game).common;
    let held = match slot {
        40 => &common.offhand,
        _ => &common.inventory[slot],
    };
    held.as_ref().map(|s| (s.item.to_string(), s.count))
}

/// The slot packets and whether any menu sync was sent, with every slot packet ahead of it.
fn sent(rx: &Receiver<Out>) -> (Vec<(i32, Option<i32>)>, bool) {
    let mut slots = Vec::new();
    let mut synced = false;
    let bodies = rx.try_iter().flat_map(|out| match out {
        Out::Packet(body) => vec![body],
        Out::Packets(bodies) => bodies,
        Out::Disconnect(_) => Vec::new(),
    });
    for body in bodies {
        let mut read = Reader::new(&body);
        match C::decode(read.varint().unwrap(), read.rest()).unwrap() {
            C::SetPlayerInventory(p) => {
                assert!(!synced, "slot packets lead the menu sync");
                slots.push((p.slot, p.item.map(|item| item.count)));
            }
            C::ContainerSetSlot(_) | C::ContainerSetContent(_) => synced = true,
            _ => {}
        }
    }
    (slots, synced)
}

fn sync(game: &mut Game<'_>, lp: &mut Turn) {
    let level = lp.lv.hub_level();
    game.server.lan.as_mut().unwrap().hub.sync_guest_after_tick(
        level,
        GUEST,
        &mut ServerPlayers::new(&mut game.server.players, &mut lp.common.pl, &mut lp.pl),
    );
}

/// Each `item` entity's count, pickup delay, only taker and thrower.
fn thrown(lp: &Turn, item: &str) -> Vec<(u32, i32, bool, bool)> {
    let items = lp.common.lv.bodies.items.iter();
    items
        .filter(|(_, entity)| entity.stack.item.strip_prefix("minecraft:") == Some(item))
        .map(|(_, entity)| {
            (
                entity.stack.count,
                entity.pickup_delay,
                entity.target.is_some(),
                entity.thrower.is_some(),
            )
        })
        .collect()
}

/// Both modes fill the same slots in vanilla's order; only `send_packet` sends them ahead of
/// the menu's sync, which follows either way.
#[test]
#[ignore = "daily"]
fn a_guest_is_sent_each_filled_slot_only_when_asked() {
    for send_packet in [true, false] {
        with_listening_guest(|game, lp, player, rx| {
            split_inventory(game);
            sync(game, lp);
            let _ = sent(rx);
            let cobblestone = stack(game, lp, "cobblestone", 10);
            assert_eq!(
                player.place_item_back(&mut ServerAt { g: game, lp }, cobblestone, send_packet),
                Ok(None)
            );
            for (slot, count) in [(40, 64), (5, 64), (7, 5)] {
                assert_eq!(
                    held(game, slot),
                    Some(("minecraft:cobblestone".into(), count)),
                    "slot {slot}"
                );
            }
            let expected = if send_packet {
                vec![(40, Some(64)), (5, Some(64)), (7, Some(5))]
            } else {
                Vec::new()
            };
            assert_eq!(sent(rx), (expected, false), "send_packet: {send_packet}");
            sync(game, lp);
            assert_eq!(sent(rx), (Vec::new(), true), "the menu sync follows");
            assert!(thrown(lp, "cobblestone").is_empty());
        });
    }
}

/// The part that fits is placed and sent; the rest is an ordinary drop, not `/give`'s.
#[test]
#[ignore = "daily"]
fn overflow_is_an_ordinary_drop() {
    with_listening_guest(|game, lp, player, rx| {
        split_inventory(game);
        record(game).common.inventory[7] = Some(EngineStack::new("minecraft:dirt", 64));
        let _ = sent(rx);
        let cobblestone = stack(game, lp, "cobblestone", 10);
        assert_eq!(
            player.place_item_back(&mut ServerAt { g: game, lp }, cobblestone, true),
            Ok(None)
        );
        assert_eq!(sent(rx).0, [(40, Some(64)), (5, Some(64))]);
        assert_eq!(thrown(lp, "cobblestone"), [(5, 40, false, false)]);
    });
}

/// A guest in the Nether, placed for from the Overworld: the overflow drops in the Nether.
#[test]
#[ignore = "daily"]
fn overflow_drops_in_the_players_own_level() {
    use sunrise_gameplay_common::game::Dim;
    with_listening_guest(|game, lp, player, _| {
        game.set_root_dim(lp, Dim::Nether).unwrap();
        game.set_root_dim(lp, Dim::Overworld).unwrap();
        let hub = &mut game.server.lan.as_mut().unwrap().hub;
        hub.update_guest(GUEST, |g| g.dimension = "minecraft:the_nether".into())
            .unwrap();
        let common = &mut record(game).common;
        common
            .inventory
            .fill(Some(EngineStack::new("minecraft:dirt", 64)));
        let stone = stack(game, lp, "stone", 3);
        assert_eq!(
            player.place_item_back(&mut ServerAt { g: game, lp }, stone, true),
            Ok(None)
        );
        assert_eq!(lp.common.lv.dim(), Dim::Overworld);
        assert!(thrown(lp, "stone").is_empty());
        game.set_root_dim(lp, Dim::Nether).unwrap();
        assert_eq!(thrown(lp, "stone"), [(3, 40, false, false)]);
        game.set_root_dim(lp, Dim::Overworld).unwrap();
    });
}

/// An abort restores the slots and sends and throws nothing; a commit does both once, and its
/// packets carry what the slots hold by then.
#[test]
#[ignore = "daily"]
fn packets_and_the_drop_wait_for_the_outermost_commit() {
    with_listening_guest(|game, lp, player, rx| {
        split_inventory(game);
        let _ = sent(rx);
        let much = stack(game, lp, "cobblestone", 64);
        let more = stack(game, lp, "cobblestone", 10);
        let aborted = game.storage_transaction(lp, |game, lp, _| {
            let host = &mut ServerAt { g: game, lp };
            for stack in [&much, &more] {
                assert_eq!(player.place_item_back(host, stack.clone(), true), Ok(None));
            }
            Err::<(), ()>(())
        });
        assert_eq!(aborted, Err(()));
        assert_eq!(held(game, 40), Some(("minecraft:cobblestone".into(), 60)));
        assert_eq!(held(game, 5), Some(("minecraft:cobblestone".into(), 63)));
        assert_eq!(held(game, 7), None);
        assert_eq!(sent(rx).0, []);
        assert!(thrown(lp, "cobblestone").is_empty());

        let _: Result<(), ()> = game.storage_transaction(lp, |game, lp, _| {
            let mut host = ServerAt { g: game, lp };
            let host: &mut dyn mod_api::ServerHost = &mut host;
            host.transaction(|host, _| {
                for stack in [&much, &more] {
                    assert_eq!(player.place_item_back(host, stack.clone(), true), Ok(None));
                }
                Ok::<(), ()>(())
            })
            .unwrap();
            player.set_inventory_slot(host, 5, None).unwrap();
            Ok(())
        });
        assert_eq!(
            sent(rx).0,
            [(40, Some(64)), (5, None), (7, Some(64)), (7, Some(64))],
        );
        assert_eq!(thrown(lp, "cobblestone"), [(5, 40, false, false)]);
    });
}

/// The host's own body, with no connection to send to, is filled and drops the same way.
#[test]
#[ignore = "daily"]
fn the_local_host_places_and_drops() {
    with_guests(|game| {
        game.with_turn(|game, lp| {
            game.server.serving = Some(crate::game::server_side::integrated::Serving::fixture(0));
            place_host(game, lp);
            let host = game.player(lp, 99).unwrap();
            let full = Some(EngineStack::new("minecraft:dirt", 64));
            lp.common.pl.inventory = vec![full; 36];
            lp.common.pl.inventory[9] = None;
            lp.common.pl.offhand = Some(EngineStack::new("minecraft:cobblestone", 63));
            for send_packet in [true, false] {
                let cobblestone = stack(game, lp, "cobblestone", 64);
                assert_eq!(
                    host.place_item_back(&mut ServerAt { g: game, lp }, cobblestone, send_packet),
                    Ok(None)
                );
            }
            assert_eq!(lp.common.pl.offhand.as_ref().unwrap().count, 64);
            assert_eq!(lp.common.pl.inventory[9].as_ref().unwrap().count, 64);
            assert_eq!(thrown(lp, "cobblestone"), [(63, 40, false, false)]);
        });
    });
}

/// Records the UUID each `item_toss` names.
struct Tosses(Arc<Mutex<Vec<u128>>>);
#[mod_api::__subscriptions]
impl mod_api::Hooks for Tosses {
    fn item_toss(
        &self,
        _: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::ItemTossEvent,
    ) -> mod_api::Flow {
        self.0.lock().unwrap().push(event.player);
        mod_api::Flow::Continue
    }
}

fn fill_with_dirt(common: &mut sunrise_gameplay_common::game::CommonPlayer) {
    common.inventory = vec![Some(EngineStack::new("minecraft:dirt", 64)); 36];
    common.offhand = Some(EngineStack::new("minecraft:dirt", 64));
}

fn kill_acting(lp: &mut Turn) {
    let body = lp.common.pl.player.as_mut().unwrap();
    body.set_health(0.0, false).unwrap();
}

/// The one stone stack thrown: an ordinary drop, moving, that `item_toss` heard for `player`.
fn assert_tossed(lp: &Turn, heard: &Mutex<Vec<u128>>, player: PlayerRef) {
    assert_eq!(thrown(lp, "stone"), [(3, 40, false, false)]);
    assert_eq!(*heard.lock().unwrap(), [player.uuid()]);
    let mut items = lp.common.lv.bodies.items.iter();
    let (key, _) = items
        .find(|(_, item)| &*item.stack.item == "minecraft:stone")
        .unwrap();
    let velocity = lp.common.lv.store.base(key).unwrap().velocity;
    assert!(velocity.length_squared() > 0.0, "thrown, not laid down");
}

fn with_tosses(name: &str, test: impl FnOnce(&Mutex<Vec<u128>>)) {
    sunrise_gameplay_common::game::in_own_process(name, || {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let listener = Box::new(Tosses(heard.clone()));
        let mods = vec![mod_api::ModEntry::new("toss-probe", listener)];
        mod_platform::testing::with_mods(mods.into(), || test(&heard));
    });
}

/// The overflow of a guest who dies before the commit is still tossed by them.
#[test]
#[ignore = "daily"]
fn a_guest_killed_in_the_transaction_still_tosses_the_overflow() {
    with_tosses(
        "game::server_side::native_place_item_back_tests::a_guest_killed_in_the_transaction_still_tosses_the_overflow",
        |heard| {
            with_listening_guest(|game, lp, player, _| {
                fill_with_dirt(&mut record(game).common);
                let stone = stack(game, lp, "stone", 3);
                let _: Result<(), ()> = game.storage_transaction(lp, |game, lp, _| {
                    let host = &mut ServerAt { g: game, lp };
                    assert_eq!(player.place_item_back(host, stone, true), Ok(None));
                    let mut body = record(game).body_parts();
                    body.death.dead = true;
                    body.body.set_health(0.0);
                    assert!(thrown(lp, "stone").is_empty());
                    Ok(())
                });
                assert_tossed(lp, heard, player);
            });
        },
    );
}

/// A guest who dies under another player's nested turn tosses once their own turn is back.
#[test]
#[ignore = "daily"]
fn a_suspended_guest_killed_in_the_transaction_still_tosses_the_overflow() {
    with_tosses(
        "game::server_side::native_place_item_back_tests::a_suspended_guest_killed_in_the_transaction_still_tosses_the_overflow",
        |heard| {
            with_listening_guest(|game, lp, player, _| {
                fill_with_dirt(&mut record(game).common);
                let stone = stack(game, lp, "stone", 3);
                game.as_player(lp, GUEST, |game, lp| {
                    game.open_storage_transaction(lp);
                    let host = &mut ServerAt { g: game, lp };
                    assert_eq!(player.place_item_back(host, stone, true), Ok(None));
                    kill_acting(lp);
                    game.as_player(lp, 13, |game, lp| {
                        game.close_storage_transaction(lp, true);
                        assert!(thrown(lp, "stone").is_empty());
                    })
                    .unwrap();
                    assert_tossed(lp, heard, player);
                })
                .unwrap();
            });
        },
    );
}

/// The host's own body, killed before the commit, tosses the same way.
#[test]
#[ignore = "daily"]
fn the_local_host_killed_in_the_transaction_still_tosses_the_overflow() {
    with_tosses(
        "game::server_side::native_place_item_back_tests::the_local_host_killed_in_the_transaction_still_tosses_the_overflow",
        |heard| {
            with_guests(|game| {
                game.with_turn(|game, lp| {
                    game.server.serving =
                        Some(crate::game::server_side::integrated::Serving::fixture(0));
                    place_host(game, lp);
                    let player = game.player(lp, 99).unwrap();
                    fill_with_dirt(&mut lp.common.pl);
                    let stone = stack(game, lp, "stone", 3);
                    let _: Result<(), ()> = game.storage_transaction(lp, |game, lp, _| {
                        let host = &mut ServerAt { g: game, lp };
                        assert_eq!(player.place_item_back(host, stone, true), Ok(None));
                        kill_acting(lp);
                        Ok(())
                    });
                    assert_tossed(lp, heard, player);
                });
            });
        },
    );
}

/// Each refusal has its own name, places nothing and sends nothing.
#[test]
#[ignore = "daily"]
fn each_refusal_places_nothing() {
    use sunrise_gameplay_common::game::execution_role::ExecutionRole;
    with_listening_guest(|game, lp, player, rx| {
        let stone = stack(game, lp, "stone", 1);
        let _ = sent(rx);
        let place = |game: &mut Game<'_>, lp: &mut Turn, stack: &ItemStack| {
            player.place_item_back(&mut ServerAt { g: game, lp }, stack.clone(), true)
        };
        let mut too_many = stone.clone();
        too_many.set_count(65).unwrap();
        assert_eq!(
            place(game, lp, &too_many),
            Err(PlayerDataRefusal::Stack(StackWriteError::CountExceeded {
                maximum: 64
            }))
        );

        let role = game.options.execution_role;
        game.options.execution_role = ExecutionRole::Client;
        let refused = place(game, lp, &stone);
        game.options.execution_role = role;
        assert_eq!(refused, Err(PlayerDataRefusal::Client));

        record(game).body_parts().death.dead = true;
        assert_eq!(place(game, lp, &stone), Err(PlayerDataRefusal::Dead));
        record(game).body_parts().death.dead = false;
        assert!(record(game).common.inventory.iter().all(Option::is_none));

        let lan = game.server.lan.as_mut().unwrap();
        let index = lan.hub.guests.connection_index(GUEST).unwrap();
        lan.hub.guests.remove(index, &mut game.server.players);
        assert_eq!(place(game, lp, &stone), Err(PlayerDataRefusal::Stale));
        assert_eq!(sent(rx).0, []);
    });
}

use sunrise_gameplay_common::game::native_server::NativeServerGameExt1 as _;
use sunrise_gameplay_common::game::transactions::TransactionsGameExt as _;
