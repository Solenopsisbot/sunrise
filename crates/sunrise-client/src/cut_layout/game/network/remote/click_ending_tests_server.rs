use super::*;

/// EndCrystalItem.useOn ends the click either way: SUCCESS (the arm swings) on obsidian with
/// air and nothing above, FAIL (no swing) on grass or with the player in the space above. Each
/// sends one use_item_on and tries neither UseItem nor the off hand, whose shield stays down.
/// On cooldown its useOn doesn't run, and the click goes on to the item.
#[cfg(feature = "client")]
#[test]
#[ignore = "daily"]
fn an_end_crystal_click_on_a_block_ends_there() {
    crate::game::native_entity_refs::tests::with_client_game(|game| {
        game.with_here(|game, lp| {
            use std::sync::Arc;
            use sunrise_core::geometry::Vec3;
            use sunrise_gameplay_common::game::Hit;
            use sunrise_protocol::packets::play;
            use {
                sunrise_level::chunk::Chunk, sunrise_sim::first_person_sim::Hand,
                sunrise_sim::motion::PlayerMotion,
            };
            let (mut peer, _writer) = connect_menu_test(game, lp);
            peer.set_read_timeout(Some(std::time::Duration::from_millis(50)))
                .unwrap();
            game.set_local_mode(lp, sunrise_command::args::GameMode::Survival);
            lp.common
                .pl
                .player
                .set_live(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)));
            lp.common
                .lv
                .world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            let registry = &game.pack.assets.registry;
            let obsidian = registry.default_state("minecraft:obsidian").unwrap();
            let grass = registry.default_state("minecraft:grass_block").unwrap();
            // Under the player (its own box fills the space above), clear, and grass.
            lp.common.lv.world.set(0, 63, 0, obsidian).unwrap();
            lp.common.lv.world.set(0, 63, 2, obsidian).unwrap();
            lp.common.lv.world.set(0, 63, 4, grass).unwrap();
            let crystal = ItemStack::new("minecraft:end_crystal", 4);
            lp.common.pl.inventory[0] = Some(crystal.clone());
            lp.common.pl.offhand = Some(ItemStack::new("minecraft:shield", 1));
            lp.common.pl.selected = 0;
            while peer.recv().is_ok() {}
            let aim = |game: &mut sunrise_client_gameplay::game::ClientGame<'_>, z: i32| {
                game.set_test_forced_hit(Some(Hit {
                    pos: [0, 63, z],
                    face: [0, 1, 0],
                    point: [0.5, 64.0, f64::from(z) + 0.5],
                    inside: false,
                }));
            };
            // The whole click (Minecraft.startUseItem): it ends at the block, so neither the main
            // hand's air use nor the offhand's shield is tried, and nothing is held in use.
            let mut click = |game: &mut sunrise_client_gameplay::game::ClientGame<'_>,
                             lp: &mut sunrise_client_gameplay::game::ClientTurn,
                             z: i32| {
                aim(game, z);
                let swings = lp.common.pl.swings_started;
                game.remote_use(lp, mod_api::InteractionAttempt::Press);
                let mut sent = Vec::new();
                while let Ok((id, bytes)) = peer.recv() {
                    match play::Serverbound::decode(id, &bytes) {
                        Ok(play::Serverbound::UseItemOn(_)) => sent.push("use_item_on"),
                        Ok(play::Serverbound::UseItem(_)) => sent.push("use_item"),
                        _ => {}
                    }
                }
                assert!(lp.common.pl.using.is_none(), "z={z}");
                (lp.common.pl.swings_started != swings, sent)
            };
            assert_eq!(click(game, lp, 2), (true, vec!["use_item_on"]));
            assert_eq!(click(game, lp, 4), (false, vec!["use_item_on"]));
            assert_eq!(click(game, lp, 0), (false, vec!["use_item_on"]));
            // On cooldown the block use itself passes.
            lp.common
                .pl
                .cooldowns
                .add(sunrise_items::cooldowns::group(&crystal, None), 20);
            aim(game, 2);
            assert!(!game.remote_use_block(
                lp,
                Hand::Main,
                mod_api::InteractionAttempt::Press,
                None
            ));
        });
    });
}

/// A minecart item under `minecart_improvements` is FAIL on a rail another cart stands on: the
/// click ends there without a swing, and neither UseItem nor the off hand's shield is tried.
#[cfg(feature = "client")]
#[test]
#[ignore = "daily"]
fn a_minecart_click_on_another_cart_ends_there() {
    use crate::game::remote::tests::client_admission_tests::{add_entity, deliver};
    use sunrise_core::geometry::Vec3;
    use sunrise_gameplay_common::game::Hit;
    use sunrise_protocol::packets::play::Serverbound;
    crate::game::native_entity_refs::tests::with_client_game(|game| {
        game.with_here(|game, lp| {
            let (mut peer, _writer) = connect_menu_test(game, lp);
            peer.set_read_timeout(Some(std::time::Duration::from_millis(50)))
                .unwrap();
            game.client.remote.as_mut().unwrap().features = [
                "minecraft:vanilla".to_owned(),
                "minecraft:minecart_improvements".to_owned(),
            ]
            .into();
            game.set_local_mode(lp, sunrise_command::args::GameMode::Creative);
            lp.common
                .pl
                .player
                .set_live(sunrise_sim::motion::PlayerMotion::new(
                    game.motion,
                    Vec3::new(0.5, 64.0, 0.5),
                ));
            lp.common.lv.world.chunks.insert(
                (0, 0),
                std::sync::Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)),
            );
            let rail = game
                .pack
                .assets
                .registry
                .default_state("minecraft:rail")
                .unwrap();
            lp.common.lv.world.set(0, 64, 2, rail).unwrap();
            let cart = add_entity(game, 90, 90, "minecraft:minecart", [0.5, 64.1, 2.5]);
            deliver(game, lp, cart);
            let carts = ItemStack::new("minecraft:minecart", 3);
            lp.common.pl.inventory[0] = Some(carts.clone());
            lp.common.pl.offhand = Some(ItemStack::new("minecraft:shield", 1));
            lp.common.pl.selected = 0;
            while peer.recv().is_ok() {}
            game.set_test_forced_hit(Some(Hit {
                pos: [0, 64, 2],
                face: [0, 1, 0],
                point: [0.5, 64.125, 2.5],
                inside: false,
            }));
            let swings = lp.common.pl.swings_started;
            game.remote_use(lp, mod_api::InteractionAttempt::Press);
            let mut sent = Vec::new();
            while let Ok((id, bytes)) = peer.recv() {
                match Serverbound::decode(id, &bytes) {
                    Ok(Serverbound::UseItemOn(_)) => sent.push("use_item_on"),
                    Ok(Serverbound::UseItem(_)) => sent.push("use_item"),
                    _ => {}
                }
            }
            assert_eq!(sent, ["use_item_on"]);
            assert_eq!(lp.common.pl.swings_started, swings);
            assert!(lp.common.pl.using.is_none(), "the shield stays down");
            assert_eq!(lp.common.pl.inventory[0], Some(carts));
        });
    });
}

/// The block turn of a click with an Eye of Ender, a compass or a
/// minecart: the order of sent packets, the swing hand and the held-stack change.
#[cfg(feature = "client")]
#[test]
#[ignore = "daily"]
fn an_ender_eye_a_compass_and_a_minecart_end_the_click_where_vanilla_does() {
    use std::sync::Arc;
    use sunrise_core::geometry::Vec3;
    use sunrise_core::nbt::Tag;
    use sunrise_gameplay_common::game::Hit;
    use sunrise_gameplay_common::game::minecarts::{CartKind, Minecart, cart_key};
    use sunrise_level::chunk::Chunk;
    use sunrise_protocol::packets::configuration::{RegistryTags, TagEntry, UpdateTags};
    use sunrise_protocol::packets::play;
    use sunrise_sim::first_person_sim::Hand;
    use sunrise_sim::motion::PlayerMotion;

    crate::game::native_entity_refs::tests::with_client_game(|game| {
        game.with_here(|game, lp| {
            let (mut peer, _writer) = connect_menu_test(game, lp);
            peer.set_read_timeout(Some(std::time::Duration::from_millis(50)))
                .unwrap();
            game.set_local_mode(lp, sunrise_command::args::GameMode::Survival);
            lp.common
                .pl
                .player
                .set_live(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)));
            lp.common
                .lv
                .world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            let registry = &game.pack.assets.registry;
            let frame = |eye: &str| {
                registry
                    .resolve(&sunrise_world::chunk::BlockState {
                        name: "minecraft:end_portal_frame".into(),
                        properties: [
                            ("eye".into(), eye.into()),
                            ("facing".into(), "north".into()),
                        ]
                        .into_iter()
                        .collect(),
                    })
                    .unwrap()
            };
            let (empty, filled) = (frame("false"), frame("true"));
            let rail = registry.default_state("minecraft:rail").unwrap();
            let stone = registry.default_state("minecraft:stone").unwrap();
            let lodestone = registry.default_state("minecraft:lodestone").unwrap();
            lp.common.lv.world.set(0, 63, 0, filled).unwrap();
            lp.common.lv.world.set(0, 63, 2, empty).unwrap();
            lp.common.lv.world.set(0, 63, 4, filled).unwrap();
            lp.common.lv.world.set(0, 64, 6, rail).unwrap();
            lp.common.lv.world.set(0, 63, 8, stone).unwrap();
            lp.common.lv.world.set(0, 63, 10, lodestone).unwrap();
            lp.common.lv.world.set(2, 64, 6, rail).unwrap();
            lp.common.lv.world.set(4, 64, 6, rail).unwrap();
            lp.common.lv.world.set(6, 64, 6, rail).unwrap();
            lp.common.lv.world.set(8, 64, 6, rail).unwrap();
            lp.common.lv.world.set(8, 63, 6, stone).unwrap();
            lp.common.pl.offhand = Some(ItemStack::new("minecraft:torch", 8));
            lp.common.pl.selected = 0;
            while peer.recv().is_ok() {}

            let add_cart = |game: &mut sunrise_client_gameplay::game::ClientGame<'_>,
                            lp: &mut sunrise_client_gameplay::game::ClientTurn,
                            id: u32,
                            at: Vec3| {
                let cart = Minecart::new(CartKind::Rideable, at);
                let key = game.admit_object_replica(
                    lp,
                    id,
                    cart_key(CartKind::Rideable),
                    at,
                    [0.0, 0.0],
                    cart.bounds_at(at),
                );
                lp.common.lv.bodies.carts.insert(key, cart);
            };
            let mut click = |game: &mut sunrise_client_gameplay::game::ClientGame<'_>,
                             lp: &mut sunrise_client_gameplay::game::ClientTurn,
                             stack: ItemStack,
                             pos: [i32; 3]| {
                lp.common.pl.inventory[lp.common.pl.selected] = Some(stack);
                game.set_test_forced_hit(Some(Hit {
                    pos,
                    face: [0, 1, 0],
                    point: [
                        f64::from(pos[0]) + 0.5,
                        f64::from(pos[1]) + 1.0,
                        f64::from(pos[2]) + 0.5,
                    ],
                    inside: false,
                }));
                lp.common.pl.swing = Default::default();
                game.remote_use(lp, mod_api::InteractionAttempt::Press);
                let mut sent = Vec::new();
                while let Ok((id, bytes)) = peer.recv() {
                    match play::Serverbound::decode(id, &bytes) {
                        Ok(play::Serverbound::UseItemOn(p)) => sent.push(if p.hand == 0 {
                            "use_item_on"
                        } else {
                            "off_hand_use_item_on"
                        }),
                        Ok(play::Serverbound::UseItem(_)) => sent.push("use_item"),
                        Ok(play::Serverbound::Interact(_)) => sent.push("interact"),
                        _ => {}
                    }
                }
                let swing = lp
                    .common
                    .pl
                    .swing
                    .current
                    .map(|c| (c.hand, c.animation.kind, c.animation.duration));
                (swing.is_some(), sent, swing)
            };

            (lp.common.pl.yaw, lp.common.pl.pitch) = (0.0, 0.0);
            assert_eq!(
                click(
                    game,
                    lp,
                    ItemStack::new("minecraft:ender_eye", 4),
                    [0, 63, 2]
                ),
                (true, vec!["use_item_on"], Some((Hand::Main, 1, 6))),
                "into an empty frame"
            );
            assert_eq!(
                click(
                    game,
                    lp,
                    ItemStack::new("minecraft:compass", 4),
                    [0, 63, 10]
                ),
                (true, vec!["use_item_on"], Some((Hand::Main, 1, 6))),
                "on a lodestone"
            );
            for (item, pos) in [
                ("minecraft:ender_eye", [0, 63, 2]),
                ("minecraft:compass", [0, 63, 10]),
            ] {
                let mut stack = ItemStack::new(item, 4);
                stack.data_mut().set_other(
                    "minecraft:use_cooldown",
                    Some(Tag::Compound(
                        [
                            ("seconds".into(), Tag::Float(1.0_f32.to_bits())),
                            ("cooldown_group".into(), Tag::String("test:use_on".into())),
                        ]
                        .into(),
                    )),
                );
                lp.common.pl.cooldowns.remove("test:use_on");
                click(game, lp, stack, pos);
                assert!(
                    lp.common.pl.cooldowns.is_on_cooldown("test:use_on"),
                    "{item} starts its use_cooldown"
                );
                assert_eq!(
                    lp.common.pl.inventory[0].as_ref().map(|s| s.count),
                    Some(4),
                    "{item} is not spent by this client"
                );
            }
            lp.common.pl.cooldowns.remove("test:use_on");
            assert_eq!(
                click(
                    game,
                    lp,
                    ItemStack::new("minecraft:minecart", 4),
                    [0, 64, 6]
                ),
                (true, vec!["use_item_on"], Some((Hand::Main, 1, 6))),
                "on a rail"
            );
            assert_eq!(
                lp.common.pl.inventory[0].as_ref().map(|s| s.count),
                Some(3),
                "MinecartItem.useOn shrinks the stack on this client too"
            );
            assert_eq!(
                click(
                    game,
                    lp,
                    ItemStack::new("minecraft:minecart", 4),
                    [0, 63, 8]
                ),
                (false, vec!["use_item_on"], None),
                "off a rail"
            );

            // minecart_improvements: a cart already in the new cart's box makes useOn FAIL.
            game.client.remote.as_mut().unwrap().features =
                Arc::from(["minecraft:minecart_improvements".to_owned()]);
            add_cart(game, lp, 901, Vec3::new(2.5, 64.0625, 6.5));
            assert_eq!(
                click(
                    game,
                    lp,
                    ItemStack::new("minecraft:minecart", 4),
                    [2, 64, 6]
                ),
                (false, vec!["use_item_on"], None),
                "onto another cart"
            );
            // AbstractMinecart.createMinecart snaps 0.1 up before the box test: below its floor passes, inside its top fails.
            for (id, y, x, swung) in [(902, 63.38, 4, true), (903, 64.78, 6, false)] {
                add_cart(game, lp, id, Vec3::new(f64::from(x) + 0.5, y, 6.5));
                assert_eq!(
                    click(
                        game,
                        lp,
                        ItemStack::new("minecraft:minecart", 4),
                        [x, 64, 6]
                    ),
                    (
                        swung,
                        vec!["use_item_on"],
                        swung.then_some((Hand::Main, 1, 6))
                    ),
                    "a cart at y={y} against the snapped box"
                );
            }
            // A rail over tagged non-rail stone selects the stone below with no snap, so 64.78 clears and clicking the stone succeeds.
            let builtin = game.client.remote.as_ref().unwrap().builtin.clone();
            let id = |registry: &str, name: &str| builtin.get(registry).unwrap().id(name).unwrap();
            game.remote_update_tags(
                lp,
                &UpdateTags {
                    registries: vec![RegistryTags {
                        registry: "minecraft:block".into(),
                        tags: vec![TagEntry {
                            name: "minecraft:rails".into(),
                            ids: vec![
                                id("minecraft:block", "minecraft:rail"),
                                id("minecraft:block", "minecraft:stone"),
                            ],
                        }],
                    }],
                },
            );
            add_cart(game, lp, 904, Vec3::new(8.5, 64.78, 6.5));
            assert_eq!(
                click(
                    game,
                    lp,
                    ItemStack::new("minecraft:minecart", 1),
                    [8, 64, 6]
                ),
                (true, vec!["use_item_on"], Some((Hand::Main, 1, 6))),
                "tagged stone below a rail is not snapped to"
            );
            assert_eq!(
                click(
                    game,
                    lp,
                    ItemStack::new("minecraft:minecart", 1),
                    [8, 63, 6]
                ),
                (true, vec!["use_item_on"], Some((Hand::Main, 1, 6))),
                "clicking the tagged non-rail stone spawns flat"
            );

            // Held-stack transforms, use_remainder, cooldown and the stack's interact animation.
            let mut cart = ItemStack::new("minecraft:minecart", 1);
            cart.data_mut().set_other(
                "minecraft:use_remainder",
                Some(Tag::compound([(
                    "id",
                    Tag::String("minecraft:bowl".into()),
                )])),
            );
            cart.data_mut().set_other(
                "minecraft:use_cooldown",
                Some(Tag::Compound(
                    [
                        ("seconds".into(), Tag::Float(1.0_f32.to_bits())),
                        ("cooldown_group".into(), Tag::String("test:cart".into())),
                    ]
                    .into(),
                )),
            );
            cart.data_mut().set_other(
                "minecraft:interact_animation",
                Some(Tag::compound([
                    ("type", Tag::String("stab".into())),
                    ("duration", Tag::Int(9)),
                ])),
            );
            lp.common.pl.cooldowns.remove("test:cart");
            assert_eq!(
                click(game, lp, cart, [0, 64, 6]),
                (true, vec!["use_item_on"], Some((Hand::Main, 2, 9))),
                "the minecart swing keeps the stack's interact animation"
            );
            assert_eq!(
                lp.common.pl.inventory[0]
                    .as_ref()
                    .map(|s| (s.item.clone(), s.count)),
                Some(("minecraft:bowl".into(), 1)),
                "a one-cart stack leaves its use_remainder"
            );
            assert!(lp.common.pl.cooldowns.is_on_cooldown("test:cart"));

            // Creative keeps the stack and applies no remainder, but still starts the cooldown.
            game.set_local_mode(lp, sunrise_command::args::GameMode::Creative);
            lp.common.pl.cooldowns.remove("test:cart");
            let mut cart = ItemStack::new("minecraft:minecart", 1);
            cart.data_mut().set_other(
                "minecraft:use_remainder",
                Some(Tag::compound([(
                    "id",
                    Tag::String("minecraft:bowl".into()),
                )])),
            );
            cart.data_mut().set_other(
                "minecraft:use_cooldown",
                Some(Tag::Compound(
                    [
                        ("seconds".into(), Tag::Float(1.0_f32.to_bits())),
                        ("cooldown_group".into(), Tag::String("test:cart".into())),
                    ]
                    .into(),
                )),
            );
            assert_eq!(
                click(game, lp, cart, [0, 64, 6]),
                (true, vec!["use_item_on"], Some((Hand::Main, 1, 6)))
            );
            assert_eq!(
                lp.common.pl.inventory[0]
                    .as_ref()
                    .map(|s| (s.item.clone(), s.count)),
                Some(("minecraft:minecart".into(), 1)),
                "creative keeps the cart"
            );
            assert!(lp.common.pl.cooldowns.is_on_cooldown("test:cart"));
            game.set_local_mode(lp, sunrise_command::args::GameMode::Survival);

            // Looking straight down at a filled frame underfoot: eye useOn and use both PASS, so the off-hand torch runs.
            (lp.common.pl.yaw, lp.common.pl.pitch) = (0.0, 90.0);
            assert_eq!(
                click(
                    game,
                    lp,
                    ItemStack::new("minecraft:ender_eye", 1),
                    [0, 63, 0]
                )
                .1,
                ["use_item_on", "use_item", "off_hand_use_item_on"],
                "its own ray meets a frame"
            );
            // The cached crosshair on a filled frame, the live ray elsewhere: the use starts.
            (lp.common.pl.yaw, lp.common.pl.pitch) = (0.0, 0.0);
            let (_, sent, _) = click(
                game,
                lp,
                ItemStack::new("minecraft:ender_eye", 1),
                [0, 63, 4],
            );
            assert_eq!(
                sent,
                ["use_item_on", "use_item"],
                "only the crosshair on a frame"
            );
            assert!(lp.common.pl.using.is_some(), "the eye's use starts");
        });
    });
}

/// A player's click on a mob: its own `mobInteract` first, then the stack's
/// `equippable.equip_on_interact`; the mob's result and synced tags decide the swing and consumption.
#[cfg(feature = "client")]
#[test]
#[ignore = "daily"]
fn a_mob_answers_first_and_then_the_stacks_own_equippable() {
    use sunrise_core::geometry::Vec3;
    use sunrise_core::nbt::Tag;
    use sunrise_protocol::packets::configuration::{RegistryTags, TagEntry, UpdateTags};
    use sunrise_protocol::packets::play;
    use sunrise_sim::first_person_sim::Hand;
    use sunrise_sim::mobs::Mob;
    use sunrise_sim::motion::PlayerMotion;
    use sunrise_sim::store::occupant::ClientOccupant;
    use sunrise_sim::store::riding::{RideRules, RidingGraph};
    use sunrise_sim::store::riding_authority::Side;

    struct ForceRide;
    impl RideRules<ClientOccupant> for ForceRide {
        fn side(&self) -> Side {
            Side::Client
        }
        fn is_player(&self, _: ClientOccupant) -> bool {
            false
        }
        fn same_level(&self, _: ClientOccupant, _: ClientOccupant) -> bool {
            true
        }
        fn accepts_passengers(&self, _: ClientOccupant) -> bool {
            true
        }
        fn can_ride(&self, _: ClientOccupant, _: ClientOccupant) -> bool {
            true
        }
        fn can_add_passenger(
            &self,
            _: &RidingGraph<ClientOccupant>,
            _: ClientOccupant,
            _: ClientOccupant,
        ) -> bool {
            true
        }
    }

    mod_platform::testing::with_mods(Vec::new().into(), || {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            game.with_here(|game, lp| {
                let (mut peer, _writer) = connect_menu_test(game, lp);
                peer.set_read_timeout(Some(std::time::Duration::from_millis(50)))
                    .unwrap();
                crate::game::remote::tests::spawn_menu_test(game, lp);
                // `#can_equip_saddle` is the server's: a client holds no entity type tag before it.
                let builtin = game.client.remote.as_ref().unwrap().builtin.clone();
                let entity_types = builtin.get("minecraft:entity_type").unwrap();
                game.remote_update_tags(
                    lp,
                    &UpdateTags {
                        registries: vec![RegistryTags {
                            registry: "minecraft:entity_type".into(),
                            tags: vec![TagEntry {
                                name: "minecraft:can_equip_saddle".into(),
                                ids: vec![entity_types.id("minecraft:pig").unwrap()],
                            }],
                        }],
                    },
                );
                lp.common
                    .pl
                    .player
                    .set_live(PlayerMotion::new(game.motion, Vec3::new(4.5, 100.0, 4.5)));
                (lp.common.pl.yaw, lp.common.pl.pitch) = (0.0, 30.0);
                lp.common.pl.offhand = None;
                lp.common.pl.selected = 0;
                let place = |game: &mut sunrise_client_gameplay::game::ClientGame<'_>,
                             lp: &mut sunrise_client_gameplay::game::ClientTurn,
                             id: i32,
                             kind: &str| {
                    game.spawn_entity(lp, id, kind, [4.5, 100.0, 6.5], [0.0; 3]);
                    game.client.replicas.key_by_wire_i32(id).unwrap()
                };
                let patched = |item: &str, component: Option<Option<&str>>| {
                    let mut stack = ItemStack::new(item, 1);
                    match component {
                        Some(allowed) => {
                            let mut fields = vec![
                                ("slot", Tag::String("body".into())),
                                ("equip_on_interact", Tag::Byte(1)),
                            ];
                            if let Some(allowed) = allowed {
                                fields.push(("allowed_entities", Tag::String(allowed.into())));
                            }
                            stack
                                .data_mut()
                                .set_other("minecraft:equippable", Some(Tag::compound(fields)));
                        }
                        None => stack.data_mut().set_other(
                            "!minecraft:equippable",
                            Some(Tag::Compound(Default::default())),
                        ),
                    }
                    stack
                };
                let saddle_patched = |item: &str, component: Option<Option<&str>>| {
                    let mut stack = ItemStack::new(item, 1);
                    match component {
                        Some(allowed) => {
                            let mut fields = vec![
                                ("slot", Tag::String("saddle".into())),
                                ("equip_on_interact", Tag::Byte(1)),
                            ];
                            if let Some(allowed) = allowed {
                                fields.push(("allowed_entities", Tag::String(allowed.into())));
                            }
                            stack
                                .data_mut()
                                .set_other("minecraft:equippable", Some(Tag::compound(fields)));
                        }
                        None => stack.data_mut().set_other(
                            "!minecraft:equippable",
                            Some(Tag::Compound(Default::default())),
                        ),
                    }
                    stack
                };
                let answer = |game: &mut sunrise_client_gameplay::game::ClientGame<'_>,
                              lp: &mut sunrise_client_gameplay::game::ClientTurn,
                              key: sunrise_sim::store::key::EntityKey,
                              stack: ItemStack| {
                    lp.common.pl.inventory[lp.common.pl.selected] = Some(stack);
                    format!("{:?}", game.remote_mob_takes(lp, key, Hand::Main))
                };
                // The real click path for the current mob kind, returning swing hand/animation.
                let mut do_click = |game: &mut sunrise_client_gameplay::game::ClientGame<'_>,
                                    lp: &mut sunrise_client_gameplay::game::ClientTurn,
                                    stack: ItemStack| {
                    lp.common.pl.inventory[lp.common.pl.selected] = Some(stack);
                    while peer.recv().is_ok() {}
                    lp.common.pl.swing = Default::default();
                    game.refresh_client_pick(lp, 1.0);
                    game.remote_use(lp, mod_api::InteractionAttempt::Press);
                    let mut sent = Vec::new();
                    while let Ok((id, bytes)) = peer.recv() {
                        match play::Serverbound::decode(id, &bytes) {
                            Ok(play::Serverbound::Interact(_)) => sent.push("interact"),
                            Ok(play::Serverbound::UseItem(_)) => sent.push("use_item"),
                            Ok(play::Serverbound::UseItemOn(_)) => sent.push("use_item_on"),
                            _ => {}
                        }
                    }
                    let swing = lp
                        .common
                        .pl
                        .swing
                        .current
                        .map(|c| (c.hand, c.animation.kind, c.animation.duration));
                    (sent, swing)
                };

                let saddle = || ItemStack::new("minecraft:saddle", 1);
                let pig = place(game, lp, 70, "minecraft:pig");
                assert_eq!(answer(game, lp, pig, saddle()), "Some(Equip)");
                assert_eq!(
                    do_click(game, lp, saddle()),
                    (vec!["interact"], Some((Hand::Main, 1, 6))),
                    "the equip swings and ends the click"
                );
                let pig = place(game, lp, 70, "minecraft:pig");
                assert_eq!(
                    answer(game, lp, pig, saddle_patched("minecraft:stick", Some(None))),
                    "Some(Equip)",
                    "a stick the server made a saddle"
                );
                let pig = place(game, lp, 70, "minecraft:pig");
                assert_eq!(
                    answer(game, lp, pig, saddle_patched("minecraft:saddle", None)),
                    "None",
                    "a saddle without its equippable"
                );
                let pig = place(game, lp, 70, "minecraft:pig");
                assert_eq!(
                    answer(
                        game,
                        lp,
                        pig,
                        saddle_patched("minecraft:saddle", Some(Some("minecraft:cow")))
                    ),
                    "None",
                    "one only cows may wear"
                );
                let pig = place(game, lp, 70, "minecraft:pig");
                lp.common.lv.bodies.mobs.get_mut(pig).unwrap().extra.age = -24000;
                assert_eq!(
                    answer(game, lp, pig, saddle()),
                    "None",
                    "a baby pig can't wear it"
                );

                let pig = place(game, lp, 70, "minecraft:pig");
                lp.common
                    .lv
                    .bodies
                    .mobs
                    .get_mut(pig)
                    .unwrap()
                    .extra
                    .set_saddled(true);
                assert_eq!(
                    answer(game, lp, pig, saddle()),
                    "Some(Mob(Success))",
                    "a saddled pig nobody rides is ridden"
                );
                let pig = place(game, lp, 70, "minecraft:pig");
                lp.common
                    .lv
                    .bodies
                    .mobs
                    .get_mut(pig)
                    .unwrap()
                    .extra
                    .set_saddled(true);
                let rider_kind = game.res.mob_types().get("minecraft:pig").unwrap().clone();
                let rider_mob = Mob::new(rider_kind, 0.0);
                let rider_at = Vec3::new(4.5, 100.0, 6.5);
                let rider = game.admit_object_replica(
                    lp,
                    71,
                    rider_mob.kind.type_key,
                    rider_at,
                    [0.0, 0.0],
                    rider_mob.bounds_at(rider_at),
                );
                lp.common.lv.bodies.mobs.insert(rider, rider_mob);
                {
                    let mut edit = game.client.replica_store.edit();
                    edit.start_riding(ClientOccupant(rider), ClientOccupant(pig), true, &ForceRide)
                        .unwrap();
                    let _ = edit.commit();
                }
                assert_eq!(
                    answer(game, lp, pig, saddle()),
                    "None",
                    "the occupied slot takes nothing"
                );

                let pig = place(game, lp, 70, "minecraft:pig");
                assert_eq!(
                    answer(
                        game,
                        lp,
                        pig,
                        saddle_patched("minecraft:carrot", Some(None))
                    ),
                    "Some(Mob(Consume))",
                    "the pig's food comes first"
                );
                assert_eq!(
                    do_click(game, lp, saddle_patched("minecraft:carrot", Some(None))),
                    (vec!["interact"], None),
                    "Animal.mobInteract's food is CONSUME: no swing"
                );

                let parrot = place(game, lp, 70, "minecraft:parrot");
                let mut cookie = ItemStack::new("minecraft:cookie", 2);
                cookie.data_mut().set_other(
                    "minecraft:interact_animation",
                    Some(Tag::compound([
                        ("type", Tag::String("stab".into())),
                        ("duration", Tag::Int(9)),
                    ])),
                );
                assert_eq!(
                    answer(game, lp, parrot, ItemStack::new("minecraft:cookie", 1)),
                    "Some(Mob(Success))",
                    "a cookie poisons any parrot"
                );
                place(game, lp, 70, "minecraft:parrot");
                assert_eq!(
                    do_click(game, lp, cookie),
                    (vec!["interact"], Some((Hand::Main, 2, 9))),
                    "the poisoned parrot swings with the stack's interact animation"
                );
                assert_eq!(
                    lp.common.pl.inventory[0].as_ref().map(|s| s.count),
                    Some(1),
                    "the poisonous food is consumed locally"
                );

                // Synced sulfur-cube tags: stick becomes swallowable, stone is removed from it.
                let builtin = game.client.remote.as_ref().unwrap().builtin.clone();
                let id = |name: &str| builtin.get("minecraft:item").unwrap().id(name).unwrap();
                game.remote_update_tags(
                    lp,
                    &UpdateTags {
                        registries: vec![RegistryTags {
                            registry: "minecraft:item".into(),
                            tags: vec![
                                TagEntry {
                                    name: "minecraft:sulfur_cube_swallowable".into(),
                                    ids: vec![id("minecraft:stick"), id("minecraft:slime_ball")],
                                },
                                TagEntry {
                                    name: "minecraft:parrot_poisonous_food".into(),
                                    ids: vec![id("minecraft:cookie")],
                                },
                            ],
                        }],
                    },
                );
                let cube = place(game, lp, 70, "minecraft:sulfur_cube");
                let patched_stick = patched("minecraft:stick", Some(None));
                assert_eq!(
                    answer(game, lp, cube, patched_stick),
                    "Some(Mob(SuccessServer))",
                    "swallowable wins over equip-on-interact"
                );
                place(game, lp, 70, "minecraft:sulfur_cube");
                assert_eq!(
                    do_click(game, lp, patched("minecraft:stick", Some(None))),
                    (vec!["interact"], None),
                    "the bare adult swallows the stick without a client swing"
                );
                assert_eq!(
                    lp.common.pl.inventory[0]
                        .as_ref()
                        .map(|s| (s.item.clone(), s.count)),
                    None,
                    "the swallowed stick is consumed on the client"
                );
                let cube = place(game, lp, 70, "minecraft:sulfur_cube");
                assert_eq!(
                    answer(game, lp, cube, patched("minecraft:stone", Some(None))),
                    "None",
                    "server tag removal stops stone from being swallowed or equipped"
                );
                // Not swappable: `Item.use` would put it on the player's own body slot otherwise.
                let mut stone = ItemStack::new("minecraft:stone", 1);
                stone.data_mut().set_other(
                    "minecraft:equippable",
                    Some(Tag::compound([
                        ("slot", Tag::String("body".into())),
                        ("equip_on_interact", Tag::Byte(1)),
                        ("swappable", Tag::Byte(0)),
                    ])),
                );
                assert_eq!(
                    do_click(game, lp, stone),
                    (vec!["interact", "use_item", "interact"], None),
                    "a non-swallowable stone with equip_on_interact passes both hands without a swing"
                );
            });
        });
    });
}

/// A minecart item used on a rail, on the server: the placed cart takes the snapped experimental pose, a predicted
/// swing is not echoed to the actor, and another cart in its box is terminal FAIL without a swing.
#[cfg(feature = "client")]
#[test]
#[ignore = "daily"]
fn a_placed_minecart_spawns_snapped_and_fails_terminally_on_overlap() {
    use sunrise_core::geometry::Vec3;
    use sunrise_core::nbt::Tag;
    use sunrise_gameplay_common::game::GuestUse;
    use sunrise_gameplay_common::game::Hit;
    use sunrise_gameplay_common::game::held_items::HeldItemsGameExt1 as _;
    use sunrise_gameplay_common::game::minecarts::CartKind;
    use sunrise_gameplay_common::game::minecarts::cart_key;
    use sunrise_sim::first_person_sim::Hand;

    crate::game::remote::interaction_event_tests::with_interaction_server_game_at(
        crate::prepared_test_root::prepared_root(&[]),
        |game, lp| {
            game.set_mode_id(lp, 0);
            let mut features = game.level.enabled_features.to_vec();
            features.push("minecraft:minecart_improvements".into());
            game.level.enabled_features = features.into();
            game.ui.rules = sunrise_game_data::gamerules::GameRules::with_features(
                &game.level.enabled_features,
            );
            let rail = game
                .pack
                .assets
                .registry
                .default_state("minecraft:rail")
                .unwrap();
            let stone = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone")
                .unwrap();
            lp.common.lv.world.set(0, 64, 0, rail).unwrap();
            lp.common.lv.world.set(0, 63, 0, stone).unwrap();
            let hit = Hit {
                pos: [0, 64, 0],
                face: [0, 1, 0],
                point: [0.5, 65.0, 0.5],
                inside: false,
            };
            let mut cart = ItemStack::new("minecraft:minecart", 1);
            cart.data_mut().set_other(
                "minecraft:use_remainder",
                Some(Tag::compound([(
                    "id",
                    Tag::String("minecraft:bowl".into()),
                )])),
            );
            cart.data_mut().set_other(
                "minecraft:use_cooldown",
                Some(Tag::Compound(
                    [
                        ("seconds".into(), Tag::Float(1.0_f32.to_bits())),
                        ("cooldown_group".into(), Tag::String("test:cart".into())),
                    ]
                    .into(),
                )),
            );
            cart.data_mut().set_other(
                "minecraft:interact_animation",
                Some(Tag::compound([
                    ("type", Tag::String("stab".into())),
                    ("duration", Tag::Int(9)),
                ])),
            );
            lp.common.pl.selected = 0;
            lp.common.pl.inventory[0] = Some(cart);
            game.server.guest_use = Some(GuestUse::on_block(Hand::Main));
            let swings = lp.common.pl.swings_started;
            lp.common.pl.swing = Default::default();
            assert!(
                game.with_hand(lp, Hand::Main, |game, lp| { game.use_hand(lp, Some(&hit)) })
                    .unwrap()
            );
            assert_eq!(lp.common.pl.swings_started, swings + 1);
            assert_eq!(
                lp.common
                    .pl
                    .swing
                    .current
                    .map(|c| { (c.hand, c.animation.kind, c.animation.duration) }),
                Some((Hand::Main, 2, 9))
            );
            assert_eq!(
                lp.common.pl.inventory[0]
                    .as_ref()
                    .map(|s| (s.item.clone(), s.count)),
                Some(("minecraft:bowl".into(), 1))
            );
            assert!(lp.common.pl.cooldowns.is_on_cooldown("test:cart"));
            assert!(!game.server.use_failed);
            let key = lp.common.lv.bodies.carts.iter().next().unwrap().0;
            let base = lp.common.lv.store.base(key).unwrap();
            assert_eq!(base.position(), Vec3::new(0.5, 64.0 + 0.1, 0.5));
            assert_eq!(base.yaw, 270.0);
            let id = base.id.get();
            assert_eq!(
                lp.common.lv.bodies.carts.get(key).unwrap().kind,
                CartKind::Rideable
            );
            assert_eq!(cart_key(CartKind::Rideable), base.kind);

            // A second cart in the snapped box is terminal FAIL: no swing, no predict echo, no shrink.
            lp.common.pl.inventory[0] = Some(ItemStack::new("minecraft:minecart", 5));
            game.server.guest_use = Some(GuestUse::on_block(Hand::Main));
            game.server.use_failed = false;
            let swings = lp.common.pl.swings_started;
            assert!(
                game.with_hand(lp, Hand::Main, |game, lp| { game.use_hand(lp, Some(&hit)) })
                    .unwrap()
            );
            assert!(game.server.use_failed);
            assert_eq!(lp.common.pl.swings_started, swings);
            assert_eq!(lp.common.pl.inventory[0].as_ref().map(|s| s.count), Some(5));
            assert_eq!(lp.common.lv.bodies.carts.iter().len(), 1);
            assert_eq!(lp.common.lv.store.base(key).unwrap().id.get(), id);
        },
    );
}

/// #14773: Flint and steel and fire charge useOn on a client level ends the
/// click (returning true), so when held with an unusable off-hand item, the
/// click does not fall through to UseItem or try the off hand.
#[cfg(feature = "client")]
#[test]
#[ignore = "daily"]
fn flint_and_steel_use_on_ends_the_click() {
    use sunrise_core::geometry::Vec3;
    use sunrise_gameplay_common::game::Hit;
    use {
        crate::game::load_resources, crate::settings::Settings, sunrise_client_lib::audio::Audio,
        sunrise_gameplay_common::game::Options, sunrise_gameplay_common::game::Progress,
        sunrise_gameplay_common::game::execution_role::ExecutionRole,
    };
    use {sunrise_sim::first_person_sim::Hand, sunrise_sim::motion::PlayerMotion};

    let root = std::path::PathBuf::from(
        std::env::var_os("SUNRISE_TEST_RESOURCES")
            .expect("set SUNRISE_TEST_RESOURCES to prepared resources"),
    );
    let settings = Settings::default();
    let loaded = load_resources(
        sunrise_assets::resource_source::ResourceRoot::directory(root.clone()),
        Vec::new(),
        None,
        &root,
        &settings,
        std::time::Instant::now(),
        false,
        sunrise_gameplay_common::game::execution_role::ExecutionRole::Client,
        &Progress::new(),
        &mut |_, _| unreachable!(),
    )
    .unwrap();
    let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
    options.resources = root.clone();
    options.execution_role = ExecutionRole::Client;
    let mut game = sunrise_client_gameplay::game::ClientGame::new(
        &loaded.resources,
        loaded.client_res.unwrap(),
        loaded.pack,
        loaded.client_pack.unwrap(),
        loaded.gui.unwrap(),
        options,
        settings,
        Audio::silent(&sunrise_assets::resource_source::ResourceSource::directory(
            root.clone(),
        )),
        None,
        sunrise_gameplay::game::server_side::integrated::serve,
        sunrise_gameplay::game::server_side::integrated::run_component_harness_on_server,
        crate::game::session_verifier(),
        crate::game::profile_resolver,
    )
    .unwrap();
    let (client, _server) = sunrise_protocol::connection::Pipe::pair();
    game.with_here(|game, lp| {
        game.connect_local(lp, client, "FlintTest").unwrap();
        game.client.remote.as_mut().unwrap().entity_id = 7;
        lp.common
            .pl
            .player
            .set_live(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)));
        lp.common.pl.inventory[0] = Some(ItemStack::new("minecraft:flint_and_steel", 1));
        lp.common.pl.offhand = Some(ItemStack::new("minecraft:stick", 1));
        lp.common.pl.selected = 0;
        game.set_test_forced_hit(Some(Hit {
            pos: [0, 63, 0],
            face: [0, 1, 0],
            point: [0.5, 64.0, 0.5],
            inside: false,
        }));

        let done = game.remote_use_block(lp, Hand::Main, mod_api::InteractionAttempt::Press, None);
        assert!(done, "flint and steel useOn must end the click");
    });
}

use sunrise_gameplay_common::game::pick_ray::PickRayGameExt1 as _;
