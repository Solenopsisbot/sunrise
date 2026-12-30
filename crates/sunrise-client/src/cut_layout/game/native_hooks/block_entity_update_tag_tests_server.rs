//! `block_entity_update_tag`: zero upfront allocation, fresh broadcast snapshots, and `ConfigHost`.
#![cfg(test)]

#[cfg(test)]
pub(crate) mod tests {
    use mod_api::{
        BlockEntityPart, BlockEntityUpdateTagEvent, DimensionKey, Hooks, ItemStack, LevelRef,
        ModEntry, SettingKey, SettingSpec,
    };
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use sunrise_core::nbt::{Compound, Tag};
    use sunrise_gameplay::game::native_entity_refs::tests::with_game;
    use sunrise_gameplay::game::server_side::view_pass::tests::host_a_viewer;
    use sunrise_gameplay_common::game::Dim;
    use sunrise_gameplay_common::game::server_side::view_pass::tests::sent as sent_viewed;
    use sunrise_level::chunk::Chunk;
    use sunrise_level::containers::{BlockEntity, ModBlockEntity, ModBlockEntityFields};
    use sunrise_level::fast_hash::FxHashMap;
    use sunrise_protocol::buf::Reader;
    use sunrise_protocol::packets::play::{self, Clientbound as C, Serverbound as S};
    use sunrise_protocol::registry::Builtin;
    use sunrise_sim::block_entity_types::BlockEntityTypes;
    use sunrise_sim::lan::Out;
    use sunrise_sim::lan::chunks::{ChunkEncoder, ModSendLevel};
    use sunrise_sim::lan::guest::InboxItem;
    use sunrise_sim::lan::viewed_levels::areas::{ChunkArea, ChunkAreaMode};

    fn with_server_turn(
        test: impl FnOnce(
            &mut sunrise_gameplay::game::ServerGame<'_>,
            &mut sunrise_gameplay::game::server_side::ServerTurn,
        ),
    ) {
        with_game(|game| game.with_turn(test));
    }

    /// Decode plain play packets sent to a guest receiver.
    fn sent_play(rx: &std::sync::mpsc::Receiver<Out>) -> Vec<C> {
        rx.try_iter()
            .flat_map(|out| match out {
                Out::Packet(body) => vec![body],
                Out::Packets(bodies) => bodies,
                Out::Disconnect(_) => Vec::new(),
            })
            .map(|body| {
                let mut reader = Reader::new(&body);
                let id = reader.varint().unwrap();
                C::decode(id, reader.rest()).unwrap()
            })
            .collect()
    }

    #[derive(Debug, PartialEq)]
    struct Seen {
        pos: [i32; 3],
        level: LevelRef,
        dimension: &'static str,
        game_time: Option<i64>,
        day_time: Option<i64>,
        frozen: Option<bool>,
        stone_nbt: Option<Compound>,
        self_on: bool,
        disabled_on: bool,
        config_dir: PathBuf,
        has_time: bool,
        toggle: Option<bool>,
    }

    struct Probe {
        seen: Arc<Mutex<Vec<Seen>>>,
        toggle: Arc<Mutex<Option<SettingKey>>>,
    }
    #[mod_api::sunrise_part]
    impl mod_api::BlockPart for Probe {}
    #[mod_api::sunrise_part]
    impl BlockEntityPart for Probe {
        fn block_entity_update_tag(
            &self,
            host: &dyn mod_api::Host,
            event: &mut BlockEntityUpdateTagEvent<'_>,
        ) -> Option<Compound> {
            // Guard with the documented `host.on(...)` check.
            if !host.on("test") {
                return None;
            }
            let stone_nbt = mod_api::Identifier::parse("minecraft:stone")
                .ok()
                .and_then(|id| host.item_key(&id))
                .and_then(|key| ItemStack::of(key).to_nbt(host));
            let toggle = self
                .toggle
                .lock()
                .unwrap()
                .and_then(|key| host.setting_bool(key).ok());
            let disabled_on = host.on("disabled_mod");
            let day_time = event.level.day_time(host);
            let frozen = host.tick_rate_is_frozen();
            let _ = (
                host.dist(),
                host.game_version(),
                host.server_data_version(),
                host.sunrise_version(),
                host.instance_dir(),
                host.mods(),
                host.is_loaded("test"),
                host.math_profile(),
            );
            self.seen.lock().unwrap().push(Seen {
                pos: event.pos,
                level: event.level,
                dimension: event.level.dimension_id(),
                game_time: event.level.game_time(host),
                day_time,
                frozen,
                stone_nbt,
                self_on: host.on("test"),
                disabled_on,
                config_dir: host.config_dir().to_path_buf(),
                has_time: host.server_has_time(),
                toggle,
            });
            Some(Compound::from([
                (
                    "level".into(),
                    Tag::String(event.level.dimension_id().into()),
                ),
                ("day_time".into(), Tag::Long(day_time.unwrap_or(-1))),
                (
                    "frozen".into(),
                    Tag::Byte(i8::from(frozen.unwrap_or(false))),
                ),
                ("disabled_on".into(), Tag::Byte(i8::from(disabled_on))),
            ]))
        }
    }
    #[mod_api::__subscriptions]
    impl Hooks for Probe {
        fn register(
            &self,
            registrar: &mut dyn mod_api::Registrar,
            _: &mod_api::RegistrationContext,
        ) {
            let toggle = registrar
                .register_setting(SettingSpec::toggle("sync_flag", "test.sync_flag", true))
                .unwrap();
            *self.toggle.lock().unwrap() = Some(toggle);
            let kind = registrar.block_entity_type("probe").build();
            registrar
                .block_entity_part(
                    &kind,
                    Probe {
                        seen: self.seen.clone(),
                        toggle: self.toggle.clone(),
                    },
                )
                .unwrap();
        }
    }

    /// Install a `ChunkEncoder` declaring `test:probe` alongside the game's real states.
    fn install_probe_encoder(
        game: &mut sunrise_gameplay::game::ServerGame<'_>,
        lp: &sunrise_gameplay::game::server_side::ServerTurn,
    ) -> u32 {
        let prod_callback = game
            .server
            .lan
            .as_ref()
            .unwrap()
            .hub
            .encoder
            .mod_update_tag
            .expect("lan_host wires mod_update_tag");
        let builtin = Builtin::parse(
            r#"{"minecraft:block_entity_type":{"entries":{"test:probe":{"protocol_id":49}}}}"#,
        )
        .unwrap();
        let types = BlockEntityTypes::new(
            [("test:probe".into(), "test:probe".into())].into(),
            builtin
                .get("minecraft:block_entity_type")
                .unwrap()
                .names
                .clone(),
            ["test:probe".into()],
        );
        let probe_state = game.res.facts().states.len() as u32;
        let states = game
            .res
            .facts()
            .states
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    s.fluid_level > 0 || s.waterlogged,
                    s.sign_form(),
                )
            })
            .chain(std::iter::once((
                Arc::<str>::from("test:probe"),
                false,
                None,
            )));
        let mut test_encoder =
            ChunkEncoder::with_types(states, &builtin, &[], &[], Some(&types), Default::default());
        test_encoder.mod_update_tag = Some(prod_callback);
        game.server.lan.as_mut().unwrap().hub.encoder = test_encoder;
        game.sync_encoder_send_level(lp);
        probe_state
    }

    /// Subscribed server skips non-LAN, allocates nothing on sync, and dispatches chunk/block updates.
    #[test]
    #[ignore = "daily"]
    fn subscribed_send_pass_skips_non_lan_allocates_nothing_and_dispatches_chunk_and_block_updates()
    {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let toggle = Arc::new(Mutex::new(None));
        let mods: mod_api::Mods = vec![ModEntry::new(
            "test",
            Box::new(Probe {
                seen: seen.clone(),
                toggle,
            }),
        )]
        .into();
        mod_platform::testing::with_mods(mods.clone(), || {
            with_server_turn(|game, lp| {
                mod_api::__private::resolve_block_entity_types(["test:probe"], |_| Some(()))
                    .expect("probe block entity type resolves");
                assert!(mod_api::__private::has_part_hook(
                    mod_api::HookId::BlockEntityUpdateTag
                ));

                // 1. Without a LAN host, packet drain and send-level sync skip with zero allocations.
                assert!(game.server.lan.is_none());
                #[cfg(not(any(feature = "system-allocator", feature = "alloc-census")))]
                {
                    let (_, control) = sunrise_threads::allocation_count::measure(|| {
                        std::hint::black_box(vec![0u8; 128]);
                    });
                    assert!(
                        control > 0,
                        "allocation counter did not observe its control"
                    );
                    let (_, sync_allocs) = sunrise_threads::allocation_count::measure(|| {
                        game.sync_encoder_send_level(lp);
                    });
                    assert_eq!(sync_allocs, 0, "non-LAN sync_encoder_send_level allocated");
                    let (_, drain_allocs) = sunrise_threads::allocation_count::measure(|| {
                        game.tick_lan_ingress(lp);
                    });
                    assert_eq!(drain_allocs, 0, "non-LAN tick_lan_ingress allocated");
                }
                #[cfg(any(feature = "system-allocator", feature = "alloc-census"))]
                {
                    game.sync_encoder_send_level(lp);
                    game.tick_lan_ingress(lp);
                }
                assert!(seen.lock().unwrap().is_empty());

                // 2. Subscribed LAN refresh performs zero heap allocations and dispatches nothing alone.
                let _rx = host_a_viewer(game, lp);
                game.common.level_data.game_time = 321;
                game.common.set_day_time(&lp.common.lv, 654);
                game.clock.set_frozen(false);
                #[cfg(not(any(feature = "system-allocator", feature = "alloc-census")))]
                {
                    let (_, sync_allocs) = sunrise_threads::allocation_count::measure(|| {
                        game.sync_encoder_send_level(lp);
                    });
                    assert_eq!(
                        sync_allocs, 0,
                        "subscribed LAN sync_encoder_send_level must not allocate"
                    );
                }
                #[cfg(any(feature = "system-allocator", feature = "alloc-census"))]
                game.sync_encoder_send_level(lp);

                let epoch = game
                    .native_lifecycle
                    .epoch()
                    .expect("server game has a live epoch");
                let overworld = game.level_ref(epoch, DimensionKey::OVERWORLD);
                assert_eq!(
                    game.server.lan.as_ref().unwrap().hub.encoder.mod_send_level,
                    Some(ModSendLevel {
                        level: overworld,
                        game_time: 321,
                        day_time: 654,
                        tick_frozen: false,
                        server_tick_deadline: game.server.server_tick_deadline,
                    })
                );
                assert!(seen.lock().unwrap().is_empty());

                // 3. Dispatch chunk send and single-block update across dimensions via production hook.
                let probe_state = install_probe_encoder(game, lp);
                let config_dir = game.config_root.to_path_buf();

                // Empty chunk never dispatches even with the production callback wired.
                let empty_chunk = Chunk::empty(0, 0);
                let empty_entities: FxHashMap<(i32, i32, i32), BlockEntity> = FxHashMap::default();
                assert!(
                    game.server
                        .lan
                        .as_ref()
                        .unwrap()
                        .hub
                        .encoder
                        .encode(
                            sunrise_level::chunk::LevelShape::OVERWORLD,
                            &empty_chunk,
                            &empty_entities
                        )
                        .chunk
                        .block_entities
                        .is_empty()
                );
                assert!(seen.lock().unwrap().is_empty());

                // Chunk send in Overworld passes Overworld's LevelRef and read host.
                let pos = (1, 64, 3);
                let mut chunk = Chunk::empty(0, 0);
                chunk.set(pos.0, pos.1, pos.2, probe_state);
                let entity =
                    ModBlockEntity::new("test:probe".into(), ModBlockEntityFields::default());
                let entities =
                    FxHashMap::from_iter([(pos, BlockEntity::Mod(Box::new(entity.clone())))]);
                let infos = game
                    .server
                    .lan
                    .as_ref()
                    .unwrap()
                    .hub
                    .encoder
                    .encode(
                        sunrise_level::chunk::LevelShape::OVERWORLD,
                        &chunk,
                        &entities,
                    )
                    .chunk
                    .block_entities;
                assert_eq!(infos.len(), 1);
                assert_eq!(
                    infos[0].tag,
                    Tag::Compound(Compound::from([
                        ("level".into(), Tag::String("minecraft:overworld".into())),
                        ("day_time".into(), Tag::Long(654)),
                        ("frozen".into(), Tag::Byte(0)),
                        ("disabled_on".into(), Tag::Byte(1)),
                    ]))
                );

                // Single-block update in Nether sees refreshed times, freeze state, and zero-alloc sync.
                game.set_root_dim(lp, Dim::Nether).unwrap();
                game.common.level_data.game_time = 900;
                game.common.set_day_time(&lp.common.lv, 1_200);
                game.clock.set_frozen(true);
                #[cfg(not(any(feature = "system-allocator", feature = "alloc-census")))]
                {
                    let (_, sync_allocs) = sunrise_threads::allocation_count::measure(|| {
                        game.sync_encoder_send_level(lp);
                    });
                    assert_eq!(
                        sync_allocs, 0,
                        "Nether sync_encoder_send_level must not allocate"
                    );
                }
                #[cfg(any(feature = "system-allocator", feature = "alloc-census"))]
                game.sync_encoder_send_level(lp);

                let nether = game.level_ref(epoch, DimensionKey::NETHER);
                entity.set_client_update_fields(Compound::from([("pulse".into(), Tag::Int(9))]));
                let changed = game.server.lan.as_ref().unwrap().hub.encoder.change_tag(
                    pos,
                    probe_state,
                    &BlockEntity::Mod(Box::new(entity)),
                );
                assert_eq!(
                    changed,
                    Some(Tag::Compound(Compound::from([
                        ("level".into(), Tag::String("minecraft:the_nether".into())),
                        ("day_time".into(), Tag::Long(1_200)),
                        ("frozen".into(), Tag::Byte(1)),
                        ("disabled_on".into(), Tag::Byte(1)),
                        ("pulse".into(), Tag::Int(9)),
                    ])))
                );

                let expected_stone = Some(Compound::from([
                    ("id".into(), Tag::String("minecraft:stone".into())),
                    ("count".into(), Tag::Int(1)),
                ]));
                assert_eq!(
                    *seen.lock().unwrap(),
                    vec![
                        Seen {
                            pos: [pos.0, pos.1, pos.2],
                            level: overworld,
                            dimension: "minecraft:overworld",
                            game_time: Some(321),
                            day_time: Some(654),
                            frozen: Some(false),
                            stone_nbt: expected_stone.clone(),
                            self_on: true,
                            disabled_on: true,
                            config_dir: config_dir.clone(),
                            has_time: true,
                            toggle: Some(true),
                        },
                        Seen {
                            pos: [pos.0, pos.1, pos.2],
                            level: nether,
                            dimension: "minecraft:the_nether",
                            game_time: Some(900),
                            day_time: Some(1_200),
                            frozen: Some(true),
                            stone_nbt: expected_stone,
                            self_on: true,
                            disabled_on: true,
                            config_dir,
                            has_time: true,
                            toggle: Some(true),
                        },
                    ]
                );
            });
        });
    }

    /// `lan_broadcast_changes` refreshes clock/freeze/mod state after packet drain and serves `ConfigHost`.
    #[test]
    #[ignore = "daily"]
    fn lan_broadcast_changes_refreshes_clock_after_packet_drain_and_answers_config_host() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let toggle = Arc::new(Mutex::new(None));
        let mods: mod_api::Mods = vec![ModEntry::new(
            "test",
            Box::new(Probe {
                seen: seen.clone(),
                toggle,
            }),
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            with_server_turn(|game, lp| {
                mod_api::__private::resolve_block_entity_types(["test:probe"], |_| Some(()))
                    .expect("probe block entity type resolves");
                game.set_allow_commands(true);
                let rx = host_a_viewer(game, lp);
                let probe_state = install_probe_encoder(game, lp);

                // Seat the viewer holding chunk (0, 0) and cover its 5x5 radius so only our block broadcasts.
                let pos = (1, 64, 3);
                let mut chunk = Chunk::empty(0, 0);
                chunk.set(pos.0, pos.1, pos.2, probe_state);
                chunk.lit = true;
                lp.common.lv.world.chunks.insert((0, 0), Arc::new(chunk));
                lp.common.lv.world.block_entities.insert(
                    pos,
                    BlockEntity::Mod(Box::new(ModBlockEntity::new(
                        "test:probe".into(),
                        ModBlockEntityFields::default(),
                    ))),
                );
                let key = game.server.lan.as_ref().unwrap().hub.guests.as_slice()[0].player;
                game.server.players.get_mut(key).unwrap().server.permission = 4;
                game.server.lan.as_mut().unwrap().hub.guests.update(0, |g| {
                    g.view_distance = 2;
                    g.center = Some((0, 0));
                    g.sent_chunks
                        .extend((-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))));
                });

                // Start unfrozen at day_time 200, then drain guest `/tick freeze` and `/time set 6000`.
                game.common.level_data.game_time = 100;
                game.common.set_day_time(&lp.common.lv, 200);
                game.clock.set_frozen(false);
                {
                    let inbox = game
                        .server
                        .lan
                        .as_mut()
                        .unwrap()
                        .hub
                        .guests
                        .inbox_mut(0)
                        .unwrap();
                    inbox.push_back(InboxItem::Packet(
                        S::ChatCommand(play::ChatCommand {
                            command: "tick freeze".into(),
                        }),
                        None,
                    ));
                    inbox.push_back(InboxItem::Packet(
                        S::ChatCommand(play::ChatCommand {
                            command: "time set 6000".into(),
                        }),
                        None,
                    ));
                }
                game.tick_lan_ingress(lp);
                assert!(game.clock.frozen(), "packet drain executed /tick freeze");
                assert_eq!(
                    game.common.day_time(&lp.common.lv),
                    6_000,
                    "packet drain executed /time set"
                );
                // Before `lan_broadcast_changes`, the encoder still carries packet-drain's earlier snapshot.
                let pre_broadcast = game
                    .server
                    .lan
                    .as_ref()
                    .unwrap()
                    .hub
                    .encoder
                    .mod_send_level
                    .expect("tick_lan_ingress captured initial snapshot");
                assert!(!pre_broadcast.tick_frozen);
                assert_eq!(pre_broadcast.day_time, 200);

                // Toggle a disabled mod, custom config root, and expired tick deadline before broadcast.
                let custom_config = PathBuf::from("/tmp/sunrise-broadcast-config");
                game.config_root = custom_config.clone().into();
                game.server
                    .settings
                    .mods
                    .disabled
                    .insert("disabled_mod".into());
                game.server.server_tick_deadline = Some(Instant::now() - Duration::from_secs(1));
                let _ = sent_play(&rx);
                lp.common.lv.world.open_block_log();
                lp.common.lv.world.log_block_change(pos);
                game.lan_broadcast_changes(lp);

                let first_tag = sent_play(&rx)
                    .into_iter()
                    .find_map(|p| match p {
                        C::BlockEntityData(data) if data.pos == [pos.0, pos.1, pos.2] => {
                            Some(data.tag)
                        }
                        _ => None,
                    })
                    .expect("lan_broadcast_changes sent BlockEntityData");
                assert_eq!(
                    first_tag,
                    Tag::Compound(Compound::from([
                        ("level".into(), Tag::String("minecraft:overworld".into())),
                        ("day_time".into(), Tag::Long(6_000)),
                        ("frozen".into(), Tag::Byte(1)),
                        ("disabled_on".into(), Tag::Byte(0)),
                    ]))
                );

                // Steady-state sync with a disabled mod present still performs zero allocations.
                #[cfg(not(any(feature = "system-allocator", feature = "alloc-census")))]
                {
                    let (_, steady_allocs) = sunrise_threads::allocation_count::measure(|| {
                        game.sync_encoder_send_level(lp);
                    });
                    assert_eq!(
                        steady_allocs, 0,
                        "steady-state sync_encoder_send_level with disabled mod must not allocate"
                    );
                }

                // Re-enable the mod, unfreeze, advance time, and verify a second broadcast still fires.
                game.server.settings.mods.disabled.remove("disabled_mod");
                assert!(game.run_command(lp, "tick unfreeze"));
                assert!(game.run_command(lp, "time set 9000"));
                game.server.server_tick_deadline = Some(Instant::now() + Duration::from_secs(60));
                lp.common.lv.world.log_block_change(pos);
                game.lan_broadcast_changes(lp);

                let records = seen.lock().unwrap();
                assert_eq!(
                    records.len(),
                    2,
                    "hook was not poisoned by host.on/config_dir"
                );
                assert_eq!(records[0].day_time, Some(6_000));
                assert_eq!(records[0].frozen, Some(true));
                assert!(records[0].self_on);
                assert!(!records[0].disabled_on);
                assert_eq!(records[0].config_dir, custom_config);
                assert!(!records[0].has_time);
                assert_eq!(records[0].toggle, Some(true));

                assert_eq!(records[1].day_time, Some(9_000));
                assert_eq!(records[1].frozen, Some(false));
                assert!(records[1].self_on);
                assert!(records[1].disabled_on);
                assert!(records[1].has_time);
            });
        });
    }

    /// Viewed-only incremental broadcast refreshes the Nether send snapshot before encoding tags.
    #[test]
    #[ignore = "daily"]
    fn viewed_only_incremental_broadcast_refreshes_send_level_before_encoding() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let toggle = Arc::new(Mutex::new(None));
        let mods: mod_api::Mods = vec![ModEntry::new(
            "test",
            Box::new(Probe {
                seen: seen.clone(),
                toggle,
            }),
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            with_server_turn(|game, lp| {
                mod_api::__private::resolve_block_entity_types(["test:probe"], |_| Some(()))
                    .expect("probe block entity type resolves");
                let rx = host_a_viewer(game, lp);
                let probe_state = install_probe_encoder(game, lp);
                game.set_allow_commands(true);
                game.server.lan.as_mut().unwrap().hub.guests.update(0, |g| {
                    g.view_distance = 2;
                    g.batch_quota = 9.0;
                    g.center = Some((0, 0));
                    g.sent_chunks
                        .extend((-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))));
                });

                // Place a lit 3x3 Nether neighbourhood with `test:probe` at (0, 0) and open a viewed area.
                let pos = (1, 64, 3);
                game.set_root_dim(lp, Dim::Nether).unwrap();
                for cx in -1..=1 {
                    for cz in -1..=1 {
                        let mut chunk = Chunk::empty(cx, cz);
                        if (cx, cz) == (0, 0) {
                            chunk.set(pos.0, pos.1, pos.2, probe_state);
                        }
                        chunk.lit = true;
                        lp.common.lv.world.chunks.insert((cx, cz), Arc::new(chunk));
                    }
                }
                lp.common.lv.world.block_entities.insert(
                    pos,
                    BlockEntity::Mod(Box::new(ModBlockEntity::new(
                        "test:probe".into(),
                        ModBlockEntityFields::default(),
                    ))),
                );
                game.set_root_dim(lp, Dim::Overworld).unwrap();
                let area = ChunkArea {
                    level: Dim::Nether.id().into(),
                    center: (0, 0),
                    radius: 0,
                    mode: ChunkAreaMode::Loaded,
                };
                game.server
                    .lan
                    .as_mut()
                    .unwrap()
                    .hub
                    .set_viewed_areas(2, "test:portal", vec![area])
                    .unwrap();

                // Advance server ticks until the viewed Nether chunk (0, 0) has been sent to the viewer.
                let mut sent_chunk = false;
                for _ in 0..8 {
                    game.tick_server(lp, false).unwrap();
                    assert!(!game.levels_to_tick(lp).contains(&Dim::Nether));
                    if sent_viewed(&rx).chunks.contains(&(0, 0)) {
                        sent_chunk = true;
                        break;
                    }
                }
                assert!(sent_chunk, "viewed Nether chunk (0, 0) was sent");
                seen.lock().unwrap().clear();

                // Queue a Nether block-entity change, freeze the clock, set time, and tick the server.
                game.set_root_dim(lp, Dim::Nether).unwrap();
                lp.common.lv.world.log_block_change(pos);
                game.set_root_dim(lp, Dim::Overworld).unwrap();
                assert!(game.run_command(lp, "tick freeze"));
                assert!(game.run_command(lp, "time set 11000"));
                game.tick_server(lp, false).unwrap();

                let viewed_tag = sent_viewed(&rx)
                    .others
                    .into_iter()
                    .find_map(|p| match p {
                        C::BlockEntityData(data) if data.pos == [pos.0, pos.1, pos.2] => {
                            Some(data.tag)
                        }
                        _ => None,
                    })
                    .expect("viewed_broadcast_incremental sent Nether BlockEntityData");
                assert_eq!(
                    viewed_tag,
                    Tag::Compound(Compound::from([
                        ("level".into(), Tag::String("minecraft:the_nether".into())),
                        ("day_time".into(), Tag::Long(11_000)),
                        ("frozen".into(), Tag::Byte(1)),
                        ("disabled_on".into(), Tag::Byte(1)),
                    ]))
                );

                let epoch = game
                    .native_lifecycle
                    .epoch()
                    .expect("server game has a live epoch");
                let nether = game.level_ref(epoch, DimensionKey::NETHER);
                let records = seen.lock().unwrap();
                assert!(
                    records.iter().any(|s| {
                        s.level == nether
                            && s.day_time == Some(11_000)
                            && s.frozen == Some(true)
                            && s.self_on
                    }),
                    "expected viewed-only Nether incremental broadcast with refreshed clock: {records:?}"
                );
            });
        });
    }
}
