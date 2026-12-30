//! `block_entity_update_tag`: level identity and the chunk-send boundary read host.
#![cfg(test)]

#[cfg(test)]
mod tests {
    use crate::game::native_hooks::block_entity_update_tag::{ChunkSendHost, SendSettingsLookup};
    use crate::game::native_hooks::mod_settings::SharedSettings;
    use crate::game::native_hooks::{NativeHookHost, ResidentReadBlockEntity};
    use mod_api::prelude::ItemsHost as _;
    use mod_api::{
        BlockEntityPart, BlockEntityUpdateTagEvent, DimensionKey, Hooks, ItemStack, LevelRef,
        ModEntry, SettingAccessError, SettingKey, SettingSpec, SettingValue, WorldEpoch,
    };
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use sunrise_core::nbt::{Compound, Tag};
    use sunrise_level::containers::{ModBlockEntity, ModBlockEntityFields};
    use sunrise_sim::lan::chunks::{ModSendBoundary, ModSendConfig, ModSendLevel};

    /// Observations recorded by the probe listener during `block_entity_update_tag`.
    #[derive(Debug, PartialEq)]
    struct Seen {
        pos: [i32; 3],
        level: LevelRef,
        dimension: &'static str,
        game_time: Option<i64>,
        day_time: Option<i64>,
        frozen: Option<bool>,
    }

    struct Probe(Arc<Mutex<Vec<Seen>>>);
    #[mod_api::sunrise_part]
    impl mod_api::BlockPart for Probe {}
    #[mod_api::sunrise_part]
    impl BlockEntityPart for Probe {
        fn block_entity_update_tag(
            &self,
            host: &dyn mod_api::Host,
            event: &mut BlockEntityUpdateTagEvent<'_>,
        ) -> Option<Compound> {
            self.0.lock().unwrap().push(Seen {
                pos: event.pos,
                level: event.level,
                dimension: event.level.dimension_id(),
                game_time: event.level.game_time(host),
                day_time: event.level.day_time(host),
                frozen: host.tick_rate_is_frozen(),
            });
            // Carry the level dimension in the client tag.
            Some(Compound::from([(
                "level".into(),
                Tag::String(event.level.dimension_id().into()),
            )]))
        }
    }
    #[mod_api::__subscriptions]
    impl Hooks for Probe {
        fn register(
            &self,
            registrar: &mut dyn mod_api::Registrar,
            _: &mod_api::RegistrationContext,
        ) {
            let kind = registrar.block_entity_type("probe").build();
            registrar
                .block_entity_part(&kind, Probe(self.0.clone()))
                .unwrap();
        }
    }

    /// Run `run` with the probe registered as `test:probe`.
    fn with_probe(seen: &Arc<Mutex<Vec<Seen>>>, run: impl FnOnce()) {
        // Bare `block_entity_type("probe")` resolves under the mod namespace `test:probe`.
        let mods: mod_api::Mods = vec![ModEntry::new("test", Box::new(Probe(seen.clone())))].into();
        mod_platform::testing::with_mods(mods.clone(), || {
            mod_platform::__private::part_tests::install_parts_fixture(&mods)
                .expect("the probe's part installs");
            mod_api::__private::resolve_block_entity_types(["test:probe"], |_| Some(()))
                .expect("the probe's block entity type resolves");
            mod_api::__private::resolve_parts(
                &Default::default(),
                &Default::default(),
                mod_api::__private::KnownIds {
                    block: &|_| false,
                    item: &|_| false,
                },
            )
            .expect("the probe's part resolves against the type");
            run();
        });
    }

    /// Dispatch `block_entity_update_tag` once for `level` from `host`.
    fn ask(host: &dyn mod_api::Host, level: LevelRef, pos: [i32; 3]) -> Option<Compound> {
        let row = ModBlockEntity::new("test:probe".into(), ModBlockEntityFields::default());
        let data = ResidentReadBlockEntity::stored(&row);
        let mut tag = None;
        NativeHookHost { host }.native_block_entity_update_tag(
            pos,
            mod_api::BlockEntityDataView::new(&data),
            level,
            &mut tag,
        );
        tag
    }

    /// Hook receives its own level and send-boundary read host while refusing other levels' times.
    #[test]
    fn the_update_tag_is_asked_with_its_own_level_and_its_send_boundary_host() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        with_probe(&seen, || {
            let nether = LevelRef::with_generation(WorldEpoch::new(9), DimensionKey::NETHER, 3);
            let host = ChunkSendHost::from_send_level(ModSendLevel {
                level: nether,
                game_time: 1234,
                day_time: 5678,
                tick_frozen: false,
                server_tick_deadline: None,
            });
            assert_eq!(host.level(), nether);

            let tag = ask(&host, nether, [4, 70, -2]);
            assert_eq!(
                tag,
                Some(Compound::from([(
                    "level".into(),
                    Tag::String("minecraft:the_nether".into())
                )]))
            );
            assert_eq!(
                *seen.lock().unwrap(),
                vec![Seen {
                    pos: [4, 70, -2],
                    level: nether,
                    dimension: "minecraft:the_nether",
                    game_time: Some(1_234),
                    day_time: Some(5_678),
                    frozen: Some(false),
                }]
            );

            // A different level handle refuses time reads on this boundary.
            let overworld =
                LevelRef::with_generation(WorldEpoch::new(9), DimensionKey::OVERWORLD, 0);
            ask(&host, overworld, [0, 64, 0]);
            assert_eq!(
                seen.lock().unwrap().last(),
                Some(&Seen {
                    pos: [0, 64, 0],
                    level: overworld,
                    dimension: "minecraft:overworld",
                    game_time: None,
                    day_time: None,
                    frozen: Some(false),
                })
            );
        });
    }

    /// Rebuilding the send boundary on a later pass hands the hook refreshed times and freeze state.
    #[test]
    fn a_later_pass_hands_the_hook_the_levels_new_time_and_freeze_state() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        with_probe(&seen, || {
            let nether = LevelRef::with_generation(WorldEpoch::new(9), DimensionKey::NETHER, 0);
            ask(
                &ChunkSendHost::from_send_level(ModSendLevel {
                    level: nether,
                    game_time: 20,
                    day_time: 21,
                    tick_frozen: false,
                    server_tick_deadline: None,
                }),
                nether,
                [0, 64, 0],
            );

            ask(
                &ChunkSendHost::from_send_level(ModSendLevel {
                    level: nether,
                    game_time: 4000,
                    day_time: 6000,
                    tick_frozen: true,
                    server_tick_deadline: None,
                }),
                nether,
                [0, 64, 0],
            );

            let seen = seen.lock().unwrap();
            assert_eq!(
                seen.iter()
                    .map(|seen| (seen.game_time, seen.day_time, seen.frozen))
                    .collect::<Vec<_>>(),
                vec![
                    (Some(20), Some(21), Some(false)),
                    (Some(4_000), Some(6_000), Some(true)),
                ]
            );
        });
    }

    /// Listeners encode item stacks via load-owned item keys through the send-boundary host.
    #[test]
    fn a_listener_encodes_an_item_stack_with_the_send_boundary_host() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mods: mod_api::Mods = vec![ModEntry::new("test", Box::new(Probe(seen.clone())))].into();
        mod_platform::testing::with_mods(mods.clone(), || {
            mod_platform::__private::part_tests::install_parts_fixture(&mods)
                .expect("the probe's part installs");
            mod_api::__private::resolve_items(["minecraft:stone"])
                .expect("the item table resolves");
            let nether = LevelRef::with_generation(WorldEpoch::new(3), DimensionKey::NETHER, 0);
            let host = ChunkSendHost::from_send_level(ModSendLevel {
                level: nether,
                game_time: 0,
                day_time: 0,
                tick_frozen: false,
                server_tick_deadline: None,
            });

            let stone = mod_api::Identifier::parse("minecraft:stone").unwrap();
            let key = host
                .item_key(&stone)
                .expect("the boundary resolves an item");
            assert_eq!(key.id(&host), Some("minecraft:stone"));
            assert_eq!(
                ItemStack::of(key).to_nbt(&host),
                Some(Compound::from([
                    ("id".into(), Tag::String("minecraft:stone".into())),
                    ("count".into(), Tag::Int(1)),
                ]))
            );
            assert_eq!(
                host.item_key(&mod_api::Identifier::parse("test:absent").unwrap()),
                None
            );
        });
    }

    /// `ChunkEncoder` builds `ChunkSendHost` on the stack only when a matching block entity dispatches.
    #[test]
    fn chunk_send_and_single_block_update_build_host_only_at_dispatch() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use sunrise_level::chunk::{Chunk, MIN_Y};
        use sunrise_level::containers::BlockEntity;
        use sunrise_level::fast_hash::FxHashMap;
        use sunrise_protocol::registry::Builtin;
        use sunrise_sim::block_entity_types::BlockEntityTypes;
        use sunrise_sim::lan::chunks::ChunkEncoder;

        static BUILT_HOSTS: AtomicUsize = AtomicUsize::new(0);
        BUILT_HOSTS.store(0, Ordering::SeqCst);

        let seen = Arc::new(Mutex::new(Vec::new()));
        with_probe(&seen, || {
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
            let states =
                ["minecraft:air", "test:probe"].map(|n| (Arc::<str>::from(n), false, None));
            let mut encoder = ChunkEncoder::with_types(
                states,
                &builtin,
                &[],
                &[],
                Some(&types),
                Default::default(),
            );
            encoder.mod_update_tag = Some(|pos, entity, boundary| {
                BUILT_HOSTS.fetch_add(1, Ordering::SeqCst);
                let data = ResidentReadBlockEntity::stored(entity);
                let host = ChunkSendHost::from_send_boundary(boundary);
                let mut tag = None;
                NativeHookHost { host: &host }.native_block_entity_update_tag(
                    pos,
                    mod_api::BlockEntityDataView::new(&data),
                    boundary.pass.level,
                    &mut tag,
                );
                tag
            });

            let nether = LevelRef::with_generation(WorldEpoch::new(11), DimensionKey::NETHER, 2);
            encoder.set_send_level(ModSendLevel {
                level: nether,
                game_time: 500,
                day_time: 900,
                tick_frozen: false,
                server_tick_deadline: None,
            });

            // Empty chunk never constructs `ChunkSendHost`.
            let empty_chunk = Chunk::empty(0, 0);
            let empty_entities: FxHashMap<(i32, i32, i32), BlockEntity> = FxHashMap::default();
            let empty_packet = encoder.encode(
                sunrise_level::chunk::LevelShape::OVERWORLD,
                &empty_chunk,
                &empty_entities,
            );
            assert!(empty_packet.chunk.block_entities.is_empty());
            assert_eq!(BUILT_HOSTS.load(Ordering::SeqCst), 0);
            assert!(seen.lock().unwrap().is_empty());

            // Chunk send dispatches with the pass's exact level and read host.
            let mut chunk = Chunk::empty(0, 0);
            let pos = (2, MIN_Y + 4, 5);
            chunk.set(pos.0, pos.1, pos.2, 1);
            let entity = ModBlockEntity::new("test:probe".into(), ModBlockEntityFields::default());
            let entities =
                FxHashMap::from_iter([(pos, BlockEntity::Mod(Box::new(entity.clone())))]);
            let infos = encoder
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
                Tag::Compound(Compound::from([(
                    "level".into(),
                    Tag::String("minecraft:the_nether".into())
                )]))
            );
            assert_eq!(BUILT_HOSTS.load(Ordering::SeqCst), 1);

            // Single-block update sees refreshed pass state and merges one-shot fields.
            encoder.set_send_level(ModSendLevel {
                level: nether,
                game_time: 700,
                day_time: 1_100,
                tick_frozen: true,
                server_tick_deadline: None,
            });
            entity.set_client_update_fields(Compound::from([("pulse".into(), Tag::Int(42))]));
            let changed = encoder.change_tag(pos, 1, &BlockEntity::Mod(Box::new(entity)));
            assert_eq!(
                changed,
                Some(Tag::Compound(Compound::from([
                    ("level".into(), Tag::String("minecraft:the_nether".into())),
                    ("pulse".into(), Tag::Int(42)),
                ])))
            );
            assert_eq!(BUILT_HOSTS.load(Ordering::SeqCst), 2);
            assert_eq!(
                *seen.lock().unwrap(),
                vec![
                    Seen {
                        pos: [pos.0, pos.1, pos.2],
                        level: nether,
                        dimension: "minecraft:the_nether",
                        game_time: Some(500),
                        day_time: Some(900),
                        frozen: Some(false),
                    },
                    Seen {
                        pos: [pos.0, pos.1, pos.2],
                        level: nether,
                        dimension: "minecraft:the_nether",
                        game_time: Some(700),
                        day_time: Some(1_100),
                        frozen: Some(true),
                    },
                ]
            );
        });
    }

    /// `ConfigHost` reads (`on`, `config_dir`, `server_has_time`, `instance_dir`, `setting*`) work without panicking or poisoning.
    #[test]
    fn config_host_reads_answer_authoritatively_without_panicking_or_poisoning() {
        #[derive(Debug, PartialEq)]
        struct ConfigSeen {
            self_on: bool,
            disabled_on: bool,
            runtime_off_on: bool,
            config_dir: PathBuf,
            has_time: bool,
            instance_dir_non_empty: bool,
            data_version: i32,
            setting_val: Result<SettingValue, SettingAccessError>,
            setting_bool: Result<bool, SettingAccessError>,
            setting_choice: Result<u32, SettingAccessError>,
            setting_f64: Result<f64, SettingAccessError>,
            setting_color: Result<u32, SettingAccessError>,
            is_loaded: bool,
            math_profile: mod_api::MathProfile,
        }

        struct GuardProbe {
            seen: Arc<Mutex<Vec<ConfigSeen>>>,
            key: Arc<Mutex<Option<SettingKey>>>,
        }
        #[mod_api::sunrise_part]
        impl mod_api::BlockPart for GuardProbe {}
        #[mod_api::sunrise_part]
        impl BlockEntityPart for GuardProbe {
            fn block_entity_update_tag(
                &self,
                host: &dyn mod_api::Host,
                _event: &mut BlockEntityUpdateTagEvent<'_>,
            ) -> Option<Compound> {
                if !host.on("test") {
                    return None;
                }
                let key = self.key.lock().unwrap().unwrap();
                let _ = host.mods();
                self.seen.lock().unwrap().push(ConfigSeen {
                    self_on: host.on("test"),
                    disabled_on: host.on("disabled_pack"),
                    runtime_off_on: host.on("sibling"),
                    config_dir: host.config_dir().to_path_buf(),
                    has_time: host.server_has_time(),
                    instance_dir_non_empty: !host.instance_dir().as_os_str().is_empty(),
                    data_version: host.server_data_version(),
                    setting_val: host.setting(key),
                    setting_bool: host.setting_bool(key),
                    setting_choice: host.setting_choice(key),
                    setting_f64: host.setting_f64(key),
                    setting_color: host.setting_color(key),
                    is_loaded: host.is_loaded("test"),
                    math_profile: host.math_profile(),
                });
                Some(Compound::from([("ok".into(), Tag::Byte(1))]))
            }
        }
        #[mod_api::__subscriptions]
        impl Hooks for GuardProbe {
            fn register(
                &self,
                registrar: &mut dyn mod_api::Registrar,
                _: &mod_api::RegistrationContext,
            ) {
                let setting = registrar
                    .register_setting(SettingSpec::toggle("flag", "test.flag", true))
                    .unwrap();
                *self.key.lock().unwrap() = Some(setting);
                let kind = registrar.block_entity_type("probe").build();
                registrar
                    .block_entity_part(
                        &kind,
                        GuardProbe {
                            seen: self.seen.clone(),
                            key: self.key.clone(),
                        },
                    )
                    .unwrap();
            }
        }

        struct Sibling;
        #[mod_api::__subscriptions]
        impl Hooks for Sibling {}

        let seen = Arc::new(Mutex::new(Vec::new()));
        let key = Arc::new(Mutex::new(None));
        let mods: mod_api::Mods = vec![
            ModEntry::new(
                "test",
                Box::new(GuardProbe {
                    seen: seen.clone(),
                    key: key.clone(),
                }),
            ),
            ModEntry::new("sibling", Box::new(Sibling)),
        ]
        .into();
        mod_platform::testing::with_mods(mods.clone(), || {
            mod_platform::__private::part_tests::install_parts_fixture(&mods)
                .expect("guard probe installs");
            mod_api::__private::resolve_block_entity_types(["test:probe"], |_| Some(()))
                .expect("probe type resolves");
            mod_api::__private::resolve_parts(
                &Default::default(),
                &Default::default(),
                mod_api::__private::KnownIds {
                    block: &|_| false,
                    item: &|_| false,
                },
            )
            .expect("probe part resolves");

            assert!(mod_api::__private::set_mod_enabled("sibling", false));
            let level = LevelRef::with_generation(WorldEpoch::new(5), DimensionKey::OVERWORLD, 0);
            let custom_dir: Arc<std::path::Path> = PathBuf::from("/tmp/sunrise-test-config").into();
            let shared_settings = SharedSettings::default();
            let config = ModSendConfig {
                dist: mod_api::Dist::DedicatedServer,
                config_dir: custom_dir.clone(),
                disabled_mods: vec!["disabled_pack".to_owned().into_boxed_str()].into(),
                settings: Some(Arc::new(SendSettingsLookup(shared_settings))),
            };
            let pass_expired = ModSendLevel {
                level,
                game_time: 10,
                day_time: 20,
                tick_frozen: false,
                server_tick_deadline: Some(Instant::now() - Duration::from_secs(1)),
            };
            let host = ChunkSendHost::from_send_boundary(ModSendBoundary {
                pass: pass_expired,
                config: Some(&config),
            });
            let first = ask(&host, level, [1, 64, 2]);
            assert_eq!(first, Some(Compound::from([("ok".into(), Tag::Byte(1))])));

            // Re-enabling sibling and dispatching standalone without config still runs without poisoning.
            assert!(mod_api::__private::set_mod_enabled("sibling", true));
            let standalone = ChunkSendHost::from_send_level(ModSendLevel {
                level,
                game_time: 11,
                day_time: 21,
                tick_frozen: false,
                server_tick_deadline: Some(Instant::now() + Duration::from_secs(60)),
            });
            let second = ask(&standalone, level, [1, 64, 2]);
            assert_eq!(second, Some(Compound::from([("ok".into(), Tag::Byte(1))])));

            let records = seen.lock().unwrap();
            assert_eq!(records.len(), 2);
            assert!(records[0].self_on);
            assert!(!records[0].disabled_on);
            assert!(!records[0].runtime_off_on);
            assert_eq!(
                records[0].config_dir,
                PathBuf::from("/tmp/sunrise-test-config")
            );
            assert!(!records[0].has_time);
            assert!(records[0].instance_dir_non_empty);
            assert_eq!(records[0].data_version, sunrise_core::version::DATA_VERSION);
            assert_eq!(records[0].setting_val, Ok(SettingValue::Toggle(true)));
            assert_eq!(records[0].setting_bool, Ok(true));
            assert_eq!(
                records[0].setting_choice,
                Err(SettingAccessError::WrongKind)
            );
            assert_eq!(records[0].setting_f64, Err(SettingAccessError::WrongKind));
            assert_eq!(records[0].setting_color, Err(SettingAccessError::WrongKind));
            assert_eq!(records[0].math_profile, crate::game::startup_math_profile());

            assert!(records[1].self_on);
            assert!(records[1].disabled_on);
            assert!(records[1].runtime_off_on);
            assert_eq!(
                records[1].config_dir,
                mod_api::__private::RegistrationData::resolved_config_dir().to_path_buf()
            );
            assert!(records[1].has_time);
            assert_eq!(records[1].setting_val, Err(SettingAccessError::Unavailable));
            assert_eq!(
                records[1].setting_bool,
                Err(SettingAccessError::Unavailable)
            );
        });
    }

    #[test]
    fn reads_that_need_a_live_registry_refuse_instead_of_panicking() {
        use mod_api::prelude::{BlockStatesHost, ItemsHost, KeysHost};
        let host = ChunkSendHost::from_send_level(ModSendLevel {
            level: LevelRef::new(
                mod_api::WorldEpoch::new(1),
                mod_api::DimensionKey::OVERWORLD,
            ),
            game_time: 0,
            day_time: 0,
            tick_frozen: false,
            server_tick_deadline: None,
        });
        assert_eq!(
            host.biome("minecraft:plains").err(),
            Some(mod_api::BiomeKeyError::Unavailable)
        );
        assert!(host.block_keys().is_empty());
        assert_eq!(host.block_state_id("minecraft:stone"), None);
        assert_eq!(
            host.item_from_json("{}").err(),
            Some(mod_api::ItemJsonError::Unavailable)
        );
        assert!(host.built_creative_tabs().is_err());
    }
}
