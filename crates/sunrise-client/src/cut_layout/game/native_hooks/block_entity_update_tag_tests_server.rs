//! `block_entity_update_tag`: zero upfront allocation on send passes (both non-LAN and
//! subscribed LAN without matching block entities), and end-to-end `ServerGame` dispatch on
//! chunk send and single-block update with the exact `LevelRef` and working read host.
#![cfg(test)]

#[cfg(test)]
pub(crate) mod tests {
    use mod_api::{
        BlockEntityPart, BlockEntityUpdateTagEvent, DimensionKey, Hooks, ItemStack, LevelRef,
        ModEntry,
    };
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use sunrise_core::nbt::{Compound, Tag};
    use sunrise_gameplay::game::native_entity_refs::tests::with_game;
    use sunrise_gameplay::game::server_side::view_pass::tests::host_a_viewer;
    use sunrise_gameplay_common::game::Dim;
    use sunrise_level::chunk::Chunk;
    use sunrise_level::containers::{BlockEntity, ModBlockEntity, ModBlockEntityFields};
    use sunrise_protocol::registry::Builtin;
    use sunrise_sim::block_entity_types::BlockEntityTypes;
    use sunrise_sim::lan::chunks::{ChunkEncoder, ModSendLevel};

    #[derive(Debug, PartialEq)]
    struct Seen {
        pos: [i32; 3],
        level: LevelRef,
        dimension: &'static str,
        in_place: bool,
        game_time: Option<i64>,
        day_time: Option<i64>,
        frozen: Option<bool>,
        stone_nbt: Option<Compound>,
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
            let stone_nbt = mod_api::Identifier::parse("minecraft:stone")
                .ok()
                .and_then(|id| host.item_key(&id))
                .and_then(|key| ItemStack::of(key).to_nbt(host));
            self.0.lock().unwrap().push(Seen {
                pos: event.pos,
                level: event.level,
                dimension: event.level.dimension_id(),
                in_place: event.level.in_place(host),
                game_time: event.level.game_time(host),
                day_time: event.level.day_time(host),
                frozen: host.tick_rate_is_frozen(),
                stone_nbt,
            });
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

    /// A subscribed `ServerGame` allocates nothing when no LAN host exists and nothing upfront
    /// when refreshing the encoder's send level before a pass; when a matching mod block entity
    /// is encoded on chunk send or single-block update, the hook receives the exact `LevelRef`
    /// and a working read host.
    #[test]
    #[ignore = "daily"]
    fn subscribed_send_pass_skips_non_lan_allocates_nothing_and_dispatches_chunk_and_block_updates()
    {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mods: mod_api::Mods = vec![ModEntry::new("test", Box::new(Probe(seen.clone())))].into();
        mod_platform::testing::with_mods(mods.clone(), || {
            with_game(|game| {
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
                        game.sync_encoder_send_level();
                    });
                    assert_eq!(sync_allocs, 0, "non-LAN sync_encoder_send_level allocated");
                    let (_, drain_allocs) = sunrise_threads::allocation_count::measure(|| {
                        game.tick_lan_packets();
                    });
                    assert_eq!(drain_allocs, 0, "non-LAN tick_lan_packets allocated");
                }
                #[cfg(any(feature = "system-allocator", feature = "alloc-census"))]
                {
                    game.sync_encoder_send_level();
                    game.tick_lan_packets();
                }
                assert!(seen.lock().unwrap().is_empty());

                // 2. With a LAN host and a subscribed listener, refreshing the encoder's send
                // level performs zero heap allocations and invokes no hook when no matching
                // block entity is encoded.
                let _rx = host_a_viewer(game);
                game.world.game_time = 321;
                game.world.day_time = 654;
                game.clock.set_frozen(false);
                #[cfg(not(any(feature = "system-allocator", feature = "alloc-census")))]
                {
                    let (_, sync_allocs) = sunrise_threads::allocation_count::measure(|| {
                        game.sync_encoder_send_level();
                    });
                    assert_eq!(
                        sync_allocs, 0,
                        "subscribed LAN sync_encoder_send_level must not allocate"
                    );
                }
                #[cfg(any(feature = "system-allocator", feature = "alloc-census"))]
                game.sync_encoder_send_level();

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
                    })
                );
                assert!(seen.lock().unwrap().is_empty());

                // 3. Keep the production `mod_update_tag` wired by `lan_host` (`api_block_entity_update_tag`)
                // on a test encoder that declares `test:probe`, and verify both chunk send and
                // single-block update across dimensions.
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
                let states =
                    ["minecraft:air", "test:probe"].map(|n| (Arc::<str>::from(n), false, None));
                let mut test_encoder = ChunkEncoder::with_types(
                    states,
                    &builtin,
                    &[],
                    &[],
                    Some(&types),
                    Default::default(),
                );
                test_encoder.mod_update_tag = Some(prod_callback);
                game.server.lan.as_mut().unwrap().hub.encoder = test_encoder;
                game.sync_encoder_send_level();

                // Empty chunk: no dispatch even with the production callback wired.
                let empty_chunk = Chunk::empty(0, 0);
                let empty_entities: HashMap<(i32, i32, i32), BlockEntity> = HashMap::new();
                assert!(
                    game.server
                        .lan
                        .as_ref()
                        .unwrap()
                        .hub
                        .encoder
                        .encode(&empty_chunk, &empty_entities)
                        .chunk
                        .block_entities
                        .is_empty()
                );
                assert!(seen.lock().unwrap().is_empty());

                // Chunk send in Overworld: hook gets exact Overworld LevelRef and working read host.
                let pos = (1, 64, 3);
                let mut chunk = Chunk::empty(0, 0);
                chunk.set(pos.0, pos.1, pos.2, 1);
                let entity =
                    ModBlockEntity::new("test:probe".into(), ModBlockEntityFields::default());
                let entities = HashMap::from([(pos, BlockEntity::Mod(Box::new(entity.clone())))]);
                let infos = game
                    .server
                    .lan
                    .as_ref()
                    .unwrap()
                    .hub
                    .encoder
                    .encode(&chunk, &entities)
                    .chunk
                    .block_entities;
                assert_eq!(infos.len(), 1);
                assert_eq!(
                    infos[0].tag,
                    Tag::Compound(Compound::from([(
                        "level".into(),
                        Tag::String("minecraft:overworld".into())
                    )]))
                );

                // Single-block update after entering Nether, advancing time, and freezing the clock.
                game.enter_level(Dim::Nether).unwrap();
                game.world.game_time = 900;
                game.world.day_time = 1_200;
                game.clock.set_frozen(true);
                #[cfg(not(any(feature = "system-allocator", feature = "alloc-census")))]
                {
                    let (_, sync_allocs) = sunrise_threads::allocation_count::measure(|| {
                        game.sync_encoder_send_level();
                    });
                    assert_eq!(
                        sync_allocs, 0,
                        "Nether sync_encoder_send_level must not allocate"
                    );
                }
                #[cfg(any(feature = "system-allocator", feature = "alloc-census"))]
                game.sync_encoder_send_level();

                let nether = game.level_ref(epoch, DimensionKey::NETHER);
                entity.set_client_update_fields(Compound::from([("pulse".into(), Tag::Int(9))]));
                let changed = game.server.lan.as_ref().unwrap().hub.encoder.change_tag(
                    pos,
                    1,
                    &BlockEntity::Mod(Box::new(entity)),
                );
                assert_eq!(
                    changed,
                    Some(Tag::Compound(Compound::from([
                        ("level".into(), Tag::String("minecraft:the_nether".into())),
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
                            in_place: true,
                            game_time: Some(321),
                            day_time: Some(654),
                            frozen: Some(false),
                            stone_nbt: expected_stone.clone(),
                        },
                        Seen {
                            pos: [pos.0, pos.1, pos.2],
                            level: nether,
                            dimension: "minecraft:the_nether",
                            in_place: true,
                            game_time: Some(900),
                            day_time: Some(1_200),
                            frozen: Some(true),
                            stone_nbt: expected_stone,
                        },
                    ]
                );
            });
        });
    }
}
