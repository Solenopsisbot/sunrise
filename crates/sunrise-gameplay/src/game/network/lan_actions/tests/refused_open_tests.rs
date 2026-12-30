//! A container that refuses to open has closed the window that was open.
use std::sync::Arc;
use sunrise_core::nbt::{Tag, parse_snbt};
use sunrise_gameplay_common::game::lan_actions::MenuOpen;
use sunrise_level::{chunk::Chunk, containers::BlockEntity};
use sunrise_sim::lan::PlayerBodies as _;

#[test]
#[ignore = "daily"]
fn a_locked_container_closes_the_window_that_was_open() {
    sunrise_gameplay_common::game::in_own_process(
        concat!(
            module_path!(),
            "::a_locked_container_closes_the_window_that_was_open"
        )
        .split_once("::")
        .unwrap()
        .1,
        || {
            super::super::native_guest_turn_tests::with_guests(|game| {
                game.with_turn(|game, lp| {
                    game.options.dedicated = Some(Vec::new());
                    let world = &mut lp.common.lv.world;
                    world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                    let key = game.server.lan.as_ref().unwrap().hub.guests[0].player;
                    let at = game.server.players.body_view(key).unwrap().body.position();
                    let at = at.map(|v| v as i32);
                    let registry = &game.pack.assets.registry;
                    let barrel = registry.default_state("minecraft:barrel").unwrap();
                    let [open, locked] = [2, 3].map(|z| (at[0], at[1], at[2] + z));
                    for pos in [open, locked] {
                        world.set(pos.0, pos.1, pos.2, barrel).unwrap();
                        let items = BlockEntity::Chest(vec![None; 27]);
                        world.block_entities.insert(pos, items);
                    }
                    let lock: Tag = parse_snbt("{lock:{items:\"minecraft:stick\"}}").unwrap().0;
                    world.set_block_lock(locked, &lock);

                    let window = |game: &crate::game::ServerGame<'_>| {
                        let guest = &game.server.lan.as_ref().unwrap().hub.guests[0];
                        guest.menu.as_ref().map(|menu| menu.window)
                    };
                    assert_eq!(game.lan_open_container(lp, 12, open), MenuOpen::Opened);
                    let first = window(game).unwrap();
                    assert_eq!(game.lan_open_container(lp, 12, locked), MenuOpen::Refused);
                    assert_eq!(window(game), None);
                    assert_eq!(game.lan_open_container(lp, 12, open), MenuOpen::Opened);
                    assert_eq!(window(game), Some(first + 2), "the refused menu took an id");
                })
            });
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_vehicle_opened_over_its_own_window_keeps_its_items() {
    use mod_api::EntityId;
    use sunrise_core::geometry::Vec3;
    use sunrise_gameplay_common::game::minecarts::{CART_KEY_Y, CartKind, Minecart, cart_key};
    use sunrise_sim::store::{
        base::{DEFAULT_MAX_AIR, EntityBase},
        cold::ColdBase,
    };
    sunrise_gameplay_common::game::in_own_process(
        concat!(
            module_path!(),
            "::a_vehicle_opened_over_its_own_window_keeps_its_items"
        )
        .split_once("::")
        .unwrap()
        .1,
        || {
            super::super::native_guest_turn_tests::with_guests(|game| {
                game.with_turn(|game, lp| {
                    let guest = game.server.lan.as_ref().unwrap().hub.guests[0].player;
                    let at = game
                        .server
                        .players
                        .body_view(guest)
                        .unwrap()
                        .body
                        .position();
                    let at = Vec3::new(at[0], at[1], at[2]);
                    let mut cart = Minecart::new(CartKind::Chest, at);
                    cart.items[4] =
                        Some(sunrise_items::items::ItemStack::new("minecraft:stone", 3));
                    let base = EntityBase::new(
                        EntityId::new(6110).unwrap(),
                        cart_key(CartKind::Chest),
                        [0, 0, 0, 6110],
                        at,
                        DEFAULT_MAX_AIR,
                    );
                    game.admit_new_cart(lp, base, ColdBase::new(), cart);
                    let key = (i32::MAX - 15, CART_KEY_Y, 6110);
                    let vehicle = super::super::acting_state::entity_key_of(lp, 6110).unwrap();
                    for window in ["first", "second"] {
                        game.show_cart_container(lp, vehicle);
                        lp.common.pl.container = None;
                        let opened = game.lan_open_container(lp, 12, key);
                        assert_eq!(opened, MenuOpen::Opened, "{window}");
                        let Some(BlockEntity::Chest(items)) =
                            lp.common.lv.world.block_entities.get(&key)
                        else {
                            panic!("nothing under the {window} window");
                        };
                        assert_eq!(items[4].as_ref().unwrap().count, 3, "{window}");
                    }
                })
            });
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_spectator_opens_every_block_with_a_menu_but_no_unrolled_chest() {
    sunrise_gameplay_common::game::in_own_process(
        concat!(
            module_path!(),
            "::a_spectator_opens_every_block_with_a_menu_but_no_unrolled_chest"
        )
        .split_once("::")
        .unwrap()
        .1,
        || {
            super::super::native_guest_turn_tests::with_guests(|game| {
                game.with_turn(|game, lp| {
                    let world = &mut lp.common.lv.world;
                    world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                    let mut set = |x: i32, block: &str, half: Option<&str>| {
                        let registry = &game.pack.assets.registry;
                        let mut state = registry.default_state(block).unwrap();
                        if let Some(half) = half {
                            state = game.common.with_props(state, &[("type", half)]).unwrap();
                        }
                        world.set(x, 64, 2, state).unwrap();
                    };
                    set(1, "minecraft:crafting_table", None);
                    set(2, "minecraft:anvil", None);
                    set(3, "minecraft:enchanting_table", None);
                    set(4, "minecraft:copper_chest", None);
                    set(6, "minecraft:chest", Some("left"));
                    set(7, "minecraft:chest", Some("right"));
                    for x in [4, 6, 7] {
                        let items = BlockEntity::Chest(vec![None; 27]);
                        world.block_entities.insert((x, 64, 2), items);
                    }

                    game.spectator_open_menu(lp, [1, 64, 2]);
                    assert_eq!(lp.pl.craft_table, Some([1, 64, 2]));
                    for x in [2, 3] {
                        lp.common.pl.station = None;
                        game.spectator_open_menu(lp, [x, 64, 2]);
                        assert!(lp.common.pl.station.is_some(), "{x}");
                    }
                    for x in [4, 6, 7] {
                        lp.common.pl.container = None;
                        game.spectator_open_menu(lp, [x, 64, 2]);
                        assert!(lp.common.pl.container.is_some(), "{x}");
                    }
                    let loot = sunrise_level::chunk::PendingContainerLoot {
                        table: Tag::String("minecraft:chests/igloo_chest".into()),
                        seed: None,
                    };
                    lp.common.lv.world.with_chunk_extras((7, 64, 2), |extras| {
                        extras.pending_loot.insert((7, 64, 2), loot);
                    });
                    for x in [6, 7] {
                        lp.common.pl.container = None;
                        game.spectator_open_menu(lp, [x, 64, 2]);
                        assert_eq!(lp.common.pl.container, None, "{x}");
                    }
                })
            });
        },
    );
}
