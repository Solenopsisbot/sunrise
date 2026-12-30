//! A content mod's own hopper minecart: each engine path that knows a cart by its type. The
//! expected answers are `MinecartHopper`'s, with the getters a Java subclass overrides.
use std::{collections::HashSet, ops::ControlFlow};
use sunrise_core::{
    geometry::{Direction, Vec3},
    nbt::Tag,
};
use sunrise_gameplay::game::server_side::{ServerTurn, minecarts_server::CartHit};
use sunrise_gameplay::game::{ServerGame, persist::EntitySnapshot};
use sunrise_gameplay_common::game::{
    Hit, commands_common::Target, minecarts::display_offset,
    pick_entity_common::PickEntityCommonGameExt1 as _,
};
use sunrise_items::items::ItemStack;
#[cfg(feature = "client")]
use sunrise_protocol::packets::play::{Clientbound, RemoveEntities, Serverbound};
use sunrise_sim::store::key::EntityKey;

/// Four carts: `sorter` overrides everything a subclass can, `relay` only its drop, `loose`
/// leaves its item to the mod's code, and `crate`'s item names a block too.
const FILES: [(&str, &str); 8] = [
    (
        "item/crate_cart.json",
        r#"{"template":"minecraft:stick","block":"minecraft:gold_block"}"#,
    ),
    (
        "entity_type/crate.json",
        r#"{"template":"minecraft:hopper_minecart","item":"ruby:crate_cart"}"#,
    ),
    ("item/sorter_cart.json", r#"{"template":"minecraft:stick"}"#),
    ("item/relay_cart.json", r#"{"template":"minecraft:stick"}"#),
    ("item/loose_cart.json", r#"{"template":"minecraft:stick"}"#),
    (
        "entity_type/sorter.json",
        r#"{"template":"minecraft:hopper_minecart","item":"ruby:sorter_cart",
            "pick_item":"ruby:sorter_cart","placement":"bare","dispensable":true,
            "display_block":"minecraft:gold_block","display_block_fixed":true,
            "display_offset":9,"title":"container.ruby.sorter"}"#,
    ),
    (
        "entity_type/relay.json",
        r#"{"template":"minecraft:hopper_minecart","item":"ruby:relay_cart"}"#,
    ),
    (
        "entity_type/loose.json",
        r#"{"template":"minecraft:hopper_minecart","item":"ruby:loose_cart","placement":"none"}"#,
    ),
];

fn with_carts(test: &str, body: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn)) {
    in_own_process(test, || {
        crate::game::creatures::mod_arrow_tests::with_ruby_game(&FILES, |game| {
            game.with_turn(body);
        });
    });
}

fn in_own_process(test: &str, body: impl FnOnce()) {
    sunrise_gameplay_common::game::in_own_process(
        &format!("cut_layout::game::minecarts::mod_minecart_tests::{test}"),
        body,
    );
}

/// Every cart in the level, by wire id, oldest first.
fn carts(lp: &ServerTurn) -> Vec<(u32, EntityKey)> {
    let mut found: Vec<_> = lp
        .common
        .lv
        .bodies
        .carts
        .iter()
        .map(|(key, _)| (lp.common.lv.store.base(key).unwrap().id.get(), key))
        .collect();
    found.sort_unstable_by_key(|&(id, _)| id);
    found
}

/// The one cart in the level: its wire id, key and entity type.
fn only_cart(lp: &ServerTurn) -> (u32, EntityKey, &'static str) {
    let [(id, key)] = carts(lp)[..] else {
        panic!("expected one cart");
    };
    let cart = lp.common.lv.bodies.carts.get(key).unwrap();
    let kind = lp.common.lv.store.base(key).unwrap().kind;
    assert_eq!(
        Some(kind),
        mod_api::__private::resolved_entity_type_key(cart.id()),
        "the store and the body name one type"
    );
    (id, key, cart.id())
}

/// Takes every cart and item entity out of the level, with what a killed cart spills.
fn clear(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    game.run_command(lp, "kill @e[type=!player]");
    assert!(carts(lp).is_empty());
    game.run_command(lp, "kill @e[type=item]");
    assert!(ground(lp).is_empty());
}

fn custom_name(game: &mut ServerGame<'_>, lp: &mut ServerTurn, id: u32) -> Option<Tag> {
    let tag = game.entity_nbt_in_level(lp, Target::Cart(id)).unwrap();
    tag.get("CustomName").cloned()
}

fn named(item: &str) -> ItemStack {
    let mut stack = ItemStack::new(item, 2);
    stack.data_mut().custom_name = Some(Tag::String("Bob".into()));
    stack
}

/// What lies on the ground: each item entity's stack.
fn ground(lp: &ServerTurn) -> Vec<ItemStack> {
    let items = lp.common.lv.bodies.items.iter();
    items.map(|(_, item)| item.stack.clone()).collect()
}

#[test]
#[ignore = "daily"]
fn an_item_places_its_cart_as_the_type_says() {
    with_carts("an_item_places_its_cart_as_the_type_says", |game, lp| {
        assert!(game.run_command(lp, "setblock 5 200 5 rail"));
        lp.common.pl.creative = false;
        let mut use_on_rail = |item: &str| {
            let hit = Hit {
                pos: [5, 200, 5],
                inside: false,
                face: [0, 1, 0],
                point: [5.5, 200.1, 5.5],
            };
            game.server.forced_hit = Some(hit);
            *game.held_mut(&mut lp.common) = Some(named(item));
            game.use_hand(lp, Some(&hit)).unwrap();
            let left = game
                .held_mut(&mut lp.common)
                .take()
                .map_or(0, |held| held.count);
            let placed = (!carts(lp).is_empty()).then(|| {
                let (id, key, kind) = only_cart(lp);
                let at = lp.common.lv.store.base(key).unwrap().position();
                assert_eq!(at, Vec3::new(5.5, 200.0625, 5.5), "{item}");
                (kind, custom_name(game, lp, id).is_some())
            });
            clear(game, lp);
            (placed, left)
        };
        // Vanilla's own item, unchanged: `createDefaultStackConfig` names the cart.
        let vanilla = Some(("minecraft:hopper_minecart", true));
        assert_eq!(use_on_rail("minecraft:hopper_minecart"), (vanilla, 1));
        assert_eq!(
            use_on_rail("ruby:relay_cart"),
            (Some(("ruby:relay", true)), 1)
        );
        assert_eq!(
            use_on_rail("ruby:sorter_cart"),
            (Some(("ruby:sorter", false)), 1)
        );
        assert_eq!(use_on_rail("ruby:loose_cart"), (None, 2));
    });
}

/// The use packets one click with two of `item` sends, whether the arm swings, and the count left.
#[cfg(feature = "client")]
fn click(
    game: &mut sunrise_client_gameplay::game::ClientGame<'_>,
    lp: &mut sunrise_client_gameplay::game::ClientTurn,
    peer: &mut sunrise_protocol::connection::ConnReader,
    item: &str,
) -> (Vec<Serverbound>, bool, u32) {
    lp.common.pl.inventory[0] = Some(ItemStack::new(item, 2));
    lp.common.pl.offhand = Some(ItemStack::new("minecraft:snowball", 16));
    lp.common.pl.selected = 0;
    while peer.recv().is_ok() {}
    let swings = lp.common.pl.swings_started;
    game.remote_use(lp, mod_api::InteractionAttempt::Press);
    let mut sent = Vec::new();
    while let Ok((id, bytes)) = peer.recv() {
        let packet = Serverbound::decode(id, &bytes);
        sent.extend(packet.ok().filter(|packet| {
            matches!(packet, Serverbound::UseItemOn(_) | Serverbound::UseItem(_))
        }));
    }
    let left = lp.common.pl.inventory[0].as_ref().map_or(0, |s| s.count);
    (sent, lp.common.pl.swings_started != swings, left)
}

/// How often guest 12 was told to swing its own arm since the last call.
#[cfg(feature = "client")]
fn self_swings(receiver: &std::sync::mpsc::Receiver<sunrise_sim::lan::Out>) -> usize {
    crate::game::server_side::commands::misc::random_command_tests::packets(receiver)
        .iter()
        .filter(|body| {
            let mut reader = sunrise_protocol::buf::Reader::new(body);
            let id = reader.varint().unwrap();
            matches!(
                Clientbound::decode(id, reader.rest()),
                Ok(Clientbound::SwingAnimation(swing)) if swing.id == 12
            )
        })
        .count()
}

/// `Minecraft.startUseItem` ends the click at `MinecartItem.useOn`'s SUCCESS (a rail) or FAIL, on the client and on the server.
#[cfg(feature = "client")]
#[test]
#[ignore = "daily"]
fn a_click_with_a_cart_never_reaches_the_off_hand() {
    use crate::game::remote::{
        interaction_event_tests::{hit, setup_interaction_guest},
        tests::{
            client_admission_tests::{add_entity, deliver},
            connect_menu_test,
        },
    };
    use std::sync::Arc;
    use sunrise_client_gameplay::game::client_side::native_entity_refs::tests::with_game_role_client;
    use sunrise_core::game_mode::GameMode;
    use sunrise_gameplay_common::game::{
        execution_role::ExecutionRole,
        minecarts::{CartKind, Minecart, cart_key},
        pick_ray::PickRayGameExt1 as _,
    };
    use sunrise_level::chunk::Chunk;
    use sunrise_sim::{motion::PlayerMotion, store::cold::ColdBase};

    struct Click {
        item: &'static str,
        block: &'static str,
        /// Under `minecart_improvements`, with a cart on the block already.
        taken: bool,
        /// The cart it places there.
        cart: Option<&'static str>,
        ends: bool,
    }
    const fn on(item: &'static str, block: &'static str, cart: Option<&'static str>) -> Click {
        Click {
            item,
            block,
            taken: false,
            cart,
            ends: true,
        }
    }
    const RAIL: &str = "minecraft:rail";
    const STONE: &str = "minecraft:stone";
    const CLICKS: [Click; 13] = [
        on("minecraft:minecart", RAIL, Some("minecraft:minecart")),
        on(
            "minecraft:chest_minecart",
            "minecraft:powered_rail",
            Some("minecraft:chest_minecart"),
        ),
        on("ruby:relay_cart", RAIL, Some("ruby:relay")),
        on("ruby:sorter_cart", RAIL, Some("ruby:sorter")),
        on("ruby:crate_cart", RAIL, Some("ruby:crate")),
        on("minecraft:minecart", STONE, None),
        on("ruby:relay_cart", STONE, None),
        on("ruby:crate_cart", STONE, None),
        // No `MinecartItem`: the click goes on to the off hand.
        Click {
            ends: false,
            ..on("ruby:loose_cart", RAIL, None)
        },
        Click {
            ends: false,
            ..on("minecraft:stick", RAIL, None)
        },
        Click {
            taken: true,
            ..on("minecraft:minecart", RAIL, None)
        },
        Click {
            taken: true,
            ..on("ruby:relay_cart", RAIL, None)
        },
        // A bare placement has no overlap test.
        Click {
            taken: true,
            ..on("ruby:sorter_cart", RAIL, Some("ruby:sorter"))
        },
    ];
    let features = |taken: bool| {
        let new_carts = taken.then_some("minecraft:minecart_improvements");
        std::iter::once("minecraft:vanilla")
            .chain(new_carts)
            .map(str::to_owned)
            .collect::<Arc<[String]>>()
    };
    in_own_process("a_click_with_a_cart_never_reaches_the_off_hand", || {
        crate::game::creatures::mod_arrow_tests::with_ruby_root(&FILES, |root| {
            let mut clicks = Vec::new();
            with_game_role_client(root.to_owned(), ExecutionRole::Client, |game| {
                game.with_here(|game, lp| {
                    let (mut peer, _writer) = connect_menu_test(game, lp);
                    peer.set_read_timeout(Some(std::time::Duration::from_millis(50)))
                        .unwrap();
                    game.set_local_mode(lp, sunrise_command::args::GameMode::Survival);
                    let player = PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 3.5));
                    lp.common.pl.player.set_live(player);
                    let world = &mut lp.common.lv.world;
                    world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                    game.set_test_forced_hit(Some(hit()));
                    for Click {
                        item,
                        block,
                        taken,
                        cart,
                        ends,
                    } in CLICKS
                    {
                        game.client.remote.as_mut().unwrap().features = features(taken);
                        if taken {
                            let there = [0.5, 64.1, 0.5];
                            let there = add_entity(game, 90, 90, "minecraft:minecart", there);
                            deliver(game, lp, there);
                        }
                        let state = game.pack.assets.registry.default_state(block).unwrap();
                        lp.common.lv.world.set(0, 64, 0, state).unwrap();
                        let (sent, swung, left) = click(game, lp, &mut peer, item);
                        let case = format!("{item} on {block}, taken: {taken}");
                        let off_hand = sent.iter().any(|packet| match packet {
                            Serverbound::UseItemOn(on) => on.hand == 1,
                            Serverbound::UseItem(item) => item.hand == 1,
                            _ => unreachable!(),
                        });
                        assert_eq!(off_hand, !ends, "{case}: {sent:?}");
                        assert_eq!(swung && ends, cart.is_some(), "{case}: the arm");
                        assert_eq!(left, if cart.is_some() { 1 } else { 2 }, "{case}");
                        if ends {
                            assert!(matches!(sent[..], [Serverbound::UseItemOn(_)]), "{case}");
                        }
                        clicks.push(sent);
                        if taken {
                            let ids = vec![90];
                            let gone = Clientbound::RemoveEntities(RemoveEntities { ids });
                            deliver(game, lp, gone);
                        }
                    }
                });
            });
            sunrise_gameplay::game::native_entity_refs::tests::with_game_at(
                root.to_owned(),
                |game| {
                    let receiver = game.with_turn(|game, lp| {
                        game.options.dedicated = Some(Vec::new());
                        game.set_allow_commands(true);
                        let mut chunk = Chunk::empty(0, 0);
                        chunk.lit = true;
                        lp.common.lv.world.chunks.insert((0, 0), Arc::new(chunk));
                        setup_interaction_guest(game, lp)
                    });
                    game.with_turn(|game, lp| {
                        let key = game.server.lan.as_ref().unwrap().hub.guests[0].player;
                        let air = lp.common.lv.world.block(0, 65, 0);
                        for (click, sent) in CLICKS.into_iter().zip(clicks) {
                            let Click {
                                item,
                                block,
                                taken,
                                cart,
                                ends,
                            } = click;
                            game.level.enabled_features = features(taken).into();
                            if taken {
                                let at = Vec3::new(0.5, 64.1, 0.5);
                                let cart = CartKind::Rideable;
                                let base = super::base_at(500, cart_key(cart), at, Vec3::ZERO);
                                let cart = Minecart::new(cart, at);
                                game.admit_new_cart(lp, base, ColdBase::new(), cart);
                            }
                            let there = carts(lp);
                            let state = game.pack.assets.registry.default_state(block).unwrap();
                            lp.common.lv.world.set(0, 64, 0, state).unwrap();
                            let record = game.server.players.get_mut(key).unwrap();
                            record.mode_parts().set_mode(GameMode::Survival);
                            let selected = record.common.selected;
                            record.common.inventory[selected] = Some(ItemStack::new(item, 2));
                            record.common.offhand = Some(ItemStack::new("minecraft:snowball", 16));
                            self_swings(&receiver);
                            for packet in sent {
                                game.lan_guest_packet(lp, 12, packet);
                            }
                            let case = format!("{item} on {block}, taken: {taken}");
                            let placed: Vec<_> = carts(lp)
                                .into_iter()
                                .filter(|cart| !there.contains(cart))
                                .map(|(_, key)| lp.common.lv.bodies.carts.get(key).unwrap().id())
                                .collect();
                            assert_eq!(placed, Vec::from_iter(cart), "{case}");
                            assert_eq!(lp.common.lv.world.block(0, 65, 0), air, "{case}");
                            if ends {
                                assert_eq!(self_swings(&receiver), 0, "{case}: a second swing");
                            }
                            let record = game.server.players.get_mut(key).unwrap();
                            let count = |stack: &Option<ItemStack>| {
                                stack.as_ref().map_or(0, |stack| stack.count)
                            };
                            assert_eq!(
                                (
                                    count(&record.common.inventory[selected]),
                                    count(&record.common.offhand)
                                ),
                                (
                                    if cart.is_some() { 1 } else { 2 },
                                    if ends { 16 } else { 15 }
                                ),
                                "{case}"
                            );
                            let thrown = lp.common.lv.bodies.projectiles.iter().len();
                            assert_eq!(thrown, usize::from(!ends), "{case}");
                            clear(game, lp);
                            assert_eq!(lp.common.lv.bodies.projectiles.iter().len(), 0);
                        }
                    });
                },
            );
        });
    });
}

#[test]
#[ignore = "daily"]
fn a_dispenser_places_only_a_dispensable_cart() {
    with_carts("a_dispenser_places_only_a_dispensable_cart", |game, lp| {
        assert!(game.run_command(lp, "setblock 6 200 5 rail"));
        let mut dispense = |item: &str| {
            let left = game
                .dispense_item(lp, (5, 200, 5), Direction::East, ItemStack::new(item, 1))
                .unwrap();
            assert!(matches!(left, ControlFlow::Continue(None)), "{item}");
            let cart = (!carts(lp).is_empty()).then(|| only_cart(lp).2);
            let thrown: Vec<_> = ground(lp).iter().map(|s| s.item.to_string()).collect();
            clear(game, lp);
            (cart, thrown)
        };
        // `DispenseItemBehavior.bootStrap` gives vanilla's own items the cart behavior...
        assert_eq!(
            dispense("minecraft:hopper_minecart"),
            (Some("minecraft:hopper_minecart"), vec![])
        );
        assert_eq!(dispense("ruby:sorter_cart"), (Some("ruby:sorter"), vec![]));
        // ...and a mod's `MinecartItem` none.
        assert_eq!(
            dispense("ruby:relay_cart"),
            (None, vec!["ruby:relay_cart".to_owned()])
        );
    });
}

#[test]
#[ignore = "daily"]
fn a_broken_or_picked_cart_answers_its_own_items() {
    with_carts(
        "a_broken_or_picked_cart_answers_its_own_items",
        |game, lp| {
            let mut answers = |kind: &str, drops: bool| {
                game.run_command(lp, &format!("gamerule entity_drops {drops}"));
                assert!(game.run_command(
                    lp,
                    &format!("summon {kind} 5.5 200 5.5 {{CustomName:\"Bob\"}}")
                ));
                let (id, key, _) = only_cart(lp);
                let picked = game.pick_result_of(lp, id as i32).unwrap().item.to_string();
                assert!(game.hurt_cart_result(lp, key, 100.0, false, false, CartHit::default()));
                assert!(carts(lp).is_empty());
                let dropped: Vec<_> = ground(lp)
                    .iter()
                    .map(|s| {
                        (
                            s.item.to_string(),
                            s.extra.as_ref().is_some_and(|d| d.custom_name.is_some()),
                        )
                    })
                    .collect();
                clear(game, lp);
                (picked, dropped)
            };
            let vanilla = "minecraft:hopper_minecart".to_owned();
            let sorter = "ruby:sorter_cart".to_owned();
            assert_eq!(
                answers("minecraft:hopper_minecart", true),
                (vanilla.clone(), vec![(vanilla.clone(), true)])
            );
            assert_eq!(
                answers("ruby:sorter", true),
                (sorter.clone(), vec![(sorter.clone(), true)])
            );
            assert_eq!(answers("ruby:sorter", false), (sorter, vec![]));
            // `getPickResult` stays `MinecartHopper`'s when only `getDropItem` is overridden.
            assert_eq!(
                answers("ruby:relay", true),
                (vanilla, vec![("ruby:relay_cart".to_owned(), true)])
            );
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_mod_cart_keeps_its_type_and_display_through_commands_and_a_save() {
    with_carts(
        "a_mod_cart_keeps_its_type_and_display_through_commands_and_a_save",
        |game, lp| {
            assert!(game.run_command(
                lp,
                "summon ruby:sorter 5.5 200 5.5 \
                 {NoGravity:1b,DisplayState:{id:\"minecraft:tnt\"},\
                 Items:[{Slot:3b,id:\"minecraft:stone\",count:7}]}"
            ));
            assert!(game.run_command(lp, "execute if entity @e[type=ruby:sorter]"));
            assert!(!game.run_command(lp, "execute if entity @e[type=minecraft:hopper_minecart]"));
            let check = |game: &mut ServerGame<'_>, lp: &mut ServerTurn| {
                let (id, key, kind) = only_cart(lp);
                assert_eq!(kind, "ruby:sorter");
                let cart = lp.common.lv.bodies.carts.get(key).unwrap();
                assert_eq!(cart.items.len(), 5);
                assert_eq!(cart.items[3], Some(ItemStack::new("minecraft:stone", 7)));
                assert_eq!(display_offset(cart), 9.0);
                let tag = game.entity_nbt_in_level(lp, Target::Cart(id)).unwrap();
                assert_eq!(tag.get("id"), Some(&Tag::String("ruby:sorter".into())));
                // Kept although the type never shows it, and the default offset is not written.
                assert!(tag.get("DisplayState").is_some());
                assert!(tag.get("DisplayOffset").is_none());
            };
            check(game, lp);
            assert!(game.run_command(
                lp,
                "data merge entity @e[type=ruby:sorter,limit=1] {CustomDisplayTile:1b}"
            ));
            game.tick_entities_walk(lp, true).unwrap();
            check(game, lp);
            let keys = HashSet::from([(0, 0)]);
            let (chunks, _) = game.snapshot_entity_chunks(lp, &keys, EntitySnapshot::Save);
            let saved: Vec<Tag> = chunks
                .iter()
                .flat_map(|(_, tags)| tags.iter())
                .filter(|tag| tag.get("id") == Some(&Tag::String("ruby:sorter".into())))
                .cloned()
                .collect();
            assert_eq!(saved.len(), 1);
            clear(game, lp);
            lp.common.lv.world.queue_entity_nbt((0, 0), saved);
            game.spawn_loaded_entities(lp);
            check(game, lp);
        },
    );
}
