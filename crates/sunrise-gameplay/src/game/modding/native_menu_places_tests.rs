use super::*;
use crate::game::native_guest_turn_tests::{register_test_menu, with_guests_at};
use mod_api::{
    HostTransaction as _, ItemKey, MenuSlotBacking, Overanswered, PlaceProvider, SnapshotJournal,
    TransactionContext, TransactionError,
};
use std::sync::{Arc, Mutex, mpsc};
use sunrise_core::prepared_test_support::{SERVER_INPUTS, WORLDGEN_INPUTS};
use sunrise_gameplay_common::game::native_server::NativeServerGameExt1 as _;
use sunrise_gameplay_common::game::server_side::server_travel::credits_respawn_tests::received_packets;
use sunrise_level::containers::{BlockEntity, ModMenuType, with_mod_menu_block_slots};
use sunrise_protocol::packets::play::Clientbound;
use sunrise_sim::lan::PlayerSender;

const MENU: &str = "test:mapped_menu";
const PROVIDER: &str = "test:machine_slots";

struct Count(Mutex<u32>);
impl SnapshotJournal for Count {
    type Snapshot = u32;
    fn create_snapshot(&self) -> u32 {
        *self.0.lock().unwrap()
    }
    fn revert_to_snapshot(&self, count: u32) {
        *self.0.lock().unwrap() = count;
    }
}

struct MachineSlots {
    iron: ItemKey,
    second: Arc<Count>,
}
impl PlaceProvider for MachineSlots {
    fn stack(&self, _: &mut dyn ServerHost, key: u64) -> Option<mod_api::ItemStack> {
        let count = match key {
            1 => 2,
            2 => self.second.create_snapshot(),
            _ => return None,
        };
        mod_api::ItemStack::new(self.iron, count)
    }
    fn insert(
        &self,
        _: &mut dyn ServerHost,
        _: &TransactionContext,
        _: u64,
        _: &ItemResource,
        _: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        panic!("a display refresh must not insert into the provider")
    }
    fn extract(
        &self,
        host: &mut dyn ServerHost,
        tx: &TransactionContext,
        key: u64,
        resource: &ItemResource,
        amount: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        if key != 2 || resource.item() != self.iron {
            return Ok(0);
        }
        self.second.update_snapshots(host, tx)?;
        let mut count = self.second.0.lock().unwrap();
        let moved = amount.min(*count);
        *count -= moved;
        Ok(moved)
    }
}

struct Machine;
#[mod_api::__subscriptions]
impl mod_api::Hooks for Machine {
    fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        let iron = r.item_key("minecraft:iron_ingot");
        r.place_provider(
            PROVIDER,
            Arc::new(MachineSlots {
                iron,
                second: Arc::new(Count(Mutex::new(4))),
            }),
        );
    }
}

const MAP: &[Option<usize>] = &[None, Some(0), None, None];
static LAYOUT: ModMenuType = ModMenuType {
    id: MENU,
    owner: "test",
    slots: MAP.len(),
    player_inventory: false,
    player_equipment: false,
    data_slots: 0,
    owned_slots: None,
    results: Vec::new(),
    inputs: Vec::new(),
    crafting: None,
    links: None,
};

fn open_machine_menu(game: &mut ServerGame<'_>) -> (i32, mpsc::Receiver<sunrise_sim::lan::Out>) {
    register_test_menu(game, MENU);
    let pos = (3, 64, 5);
    let stone = Some(ItemStack::new("minecraft:stone", 3));
    game.world
        .block_entities
        .insert(pos, BlockEntity::Chest(vec![stone.clone()]));
    let (tx, rx) = mpsc::channel();
    let hub = &mut game.server.lan.as_mut().unwrap().hub;
    hub.update_guest(12, |g| g.sender = PlayerSender::new(tx, Arc::default()))
        .unwrap();
    let slots = Slots::Block(pos);
    let window = hub
        .open_menu_window_at(
            12,
            MENU,
            sunrise_core::nbt::Tag::String("Machine".into()),
            Some(pos),
            slots,
            vec![None, stone, None, None],
            None,
            Some(&LAYOUT),
            slots.block_openers(&game.common.world, Some(pos)),
        )
        .unwrap();
    (window, rx)
}

fn with_bound_machine(
    test: impl FnOnce(
        &mut ServerGame<'_>,
        MenuRef,
        i32,
        mpsc::Receiver<sunrise_sim::lan::Out>,
        [MenuSlotPlace; 2],
    ),
) {
    let root = crate::prepared_test_root::prepared_root(&[
        WORLDGEN_INPUTS,
        SERVER_INPUTS,
        &["movement-properties.nbt"],
    ]);
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("test", Box::new(Machine))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        with_guests_at(root, |game| {
            with_mod_menu_block_slots([(MENU, MAP)], || {
                let (window, rx) = open_machine_menu(game);
                let places = [1, 2].map(|key| MenuSlotPlace::Mod {
                    provider: PROVIDER.into(),
                    key,
                });
                let menu = game
                    .as_guest(12, |game| {
                        let menu = game.player(12).unwrap().container_menu(game).unwrap();
                        menu.back_slots(game, places.to_vec()).unwrap();
                        menu
                    })
                    .unwrap();
                game.run_native_menu_events();
                test(game, menu, window, rx, places);
            })
        })
    });
}

#[test]
#[ignore = "daily"]
fn mapped_block_menu_keeps_provider_slots_through_refresh() {
    with_bound_machine(|game, menu, window, rx, places| {
        for ((slot, place), count) in [0, 2].into_iter().zip(places).zip([2, 4]) {
            assert_eq!(
                menu.slot_backing(game, slot),
                Some(MenuSlotBacking::Place(place))
            );
            assert_eq!(ItemPlace::MenuSlot { menu, slot }.amount(game), count);
        }

        let hub = &mut game.server.lan.as_mut().unwrap().hub;
        assert!(hub.sync_containers(&game.common.world).is_empty());
        let iron = hub
            .registry_id("minecraft:item", "minecraft:iron_ingot")
            .unwrap();
        let changes: Vec<_> = received_packets(&rx)
            .filter_map(|packet| match packet {
                Clientbound::ContainerSetSlot(slot) if slot.container == window => {
                    let stack = slot.item.unwrap();
                    Some((slot.slot, stack.item, stack.count))
                }
                _ => None,
            })
            .collect();
        assert_eq!(changes, [(0, iron, 2), (2, iron, 4)]);

        // A whole-contents refresh can replace the unbound display slot.
        let display = (ItemPlace::MenuSlot { menu, slot: 1 })
            .resource(game)
            .unwrap()
            .to_stack(7)
            .unwrap();
        menu.set_items(game, vec![Some(display); MAP.len()])
            .unwrap();
        let packets: Vec<_> = received_packets(&rx).collect();
        let [Clientbound::ContainerSetContent(packet)] = packets.as_slice() else {
            panic!("expected one contents packet, got {packets:?}")
        };
        let stone = game
            .server
            .lan
            .as_ref()
            .unwrap()
            .hub
            .registry_id("minecraft:item", "minecraft:stone")
            .unwrap();
        assert_eq!(packet.container, window);
        assert_eq!(
            packet
                .items
                .iter()
                .map(|s| s.as_ref().map(|s| (s.item, s.count)))
                .collect::<Vec<_>>(),
            [
                Some((iron, 2)),
                Some((stone, 3)),
                Some((iron, 4)),
                Some((stone, 7))
            ]
        );
    });
}

#[test]
#[ignore = "daily"]
fn provider_menu_extract_publishes_only_committed_counts() {
    with_bound_machine(|game, menu, window, rx, _| {
        let place = ItemPlace::MenuSlot { menu, slot: 2 };
        let resource = place.resource(game).unwrap();
        let sync = |game: &mut ServerGame<'_>| {
            game.run_native_menu_events();
            let hub = &mut game.server.lan.as_mut().unwrap().hub;
            assert!(hub.sync_containers(&game.common.world).is_empty());
            received_packets(&rx)
                .filter_map(|packet| match packet {
                    Clientbound::ContainerSetSlot(slot)
                        if slot.container == window && slot.slot == 2 =>
                    {
                        Some(slot.item.map_or(0, |item| item.count))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(sync(game), [4]);
        for commit in [false, true] {
            let result = game.transaction(|host, tx| {
                assert_eq!(place.extract(host, tx, &resource, 1).unwrap(), 1);
                assert_eq!(place.amount(host), 3);
                commit.then_some(()).ok_or(())
            });
            if commit {
                result.unwrap();
                assert_eq!(sync(game), [3]);
            } else {
                assert_eq!(result, Err(TransactionError::Aborted(())));
                assert_eq!(place.amount(game), 4);
                assert!(sync(game).is_empty());
            }
        }
    });
}
