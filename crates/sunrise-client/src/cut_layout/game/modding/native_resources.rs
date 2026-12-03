#![cfg(test)]
use mod_api::Identifier;
use mod_api::PackType;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::Host;
    use std::collections::BTreeMap;
    use std::io::Read as _;
    use sunrise_assets::resource_source::{Resource, ResourceSource};
    use sunrise_gameplay_common::game::native_resources::NativeResourceReads as _;

    fn read(host: &dyn Host, pack_type: PackType, name: &str) -> Option<Vec<u8>> {
        let mut reader = host
            .open_resource(pack_type, &Identifier::parse(name).unwrap())
            .unwrap()?;
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        Some(bytes)
    }

    fn id(value: &str) -> Identifier {
        Identifier::parse(value).unwrap()
    }

    /// Contributes one pack file through the `data_pack_files` hook.
    struct Contributor;
    #[mod_api::__subscriptions]
    impl mod_api::Hooks for Contributor {
        fn data_pack_files(
            &self,
            _: &mut dyn mod_api::ServerHost,
            event: &mut mod_api::DataPackFilesEvent<'_>,
        ) {
            event.files.push((
                "machines/data_probe:widget".into(),
                br#"{"from":"mod"}"#.to_vec(),
            ));
        }
    }

    #[test]
    #[ignore = "daily"]
    fn server_resource_uses_the_higher_of_two_selected_world_packs() {
        sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
            let scratch = tempfile::tempdir().unwrap();
            game.server.world_root = scratch.path().to_owned();
            for (name, bytes) in [("low", "low"), ("high", "high")] {
                let pack = game.server.world_root.join("datapacks").join(name);
                std::fs::create_dir_all(pack.join("data/demo/value")).unwrap();
                std::fs::write(
                    pack.join("pack.mcmeta"),
                    r#"{"pack":{"description":"test","pack_format":121,"min_format":[121,0],"max_format":[121,0]}}"#,
                )
                .unwrap();
                std::fs::write(pack.join("data/demo/value/order.json"), bytes).unwrap();
            }
            game.build_registries();
            game.set_allow_commands(true);
            assert!(game.run_command("reload"));
            assert!(game.run_command("datapack disable \"file/high\""));
            assert!(game.run_command("datapack disable \"file/low\""));
            assert!(game.run_command("datapack enable \"file/low\" first"));
            assert!(game.run_command("datapack enable \"file/high\" last"));
            assert_eq!(
                read(game, PackType::ServerData, "demo:value/order.json").as_deref(),
                Some(b"high".as_slice())
            );
            assert!(game.run_command("datapack disable \"file/low\""));
            assert!(game.run_command("datapack enable \"file/low\" last"));
            assert_eq!(
                read(game, PackType::ServerData, "demo:value/order.json").as_deref(),
                Some(b"low".as_slice())
            );
        });
    }

    #[test]
    #[ignore = "daily"]
    fn server_data_reads_vanilla_files_and_refuses_missing_ones() {
        sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
            // Before the logical server publishes its first merged `DataPacks` view,
            // `PackType::ServerData` is unavailable rather than falling back to raw layers.
            assert_eq!(
                read(
                    game,
                    PackType::ServerData,
                    "minecraft:enchantment/sharpness.json"
                ),
                None
            );
            assert!(
                game.resource_stack(
                    PackType::ServerData,
                    &id("minecraft:enchantment/sharpness.json")
                )
                .is_empty()
            );
            assert!(
                game.list_resources(PackType::ServerData, "enchantment", ".json")
                    .is_empty()
            );

            let scratch = tempfile::tempdir().unwrap();
            game.server.world_root = scratch.path().to_owned();
            game.build_registries();
            game.reload_datapacks(false, &[]).unwrap();

            let bytes = read(
                game,
                PackType::ServerData,
                "minecraft:enchantment/sharpness.json",
            )
            .expect("the game's own data pack holds sharpness");
            assert!(bytes.starts_with(b"{"));
            assert!(
                read(
                    game,
                    PackType::ServerData,
                    "minecraft:enchantment/not_a_real_enchantment.json"
                )
                .is_none()
            );
            // A server has no selected client asset stack to read.
            assert!(
                read(
                    game,
                    PackType::ClientResources,
                    "minecraft:models/block/stone.json"
                )
                .is_none()
            );
        });
    }

    #[test]
    #[ignore = "daily"]
    fn server_data_reads_mod_content_and_lets_it_override_the_game() {
        sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
            let scratch = tempfile::tempdir().unwrap();
            game.server.world_root = scratch.path().to_owned();
            game.build_registries();
            game.reload_datapacks(false, &[]).unwrap();
            let vanilla = read(
                game,
                PackType::ServerData,
                "minecraft:enchantment/sharpness.json",
            )
            .expect("the game's own data pack holds sharpness");
            let mut modified: serde_json::Value = serde_json::from_slice(&vanilla).unwrap();
            modified["max_level"] = serde_json::json!(6);
            let modified_bytes = serde_json::to_vec(&modified).unwrap();
            game.pack.data_changes = ResourceSource::indexed(BTreeMap::from([
                (
                    "data/demo/machines/furnace.json".to_owned(),
                    Resource::bytes(b"{\"mod\":true}".to_vec()),
                ),
                (
                    "data/minecraft/enchantment/sharpness.json".to_owned(),
                    Resource::bytes(modified_bytes.clone()),
                ),
            ]));
            // Unpublished edits to raw `data_changes` are invisible until a reload publishes them.
            assert_eq!(
                read(game, PackType::ServerData, "demo:machines/furnace.json"),
                None
            );
            assert_eq!(
                read(
                    game,
                    PackType::ServerData,
                    "minecraft:enchantment/sharpness.json"
                )
                .as_deref(),
                Some(vanilla.as_slice())
            );
            game.reload_datapacks(true, &[]).unwrap();
            // A mod's own data file resolves through its content layer.
            assert_eq!(
                read(game, PackType::ServerData, "demo:machines/furnace.json").as_deref(),
                Some(b"{\"mod\":true}".as_slice())
            );
            // A later layer in the stack overrides the game's own data.
            assert_eq!(
                read(
                    game,
                    PackType::ServerData,
                    "minecraft:enchantment/sharpness.json"
                )
                .as_deref(),
                Some(modified_bytes.as_slice())
            );
            assert_ne!(vanilla, modified_bytes);
        });
    }

    /// `getResourceStack` gives each copy lowest first, and `listResources` the names under a
    /// folder of every namespace with the suffix, path first, without metadata files.
    #[cfg(feature = "client")]
    #[test]
    #[ignore = "daily"]
    fn resource_stacks_and_listings_cover_every_pack_and_namespace() {
        let name = "cut_layout::game::native_resources::tests::resource_stacks_and_listings_cover_every_pack_and_namespace";
        let flag = "SUNRISE_RESOURCE_STACK_CASE";
        if sunrise_gameplay::game::native_entity_refs::tests::run_fresh_cases(
            name,
            flag,
            &["server", "client"],
        ) {
            return;
        }
        let files = |top: &str| -> BTreeMap<String, Resource> {
            [
                ("demo/machines/a.json", "a"),
                ("demo/machines/a.json.mcmeta", "meta"),
                ("demo/machines/sub/b.json", "b"),
                ("demo/machines/e.txt", "e"),
                ("demo/other/d.json", "d"),
                ("other/machines/c.json", "c"),
            ]
            .into_iter()
            .map(|(path, bytes)| (format!("{top}/{path}"), Resource::bytes(bytes.into())))
            .collect()
        };
        let listed = [
            id("demo:machines/a.json"),
            id("other:machines/c.json"),
            id("demo:machines/sub/b.json"),
        ];
        match std::env::var(flag).unwrap().as_str() {
            "server" => sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
                let sharpness = id("minecraft:enchantment/sharpness.json");
                let scratch = tempfile::tempdir().unwrap();
                game.server.world_root = scratch.path().to_owned();
                game.build_registries();
                // Before the first publish, `ServerData` stack and listing are empty.
                assert!(
                    game.resource_stack(PackType::ServerData, &sharpness)
                        .is_empty()
                );
                assert!(
                    game.list_resources(PackType::ServerData, "enchantment", ".json")
                        .is_empty()
                );
                game.reload_datapacks(false, &[]).unwrap();
                let vanilla = read(
                    game,
                    PackType::ServerData,
                    "minecraft:enchantment/sharpness.json",
                )
                .unwrap();
                let mut modified: serde_json::Value = serde_json::from_slice(&vanilla).unwrap();
                modified["max_level"] = serde_json::json!(6);
                let modified_bytes = serde_json::to_vec(&modified).unwrap();
                let mut changes = files("data");
                changes.insert(
                    "data/minecraft/enchantment/sharpness.json".to_owned(),
                    Resource::bytes(modified_bytes.clone()),
                );
                game.pack.data_changes = ResourceSource::indexed(changes);
                game.reload_datapacks(true, &[]).unwrap();
                assert_eq!(
                    game.resource_stack(PackType::ServerData, &sharpness),
                    [vanilla, modified_bytes]
                );
                assert_eq!(
                    game.resource_stack(PackType::ServerData, &id("demo:machines/none.json")),
                    Vec::<Vec<u8>>::new()
                );
                assert_eq!(
                    game.list_resources(PackType::ServerData, "machines", ".json"),
                    listed
                );
                assert!(
                    game.list_resources(PackType::ServerData, "../machines", "")
                        .is_empty()
                );
                // A server has no client resource stack.
                assert!(
                    game.resource_stack(PackType::ClientResources, &listed[0])
                        .is_empty()
                );
                assert!(
                    game.list_resources(PackType::ClientResources, "", "")
                        .is_empty()
                );
            }),
            "client" => {
                crate::game::server_side::native_entity_refs::tests::with_client_game(|game| {
                    let mut index = files("assets");
                    let model = "assets/demo/models/gem.json".to_owned();
                    let copies = vec![
                        Resource::bytes(b"low".to_vec()),
                        Resource::bytes(b"high".to_vec()),
                    ];
                    index.insert(model.clone(), copies[1].clone());
                    game.pack.source = ResourceSource::indexed_with_layers(
                        index,
                        BTreeMap::from([(model, copies)]),
                        None,
                    );
                    // Even when raw data layers are populated on a client, `ServerData` has no
                    // published server stack and never falls back to raw layers.
                    game.pack.data_changes = ResourceSource::indexed(files("data"));
                    assert_eq!(
                        game.resource_stack(PackType::ClientResources, &id("demo:models/gem.json")),
                        [b"low".to_vec(), b"high".to_vec()]
                    );
                    assert_eq!(
                        game.list_resources(PackType::ClientResources, "machines", ".json"),
                        listed
                    );
                    assert_eq!(
                        read(
                            game,
                            PackType::ServerData,
                            "minecraft:enchantment/sharpness.json"
                        ),
                        None
                    );
                    assert_eq!(
                        read(game, PackType::ServerData, "demo:machines/a.json"),
                        None
                    );
                    assert!(
                        game.resource_stack(
                            PackType::ServerData,
                            &id("minecraft:enchantment/sharpness.json")
                        )
                        .is_empty()
                    );
                    assert!(
                        game.resource_stack(PackType::ServerData, &id("demo:machines/a.json"))
                            .is_empty()
                    );
                    assert!(
                        game.list_resources(PackType::ServerData, "machines", ".json")
                            .is_empty()
                    );
                    assert!(game.list_resources(PackType::ServerData, "", "").is_empty());
                })
            }
            case => unreachable!("{case}"),
        }
    }

    #[cfg(feature = "client")]
    #[test]
    #[ignore = "daily"]
    fn client_assets_read_the_winning_pack_file() {
        crate::game::server_side::native_entity_refs::tests::with_client_game(|game| {
            let bytes = read(
                game,
                PackType::ClientResources,
                "minecraft:models/block/stone.json",
            )
            .expect("the vanilla asset pack holds stone's model");
            assert!(bytes.starts_with(b"{"));
            assert!(
                read(
                    game,
                    PackType::ClientResources,
                    "minecraft:models/block/not_a_real_model.json"
                )
                .is_none()
            );
            // A client has no published server-data view and never reads raw data layers.
            assert!(
                read(
                    game,
                    PackType::ServerData,
                    "minecraft:enchantment/sharpness.json"
                )
                .is_none()
            );
        });
    }

    /// A higher world pack's `pack.mcmeta` `filter` hides a lower pack's file from
    /// `open_resource`, `resource_stack` and `list_resources`, while the filtering pack's own
    /// copy of a filtered path is the only one left.
    #[test]
    #[ignore = "daily"]
    fn server_data_reads_honor_a_higher_packs_filter() {
        sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
            let scratch = tempfile::tempdir().unwrap();
            game.server.world_root = scratch.path().to_owned();
            let low = scratch.path().join("datapacks/a_low");
            let high = scratch.path().join("datapacks/b_high");
            for (pack, files, meta) in [
                (
                    &low,
                    [
                        ("data/demo/value/hidden.json", "low hidden"),
                        ("data/demo/value/kept.json", "low kept"),
                        ("data/demo/value/shadow.json", "low shadow"),
                    ]
                    .as_slice(),
                    r#"{"pack":{"description":"low","pack_format":121,"min_format":[121,0],"max_format":[121,0]}}"#,
                ),
                (
                    &high,
                    [
                        ("data/demo/value/own.json", "high own"),
                        ("data/demo/value/shadow.json", "high shadow"),
                    ]
                    .as_slice(),
                    r#"{"pack":{"description":"high","pack_format":121,"min_format":[121,0],"max_format":[121,0]},"filter":{"block":[{"namespace":"^demo$","path":"^value/(hidden|shadow)[.]json$"}]}}"#,
                ),
            ] {
                for (name, text) in files {
                    let path = pack.join(name);
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(path, text).unwrap();
                }
                std::fs::write(pack.join("pack.mcmeta"), meta).unwrap();
            }
            game.build_registries();
            game.set_allow_commands(true);
            // Before the first publish, even files present in raw/world layers are unavailable.
            assert_eq!(
                read(game, PackType::ServerData, "demo:value/kept.json"),
                None
            );
            assert!(
                game.resource_stack(PackType::ServerData, &id("demo:value/kept.json"))
                    .is_empty()
            );
            assert!(
                game.list_resources(PackType::ServerData, "value", ".json")
                    .is_empty()
            );
            assert!(game.run_command("reload"));
            // The filter hides the lower copy; the higher pack's own copy survives.
            assert_eq!(
                read(game, PackType::ServerData, "demo:value/hidden.json"),
                None
            );
            assert_eq!(
                read(game, PackType::ServerData, "demo:value/shadow.json").as_deref(),
                Some(b"high shadow".as_slice())
            );
            assert_eq!(
                read(game, PackType::ServerData, "demo:value/kept.json").as_deref(),
                Some(b"low kept".as_slice())
            );
            assert_eq!(
                read(game, PackType::ServerData, "demo:value/own.json").as_deref(),
                Some(b"high own".as_slice())
            );
            assert!(
                game.resource_stack(PackType::ServerData, &id("demo:value/hidden.json"))
                    .is_empty()
            );
            assert_eq!(
                game.resource_stack(PackType::ServerData, &id("demo:value/shadow.json")),
                [b"high shadow".to_vec()]
            );
            assert_eq!(
                game.resource_stack(PackType::ServerData, &id("demo:value/kept.json")),
                [b"low kept".to_vec()]
            );
            assert_eq!(
                game.list_resources(PackType::ServerData, "value", ".json"),
                [
                    id("demo:value/kept.json"),
                    id("demo:value/own.json"),
                    id("demo:value/shadow.json"),
                ]
            );
        });
    }

    /// A native mod's `DataPackFiles` contribution is a layer of the server's merged view, so
    /// `open_resource`, `resource_stack` and `list_resources` all see it.
    #[test]
    #[ignore = "daily"]
    fn server_data_reads_see_a_contributed_data_pack_file() {
        let name = "cut_layout::game::native_resources::tests::server_data_reads_see_a_contributed_data_pack_file";
        let flag = "SUNRISE_DATA_PACK_CONTRIBUTION_CASE";
        if sunrise_gameplay::game::native_entity_refs::tests::run_fresh_cases(
            name,
            flag,
            &["contributed"],
        ) {
            return;
        }
        mod_platform::testing::with_mods(
            vec![mod_api::ModEntry::new("data_probe", Box::new(Contributor))].into(),
            || {
                sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
                    let scratch = tempfile::tempdir().unwrap();
                    game.server.world_root = scratch.path().to_owned();
                    game.build_registries();
                    game.reload_datapacks(false, &[]).unwrap();
                    assert_eq!(
                        read(
                            game,
                            PackType::ServerData,
                            "data_probe:machines/widget.json"
                        )
                        .as_deref(),
                        Some(br#"{"from":"mod"}"#.as_slice())
                    );
                    assert_eq!(
                        game.resource_stack(
                            PackType::ServerData,
                            &id("data_probe:machines/widget.json")
                        ),
                        [br#"{"from":"mod"}"#.to_vec()]
                    );
                    assert_eq!(
                        game.list_resources(PackType::ServerData, "machines", ".json"),
                        [id("data_probe:machines/widget.json")]
                    );
                });
            },
        );
    }

    /// Exercises `PackType::ServerData` availability across the full logical-server lifecycle:
    /// absent before first publish (including during initial `add_server_reload_listeners` and
    /// `data_pack_files`), reading the published merged view after first publish, retaining the
    /// previous generation during reload preparation and on failed reload, switching to the new
    /// generation by `tags_updated`, and returning to absent after world close.
    #[test]
    #[ignore = "daily"]
    fn server_data_lifecycle_before_publish_across_reload_and_after_close() {
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
        use std::sync::{Arc, Mutex};

        let name = "cut_layout::game::native_resources::tests::server_data_lifecycle_before_publish_across_reload_and_after_close";
        let flag = "SUNRISE_SERVER_DATA_LIFECYCLE_CASE";
        if sunrise_gameplay::game::native_entity_refs::tests::run_fresh_cases(
            name,
            flag,
            &["lifecycle"],
        ) {
            return;
        }

        type Snapshot = (&'static str, Option<Vec<u8>>, usize, usize);

        fn read_from(
            resources: &dyn mod_api::prelude::ResourcesHost,
            name: &str,
        ) -> Option<Vec<u8>> {
            let mut reader = resources
                .open_resource(PackType::ServerData, &id(name))
                .unwrap()?;
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).unwrap();
            Some(bytes)
        }

        struct FailPrepare;
        impl mod_api::ServerReloadListener for FailPrepare {
            fn prepare(
                &self,
                _: &mod_api::ServerReloadContext,
            ) -> Result<Box<dyn FnOnce() + Send + 'static>, mod_api::ReloadResourceError>
            {
                Err(mod_api::ReloadResourceError::new(
                    id("lifecycle:fail"),
                    std::io::Error::other("forced reload failure"),
                ))
            }
        }

        struct LifecycleProbe {
            generation: Arc<AtomicU32>,
            fail_prepare: Arc<AtomicBool>,
            events: Arc<Mutex<Vec<Snapshot>>>,
        }

        impl LifecycleProbe {
            fn record(&self, phase: &'static str, resources: &dyn mod_api::prelude::ResourcesHost) {
                let widget = read_from(resources, "lifecycle:machines/widget.json");
                let sharpness_stack = resources
                    .resource_stack(
                        PackType::ServerData,
                        &id("minecraft:enchantment/sharpness.json"),
                    )
                    .len();
                let listed = resources
                    .list_resources(PackType::ServerData, "machines", ".json")
                    .len();
                self.events
                    .lock()
                    .unwrap()
                    .push((phase, widget, sharpness_stack, listed));
            }
        }

        #[mod_api::__subscriptions]
        impl mod_api::Hooks for LifecycleProbe {
            fn add_server_reload_listeners(
                &self,
                context: &dyn mod_api::ReloadContext,
                event: &mut mod_api::AddServerReloadListenersEvent<'_>,
            ) {
                self.record("add_listeners", context);
                if self.fail_prepare.load(Ordering::SeqCst) {
                    event
                        .listeners
                        .add_listener(
                            id("lifecycle:fail"),
                            mod_api::FileToIdConverter::json("machines").unwrap(),
                            Arc::new(FailPrepare),
                        )
                        .unwrap();
                }
            }

            fn data_pack_files(
                &self,
                host: &mut dyn mod_api::ServerHost,
                event: &mut mod_api::DataPackFilesEvent<'_>,
            ) {
                self.record("data_pack_files", host);
                let generation = self.generation.load(Ordering::SeqCst);
                event.files.push((
                    "machines/lifecycle:widget".into(),
                    format!(r#"{{"gen":{generation}}}"#).into_bytes(),
                ));
            }

            fn tags_updated(
                &self,
                context: &dyn mod_api::ReloadContext,
                event: &mut mod_api::TagsUpdatedEvent,
            ) {
                if matches!(
                    event.cause,
                    mod_api::TagsUpdateCause::ServerDataLoad { reload: true }
                ) {
                    self.record("tags_updated", context);
                }
            }
        }

        let generation = Arc::new(AtomicU32::new(1));
        let fail_prepare = Arc::new(AtomicBool::new(false));
        let events: Arc<Mutex<Vec<Snapshot>>> = Arc::new(Mutex::new(Vec::new()));
        let probe = LifecycleProbe {
            generation: Arc::clone(&generation),
            fail_prepare: Arc::clone(&fail_prepare),
            events: Arc::clone(&events),
        };

        mod_platform::testing::with_mods(
            vec![mod_api::ModEntry::new("lifecycle", Box::new(probe))].into(),
            || {
                sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
                    let scratch = tempfile::tempdir().unwrap();
                    game.server.world_root = scratch.path().to_owned();
                    game.pack.data_changes = ResourceSource::indexed(BTreeMap::from([(
                        "data/demo/machines/raw.json".to_owned(),
                        Resource::bytes(br#"{"raw":true}"#.to_vec()),
                    )]));
                    game.build_registries();

                    let sharpness = id("minecraft:enchantment/sharpness.json");
                    // 1. Before first publish: raw layers are never exposed.
                    assert_eq!(
                        read(
                            game,
                            PackType::ServerData,
                            "minecraft:enchantment/sharpness.json"
                        ),
                        None
                    );
                    assert_eq!(
                        read(game, PackType::ServerData, "demo:machines/raw.json"),
                        None
                    );
                    assert!(
                        game.resource_stack(PackType::ServerData, &sharpness)
                            .is_empty()
                    );
                    assert!(
                        game.list_resources(PackType::ServerData, "machines", ".json")
                            .is_empty()
                    );

                    // 2. First publish: hooks before publish see absent; reads after see gen 1.
                    game.reload_datapacks(false, &[]).unwrap();
                    assert_eq!(
                        std::mem::take(&mut *events.lock().unwrap()),
                        vec![
                            ("add_listeners", None, 0, 0),
                            ("data_pack_files", None, 0, 0),
                        ]
                    );
                    assert_eq!(
                        read(game, PackType::ServerData, "lifecycle:machines/widget.json")
                            .as_deref(),
                        Some(br#"{"gen":1}"#.as_slice())
                    );
                    assert_eq!(
                        read(game, PackType::ServerData, "demo:machines/raw.json").as_deref(),
                        Some(br#"{"raw":true}"#.as_slice())
                    );
                    assert_eq!(
                        game.resource_stack(PackType::ServerData, &sharpness).len(),
                        1
                    );
                    assert_eq!(
                        game.list_resources(PackType::ServerData, "machines", ".json"),
                        [
                            id("demo:machines/raw.json"),
                            id("lifecycle:machines/widget.json"),
                        ]
                    );

                    // 3. Failed reload keeps generation 1 intact.
                    generation.store(2, Ordering::SeqCst);
                    fail_prepare.store(true, Ordering::SeqCst);
                    assert!(game.reload_datapacks(true, &[]).is_err());
                    assert_eq!(
                        std::mem::take(&mut *events.lock().unwrap()),
                        vec![("add_listeners", Some(br#"{"gen":1}"#.to_vec()), 1, 2)]
                    );
                    assert_eq!(
                        read(game, PackType::ServerData, "lifecycle:machines/widget.json")
                            .as_deref(),
                        Some(br#"{"gen":1}"#.as_slice())
                    );

                    // 4. Successful reload keeps generation 1 during prepare and switches to
                    //    generation 2 once published (observed by `tags_updated` and after).
                    fail_prepare.store(false, Ordering::SeqCst);
                    game.reload_datapacks(true, &[]).unwrap();
                    assert_eq!(
                        std::mem::take(&mut *events.lock().unwrap()),
                        vec![
                            ("add_listeners", Some(br#"{"gen":1}"#.to_vec()), 1, 2),
                            ("data_pack_files", Some(br#"{"gen":1}"#.to_vec()), 1, 2),
                            ("tags_updated", Some(br#"{"gen":2}"#.to_vec()), 1, 2),
                        ]
                    );
                    assert_eq!(
                        read(game, PackType::ServerData, "lifecycle:machines/widget.json")
                            .as_deref(),
                        Some(br#"{"gen":2}"#.as_slice())
                    );

                    // 5. After world close, `ServerData` returns to absent (no raw fallback).
                    game.finish_close_world_server();
                    assert_eq!(
                        read(game, PackType::ServerData, "lifecycle:machines/widget.json"),
                        None
                    );
                    assert_eq!(
                        read(game, PackType::ServerData, "demo:machines/raw.json"),
                        None
                    );
                    assert_eq!(
                        read(
                            game,
                            PackType::ServerData,
                            "minecraft:enchantment/sharpness.json"
                        ),
                        None
                    );
                    assert!(
                        game.resource_stack(PackType::ServerData, &sharpness)
                            .is_empty()
                    );
                    assert!(
                        game.list_resources(PackType::ServerData, "machines", ".json")
                            .is_empty()
                    );
                });
            },
        );
    }
}
