//! `set_removed` through a real game (#6257): live removal/displacement paths, transactions, and unload exclusion.
use mod_api::{
    BlockEdit, BlockEntityPart, BlockEntityRef, BlockPart, BlockRun, BlockUpdateFlags, Hooks,
    HostTransaction, LevelRandomHost, PreRemoveSideEffectsEvent, Registrar, ServerHost,
    SetRemovedEvent, TransactionError,
};
use std::sync::{Arc, Mutex};
use sunrise_gameplay::game::server_side::{ServerAt, ServerTurn};
use sunrise_gameplay_common::game::native_block_entity_read::NativeBlockEntityReadGameExt1 as _;
use sunrise_gameplay_common::game::{
    GameGameExt1, api_values::TryIntoApi as _, chat_common::ChatCommonGameExt1 as _,
    native_entity_refs_common::NativeEntityRefsCommonGameExt1,
};
use sunrise_level::{
    chunk::Chunk,
    containers::{BlockEntity, ModBlockEntity},
};
use sunrise_world::{level::flags, registry::BlockStateId};

/// Where the fixture's press stands.
const AT: (i32, i32, i32) = (1, 64, 2);
/// A second cell in the same chunk for clone displacement checks.
const OTHER: (i32, i32, i32) = (3, 64, 2);
/// The type the mod declares for its subscribed press.
const KIND: &str = "set_removed:press";
/// A replaceable block owned by the same block entity type.
const FLOWER: &str = "set_removed:flower";
/// A second mod block entity type without a `set_removed` subscriber.
const SILENT_KIND: &str = "set_removed:silent";
/// One notice: the position, the departing handle, and the type.
type Heard = ([i32; 3], BlockEntityRef, mod_api::BlockEntityTypeKey);

#[derive(Clone, Default)]
struct Press {
    removed: Arc<Mutex<Vec<Heard>>>,
    removed_side_effects: Arc<Mutex<Vec<[i32; 3]>>>,
    order: Arc<Mutex<Vec<&'static str>>>,
}

#[mod_api::sunrise_part]
impl BlockPart for Press {}

#[mod_api::sunrise_part]
impl BlockEntityPart for Press {
    fn set_removed(&self, _: &mut dyn LevelRandomHost, event: &mut SetRemovedEvent) {
        self.removed.lock().unwrap().push((
            [event.pos.x, event.pos.y, event.pos.z],
            event.block_entity,
            event.kind,
        ));
        self.order.lock().unwrap().push("set_removed");
    }

    fn pre_remove_side_effects(
        &self,
        _: &mut dyn LevelRandomHost,
        event: &mut PreRemoveSideEffectsEvent<'_>,
    ) {
        self.removed_side_effects
            .lock()
            .unwrap()
            .push([event.pos.x, event.pos.y, event.pos.z]);
        self.order.lock().unwrap().push("pre_remove_side_effects");
    }
}

struct Mod {
    press: Press,
}

#[mod_api::__subscriptions]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        let kind = r.block_entity_type("press").blocks(&[KIND, FLOWER]).build();
        let _silent = r.block_entity_type("silent").blocks(&[]).build();
        r.block_entity_part(&kind, self.press.clone()).unwrap();
    }

    fn blocks(&self, _: &mod_api::RegistrationContext, event: &mut mod_api::BlocksEvent<'_>) {
        for (id, template) in [(KIND, "minecraft:stone"), (FLOWER, "minecraft:poppy")] {
            event
                .register(mod_api::Block::new(id, template).with_item(false))
                .unwrap();
        }
    }
}

/// Run `test` with the press part installed in its own process to isolate process-wide part tables.
fn with_press(
    name: &str,
    test: impl FnOnce(&mut sunrise_gameplay::game::ServerGame<'_>, &mut ServerTurn, &Press),
) {
    if sunrise_gameplay::game::native_entity_refs::tests::run_fresh_cases(
        name,
        "SUNRISE_SET_REMOVED_GAME_CHILD",
        &["valid"],
    ) {
        return;
    }
    let press = Press::default();
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "set_removed",
        Box::new(Mod {
            press: press.clone(),
        }),
    )]
    .into();
    let root = sunrise_gameplay::game::native_entity_refs::tests::fixture_root();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        let root = sunrise_gameplay_common::game::mods::content_root(&root, &Default::default())
            .unwrap()
            .prepared()
            .to_path_buf();
        sunrise_gameplay::game::native_entity_refs::tests::with_game_at(root, |game| {
            game.with_turn(|game, lp| {
                game.options.dedicated = Some(Vec::new());
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                test(game, lp, &press);
            });
        });
    });
}

fn default_state(game: &sunrise_gameplay::game::ServerGame<'_>, name: &str) -> BlockStateId {
    game.pack.assets.registry.default_state(name).unwrap()
}

/// Place a mod block entity of `entity_kind` on `block` at `address` and return its handle.
fn place_mod(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut ServerTurn,
    block: &str,
    address: (i32, i32, i32),
    entity_kind: &str,
) -> BlockEntityRef {
    let state = default_state(game, block);
    lp.common
        .lv
        .world
        .set(address.0, address.1, address.2, state)
        .unwrap();
    lp.common.lv.world.block_entities.insert(
        address,
        BlockEntity::Mod(Box::new(ModBlockEntity::new(
            entity_kind.into(),
            Default::default(),
        ))),
    );
    let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
    game.block_entity(lp, level, vec3(address)).unwrap()
}

/// Place a subscribed press on `block` at `address` and return its handle.
fn place_press(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut ServerTurn,
    block: &str,
    address: (i32, i32, i32),
) -> BlockEntityRef {
    place_mod(game, lp, block, address, KIND)
}

/// Replace the block at `address` with `block`, under `flags`.
fn replace_block(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut ServerTurn,
    address: (i32, i32, i32),
    block: &str,
    flags: i32,
) {
    use sunrise_core::position::BlockPos;
    let to = default_state(game, block);
    let at = BlockPos::new(address.0, address.1, address.2);
    assert!(
        game.with_level(lp, |b, level, ticks| b
            .set_block(level, ticks, at, to, flags)),
        "the write changes the block at {address:?}"
    );
}

fn kind() -> mod_api::BlockEntityTypeKey {
    mod_api::__private::block_entity_type_key(KIND).expect("the mod declares its type")
}

fn vec3(address: (i32, i32, i32)) -> [i32; 3] {
    [address.0, address.1, address.2]
}

fn single_cell_edit(
    game: &sunrise_gameplay::game::ServerGame<'_>,
    address: (i32, i32, i32),
    block: &str,
) -> BlockEdit {
    BlockEdit {
        palette: vec![default_state(game, block).try_into_api().unwrap()],
        filters: vec![],
        runs: vec![BlockRun {
            x: address.0,
            y: address.1,
            z: address.2,
            block: 0,
            height: 1,
            surface: None,
            only: None,
        }],
    }
}

#[test]
#[ignore = "daily"]
fn a_replaced_instance_is_told_once_with_or_without_the_side_effect_flag() {
    const NAME: &str = "cut_layout::game::native_hooks::set_removed_tests::a_replaced_instance_is_told_once_with_or_without_the_side_effect_flag";
    with_press(NAME, |game, lp, press| {
        let handle = place_press(game, lp, "minecraft:stone", AT);
        // Flag 256 suppresses `preRemoveSideEffects`, and still ends the instance.
        replace_block(
            game,
            lp,
            AT,
            "minecraft:air",
            flags::UPDATE_CLIENTS | flags::UPDATE_SKIP_BLOCK_ENTITY_SIDEEFFECTS,
        );
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(AT), handle, kind())],
            "the departing instance's own handle, once"
        );
        assert!(
            press.removed_side_effects.lock().unwrap().is_empty(),
            "flag 256 suppresses pre_remove_side_effects, not set_removed"
        );

        // An ordinary replacement runs `pre_remove_side_effects` strictly before `set_removed`.
        press.order.lock().unwrap().clear();
        let replacement = place_press(game, lp, "minecraft:stone", AT);
        assert_ne!(replacement, handle, "a new instance, a new handle");
        replace_block(game, lp, AT, "minecraft:air", flags::UPDATE_ALL);
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(AT), handle, kind()), (vec3(AT), replacement, kind())]
        );
        assert_eq!(*press.removed_side_effects.lock().unwrap(), [vec3(AT)]);
        assert_eq!(
            *press.order.lock().unwrap(),
            ["pre_remove_side_effects", "set_removed"]
        );

        // A transactional block replacement stays silent until commit and keeps pre-removal before terminal order.
        press.order.lock().unwrap().clear();
        let tx_replaced = place_press(game, lp, "minecraft:stone", AT);
        let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
        let air = default_state(game, "minecraft:air").try_into_api().unwrap();
        let aborted: Result<(), TransactionError<()>> =
            (&mut ServerAt { g: game, lp } as &mut dyn ServerHost).transaction(|host, _| {
                assert_eq!(
                    level.set_block(
                        host,
                        vec3(AT),
                        air,
                        BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS
                    ),
                    Ok(true)
                );
                assert!(press.order.lock().unwrap().is_empty());
                Err(())
            });
        assert_eq!(aborted, Err(TransactionError::Aborted(())));
        assert!(press.order.lock().unwrap().is_empty());
        assert_eq!(game.block_entity(lp, level, vec3(AT)), Some(tx_replaced));
        let committed: Result<(), TransactionError<()>> =
            (&mut ServerAt { g: game, lp } as &mut dyn ServerHost).transaction(|host, _| {
                assert_eq!(
                    level.set_block(
                        host,
                        vec3(AT),
                        air,
                        BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS
                    ),
                    Ok(true)
                );
                assert!(press.order.lock().unwrap().is_empty());
                Ok(())
            });
        assert_eq!(committed, Ok(()));
        assert_eq!(
            *press.order.lock().unwrap(),
            ["pre_remove_side_effects", "set_removed"]
        );
        assert_eq!(
            press.removed.lock().unwrap().last().copied(),
            Some((vec3(AT), tx_replaced, kind()))
        );
    });
}

#[test]
#[ignore = "daily"]
fn an_explicit_removal_is_told_once_and_a_rolled_back_one_not_at_all() {
    const NAME: &str = "cut_layout::game::native_hooks::set_removed_tests::an_explicit_removal_is_told_once_and_a_rolled_back_one_not_at_all";
    with_press(NAME, |game, lp, press| {
        let handle = place_press(game, lp, "minecraft:stone", AT);
        assert_eq!(handle.remove(&mut ServerAt { g: game, lp }), Ok(()));
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(AT), handle, kind())],
            "an explicit removal leaves the block alone"
        );
        assert_eq!(
            lp.common.lv.world.block(AT.0, AT.1, AT.2),
            default_state(game, "minecraft:stone")
        );
        // Removing it again is stale, and tells nothing a second time.
        assert_eq!(
            handle.remove(&mut ServerAt { g: game, lp }),
            Err(mod_api::BlockEntityError::Stale)
        );
        assert_eq!(press.removed.lock().unwrap().len(), 1);

        // Removing an unsubscribed mod type must skip `with_level` (leaving spill untouched).
        let silent = place_mod(game, lp, "minecraft:stone", OTHER, SILENT_KIND);
        game.server
            .spill
            .0
            .removed
            .push(([0, 0, 0], BlockEntity::Chest(vec![])));
        assert_eq!(silent.remove(&mut ServerAt { g: game, lp }), Ok(()));
        assert_eq!(game.server.spill.0.removed.len(), 1);
        game.server.spill.0.removed.clear();
        assert_eq!(press.removed.lock().unwrap().len(), 1);

        // A removal inside a transaction stays silent until root commit and never fires on abort.
        let transaction = place_press(game, lp, "minecraft:stone", AT);
        let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
        let aborted: Result<(), TransactionError<()>> =
            (&mut ServerAt { g: game, lp } as &mut dyn ServerHost).transaction(|host, _| {
                let inner: Result<(), TransactionError<()>> = host.transaction(|host, _| {
                    assert_eq!(transaction.remove(host), Ok(()));
                    Ok(())
                });
                assert_eq!(inner, Ok(()));
                assert_eq!(host.block_entity(level, vec3(AT)), None);
                assert_eq!(press.removed.lock().unwrap().len(), 1);
                Err(())
            });
        assert_eq!(aborted, Err(TransactionError::Aborted(())));
        assert_eq!(
            press.removed.lock().unwrap().len(),
            1,
            "an abort tells no removal"
        );
        assert_eq!(
            game.block_entity(lp, level, vec3(AT)),
            Some(transaction),
            "and the instance is back under the same handle"
        );

        let committed: Result<(), TransactionError<()>> =
            (&mut ServerAt { g: game, lp } as &mut dyn ServerHost).transaction(|host, _| {
                assert_eq!(transaction.remove(host), Ok(()));
                assert_eq!(press.removed.lock().unwrap().len(), 1);
                Ok(())
            });
        assert_eq!(committed, Ok(()));
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(AT), handle, kind()), (vec3(AT), transaction, kind())]
        );
    });
}

#[test]
#[ignore = "daily"]
fn strict_bulk_fill_command_clone_fluid_and_unload_follow_central_retirement() {
    const NAME: &str = "cut_layout::game::native_hooks::set_removed_tests::strict_bulk_fill_command_clone_fluid_and_unload_follow_central_retirement";
    with_press(NAME, |game, lp, press| {
        game.build_registries();
        game.set_allow_commands(true);
        let level = game.level(lp, lp.common.lv.dim().id()).unwrap();

        // Use the declared factory on placement and removal. The stone template itself
        // carries no block entity and does not need tracking during a bulk edit.
        let place = |game: &mut sunrise_gameplay::game::ServerGame<'_>,
                     lp: &mut ServerTurn,
                     block: &str,
                     at| {
            let edit = single_cell_edit(game, at, block);
            assert_eq!(
                level.edit_blocks(&mut ServerAt { g: game, lp }, &edit),
                Ok(1)
            );
            game.block_entity(lp, level, vec3(at)).unwrap()
        };

        // Immediate strict bulk fill fires `set_removed` once with the departing handle.
        let bulk_immediate = place(game, lp, KIND, AT);
        let to_air = single_cell_edit(game, AT, "minecraft:air");
        assert_eq!(
            level.edit_blocks(&mut ServerAt { g: game, lp }, &to_air),
            Ok(1)
        );
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(AT), bulk_immediate, kind())]
        );

        // Transactional strict bulk fill is silent on abort and fires once on root commit.
        let bulk_tx = place(game, lp, KIND, AT);
        let aborted: Result<(), TransactionError<()>> =
            (&mut ServerAt { g: game, lp } as &mut dyn ServerHost).transaction(|host, _| {
                assert_eq!(level.edit_blocks(host, &to_air), Ok(1));
                assert_eq!(press.removed.lock().unwrap().len(), 1);
                Err(())
            });
        assert_eq!(aborted, Err(TransactionError::Aborted(())));
        assert_eq!(press.removed.lock().unwrap().len(), 1);
        assert_eq!(game.block_entity(lp, level, vec3(AT)), Some(bulk_tx));

        let committed: Result<(), TransactionError<()>> =
            (&mut ServerAt { g: game, lp } as &mut dyn ServerHost).transaction(|host, _| {
                assert_eq!(level.edit_blocks(host, &to_air), Ok(1));
                assert_eq!(press.removed.lock().unwrap().len(), 1);
                Ok(())
            });
        assert_eq!(committed, Ok(()));
        assert_eq!(
            *press.removed.lock().unwrap(),
            [
                (vec3(AT), bulk_immediate, kind()),
                (vec3(AT), bulk_tx, kind()),
            ]
        );

        // `/setblock` (normal and strict) retires the old handle exactly once.
        press.removed.lock().unwrap().clear();
        let cmd_normal = place(game, lp, KIND, AT);
        assert!(game.run_command(lp, "setblock 1 64 2 minecraft:air"));
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(AT), cmd_normal, kind())]
        );
        let cmd_strict = place(game, lp, KIND, AT);
        assert!(game.run_command(lp, "setblock 1 64 2 minecraft:dirt strict"));
        assert_eq!(
            *press.removed.lock().unwrap(),
            [
                (vec3(AT), cmd_normal, kind()),
                (vec3(AT), cmd_strict, kind()),
            ]
        );

        // Same-state `/clone` displacement retires the prior destination generation once.
        press.removed.lock().unwrap().clear();
        let source = place(game, lp, KIND, AT);
        let displaced = place(game, lp, KIND, OTHER);
        assert!(game.run_command(lp, "clone 1 64 2 1 64 2 3 64 2"));
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(OTHER), displaced, kind())]
        );
        let newcomer = game.block_entity(lp, level, vec3(OTHER)).unwrap();
        assert_ne!(newcomer, displaced);
        assert_eq!(game.block_entity(lp, level, vec3(AT)), Some(source));

        // Transactional fluid replacement is silent on abort and retires once on root commit.
        press.removed.lock().unwrap().clear();
        let dirt = default_state(game, "minecraft:dirt");
        for x in 0..4 {
            for z in 0..4 {
                lp.common.lv.world.set(x, AT.1 - 1, z, dirt).unwrap();
            }
        }
        let water = mod_api::__private::fluid_key("minecraft:water").unwrap();
        let flower = (2, 64, 2);
        let fluid_press = place(game, lp, FLOWER, flower);
        let fluid_abort: Result<(), TransactionError<()>> =
            (&mut ServerAt { g: game, lp } as &mut dyn ServerHost).transaction(|host, tx| {
                assert_eq!(
                    level.place_fluid(host, vec3(flower), water, None, false, tx),
                    Ok(true)
                );
                assert!(press.removed.lock().unwrap().is_empty());
                Err(())
            });
        assert_eq!(fluid_abort, Err(TransactionError::Aborted(())));
        assert!(press.removed.lock().unwrap().is_empty());
        assert_eq!(
            game.block_entity(lp, level, vec3(flower)),
            Some(fluid_press)
        );

        let fluid_commit: Result<(), TransactionError<()>> =
            (&mut ServerAt { g: game, lp } as &mut dyn ServerHost).transaction(|host, tx| {
                assert_eq!(
                    level.place_fluid(host, vec3(flower), water, None, false, tx),
                    Ok(true)
                );
                assert!(press.removed.lock().unwrap().is_empty());
                Ok(())
            });
        assert_eq!(fluid_commit, Ok(()));
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(flower), fluid_press, kind())]
        );

        assert_eq!(game.block_entity(lp, level, vec3(flower)), None);

        // Chunk unload and level clear do not fire `set_removed`.
        press.removed.lock().unwrap().clear();
        assert_eq!(game.block_entity(lp, level, vec3(AT)), Some(source));
        lp.common.lv.world.block_entities.unload_column((0, 0));
        assert_eq!(game.block_entity(lp, level, vec3(AT)), None);
        game.with_level(lp, |_, level, _| level.drain_retired_mod_block_entities());
        assert!(press.removed.lock().unwrap().is_empty());

        let _cleared = place(game, lp, KIND, (4, 64, 2));
        lp.common.lv.world.block_entities.clear();
        game.with_level(lp, |_, level, _| level.drain_retired_mod_block_entities());
        assert!(press.removed.lock().unwrap().is_empty());
    });
}

#[test]
#[ignore = "daily"]
fn a_clone_tells_the_displaced_instance_once_and_never_the_new_one() {
    const NAME: &str = "cut_layout::game::native_hooks::set_removed_tests::a_clone_tells_the_displaced_instance_once_and_never_the_new_one";
    with_press(NAME, |game, lp, press| {
        game.build_registries();
        game.set_allow_commands(true);
        let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
        for mode in ["", " strict", " replace move", " strict replace move"] {
            for displaced in [None, Some(FLOWER), Some(KIND)] {
                let case = format!("clone{mode} over {displaced:?}");
                for at in [AT, OTHER] {
                    let air = single_cell_edit(game, at, "minecraft:air");
                    level
                        .edit_blocks(&mut ServerAt { g: game, lp }, &air)
                        .unwrap();
                }
                let mut place = |block: &str, at| {
                    let edit = single_cell_edit(game, at, block);
                    let placed = level.edit_blocks(&mut ServerAt { g: game, lp }, &edit);
                    assert_eq!(placed, Ok(1), "{case}");
                    game.block_entity(lp, level, vec3(at)).unwrap()
                };
                let source = place(KIND, AT);
                let old = displaced.map(|block| place(block, OTHER));
                press.removed.lock().unwrap().clear();

                assert!(
                    game.run_command(lp, &format!("clone 1 64 2 1 64 2 3 64 2{mode}")),
                    "{case}"
                );
                let newcomer = game.block_entity(lp, level, vec3(OTHER)).unwrap();
                assert_ne!(Some(newcomer), old, "{case}");
                let mut expected = Vec::new();
                if mode.ends_with("move") {
                    expected.push((vec3(AT), source, kind()));
                }
                expected.extend(old.map(|old| (vec3(OTHER), old, kind())));
                assert_eq!(*press.removed.lock().unwrap(), expected, "{case}");
            }
        }
    });
}
