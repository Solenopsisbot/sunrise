//! `block_entity_update_tag`: the block entity's level and the send boundary's read host.
#![cfg(test)]

#[cfg(test)]
mod tests {
    use crate::game::native_hooks::block_entity_update_tag::ChunkSendHost;
    use crate::game::native_hooks::{NativeHookHost, ResidentReadBlockEntity};
    use mod_api::prelude::ItemsHost as _;
    use mod_api::{
        BlockEntityPart, BlockEntityUpdateTagEvent, DimensionKey, Hooks, ItemStack, LevelRef,
        ModEntry, WorldEpoch,
    };
    use std::sync::{Arc, Mutex};
    use sunrise_core::nbt::{Compound, Tag};
    use sunrise_level::containers::{ModBlockEntity, ModBlockEntityFields};
    use sunrise_level::world::World;

    /// What a listener read of the level it was given.
    #[derive(Debug, PartialEq)]
    struct Seen {
        pos: [i32; 3],
        level: LevelRef,
        dimension: &'static str,
        in_place: bool,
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
                in_place: event.level.in_place(host),
                game_time: event.level.game_time(host),
                day_time: event.level.day_time(host),
                frozen: host.tick_rate_is_frozen(),
            });
            // The tag a client gets carries the level it was built for.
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

    /// Run `run` with the probe registered as `test:probe`, the only block entity type.
    fn with_probe(seen: &Arc<Mutex<Vec<Seen>>>, run: impl FnOnce()) {
        // The mod's namespace owns the type: bare `block_entity_type("probe")` is `test:probe`.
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

    /// Ask the hook once for `level` from `host`, as a chunk send does.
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

    /// The hook is asked with the level the block entity is in, and its read-only host answers
    /// that level's own time and the server clock's freeze state: a parked dimension's block
    /// entity is not told the owner's level.
    #[test]
    fn the_update_tag_is_asked_with_its_own_level_and_its_send_boundary_host() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        with_probe(&seen, || {
            let mut world = World::new(sunrise_world::registry::BlockStateId(0), 0);
            world.game_time = 1_234;
            world.day_time = 5_678;
            let nether = LevelRef::with_generation(WorldEpoch::new(9), DimensionKey::NETHER, 3);
            let host = ChunkSendHost::new(nether, &world, false);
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
                    in_place: true,
                    game_time: Some(1_234),
                    day_time: Some(5_678),
                    frozen: Some(false),
                }]
            );

            // The overworld's handle, from the same boundary: told as its own level, and the
            // boundary answers nothing of this level's time for it.
            let overworld =
                LevelRef::with_generation(WorldEpoch::new(9), DimensionKey::OVERWORLD, 0);
            ask(&host, overworld, [0, 64, 0]);
            assert_eq!(
                seen.lock().unwrap().last(),
                Some(&Seen {
                    pos: [0, 64, 0],
                    level: overworld,
                    dimension: "minecraft:overworld",
                    in_place: false,
                    game_time: None,
                    day_time: None,
                    frozen: Some(false),
                })
            );
        });
    }

    /// The game rebuilds the boundary before every send pass, so a tick that advanced the
    /// level's time or ran `/tick freeze` hands the hook the values that pass holds.
    #[test]
    fn a_later_pass_hands_the_hook_the_levels_new_time_and_freeze_state() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        with_probe(&seen, || {
            let mut world = World::new(sunrise_world::registry::BlockStateId(0), 0);
            world.game_time = 20;
            world.day_time = 21;
            let nether = LevelRef::with_generation(WorldEpoch::new(9), DimensionKey::NETHER, 0);
            ask(
                &ChunkSendHost::new(nether, &world, false),
                nether,
                [0, 64, 0],
            );

            world.game_time = 4_000;
            world.day_time = 6_000;
            ask(
                &ChunkSendHost::new(nether, &world, true),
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

    /// A listener that encodes an item stack into its tag reads the load-owned item table
    /// through the send boundary's host, as it does on any host: `to_nbt` and `id` answer.
    #[test]
    fn a_listener_encodes_an_item_stack_with_the_send_boundary_host() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mods: mod_api::Mods = vec![ModEntry::new("test", Box::new(Probe(seen.clone())))].into();
        mod_platform::testing::with_mods(mods.clone(), || {
            mod_platform::__private::part_tests::install_parts_fixture(&mods)
                .expect("the probe's part installs");
            mod_api::__private::resolve_items(["minecraft:stone"])
                .expect("the item table resolves");
            let world = World::new(sunrise_world::registry::BlockStateId(0), 0);
            let nether = LevelRef::with_generation(WorldEpoch::new(3), DimensionKey::NETHER, 0);
            let host = ChunkSendHost::new(nether, &world, false);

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

    /// `ChunkEncoder` carries only the plain `Copy` `ModSendLevel`: encoding a chunk without
    /// a matching mod block entity never builds `ChunkSendHost`, while both chunk send and
    /// single-block update (`change_tag`) construct it on the stack at dispatch with the
    /// exact `LevelRef`, times, and freeze state.
    #[test]
    fn chunk_send_and_single_block_update_build_host_only_at_dispatch() {
        use std::collections::HashMap;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use sunrise_level::chunk::{Chunk, MIN_Y};
        use sunrise_level::containers::BlockEntity;
        use sunrise_protocol::registry::Builtin;
        use sunrise_sim::block_entity_types::BlockEntityTypes;
        use sunrise_sim::lan::chunks::{ChunkEncoder, ModSendLevel};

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
            encoder.mod_update_tag = Some(|pos, entity, send| {
                BUILT_HOSTS.fetch_add(1, Ordering::SeqCst);
                let data = ResidentReadBlockEntity::stored(entity);
                let host = ChunkSendHost::from_send_level(send);
                let mut tag = None;
                NativeHookHost { host: &host }.native_block_entity_update_tag(
                    pos,
                    mod_api::BlockEntityDataView::new(&data),
                    send.level,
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
            });

            // A chunk with no matching mod block entity never constructs the typed host.
            let empty_chunk = Chunk::empty(0, 0);
            let empty_entities: HashMap<(i32, i32, i32), BlockEntity> = HashMap::new();
            let empty_packet = encoder.encode(&empty_chunk, &empty_entities);
            assert!(empty_packet.chunk.block_entities.is_empty());
            assert_eq!(BUILT_HOSTS.load(Ordering::SeqCst), 0);
            assert!(seen.lock().unwrap().is_empty());

            // Chunk send: matching mod block entity dispatches with the pass's exact level/host.
            let mut chunk = Chunk::empty(0, 0);
            let pos = (2, MIN_Y + 4, 5);
            chunk.set(pos.0, pos.1, pos.2, 1);
            let entity = ModBlockEntity::new("test:probe".into(), ModBlockEntityFields::default());
            let entities = HashMap::from([(pos, BlockEntity::Mod(Box::new(entity.clone())))]);
            let infos = encoder.encode(&chunk, &entities).chunk.block_entities;
            assert_eq!(infos.len(), 1);
            assert_eq!(
                infos[0].tag,
                Tag::Compound(Compound::from([(
                    "level".into(),
                    Tag::String("minecraft:the_nether".into())
                )]))
            );
            assert_eq!(BUILT_HOSTS.load(Ordering::SeqCst), 1);

            // Single-block update (`change_tag`) on a later pass sees refreshed times/freeze and
            // merges queued one-shot client update fields over the hook's tag.
            encoder.set_send_level(ModSendLevel {
                level: nether,
                game_time: 700,
                day_time: 1_100,
                tick_frozen: true,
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
                        in_place: true,
                        game_time: Some(500),
                        day_time: Some(900),
                        frozen: Some(false),
                    },
                    Seen {
                        pos: [pos.0, pos.1, pos.2],
                        level: nether,
                        dimension: "minecraft:the_nether",
                        in_place: true,
                        game_time: Some(700),
                        day_time: Some(1_100),
                        frozen: Some(true),
                    },
                ]
            );
        });
    }
}
