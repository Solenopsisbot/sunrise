//! A block-backed menu lays out all its declared slots before the first write.
use super::{container_click, register_test_menu};
use mod_api::{
    BlockEntityLoadAdditionalEvent, BlockEntityOnLoadEvent, BlockEntityPart, BlockEntitySideScope,
    BlockUpdateFlags, Flow, Hooks, LevelLoadEvent, MenuQuickMoveEvent, ModContainer, ModEntry,
    Mods, Registrar, ServerHost,
};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};
use sunrise_core::nbt::Tag;
use sunrise_gameplay_common::game::{
    Dim, GameGameExt1,
    native_hooks::{SharedGameExt1, block_entity_on_load::BlockEntityOnLoadGameExt1},
};
use sunrise_items::items::ItemStack;
use sunrise_level::{
    chunk::Chunk, chunk_streamer::ChunkStreamer, containers, testgen::TestTerrain,
};
use sunrise_sim::save;
use {
    sunrise_gameplay::game::native_entity_refs::tests::fixture_root,
    sunrise_gameplay::game::native_entity_refs::tests::run_fresh_cases,
    sunrise_gameplay::game::native_guest_turn_tests::with_guests_at,
    sunrise_gameplay_common::game::api_values,
    sunrise_gameplay_common::game::lan_actions::MenuOpen,
};

const BLOCK: &str = "layout_test:machine";
const MENU: &str = "layout_test:menu";
const POS: (i32, i32, i32) = (1, 64, 1);

thread_local! {
    static CLICK: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
    static LOAD_ADDITIONAL_SLOTS: Cell<Option<(usize, Option<u32>)>> = const { Cell::new(None) };
    static ON_LOAD_SLOTS: Cell<Option<(usize, Option<u32>)>> = const { Cell::new(None) };
    static LOAD_ON_LEVEL_OPEN: Cell<bool> = const { Cell::new(false) };
    static LEVEL_LOAD_OBSERVED: RefCell<Vec<(String, Option<(usize, Option<u32>)>)>> =
        const { RefCell::new(Vec::new()) };
}

struct LayoutMod;
#[mod_api::__subscriptions]
impl Hooks for LayoutMod {
    fn blocks(&self, _: &mod_api::RegistrationContext, event: &mut mod_api::BlocksEvent<'_>) {
        event
            .register(mod_api::Block::new(BLOCK, "minecraft:barrel").with_item(false))
            .unwrap();
    }

    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        let block = r.block_key(BLOCK);
        let kind = r.block_entity_type("machine").blocks(&[BLOCK]).build();
        r.block_entity_part(&kind, StoreShiftClick).unwrap();
        r.block_container(
            &block,
            ModContainer {
                slots: 6,
                menu: Some(MENU.into()),
                ..Default::default()
            },
        );
    }

    fn level_load(&self, host: &mut dyn ServerHost, event: &mut LevelLoadEvent<'_>) {
        if !LOAD_ON_LEVEL_OPEN.get()
            || !matches!(
                event.dimension,
                "minecraft:overworld" | "minecraft:the_nether"
            )
        {
            return;
        }
        LOAD_ADDITIONAL_SLOTS.set(None);
        let level = host.level(event.dimension).expect("published server level");
        level.load_chunk(host, [0, 0]).unwrap();
        LEVEL_LOAD_OBSERVED.with(|seen| {
            seen.borrow_mut()
                .push((event.dimension.to_owned(), LOAD_ADDITIONAL_SLOTS.get()));
        });
    }
}

struct StoreShiftClick;
#[mod_api::sunrise_part]
impl mod_api::BlockPart for StoreShiftClick {}
#[mod_api::sunrise_part]
impl BlockEntityPart for StoreShiftClick {
    fn block_entity_load_additional(&self, event: &mut BlockEntityLoadAdditionalEvent<'_>) {
        LOAD_ADDITIONAL_SLOTS.set(event.subject.with_view(|view| {
            (
                view.item_slots(),
                view.item_slot(1).map(|stack| stack.count()),
            )
        }));
    }

    fn block_entity_on_load(&self, event: &mut BlockEntityOnLoadEvent<'_>) {
        if let BlockEntitySideScope::Server(scope) = &mut event.subject {
            ON_LOAD_SLOTS.set(scope.with_view(|view| {
                (
                    view.item_slots(),
                    view.item_slot(1).map(|stack| stack.count()),
                )
            }));
        }
    }

    fn menu_quick_move(&self, event: &mut MenuQuickMoveEvent<'_>) -> Flow {
        CLICK.set(Some((event.container_slots, event.slot)));
        let stack = event.stack.take().unwrap();
        assert_eq!(
            event
                .subject
                .with_view(|mut entity| entity.set_item_slot(0, Some(stack))),
            Some(Ok(true)),
        );
        Flow::Cancel
    }
}

#[test]
#[ignore = "daily"]
fn six_slot_menu_shift_click_uses_hotbar_zero_before_any_container_write() {
    const TEST: &str = "cut_layout::game::client_side::mod_menu_decisions_tests::container_layout::six_slot_menu_shift_click_uses_hotbar_zero_before_any_container_write";
    const CASE: &str = "SUNRISE_TEST_MOD_CONTAINER_LAYOUT_CASE";
    if run_fresh_cases(TEST, CASE, &["fresh", "sparse-save"]) {
        return;
    }
    let from_save = std::env::var(CASE).unwrap() == "sparse-save";
    let mods: Mods = vec![ModEntry::new("layout_test", Box::new(LayoutMod))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        api_values::install_parts(&mods).unwrap();
        mod_api::__private::mark_game_thread();
        let base = fixture_root();
        let root =
            sunrise_gameplay_common::game::mods::content_root(&base, &Default::default()).unwrap();
        containers::with_mod_menu_types(
            [(
                MENU.into(),
                "layout_test".into(),
                6,
                0,
                Vec::new(),
                Vec::new(),
                None,
                None,
                true,
                None,
            )],
            || {
                with_guests_at(root.prepared().to_owned(), |game| {
                    game.with_turn(|game, lp| {
                        register_test_menu(game, lp, MENU);
                        lp.common
                            .lv
                            .world
                            .chunks
                            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                        let state = game.pack.assets.registry.default_state(BLOCK).unwrap();
                        if from_save {
                            lp.common.lv.world.set(POS.0, POS.1, POS.2, state).unwrap();
                            let tag = Tag::compound([
                                ("id", Tag::String(BLOCK.into())),
                                ("x", Tag::Int(POS.0)),
                                ("y", Tag::Int(POS.1)),
                                ("z", Tag::Int(POS.2)),
                                (
                                    "Items",
                                    Tag::List(vec![Tag::compound([
                                        ("Slot", Tag::Byte(1)),
                                        ("id", Tag::String("minecraft:stone".into())),
                                        ("count", Tag::Int(2)),
                                    ])]),
                                ),
                            ]);
                            let entity = save::decode_block_entity_for_block(&tag, BLOCK).unwrap();
                            lp.common
                                .lv
                                .world
                                .load_chunk_block_entities((0, 0), vec![entity]);
                        } else {
                            assert!(game.set_block_live(
                                lp,
                                [POS.0, POS.1, POS.2],
                                state,
                                BlockUpdateFlags::NONE.bits(),
                                true,
                            ));
                        }

                        let stack = ItemStack::new("minecraft:stone", 10);
                        let untouched = ItemStack::new("minecraft:oak_log", 3);
                        game.server
                            .lan
                            .as_mut()
                            .unwrap()
                            .hub
                            .guests
                            .update(0, |guest| {
                                guest.brand = "sunrise".into();
                                guest.sender.menu_extra_rev =
                                    sunrise_protocol::menu_extra::LIVE_DATA_REVISION;
                            });
                        let key = game.server.lan.as_ref().unwrap().hub.guests[0].player;
                        {
                            let common = &mut game.server.players.get_mut(key).unwrap().common;
                            common.inventory[0] = Some(stack.clone());
                            common.inventory[6] = Some(untouched.clone());
                        }
                        assert_eq!(game.open_block_menu(lp, 12, POS), MenuOpen::Opened);
                        let window = game.server.lan.as_ref().unwrap().hub.guests[0]
                            .menu
                            .as_ref()
                            .unwrap()
                            .window;
                        game.lan_guest_packet(lp, 12, container_click(window, 33, 1));

                        assert_eq!(CLICK.get(), Some((6, 33)));
                        let guest = &game.server.lan.as_ref().unwrap().hub.guests[0];
                        let record = game.server.players.get(key).unwrap();
                        let inventory = &record.common.inventory;
                        assert_eq!(inventory[0], None, "the clicked hotbar slot must empty");
                        assert_eq!(inventory[6].as_ref(), Some(&untouched));
                        let slots = sunrise_sim::lan::menu::Slots::Block(POS)
                            .read(
                                &lp.common.lv.world,
                                sunrise_sim::lan::GuestView {
                                    row: guest,
                                    player: record.view(),
                                },
                            )
                            .unwrap();
                        assert_eq!(
                            slots,
                            [
                                Some(stack),
                                from_save.then(|| ItemStack::new("minecraft:stone", 2)),
                                None,
                                None,
                                None,
                                None
                            ]
                        );
                        let total: u32 = slots
                            .iter()
                            .chain(inventory)
                            .flatten()
                            .map(|stack| stack.count)
                            .sum();
                        assert_eq!(total, if from_save { 15 } else { 13 });
                    });
                })
            },
        );
    });
}

fn saved_machine_entity() -> ((i32, i32, i32), containers::BlockEntity) {
    let tag = Tag::compound([
        ("id", Tag::String(BLOCK.into())),
        ("x", Tag::Int(POS.0)),
        ("y", Tag::Int(POS.1)),
        ("z", Tag::Int(POS.2)),
        (
            "Items",
            Tag::List(vec![Tag::compound([
                ("Slot", Tag::Byte(1)),
                ("id", Tag::String("minecraft:stone".into())),
                ("count", Tag::Int(2)),
            ])]),
        ),
    ]);
    save::decode_block_entity_for_block(&tag, BLOCK).unwrap()
}

fn assert_server_tables_bound(
    block_entities: &sunrise_level::block_entities::BlockEntities,
    state: u32,
) {
    assert!(block_entities.has_mod_energy_table());
    assert_eq!(
        block_entities.mod_container(state).map(|c| c.slots),
        Some(6)
    );
}

#[test]
#[ignore = "daily"]
fn an_early_state_bind_still_installs_the_registered_container() {
    const TEST: &str = "cut_layout::game::client_side::mod_menu_decisions_tests::container_layout::an_early_state_bind_still_installs_the_registered_container";
    const CASE: &str = "SUNRISE_TEST_MOD_CONTAINER_EARLY_BIND_CASE";
    if run_fresh_cases(
        TEST,
        CASE,
        &[
            "early-bind",
            "before-first-tick",
            "chunk-load-drain",
            "direct-tick-load",
            "configured-levels",
        ],
    ) {
        return;
    }
    let case = std::env::var(CASE).unwrap();
    let mods: Mods = vec![ModEntry::new("layout_test", Box::new(LayoutMod))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        api_values::install_parts(&mods).unwrap();
        mod_api::__private::mark_game_thread();
        let base = fixture_root();
        let root =
            sunrise_gameplay_common::game::mods::content_root(&base, &Default::default()).unwrap();
        let temp = tempfile::tempdir().unwrap();
        containers::with_mod_menu_types(
            [(
                MENU.into(),
                "layout_test".into(),
                6,
                0,
                Vec::new(),
                Vec::new(),
                None,
                None,
                true,
                None,
            )],
            || {
                with_guests_at(root.prepared().to_owned(), |game| {
                    game.with_turn(|game, lp| {
                        register_test_menu(game, lp, MENU);
                        LOAD_ADDITIONAL_SLOTS.set(None);
                        ON_LOAD_SLOTS.set(None);
                        LOAD_ON_LEVEL_OPEN.set(false);
                        LEVEL_LOAD_OBSERVED.with(|seen| seen.borrow_mut().clear());
                        let state = game.pack.assets.registry.default_state(BLOCK).unwrap();
                        match case.as_str() {
                            "early-bind" => {
                                lp.common
                                    .lv
                                    .world
                                    .chunks
                                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                                assert!(game.set_block_live(
                                    lp,
                                    [POS.0, POS.1, POS.2],
                                    state,
                                    BlockUpdateFlags::NONE.bits(),
                                    true,
                                ));
                                // A state bind before the first pass must still populate mod tables.
                                game.bind_server_ticking_states(lp);
                                game.tick_block_entities_with(lp, &mut ()).unwrap();
                            }
                            "before-first-tick" => {
                                lp.common
                                    .lv
                                    .world
                                    .chunks
                                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                                assert!(game.set_block_live(
                                    lp,
                                    [POS.0, POS.1, POS.2],
                                    state,
                                    BlockUpdateFlags::NONE.bits(),
                                    true,
                                ));
                            }
                            "chunk-load-drain" => {
                                lp.common
                                    .lv
                                    .world
                                    .chunks
                                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                                lp.common.lv.world.set(POS.0, POS.1, POS.2, state).unwrap();
                                lp.common.lv.world.load_chunk_block_entities(
                                    (0, 0),
                                    vec![saved_machine_entity()],
                                );
                                assert_server_tables_bound(
                                    &lp.common.lv.world.block_entities,
                                    state.0,
                                );
                                // The load callback sees the table before any ticking pass.
                                game.native_chunks_loaded(lp);
                                assert_eq!(LOAD_ADDITIONAL_SLOTS.get(), Some((6, Some(2))));
                                game.fire_pending_block_entity_loads(lp);
                                assert_eq!(ON_LOAD_SLOTS.get(), Some((6, Some(2))));
                            }
                            "direct-tick-load" => {
                                lp.common
                                    .lv
                                    .world
                                    .chunks
                                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                                lp.common.lv.world.set(POS.0, POS.1, POS.2, state).unwrap();
                                lp.common.lv.world.load_chunk_block_entities(
                                    (0, 0),
                                    vec![saved_machine_entity()],
                                );
                                assert_server_tables_bound(
                                    &lp.common.lv.world.block_entities,
                                    state.0,
                                );
                                // Direct ticks drain pending loads before ticking and must see slots.
                                game.tick_mod_block_entity(lp, POS);
                                assert_eq!(LOAD_ADDITIONAL_SLOTS.get(), Some((6, Some(2))));
                                assert_eq!(ON_LOAD_SLOTS.get(), Some((6, Some(2))));
                            }
                            "configured-levels" => {
                                game.join_world_rest().unwrap();
                                let registry = game.pack.assets.registry;
                                let biomes = game.res.biomes();
                                let make_saved_chunk = || {
                                    let mut chunk = Chunk::empty(0, 0);
                                    chunk.lit = true;
                                    chunk.set(POS.0, POS.1, POS.2, state.0);
                                    chunk.block_entities.push(saved_machine_entity());
                                    Arc::new(chunk)
                                };
                                let overworld_save = Arc::new(save::SaveDir::new(
                                    temp.path().to_path_buf(),
                                    save::LevelShape::OVERWORLD,
                                    Some(game.res.shared_items()),
                                ));
                                overworld_save
                                    .save(&[make_saved_chunk()], registry, biomes)
                                    .unwrap();
                                let nether_save = save::SaveDir::new(
                                    save::dimension_dir(temp.path(), Dim::Nether.id()),
                                    save::LevelShape::NETHER,
                                    Some(game.res.shared_items()),
                                );
                                nether_save
                                    .save(&[make_saved_chunk()], registry, biomes)
                                    .unwrap();
                                let mut streamer = ChunkStreamer::new(
                                    Arc::new(save::Persistent {
                                        inner: Arc::new(
                                            TestTerrain::new(registry, biomes).unwrap(),
                                        ),
                                        save: Arc::clone(&overworld_save),
                                        registry: game.pack.assets.clone(),
                                        biomes: biomes.clone(),
                                    }),
                                    game.pack.chunk_context.clone(),
                                    1,
                                );
                                streamer.radius = -1;
                                lp.lv.streaming = streamer;
                                game.server.session.0.install_fixture_root(temp.path());
                                lp.lv.save.0 = overworld_save;
                                game.level.world_spawn = Some([0, 64, 0]);
                                assert_server_tables_bound(
                                    &lp.common.lv.world.block_entities,
                                    state.0,
                                );
                                // Startup level_load chunk loads must observe bound mod tables.
                                LOAD_ON_LEVEL_OPEN.set(true);
                                game.open_configured_levels(
                                    lp,
                                    &[Dim::Overworld, Dim::Nether, Dim::End],
                                )
                                .unwrap();
                                LOAD_ON_LEVEL_OPEN.set(false);
                                LEVEL_LOAD_OBSERVED.with(|seen| {
                                    assert_eq!(
                                        seen.borrow()
                                            .iter()
                                            .map(|(dim, observed)| {
                                                (dim.as_str(), observed.map(|(slots, _)| slots))
                                            })
                                            .collect::<Vec<_>>(),
                                        vec![
                                            ("minecraft:overworld", Some(6)),
                                            ("minecraft:the_nether", Some(6)),
                                        ]
                                    );
                                });
                                assert_server_tables_bound(
                                    &lp.common.lv.world.block_entities,
                                    state.0,
                                );
                                for dim in [Dim::Nether, Dim::End] {
                                    let parked = game.server.levels.0.home(dim).unwrap();
                                    assert_server_tables_bound(
                                        &parked.common.world.block_entities,
                                        state.0,
                                    );
                                }
                            }
                            other => panic!("unexpected case {other}"),
                        }
                        // Opening the menu before any tick pass lays out all six declared slots.
                        game.server
                            .lan
                            .as_mut()
                            .unwrap()
                            .hub
                            .guests
                            .update(0, |guest| {
                                guest.brand = "sunrise".into();
                                guest.sender.menu_extra_rev =
                                    sunrise_protocol::menu_extra::LIVE_DATA_REVISION;
                            });
                        assert_eq!(game.open_block_menu(lp, 12, POS), MenuOpen::Opened);
                        assert_server_tables_bound(&lp.common.lv.world.block_entities, state.0);
                        assert_eq!(game.common.mod_menu_at(&lp.common, POS), Some(MENU));
                        let guest = &game.server.lan.as_ref().unwrap().hub.guests[0];
                        let open = guest.menu.as_ref().expect("the block menu must be open");
                        assert_eq!(open.size, 6);
                        assert_eq!(
                            open.slots.backing(&lp.common.lv.world, 0),
                            Some(sunrise_sim::lan::menu::SlotBacking::Block(POS, 0)),
                        );
                        assert_eq!(
                            open.slots.backing(&lp.common.lv.world, 5),
                            Some(sunrise_sim::lan::menu::SlotBacking::Block(POS, 5)),
                        );
                        assert_eq!(open.slots.backing(&lp.common.lv.world, 6), None);
                        let slots = sunrise_sim::lan::menu::Slots::Block(POS)
                            .read(
                                &lp.common.lv.world,
                                sunrise_sim::lan::GuestView {
                                    row: guest,
                                    player: game.server.players.get(guest.player).unwrap().view(),
                                },
                            )
                            .unwrap();
                        assert_eq!(slots.len(), 6);
                        if matches!(case.as_str(), "chunk-load-drain" | "direct-tick-load") {
                            assert_eq!(slots[1], Some(ItemStack::new("minecraft:stone", 2)));
                        }
                    });
                })
            },
        );
    });
}
