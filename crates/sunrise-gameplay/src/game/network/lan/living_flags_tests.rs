//! `DATA_LIVING_ENTITY_FLAGS` of a player leaves in the tick the use starts or stops, with the slots, not one tick later.
use std::sync::mpsc::Receiver;

use sunrise_core::equipment_slot::EquipmentSlot;
use sunrise_gameplay_common::game::held_items::HeldItemsGameExt1 as _;
use sunrise_items::items::ItemStack;
use sunrise_protocol::buf::Reader;
use sunrise_protocol::entity_data::Value;
use sunrise_protocol::packets::play::{self, Clientbound, Serverbound};
use sunrise_sim::lan::Out;
use sunrise_sim::motion::PlayerMotion;

use crate::game::ServerGame;
use crate::game::native_entity_refs::tests::with_resident_game;
use crate::game::native_guest_turn_tests::{
    add_fixture_guest_listening, give_admitted_guest_body, open_fixture_hub, with_guest_body,
};
use crate::game::server_side::ServerTurn;

/// The guest who draws the bow; its connection and entity id.
const ARCHER: u32 = 12;
/// The guest watching it.
const WATCHER: u32 = 13;
/// `ServerboundPlayerActionPacket.Action.RELEASE_USE_ITEM`.
const RELEASE_USE_ITEM: i32 = 6;
/// The off hand in the inventory menu and in the player's inventory.
const MENU_OFFHAND: i16 = 45;
const INVENTORY_OFFHAND: i32 = 40;

fn received(rx: &Receiver<Out>) -> Vec<Clientbound> {
    rx.try_iter()
        .flat_map(|packet| match packet {
            Out::Packet(body) => vec![body],
            Out::Packets(bodies) => bodies,
            Out::Disconnect(reason) => panic!("the guest was disconnected: {reason:?}"),
        })
        .map(|body| {
            let mut reader = Reader::new(&body);
            let id = reader.varint().unwrap();
            Clientbound::decode(id, reader.rest()).unwrap()
        })
        .collect()
}

/// The living flags `packets` set on the archer, in order.
fn flags(packets: &[Clientbound]) -> Vec<i8> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            Clientbound::SetEntityData(data) if data.id == ARCHER as i32 => Some(data),
            _ => None,
        })
        .flat_map(|data| &data.values)
        .filter_map(|(slot, _, value)| match value {
            Value::Byte(flags) if *slot == 8 => Some(*flags),
            _ => None,
        })
        .collect()
}

/// The off hand's count in each slot update of `packets`.
fn offhand_counts(packets: &[Clientbound]) -> Vec<u32> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            Clientbound::ContainerSetSlot(p) if p.container == 0 && p.slot == MENU_OFFHAND => {
                Some(p.item.as_ref().map_or(0, |stack| stack.count as u32))
            }
            Clientbound::SetPlayerInventory(p) if p.slot == INVENTORY_OFFHAND => {
                Some(p.item.as_ref().map_or(0, |stack| stack.count as u32))
            }
            _ => None,
        })
        .collect()
}

/// One server tick, and what the archer and the watcher were sent in it.
fn tick(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    archer: &Receiver<Out>,
    watcher: &Receiver<Out>,
) -> (Vec<Clientbound>, Vec<Clientbound>) {
    game.tick_server(lp, false).unwrap();
    (received(archer), received(watcher))
}

/// Runs `run` once the watcher tracks the archer, who has a bow in slot 0 and holds hotbar slot `selected`.
fn with_tracked_archer(
    selected: usize,
    run: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn, &Receiver<Out>, &Receiver<Out>),
) {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            open_fixture_hub(game, lp);
            let archer = add_fixture_guest_listening(game, ARCHER);
            let watcher = add_fixture_guest_listening(game, WATCHER);
            for (index, conn) in [ARCHER, WATCHER].into_iter().enumerate() {
                game.server
                    .lan
                    .as_mut()
                    .unwrap()
                    .hub
                    .guests
                    .update(index, |guest| {
                        guest.loaded = true;
                        guest.loading = false;
                        guest.load_timeout = 0;
                        guest.dimension = lp.common.lv.dim().id().to_owned();
                    });
                let motion = PlayerMotion::new(
                    game.motion,
                    sunrise_core::geometry::Vec3::new(3.0, 64.0, 5.0),
                );
                give_admitted_guest_body(game, lp, conn, motion, false);
            }
            let host = game.server.lan.as_ref().unwrap();
            let record = game.server.players.by_conn_mut(host, ARCHER).unwrap();
            record.common.selected = selected;
            record.common.inventory[0] = Some(ItemStack::new("minecraft:bow", 1));
            record.common.offhand = Some(ItemStack::new("minecraft:arrow", 5));
            // Their chunks and first slots are sent; a moved viewer then pairs with what stands there.
            for _ in 0..3 {
                tick(game, lp, &archer, &watcher);
            }
            let host = game.server.lan.as_mut().unwrap();
            host.hub.guests.update(1, |guest| guest.moved = true);
            let (_, seen) = tick(game, lp, &archer, &watcher);
            assert!(
                seen.iter()
                    .any(|p| matches!(p, Clientbound::AddEntity(add) if add.id == ARCHER as i32)),
                "the watcher tracks the archer"
            );
            for _ in 0..3 {
                tick(game, lp, &archer, &watcher);
            }
            with_guest_body(game, ARCHER, |parts| parts.body.set_on_ground(false));
            run(game, lp, &archer, &watcher);
        });
    });
}

/// `ServerboundUseItemPacket` of the archer's `hand`.
fn use_item(game: &mut ServerGame<'_>, lp: &mut ServerTurn, hand: i32) {
    game.lan_guest_packet(
        lp,
        ARCHER,
        Serverbound::UseItem(play::UseItem {
            hand,
            sequence: 1,
            yaw: 0.0,
            pitch: 0.0,
        }),
    );
}

/// What a client's `LivingEntity.onSyncedDataUpdated` depends on, in the order sent.
#[derive(Debug, PartialEq)]
enum Told {
    /// `SetEquipment` of one slot, and whether it holds a stack.
    Equipment(u8, bool),
    Flags(i8),
}

fn told(packets: &[Clientbound]) -> Vec<Told> {
    packets
        .iter()
        .flat_map(|packet| match packet {
            Clientbound::SetEquipment(p) if p.id == ARCHER as i32 => p
                .slots
                .iter()
                .map(|(slot, item)| Told::Equipment(*slot, item.is_some()))
                .collect::<Vec<_>>(),
            _ => flags(std::slice::from_ref(packet))
                .into_iter()
                .map(Told::Flags)
                .collect(),
        })
        .collect()
}

#[test]
#[ignore = "daily"]
fn an_item_drawn_in_the_tick_it_reaches_the_hand_is_told_before_the_use() {
    const MAIN: u8 = EquipmentSlot::MainHand as u8;
    const OFF: u8 = EquipmentSlot::OffHand as u8;
    with_tracked_archer(8, |game, lp, archer, watcher| {
        game.lan_guest_packet(
            lp,
            ARCHER,
            Serverbound::SetCarriedItem(play::SetCarriedItem { slot: 0 }),
        );
        use_item(game, lp, 0);
        let (own, seen) = tick(game, lp, archer, watcher);
        assert_eq!(told(&own), [Told::Flags(1)], "its own client has the stack");
        assert_eq!(
            told(&seen),
            [
                Told::Equipment(MAIN, true),
                Told::Flags(1),
                Told::Equipment(MAIN, true)
            ],
            "startUsingItem, ChunkMap.tick, detectEquipmentUpdates"
        );
    });
    with_tracked_archer(8, |game, lp, archer, watcher| {
        let host = game.server.lan.as_ref().unwrap();
        let record = game.server.players.by_conn_mut(host, ARCHER).unwrap();
        record.common.offhand = Some(ItemStack::new("minecraft:shield", 1));
        use_item(game, lp, 1);
        let (_, seen) = tick(game, lp, archer, watcher);
        assert_eq!(
            told(&seen),
            [
                Told::Equipment(OFF, true),
                Told::Flags(3),
                Told::Equipment(OFF, true)
            ],
            "a shield raised as it reaches the off hand"
        );
    });
}

#[test]
#[ignore = "daily"]
fn drawing_and_releasing_a_bow_tells_the_living_flags_in_that_tick() {
    with_tracked_archer(0, |game, lp, archer, watcher| {
        use_item(game, lp, 0);
        let (own, seen) = tick(game, lp, archer, watcher);
        assert_eq!(flags(&own), [1], "the archer, as the draw starts");
        assert_eq!(flags(&seen), [1], "the watcher, as the draw starts");

        for _ in 0..20 {
            let (own, seen) = tick(game, lp, archer, watcher);
            assert_eq!(flags(&own), Vec::<i8>::new(), "the draw goes on");
            assert_eq!(flags(&seen), Vec::<i8>::new(), "the draw goes on");
        }

        game.lan_guest_packet(
            lp,
            ARCHER,
            Serverbound::PlayerAction(play::PlayerAction {
                action: RELEASE_USE_ITEM,
                pos: [0; 3],
                direction: 0,
                sequence: 2,
            }),
        );
        let (own, seen) = tick(game, lp, archer, watcher);
        assert_eq!(
            offhand_counts(&own),
            [4],
            "the shot's arrow leaves the off hand"
        );
        assert_eq!(flags(&own), [0], "the archer, as the arrow leaves");
        assert_eq!(flags(&seen), [0], "the watcher, as the arrow leaves");
    });
}

#[test]
#[ignore = "daily"]
fn a_use_started_after_the_chunk_map_pass_leaves_the_hub_pass_no_stale_flags() {
    with_tracked_archer(0, |game, lp, archer, watcher| {
        game.tick_chunk_map(lp);
        assert!(
            game.as_player(lp, ARCHER, |game, lp| game.start_using_item(lp))
                .unwrap()
        );
        // This pass only pairs: it takes the dirty mark and sends no changes.
        game.tick_lan(lp, false);
        let host = game.server.lan.as_ref().unwrap();
        let record = game.server.players.by_conn_mut(host, ARCHER).unwrap();
        let parts = record.body_parts();
        assert!(!parts.presence.living_flags_dirty, "the mark is consumed");
        let entity = parts.body.state().entity().unwrap();
        assert_eq!(entity.synced_slots().living.data_living_entity_flags, 1);
        assert_eq!(flags(&received(archer)), Vec::<i8>::new());
        assert_eq!(flags(&received(watcher)), Vec::<i8>::new());

        game.tick_chunk_map(lp);
        assert_eq!(flags(&received(archer)), [1]);
        assert_eq!(flags(&received(watcher)), [1]);
    });
}
