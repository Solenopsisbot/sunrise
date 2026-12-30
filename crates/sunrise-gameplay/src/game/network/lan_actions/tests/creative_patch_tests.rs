//! A stack a creative client sends keeps no component that its item already has.

use sunrise_protocol::packets::play::{self, Serverbound as S};
use sunrise_sim::items::ItemStack;

const CASE: &str = "SUNRISE_CREATIVE_PATCH_CASE";

#[test]
#[ignore = "daily"]
fn a_creative_stack_keeps_only_what_its_item_does_not_say() {
    const TEST: &str = "game::server_side::lan_actions_server::packets::creative_patch_tests::a_creative_stack_keeps_only_what_its_item_does_not_say";
    if sunrise_gameplay_common::game::test_fixtures::run_fresh_cases(TEST, CASE, &["creative"]) {
        return;
    }
    let mut resources = None;
    let mut fixture = crate::game::game_tests::tests::server_game(&mut resources);
    fixture.game_mut().with_turn(|game, lp| {
        let _rx = crate::game::lan::world_spawn_sync_tests::host_for(game, lp);
        let key = game.server.lan.as_ref().unwrap().hub.guests[0].player;
        let mut mode = game.server.players.get_mut(key).unwrap().mode_parts();
        mode.set_mode(sunrise_core::game_mode::GameMode::Creative);
        let mut set = |patch: &str| {
            let (patch, _) = sunrise_core::nbt::parse_snbt(patch).unwrap();
            let (damage, extra) = sunrise_items::item_data::decode_components(Some(&patch));
            let sent = ItemStack {
                damage,
                extra,
                ..ItemStack::new("minecraft:ender_pearl", 3)
            };
            let hub = &game.server.lan.as_ref().unwrap().hub;
            let item = sunrise_sim::item_sync::net_stack::stack_to_network(
                |name| {
                    hub.sync()
                        .builtin
                        .get("minecraft:item")
                        .unwrap()
                        .id(name)
                        .unwrap()
                },
                |_, _| None,
                &Some(sent),
            );
            game.lan_guest_packet(
                lp,
                1,
                S::SetCreativeModeSlot(play::SetCreativeModeSlot { slot: 36, item }),
            );
            let play = game.server.players.get(key).unwrap();
            play.common.inventory[0].clone().expect("the slot is set")
        };
        let plain = ItemStack::new("minecraft:ender_pearl", 3);
        let same = set("{\"minecraft:max_stack_size\":16}");
        assert_eq!(same.count, 3);
        assert!(same.same_item_same_components(&plain), "{same:?}");
        let other = set("{\"minecraft:max_stack_size\":17}");
        assert!(!other.same_item_same_components(&plain), "{other:?}");
    });
}
