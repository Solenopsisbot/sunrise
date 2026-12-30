//! `BlockEntityTypeBuilder::lockable(false)`: the type drops `lock` on every load and save path
//! and always opens, while a type left at the default keeps it and refuses a player without the key.
use super::tick_tests::{AT, CHUNK, POS, data_get_block, with_mods_game};
use mod_api::{Compound, Hooks, ModEntry, Registrar};
use std::sync::Arc;
use sunrise_core::{geometry::Vec3, nbt::Tag};
use sunrise_gameplay::game::{
    ServerGame,
    native_entity_refs::tests::run_fresh_cases,
    server_side::{ServerAt, ServerAtRef, ServerTurn, native_menus::tests::mod_menu_guest},
};
use sunrise_gameplay_common::game::{
    GameGameExt1 as _,
    block_items::{self, BlockItemsGameExt1 as _},
    chat_common::ChatCommonGameExt1 as _,
    lan_actions::MenuOpen,
    native_block_entity_read::NativeBlockEntityReadGameExt1 as _,
    native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _,
    server_side::native_menus::tests::MOD_MENU,
};
use sunrise_level::{
    chunk::Chunk,
    containers::{BlockEntity, ModContainer},
};
use sunrise_sim::{motion::PlayerMotion, save};

/// `(type, block, whether it keeps the lock)`.
const KEPT: (&str, &str, bool) = ("lock_test:kept", "lock_test:kept_machine", true);
const OPEN: (&str, &str, bool) = ("lock_test:open", "lock_test:open_machine", false);

struct Types;
#[mod_api::__subscriptions]
impl Hooks for Types {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        r.block_entity_type("kept")
            .blocks(&["kept_machine"])
            .build();
        r.block_entity_type("open")
            .blocks(&["open_machine"])
            .lockable(false)
            .build();
    }

    fn blocks(&self, _: &mod_api::RegistrationContext, event: &mut mod_api::BlocksEvent<'_>) {
        for (_, block, _) in [KEPT, OPEN] {
            event
                .register(mod_api::Block::new(block, "minecraft:furnace").with_item(true))
                .unwrap();
        }
    }
}

fn with_types(test: impl FnOnce(&mut ServerGame<'_>)) {
    with_mods_game(
        vec![ModEntry::new("lock_test", Box::new(Types))],
        || {},
        test,
    );
}

fn lock(item: &str) -> Tag {
    Tag::compound([("items", Tag::String(item.into()))])
}

fn locked(item: &str) -> Compound {
    Compound::from([("lock".into(), lock(item))])
}

/// What the data reads and `/data get` show for `lock`, with the type's own `Energy` loaded.
fn assert_shown(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    path: &str,
    expected: Option<&Tag>,
    energy: i32,
) {
    let Some(BlockEntity::Mod(entity)) = lp.common.lv.world.block_entities.get(&POS) else {
        panic!("{path}: the mod block entity is missing");
    };
    assert_eq!(
        entity.nbt.get_str("Energy"),
        Some(&Tag::Int(energy)),
        "{path}"
    );
    if expected.is_none() {
        assert_eq!(entity.nbt.get_str("lock"), None, "{path}: model");
    }
    let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
    let entity = game.block_entity(lp, level, AT).unwrap();
    let host = ServerAtRef { g: game, lp: &*lp };
    assert_eq!(
        entity.data(&host).unwrap().get_str("lock"),
        expected,
        "{path}: data"
    );
    let shown = data_get_block(game, lp);
    assert!(shown.contains("Energy"), "{path}: {shown}");
    assert_eq!(
        shown.contains("lock:"),
        expected.is_some(),
        "{path}: {shown}"
    );
}

/// [`assert_shown`], and the lock an open checks.
fn assert_lock(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    path: &str,
    expected: Option<&Tag>,
    energy: i32,
) {
    assert_shown(game, lp, path, expected, energy);
    assert_eq!(
        lp.common.lv.world.block_lock(POS),
        expected,
        "{path}: stored"
    );
    let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
    let entity = game.block_entity(lp, level, AT).unwrap();
    let host = ServerAtRef { g: game, lp: &*lp };
    assert_eq!(
        entity
            .lock(&host)
            .map(|lock| Tag::Compound(lock.clone()))
            .as_ref(),
        expected,
        "{path}: handle"
    );
}

fn run(game: &mut ServerGame<'_>, lp: &mut ServerTurn, command: &str) {
    assert!(game.run_command(lp, command), "{command}");
}

/// The chunk as its save writes it.
fn saved_chunk(game: &ServerGame<'_>, lp: &ServerTurn) -> sunrise_core::nbt::NamedTag {
    let snapshots = game.with_entities(lp, [lp.common.lv.world.chunks.get(&CHUNK).unwrap()]);
    save::encode(
        &snapshots[0],
        game.pack.assets.registry,
        game.res.biomes(),
        game.res.items(),
    )
}

fn saved_row(chunk: &mut sunrise_core::nbt::NamedTag) -> &mut Compound {
    let Tag::Compound(root) = &mut chunk.tag else {
        panic!("a chunk is a compound");
    };
    let Some(Tag::List(rows)) = root.get_mut(&"block_entities".into()) else {
        panic!("a chunk lists its block entities");
    };
    let [Tag::Compound(row)] = rows.as_mut_slice() else {
        panic!("one block entity is saved");
    };
    row
}

fn load_chunk(game: &ServerGame<'_>, lp: &mut ServerTurn, saved: &sunrise_core::nbt::NamedTag) {
    let mut loaded = save::decode(saved, game.pack.assets.registry, game.res.biomes()).unwrap();
    lp.common.lv.world.install_chunk_block_entities(&mut loaded);
    lp.common.lv.world.chunks.insert(CHUNK, Arc::new(loaded));
}

#[test]
#[ignore = "daily"]
fn a_type_that_is_not_lockable_drops_the_lock_on_every_path() {
    const NAME: &str = "cut_layout::game::server_side::native_hooks_server::block_entity_tick::lockable_tests::a_type_that_is_not_lockable_drops_the_lock_on_every_path";
    const CASE: &str = "SUNRISE_BLOCK_ENTITY_LOCKABLE_PATHS";
    if run_fresh_cases(NAME, CASE, &["kept", "open"]) {
        return;
    }
    let (kind, block, keeps) = if std::env::var(CASE).unwrap() == "kept" {
        KEPT
    } else {
        OPEN
    };
    with_types(|game| {
        game.with_turn(|game, lp| {
            lp.common
                .lv
                .world
                .chunks
                .insert(CHUNK, Arc::new(Chunk::empty(CHUNK.0, CHUNK.1)));
            game.build_registries();
            game.set_allow_commands(true);
            game.hold_console_body(
                lp,
                Box::new(PlayerMotion::new(game.motion, Vec3::new(3.5, 64.0, 1.5))),
            );
            game.update_chunk_tickets(lp);
            let gold = lock("minecraft:gold_ingot");
            let gold = keeps.then_some(&gold);
            let iron = lock("minecraft:iron_ingot");
            let iron = keeps.then_some(&iron);

            run(
                game,
                lp,
                &format!(
                    r#"setblock 1 64 1 {block}{{Energy:1,lock:{{items:"minecraft:gold_ingot"}}}}"#
                ),
            );
            assert_lock(game, lp, "setblock", gold, 1);

            run(
                game,
                lp,
                r#"data merge block 1 64 1 {Energy:2,lock:{items:"minecraft:iron_ingot"}}"#,
            );
            assert_lock(game, lp, "data merge", iron, 2);

            run(game, lp, "setblock 1 64 1 minecraft:air");
            run(game, lp, &format!("setblock 1 64 1 {block}"));
            let stack = sunrise_items::item_data::parse_stack(&format!(
                r#"{{id:"{block}",count:1,components:{{"minecraft:block_entity_data":{{id:"{kind}",Energy:3,lock:{{items:"minecraft:gold_ingot"}}}}}}}}"#
            ))
            .unwrap()
            .unwrap();
            game.apply_placed_item(lp, AT, &stack, true);
            assert_shown(game, lp, "placed item", gold, 3);
            let mut saved = saved_chunk(game, lp);
            assert_eq!(saved_row(&mut saved).get_str("lock"), gold, "placed save");
            load_chunk(game, lp, &saved);
            assert_lock(game, lp, "placed item reloaded", gold, 3);

            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            let entity = game.block_entity(lp, level, AT).unwrap();
            let energy = Compound::from([("Energy".into(), Tag::Int(4))]);
            assert_eq!(
                entity.replace_data(&mut ServerAt { g: game, lp }, energy),
                Ok(true)
            );
            assert_lock(game, lp, "replace_data", None, 4);
            assert_eq!(
                entity.merge_data(
                    &mut ServerAt { g: game, lp },
                    locked("minecraft:iron_ingot")
                ),
                Ok(keeps)
            );
            assert_lock(game, lp, "merge_data", iron, 4);
            let Tag::Compound(key) = lock("minecraft:gold_ingot") else {
                unreachable!()
            };
            assert_eq!(
                entity.set_lock(&mut ServerAt { g: game, lp }, Some(key)),
                Ok(keeps)
            );
            assert_lock(game, lp, "set_lock", gold, 4);

            // A chunk saved with a lock, as another version or an edited save holds it.
            let mut saved = saved_chunk(game, lp);
            assert_eq!(saved_row(&mut saved).get_str("lock"), gold, "chunk save");
            saved_row(&mut saved).insert("lock".into(), lock("minecraft:iron_ingot"));
            load_chunk(game, lp, &saved);
            assert_lock(game, lp, "chunk load", iron, 4);
            let mut saved = saved_chunk(game, lp);
            assert_eq!(saved_row(&mut saved).get_str("lock"), iron, "chunk resave");

            let picked = game.picked_stack(lp, AT, true).expect("picked");
            let components = block_items::components(&picked);
            let Some(Tag::Compound(data)) = components.get_str("minecraft:block_entity_data")
            else {
                panic!("Ctrl + Pick Block keeps the block entity's data");
            };
            assert_eq!(data.get_str("Energy"), Some(&Tag::Int(4)));
            assert_eq!(data.get_str("lock"), iron, "pick");
        });
    });
}

#[test]
#[ignore = "daily"]
fn a_type_that_is_not_lockable_opens_without_a_key() {
    const NAME: &str = "cut_layout::game::server_side::native_hooks_server::block_entity_tick::lockable_tests::a_type_that_is_not_lockable_opens_without_a_key";
    const CASE: &str = "SUNRISE_BLOCK_ENTITY_LOCKABLE_OPEN";
    if run_fresh_cases(NAME, CASE, &["kept", "open"]) {
        return;
    }
    let (kind, block, keeps) = if std::env::var(CASE).unwrap() == "kept" {
        KEPT
    } else {
        OPEN
    };
    let menu = (
        MOD_MENU.into(),
        "lock_test".into(),
        9,
        0,
        Vec::new(),
        Vec::new(),
        None,
        None,
        true,
        None,
    );
    sunrise_level::containers::with_mod_menu_types([menu], || {
        with_types(|game| {
            game.with_turn(|game, lp| {
                let (_packets, _) = mod_menu_guest(game, lp);
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert(CHUNK, Arc::new(Chunk::empty(CHUNK.0, CHUNK.1)));
                let state = game.pack.assets.registry.default_state(block).unwrap();
                lp.common.lv.world.set(POS.0, POS.1, POS.2, state).unwrap();
                let container = ModContainer {
                    slots: 9,
                    menu: Some(MOD_MENU.into()),
                    ..Default::default()
                };
                lp.common
                    .lv
                    .world
                    .block_entities
                    .set_mod_containers([(state.0, Arc::new(container))].into_iter().collect());
                let row = sunrise_core::nbt::parse_snbt(&format!(
                    r#"{{id:"{kind}",x:1,y:64,z:1,lock:{{items:"minecraft:gold_ingot"}}}}"#
                ))
                .unwrap()
                .0;
                let (_, entity) = save::decode_block_entity(&row, &Default::default()).unwrap();
                lp.common.lv.world.block_entities.insert(POS, entity);
                lp.common.lv.world.set_block_lock(POS, &row);
                assert_eq!(
                    game.open_block_menu(lp, 1, POS),
                    if keeps {
                        MenuOpen::Refused
                    } else {
                        MenuOpen::Opened
                    }
                );
                // The empty hand is what the lock refuses.
                lp.common
                    .lv
                    .world
                    .set_block_lock(POS, &Tag::Compound(Compound::new()));
                assert_eq!(game.open_block_menu(lp, 1, POS), MenuOpen::Opened);
            });
        });
    });
}
