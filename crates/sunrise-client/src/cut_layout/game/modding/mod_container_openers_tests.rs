//! ContainerOpenersCounter timing, including lost openers.
#![cfg(test)]

#[cfg(test)]
pub(crate) mod tests {
    use super::super::native_entity_refs::tests::run_fresh_cases;
    use mod_api::{
        BlockState, BlockUpdateFlags, Flow, Hooks, HostBlockStates, MenuReplace,
        ModContainerViewersEvent, ModEntry, PlayerContainerOpenEvent, ServerHost, Text,
        VanillaGameEventEvent,
    };
    use std::sync::{Arc, Mutex};
    use sunrise_core::nbt::Tag;
    use sunrise_gameplay_common::game::lan_actions::MenuOpen;
    use sunrise_gameplay_common::game::native_block_entity_read::NativeBlockEntityReadGameExt1;
    use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1;
    use sunrise_gameplay_common::game::native_server::NativeServerGameExt1;
    use sunrise_level::containers::{
        BlockEntity, ModBlockEntity, ModBlockEntityFields, ModContainer,
    };
    use sunrise_sim::lan::menu::Slots;

    pub(crate) const POS: (i32, i32, i32) = (3, 64, 4);
    pub(crate) const AT: [i32; 3] = [POS.0, POS.1, POS.2];

    pub(crate) fn with_container(
        block: &str,
        test: impl FnOnce(&mut sunrise_gameplay::game::ServerGame<'_>),
    ) {
        super::super::native_guest_turn_tests::with_guests(|game| {
            game.with_turn(|game, lp| {
                game.options.dedicated = Some(Vec::new());
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
                let state = game.pack.assets.registry.default_state(block).unwrap();
                let level = game.level(lp, "minecraft:overworld").unwrap();
                assert_eq!(
                    game.level_set_block(lp, level, AT, state, BlockUpdateFlags::NEIGHBORS),
                    Ok(true)
                );
            });
            test(game);
        });
    }

    #[test]
    #[ignore = "daily"]
    fn a_replacement_reusing_the_block_menu_window_is_not_announced_twice() {
        if run_fresh_cases(
            "cut_layout::game::server_side::mod_container_openers_tests::tests::a_replacement_reusing_the_block_menu_window_is_not_announced_twice",
            "SUNRISE_GUEST_MENU_REENTRY_CASE",
            &["window_wrap"],
        ) {
            return;
        }
        struct Replace(Arc<Mutex<Vec<String>>>);
        #[mod_api::__subscriptions]
        impl Hooks for Replace {
            fn vanilla_game_event(
                &self,
                host: &mut dyn ServerHost,
                event: &mut VanillaGameEventEvent<'_>,
            ) -> Flow {
                if event.event == "minecraft:container_open" {
                    let player = host.players().acting_player().unwrap();
                    // ServerPlayer.nextContainerCounter wraps 100 back to 1. Reuse the
                    // outer opening's window ID without reusing its menu identity.
                    for window in (2..=100).chain([1]) {
                        assert_eq!(
                            player
                                .open_chest_menu(
                                    host,
                                    1,
                                    Text::literal("replacement"),
                                    Vec::new(),
                                    MenuReplace::InPlace
                                )
                                .unwrap()
                                .container_id(host),
                            Some(window)
                        );
                    }
                }
                Flow::Continue
            }

            fn player_container_open(
                &self,
                _: &mut dyn ServerHost,
                event: &mut PlayerContainerOpenEvent<'_>,
            ) {
                self.0.lock().unwrap().push(event.menu_type.into());
            }
        }
        let heard = Arc::new(Mutex::new(Vec::new()));
        with_container("minecraft:chest", |game| {
            game.with_turn(|game, lp| {
                let result = mod_platform::testing::with_mods(
                    vec![ModEntry::new(
                        "replace_menu",
                        Box::new(Replace(heard.clone())),
                    )]
                    .into(),
                    || game.open_block_menu(lp, 12, POS),
                );
                assert_eq!(result, MenuOpen::Opened);
                let guest = game.server.lan.as_ref().unwrap().hub.guest(12).unwrap();
                let menu = guest.menu.as_ref().unwrap();
                assert_eq!(menu.window, 1);
                assert_eq!(&*menu.registry_id, "minecraft:generic_9x1");
                let heard = heard.lock().unwrap();
                assert_eq!(heard.len(), 100);
                assert!(heard.iter().all(|kind| kind == "minecraft:generic_9x1"));
                assert!(!lp.lv.lid_openers.contains_key(&POS));
            });
        });
    }

    #[test]
    #[ignore = "daily"]
    fn mod_openers_change_synchronously_and_recheck_five_ticks_later() {
        type Notices = Arc<Mutex<Vec<(u32, u32)>>>;
        type Events = Arc<Mutex<Vec<(String, Option<u32>)>>>;
        struct Listener(Notices, Events);
        #[mod_api::__subscriptions]
        impl Hooks for Listener {
            fn mod_container_viewers(
                &self,
                _: &mut dyn ServerHost,
                e: &mut ModContainerViewersEvent,
            ) {
                self.0.lock().unwrap().push((e.previous, e.viewers));
            }
            fn vanilla_game_event(
                &self,
                _: &mut dyn ServerHost,
                e: &mut VanillaGameEventEvent,
            ) -> mod_api::Flow {
                if e.event == "minecraft:container_open" || e.event == "minecraft:container_close" {
                    self.1.lock().unwrap().push((e.event.to_owned(), e.cause));
                }
                mod_api::Flow::Continue
            }
        }
        let notices = Arc::new(Mutex::new(Vec::new()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let mods = vec![ModEntry::new(
            "openers_test",
            Box::new(Listener(notices.clone(), events.clone())),
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            super::super::native_guest_turn_tests::with_guests(|game| {
                game.with_turn(|game, lp| {
                    let pos = (3, 64, 5);
                    game.options.dedicated = Some(Vec::new());
                    lp.common
                        .lv
                        .world
                        .chunks
                        .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
                    let state = game
                        .pack
                        .assets
                        .registry
                        .default_state("minecraft:stone")
                        .unwrap();
                    lp.common.lv.world.set(pos.0, pos.1, pos.2, state).unwrap();
                    lp.common.lv.world.block_entities.insert(
                        pos,
                        BlockEntity::Mod(Box::new(ModBlockEntity::new(
                            "openers_test:box".into(),
                            ModBlockEntityFields {
                                items: vec![None; 9],
                                ..Default::default()
                            },
                        ))),
                    );
                    lp.common.lv.world.block_entities.set_mod_containers(
                        [(
                            state.0,
                            Arc::new(ModContainer {
                                slots: 9,
                                menu: Some("minecraft:generic_3x3".into()),
                                ..Default::default()
                            }),
                        )]
                        .into_iter()
                        .collect(),
                    );
                    let start = game.level_data.game_time;
                    for conn in [12, 13] {
                        game.server.lan.as_mut().unwrap().hub.open_container(
                            &lp.common.lv.world,
                            conn,
                            "minecraft:generic_3x3",
                            Tag::String("box".into()),
                            pos,
                            Slots::Block(pos),
                            vec![None; 9],
                            None,
                            &mut game.server.players,
                        );
                        game.player_menu_opening(lp, conn);
                    }
                    assert_eq!(*notices.lock().unwrap(), [(0, 1), (1, 2)]);
                    assert_eq!(
                        *events.lock().unwrap(),
                        [("minecraft:container_open".into(), Some(12))]
                    );
                    game.guest_disconnected(lp, 12);
                    assert_eq!(notices.lock().unwrap().last(), Some(&(2, 1)));
                    // A lost menu is repaired by the scheduled recheck, not each tick.
                    game.server
                        .lan
                        .as_mut()
                        .unwrap()
                        .hub
                        .guests
                        .update_all(|g| {
                            if g.conn == 13 {
                                g.menu = None;
                            }
                        });
                    game.level_data.game_time = start + 4;
                    game.tick_mod_container_viewers(lp);
                    assert_eq!(notices.lock().unwrap().len(), 3);
                    game.level_data.game_time = start + 5;
                    game.tick_mod_container_viewers(lp);
                    assert_eq!(notices.lock().unwrap().last(), Some(&(1, 0)));
                    assert_eq!(
                        events.lock().unwrap().last(),
                        Some(&("minecraft:container_close".into(), None))
                    );
                    assert!(game.server.mod_container_viewers.is_empty());

                    // Native menus can send a position as extra data without opening its container.
                    let before = notices.lock().unwrap().len();
                    for (conn, slots) in [(13, Slots::Block(pos)), (12, Slots::Native)] {
                        game.server.lan.as_mut().unwrap().hub.open_container(
                            &lp.common.lv.world,
                            conn,
                            "minecraft:generic_3x3",
                            Tag::String("box".into()),
                            pos,
                            slots,
                            vec![None; 9],
                            None,
                            &mut game.server.players,
                        );
                        game.player_menu_opening(lp, conn);
                    }
                    game.level_data.game_time = start + 10;
                    game.tick_mod_container_viewers(lp);
                    game.guest_close_all(lp, 12);
                    assert_eq!(&notices.lock().unwrap()[before..], [(0, 1), (1, 1)]);

                    // A recheck for the old cabinet must not report on its same-type replacement.
                    let before_notices = notices.lock().unwrap().len();
                    let before_events = events.lock().unwrap().len();
                    let entity = lp.common.lv.world.block_entities.get(&pos).unwrap().clone();
                    lp.common
                        .lv
                        .world
                        .block_entities
                        .replace(pos, entity)
                        .unwrap();
                    game.level_data.game_time = start + 15;
                    game.tick_mod_container_viewers(lp);
                    game.guest_close_all(lp, 13);
                    assert_eq!(notices.lock().unwrap().len(), before_notices);
                    assert_eq!(events.lock().unwrap().len(), before_events);
                    assert!(game.server.mod_container_viewers.is_empty());

                    // If a second player opens the replacement, the first player's stale menu
                    // cannot close it, count on a recheck, or appear in its viewer list.
                    let open = |game: &mut sunrise_gameplay::game::ServerGame<'_>,
                                lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
                                conn| {
                        game.server.lan.as_mut().unwrap().hub.open_container(
                            &lp.common.lv.world,
                            conn,
                            "minecraft:generic_3x3",
                            Tag::String("box".into()),
                            pos,
                            Slots::Block(pos),
                            vec![None; 9],
                            None,
                            &mut game.server.players,
                        );
                        game.player_menu_opening(lp, conn);
                    };
                    let level = game.level(lp, "minecraft:overworld").unwrap();
                    let replacement_viewer = game.player(lp, 12).unwrap();
                    for recheck_first in [false, true] {
                        open(game, lp, 13);
                        let entity = lp.common.lv.world.block_entities.get(&pos).unwrap().clone();
                        lp.common
                            .lv
                            .world
                            .block_entities
                            .replace(pos, entity)
                            .unwrap();
                        open(game, lp, 12);
                        let replacement =
                            game.block_entity(lp, level, [pos.0, pos.1, pos.2]).unwrap();
                        if recheck_first {
                            game.level_data.game_time += 5;
                            game.tick_mod_container_viewers(lp);
                            assert_eq!(notices.lock().unwrap().last(), Some(&(1, 1)));
                            assert_eq!(
                                replacement.viewers(
                                    &sunrise_gameplay::game::server_side::ServerAtRef {
                                        g: game,
                                        lp: &*lp
                                    }
                                ),
                                Some(vec![replacement_viewer])
                            );
                        }
                        let before_notices = notices.lock().unwrap().len();
                        let before_events = events.lock().unwrap().len();
                        game.guest_close_all(lp, 13);
                        assert_eq!(
                            notices.lock().unwrap().len(),
                            before_notices,
                            "stale close notified"
                        );
                        assert_eq!(
                            events.lock().unwrap().len(),
                            before_events,
                            "stale close emitted an event"
                        );
                        assert_eq!(
                            replacement.viewers(
                                &sunrise_gameplay::game::server_side::ServerAtRef {
                                    g: game,
                                    lp: &*lp
                                }
                            ),
                            Some(vec![replacement_viewer])
                        );
                        game.guest_close_all(lp, 12);
                        assert_eq!(notices.lock().unwrap().last(), Some(&(1, 0)));
                        assert_eq!(
                            events.lock().unwrap().last(),
                            Some(&("minecraft:container_close".into(), Some(12)))
                        );
                    }

                    // Combined menus count each block entity; an ordinary close retains its source.
                    let other = (4, 64, 5);
                    lp.common
                        .lv
                        .world
                        .set(other.0, other.1, other.2, state)
                        .unwrap();
                    let entity = lp.common.lv.world.block_entities.get(&pos).unwrap().clone();
                    lp.common.lv.world.block_entities.insert(other, entity);
                    let before = notices.lock().unwrap().len();
                    game.server.lan.as_mut().unwrap().hub.open_container(
                        &lp.common.lv.world,
                        13,
                        "minecraft:generic_3x3",
                        Tag::String("box".into()),
                        pos,
                        Slots::Double(pos, other),
                        vec![None; 18],
                        None,
                        &mut game.server.players,
                    );
                    game.player_menu_opening(lp, 13);
                    assert_eq!(&notices.lock().unwrap()[before..], [(0, 1), (0, 1)]);
                    game.guest_close_all(lp, 13);
                    assert_eq!(&notices.lock().unwrap()[before + 2..], [(1, 0), (1, 0)]);
                    assert_eq!(notices.lock().unwrap().last(), Some(&(1, 0)));
                    assert_eq!(
                        events.lock().unwrap().last(),
                        Some(&("minecraft:container_close".into(), Some(13)))
                    );
                });
            });
        });
    }

    /// Replacement containers start their own opener counter independent of stale host/guest menus and family switches.
    #[test]
    #[ignore = "daily"]
    fn a_replacement_counts_only_the_openers_of_its_own_block_entity() {
        use sunrise_core::geometry::Vec3;
        use sunrise_core::position::{BlockPos, ChunkPos};
        use sunrise_gameplay_common::game::Hit;

        type GameEvents = Arc<Mutex<Vec<(String, [i32; 3])>>>;
        type ViewerNotices = Arc<Mutex<Vec<([i32; 3], u32, u32)>>>;
        struct Recorder(GameEvents, ViewerNotices);
        #[mod_api::__subscriptions]
        impl Hooks for Recorder {
            fn vanilla_game_event(
                &self,
                _: &mut dyn ServerHost,
                event: &mut VanillaGameEventEvent<'_>,
            ) -> Flow {
                if event.event == "minecraft:container_open"
                    || event.event == "minecraft:container_close"
                {
                    let pos = [
                        event.pos[0].floor() as i32,
                        event.pos[1].floor() as i32,
                        event.pos[2].floor() as i32,
                    ];
                    self.0.lock().unwrap().push((event.event.to_owned(), pos));
                }
                Flow::Continue
            }

            fn mod_container_viewers(
                &self,
                _: &mut dyn ServerHost,
                event: &mut ModContainerViewersEvent<'_>,
            ) {
                self.1
                    .lock()
                    .unwrap()
                    .push((event.pos, event.previous, event.viewers));
            }
        }

        let game_events = Arc::new(Mutex::new(Vec::new()));
        let viewer_notices = Arc::new(Mutex::new(Vec::new()));
        let mods = vec![ModEntry::new(
            "replacement_openers_probe",
            Box::new(Recorder(game_events.clone(), viewer_notices.clone())),
        )]
        .into();
        let root = crate::prepared_test_root::prepared_root(&[]);
        mod_platform::testing::with_mods(mods, || {
            sunrise_gameplay::game::native_guest_turn_tests::with_guests_at(root, |game| {
                game.with_turn(|game, lp| {
                    use sunrise_gameplay::game::server_side::{ServerAtRef, ServerTurn};
                    super::super::native_entity_refs::tests::prepare_entity_ticking_neighborhood(
                        game,
                        lp,
                        ChunkPos::new(0, 0),
                    );
                    let mut host = sunrise_sim::motion::PlayerMotion::new(
                        game.motion,
                        Vec3::new(3.5, 64.0, 5.5),
                    );
                    host.entity_id = 11;
                    game.hold_console_body(lp, Box::new(host));
                    game.server.players.forged_actor().name = Some("host".into());
                    super::super::native_entity_refs::tests::bind_local_player(game, lp, 11, 11);
                    lp.pl.permission = 0;
                    assert!(
                        game.common.eye_position(&lp.common).is_some(),
                        "host body must be installed so tick_container_reach runs validity checks"
                    );
                    let chest = game
                        .pack
                        .assets
                        .registry
                        .default_state("minecraft:chest")
                        .unwrap();
                    let barrel = game
                        .pack
                        .assets
                        .registry
                        .default_state("minecraft:barrel")
                        .unwrap();
                    let shulker = game
                        .pack
                        .assets
                        .registry
                        .default_state("minecraft:shulker_box")
                        .unwrap();
                    let stone = game
                        .pack
                        .assets
                        .registry
                        .default_state("minecraft:stone")
                        .unwrap();
                    let level = game.level(lp, "minecraft:overworld").unwrap();
                    assert_eq!(
                        game.level_set_block(lp, level, AT, chest, BlockUpdateFlags::NEIGHBORS),
                        Ok(true)
                    );
                    game.set_allow_commands(true);
                    assert!(
                        game.run_command(lp, "forceload add 0 0"),
                        "the chest must tick"
                    );
                    let hit_at = |pos: [i32; 3]| Hit {
                        pos,
                        inside: false,
                        face: [0, 1, 0],
                        point: [
                            f64::from(pos[0]) + 0.5,
                            f64::from(pos[1]) + 1.0,
                            f64::from(pos[2]) + 0.5,
                        ],
                    };
                    let use_host = |game: &mut sunrise_gameplay::game::ServerGame<'_>,
                                    lp: &mut ServerTurn,
                                    pos: [i32; 3]| {
                        let hit = hit_at(pos);
                        assert!(game.use_hand(lp, Some(&hit)).unwrap());
                    };
                    let use_guest = |game: &mut sunrise_gameplay::game::ServerGame<'_>,
                                     lp: &mut ServerTurn,
                                     conn: u32,
                                     pos: [i32; 3]| {
                        let hit = hit_at(pos);
                        assert_eq!(
                            game.as_player(lp, conn, |g, lp| g.use_hand(lp, Some(&hit)).unwrap()),
                            Some(true)
                        );
                    };
                    let take = |game: &mut sunrise_gameplay::game::ServerGame<'_>,
                                lp: &mut ServerTurn,
                                pos: [i32; 3]| {
                        let lids: Vec<i32> = std::mem::take(&mut lp.lv.lan_queues.block_events)
                            .into_iter()
                            .filter_map(|(p, a, b, _)| (p == pos && a == 1).then_some(b))
                            .collect();
                        let sounds: Vec<String> = std::mem::take(&mut game.server.pending_sounds)
                            .into_iter()
                            .map(|s| s.event)
                            .collect();
                        let events: Vec<String> = std::mem::take(&mut *game_events.lock().unwrap())
                            .into_iter()
                            .filter_map(|(event, p)| (p == pos).then_some(event))
                            .collect();
                        let notices: Vec<(u32, u32)> =
                            std::mem::take(&mut *viewer_notices.lock().unwrap())
                                .into_iter()
                                .filter_map(|(p, prev, count)| (p == pos).then_some((prev, count)))
                                .collect();
                        (lids, sounds, events, notices)
                    };
                    let take_queued_lids = |lp: &mut ServerTurn, pos: [i32; 3]| {
                        let target = BlockPos::new(pos[0], pos[1], pos[2]);
                        let mut out = Vec::new();
                        lp.common.lv.block_ticks.retain_block_events(|e| {
                            if e.pos == target && e.param_a == 1 {
                                out.push(e.param_b);
                                false
                            } else {
                                true
                            }
                        });
                        out
                    };
                    let recount = |game: &mut sunrise_gameplay::game::ServerGame<'_>,
                                   lp: &mut ServerTurn| {
                        game.level_data.game_time += 5;
                        game.tick_scheduled(lp).unwrap();
                    };
                    game.start_audio_capture();

                    // Case 1: Guest B opens a replacement chest via normal block use before the five-tick recount runs.
                    use_guest(game, lp, 12, AT);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [1]);
                    assert!(sounds.iter().any(|s| s == "minecraft:block.chest.open"));
                    assert_eq!(events, ["minecraft:container_open"]);
                    let entity = lp.common.lv.world.block_entities.get(&POS).unwrap().clone();
                    lp.common
                        .lv
                        .world
                        .block_entities
                        .replace(POS, entity)
                        .unwrap();
                    use_guest(game, lp, 13, AT);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [1]);
                    assert!(sounds.iter().any(|s| s == "minecraft:block.chest.open"));
                    assert_eq!(events, ["minecraft:container_open"]);
                    recount(game, lp);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    assert_eq!(take_queued_lids(lp, AT), [1]);
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert!(lids.is_empty());
                    assert!(sounds.is_empty());
                    assert!(events.is_empty());
                    game.guest_close_all(lp, 12);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert!(lids.is_empty());
                    assert!(sounds.is_empty());
                    assert!(events.is_empty());
                    game.guest_close_all(lp, 13);
                    assert_eq!(lp.lv.lid_openers.get(&POS), None);
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [0]);
                    assert!(sounds.iter().any(|s| s == "minecraft:block.chest.close"));
                    assert_eq!(events, ["minecraft:container_close"]);

                    // Case 2: Five-tick recount runs before anyone opens the replacement (chest queued event + barrel edge check).
                    use_guest(game, lp, 12, AT);
                    take(game, lp, AT);
                    let entity = lp.common.lv.world.block_entities.get(&POS).unwrap().clone();
                    lp.common
                        .lv
                        .world
                        .block_entities
                        .replace(POS, entity)
                        .unwrap();
                    recount(game, lp);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), None);
                    assert_eq!(take_queued_lids(lp, AT), [0]);
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert!(lids.is_empty());
                    assert!(sounds.is_empty());
                    assert!(events.is_empty());
                    use_guest(game, lp, 13, AT);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [1]);
                    assert!(sounds.iter().any(|s| s == "minecraft:block.chest.open"));
                    assert_eq!(events, ["minecraft:container_open"]);
                    game.guest_close_all(lp, 12);
                    game.guest_close_all(lp, 13);
                    take(game, lp, AT);
                    assert_eq!(
                        game.level_set_block(lp, level, AT, barrel, BlockUpdateFlags::NEIGHBORS),
                        Ok(true)
                    );
                    use_guest(game, lp, 12, AT);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    take(game, lp, AT);
                    let entity = lp.common.lv.world.block_entities.get(&POS).unwrap().clone();
                    lp.common
                        .lv
                        .world
                        .block_entities
                        .replace(POS, entity)
                        .unwrap();
                    recount(game, lp);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), None);
                    let (_, sounds, events, _) = take(game, lp, AT);
                    assert!(
                        sounds.is_empty(),
                        "barrel recount emits no close sound: {sounds:?}"
                    );
                    assert!(
                        events.is_empty(),
                        "barrel recount emits no close event: {events:?}"
                    );
                    use_guest(game, lp, 13, AT);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    let (_, sounds, events, _) = take(game, lp, AT);
                    assert!(sounds.iter().any(|s| s == "minecraft:block.barrel.open"));
                    assert_eq!(events, ["minecraft:container_open"]);
                    game.guest_close_all(lp, 12);
                    game.guest_close_all(lp, 13);
                    take(game, lp, AT);

                    // Case 3: Host opens G1; unrelated and same-position guest block uses preserve host snapshot and tick_container_reach retires G1.
                    let other_pos = (5, 64, 4);
                    let other_at = [other_pos.0, other_pos.1, other_pos.2];
                    assert_eq!(
                        game.level_set_block(lp, level, AT, chest, BlockUpdateFlags::NEIGHBORS),
                        Ok(true)
                    );
                    assert_eq!(
                        game.level_set_block(
                            lp,
                            level,
                            other_at,
                            chest,
                            BlockUpdateFlags::NEIGHBORS
                        ),
                        Ok(true)
                    );
                    use_host(game, lp, AT);
                    assert_eq!(lp.common.pl.container, Some(POS));
                    let host_snapshot = lp.pl.open_container_slots;
                    assert!(host_snapshot.is_some());
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [1]);
                    assert!(sounds.iter().any(|s| s == "minecraft:block.chest.open"));
                    assert_eq!(events, ["minecraft:container_open"]);
                    use_guest(game, lp, 12, other_at);
                    assert_eq!(lp.common.pl.container, Some(POS));
                    assert_eq!(lp.pl.open_container_slots, host_snapshot);
                    take(game, lp, other_at);
                    recount(game, lp);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    assert_eq!(take_queued_lids(lp, AT), [1]);
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert!(lids.is_empty());
                    assert!(sounds.is_empty());
                    assert!(events.is_empty());
                    game.guest_close_all(lp, 12);
                    take(game, lp, other_at);
                    let entity = lp.common.lv.world.block_entities.get(&POS).unwrap().clone();
                    lp.common
                        .lv
                        .world
                        .block_entities
                        .replace(POS, entity)
                        .unwrap();
                    use_guest(game, lp, 13, AT);
                    assert_eq!(lp.common.pl.container, Some(POS));
                    assert_eq!(lp.pl.open_container_slots, host_snapshot);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [1]);
                    assert!(sounds.iter().any(|s| s == "minecraft:block.chest.open"));
                    assert_eq!(events, ["minecraft:container_open"]);
                    recount(game, lp);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    assert_eq!(take_queued_lids(lp, AT), [1]);
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert!(lids.is_empty());
                    assert!(sounds.is_empty());
                    assert!(events.is_empty());
                    game.tick_container_reach(lp);
                    assert_eq!(lp.common.pl.container, None);
                    assert_eq!(lp.pl.open_container_slots, None);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert!(lids.is_empty());
                    assert!(sounds.is_empty());
                    assert!(events.is_empty());
                    game.guest_close_all(lp, 13);
                    assert_eq!(lp.lv.lid_openers.get(&POS), None);
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [0]);
                    assert!(sounds.iter().any(|s| s == "minecraft:block.chest.close"));
                    assert_eq!(events, ["minecraft:container_close"]);

                    // Case 4: Switching container families (chest -> shulker -> chest and reverse) never detaches counters from their generation.
                    use_guest(game, lp, 12, AT);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    take(game, lp, AT);
                    lp.common
                        .lv
                        .world
                        .set(POS.0, POS.1, POS.2, shulker)
                        .unwrap();
                    lp.common.lv.world.block_entities.replace(
                        POS,
                        BlockEntity::for_block("minecraft:shulker_box").unwrap(),
                    );
                    use_guest(game, lp, 13, AT);
                    assert_eq!(lp.lv.anims.shulkers.get(&AT).map(|s| s.open_count), Some(1));
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [1]);
                    assert!(
                        sounds
                            .iter()
                            .any(|s| s == "minecraft:block.shulker_box.open")
                    );
                    assert_eq!(events, ["minecraft:container_open"]);
                    game.guest_close_all(lp, 13);
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [0]);
                    assert!(
                        sounds
                            .iter()
                            .any(|s| s == "minecraft:block.shulker_box.close")
                    );
                    assert_eq!(events, ["minecraft:container_close"]);
                    lp.common.lv.world.set(POS.0, POS.1, POS.2, chest).unwrap();
                    lp.common
                        .lv
                        .world
                        .block_entities
                        .replace(POS, BlockEntity::for_block("minecraft:chest").unwrap());
                    use_guest(game, lp, 13, AT);
                    assert_eq!(lp.lv.lid_openers.get(&POS).copied(), Some(1));
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [1]);
                    assert!(sounds.iter().any(|s| s == "minecraft:block.chest.open"));
                    assert_eq!(events, ["minecraft:container_open"]);
                    game.guest_close_all(lp, 12);
                    game.guest_close_all(lp, 13);
                    take(game, lp, AT);
                    assert_eq!(
                        game.level_set_block(lp, level, AT, shulker, BlockUpdateFlags::NEIGHBORS),
                        Ok(true)
                    );
                    use_guest(game, lp, 12, AT);
                    assert_eq!(lp.lv.anims.shulkers.get(&AT).map(|s| s.open_count), Some(1));
                    take(game, lp, AT);
                    lp.common.lv.world.set(POS.0, POS.1, POS.2, chest).unwrap();
                    lp.common
                        .lv
                        .world
                        .block_entities
                        .replace(POS, BlockEntity::for_block("minecraft:chest").unwrap());
                    use_guest(game, lp, 13, AT);
                    game.guest_close_all(lp, 13);
                    take(game, lp, AT);
                    lp.common
                        .lv
                        .world
                        .set(POS.0, POS.1, POS.2, shulker)
                        .unwrap();
                    lp.common.lv.world.block_entities.replace(
                        POS,
                        BlockEntity::for_block("minecraft:shulker_box").unwrap(),
                    );
                    use_guest(game, lp, 13, AT);
                    assert_eq!(lp.lv.anims.shulkers.get(&AT).map(|s| s.open_count), Some(1));
                    let (lids, sounds, events, _) = take(game, lp, AT);
                    assert_eq!(lids, [1]);
                    assert!(
                        sounds
                            .iter()
                            .any(|s| s == "minecraft:block.shulker_box.open")
                    );
                    assert_eq!(events, ["minecraft:container_open"]);
                    game.guest_close_all(lp, 12);
                    game.guest_close_all(lp, 13);
                    take(game, lp, AT);

                    // Case 5: Host declared-mod containers bind open, recount, viewers, reach check, and close to generation snapshots.
                    let mod_pos = (3, 64, 6);
                    let mod_at = [mod_pos.0, mod_pos.1, mod_pos.2];
                    lp.common
                        .lv
                        .world
                        .set(mod_pos.0, mod_pos.1, mod_pos.2, stone)
                        .unwrap();
                    lp.common.lv.world.block_entities.insert(
                        mod_pos,
                        BlockEntity::Mod(Box::new(ModBlockEntity::new(
                            "replacement_openers_probe:crate".into(),
                            ModBlockEntityFields {
                                items: vec![None; 9],
                                ..Default::default()
                            },
                        ))),
                    );
                    lp.common.lv.world.block_entities.set_mod_containers(
                        [(
                            stone.0,
                            Arc::new(ModContainer {
                                slots: 9,
                                menu: Some("minecraft:generic_3x3".into()),
                                ..Default::default()
                            }),
                        )]
                        .into_iter()
                        .collect(),
                    );
                    game.server
                        .lan
                        .as_mut()
                        .unwrap()
                        .hub
                        .update_guest(13, |g| g.sender.menu_extra_rev = 1);
                    game.open_block_effect_menu(lp, mod_at);
                    assert_eq!(lp.common.pl.container, Some(mod_pos));
                    let host_mod_snapshot = lp.pl.open_container_slots;
                    assert!(host_mod_snapshot.is_some());
                    let (_, _, events, notices) = take(game, lp, mod_at);
                    assert_eq!(notices, [(0, 1)]);
                    assert_eq!(events, ["minecraft:container_open"]);
                    // A console body has no connected player handle. Check the
                    // acting viewer through a real guest before the menu handoff.
                    let original = game.block_entity(lp, level, mod_at).unwrap();
                    game.as_player(lp, 12, |game, lp| {
                        game.record_open_container(lp, mod_pos);
                        let viewer = game.native_acting_player(lp).unwrap();
                        assert_eq!(
                            original.viewers(&ServerAtRef { g: game, lp }),
                            Some(vec![viewer])
                        );
                        let entity = lp
                            .common
                            .lv
                            .world
                            .block_entities
                            .get(&mod_pos)
                            .unwrap()
                            .clone();
                        lp.common
                            .lv
                            .world
                            .block_entities
                            .replace(mod_pos, entity)
                            .unwrap();
                        let replaced = game.block_entity(lp, level, mod_at).unwrap();
                        assert_eq!(replaced.viewers(&ServerAtRef { g: game, lp }), Some(vec![]));
                        lp.common.pl.container = None;
                        lp.pl.open_container_slots = None;
                    })
                    .unwrap();
                    game.as_player(lp, 13, |g, lp| g.open_block_effect_menu(lp, mod_at))
                        .unwrap();
                    assert_eq!(lp.common.pl.container, Some(mod_pos));
                    assert_eq!(lp.pl.open_container_slots, host_mod_snapshot);
                    let (_, _, events, notices) = take(game, lp, mod_at);
                    assert_eq!(notices, [(0, 1)]);
                    assert_eq!(events, ["minecraft:container_open"]);
                    let guest13 = game.player(lp, 13).unwrap();
                    let replacement = game.block_entity(lp, level, mod_at).unwrap();
                    assert_eq!(
                        replacement.viewers(&ServerAtRef { g: game, lp }),
                        Some(vec![guest13])
                    );
                    game.level_data.game_time += 5;
                    game.tick_mod_container_viewers(lp);
                    let (_, _, events, notices) = take(game, lp, mod_at);
                    assert_eq!(notices, [(1, 1)]);
                    assert!(events.is_empty());
                    game.tick_container_reach(lp);
                    assert_eq!(lp.common.pl.container, None);
                    let (_, _, events, notices) = take(game, lp, mod_at);
                    assert!(notices.is_empty());
                    assert!(events.is_empty());
                    assert_eq!(
                        replacement.viewers(&ServerAtRef { g: game, lp }),
                        Some(vec![guest13])
                    );
                    game.guest_close_all(lp, 13);
                    let (_, _, events, notices) = take(game, lp, mod_at);
                    assert_eq!(notices, [(1, 0)]);
                    assert_eq!(events, ["minecraft:container_close"]);
                });
            });
        });
    }

    #[test]
    #[ignore = "daily"]
    fn a_shulker_close_sounds_at_its_centre_when_the_listener_replaces_it() {
        if run_fresh_cases(
            "cut_layout::game::server_side::mod_container_openers_tests::tests::a_shulker_close_sounds_at_its_centre_when_the_listener_replaces_it",
            "SUNRISE_GUEST_MENU_REENTRY_CASE",
            &["shulker_close"],
        ) {
            return;
        }
        struct Replace;
        #[mod_api::__subscriptions]
        impl Hooks for Replace {
            fn vanilla_game_event(
                &self,
                host: &mut dyn ServerHost,
                event: &mut VanillaGameEventEvent<'_>,
            ) -> Flow {
                if event.event == "minecraft:container_close" {
                    let level = host.level(event.dimension).unwrap();
                    let barrel = BlockState::of(
                        &host.block_states(),
                        mod_api::__private::block_key("minecraft:barrel").unwrap(),
                        &[],
                    )
                    .unwrap();
                    assert_eq!(
                        level.set_block(host, AT, barrel, BlockUpdateFlags::NEIGHBORS),
                        Ok(true)
                    );
                }
                Flow::Continue
            }
        }
        with_container("minecraft:shulker_box", |game| {
            game.with_turn(|game, lp| {
                game.open_block_menu(lp, 12, POS);
                assert!(
                    game.server
                        .lan
                        .as_ref()
                        .unwrap()
                        .hub
                        .guest(12)
                        .unwrap()
                        .menu
                        .is_some()
                );
                let barrel = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:barrel")
                    .unwrap();
                game.server.audio_capture_active = true;
                game.server.pending_sounds.clear();
                mod_platform::testing::with_mods(
                    vec![ModEntry::new("replace_shulker", Box::new(Replace))].into(),
                    || game.guest_close_all(lp, 12),
                );
                assert_eq!(lp.common.lv.world.block(POS.0, POS.1, POS.2), barrel);
                let sounds = game
                    .server
                    .pending_sounds
                    .iter()
                    .map(|s| (s.event.as_str(), s.position))
                    .collect::<Vec<_>>();
                assert_eq!(
                    sounds,
                    [("minecraft:block.shulker_box.close", [3.5, 64.5, 4.5])]
                );
            });
        });
    }
}
