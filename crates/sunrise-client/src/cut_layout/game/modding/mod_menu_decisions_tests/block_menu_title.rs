//! `MenuProvider.getDisplayName` of a mod block entity: its type's `menu_title` callback names the
//! opened window and the locked notice, and wins over `CustomName` (`ServerPlayer.openMenu`,
//! `BaseContainerBlockEntity.createMenu`).
use super::register_test_menu;
use mod_api::{
    BlockEntityMenuTitleEvent, Hooks, LevelHost, ModContainer, ModEntry, Mods, Registrar, Tag, Text,
};
use std::sync::Arc;
use sunrise_core::game_mode::GameMode;
use sunrise_game_data::scoreboard::tag_to_json;
use sunrise_gameplay::game::{
    ServerGame,
    native_entity_refs::tests::{fixture_root, run_fresh_cases},
    native_guest_turn_tests::with_guests_at,
    server_side::{ServerAt, ServerTurn},
};
use sunrise_gameplay_common::game::{
    api_values, lan_actions::MenuOpen, native_block_entity_read::NativeBlockEntityReadGameExt1,
    native_entity_refs_common::NativeEntityRefsCommonGameExt1, native_server::NativeServerGameExt1,
    server_side::native_menus::tests::sent,
};
use sunrise_level::{chunk::Chunk, containers};
use sunrise_protocol::packets::play::Clientbound as C;
use sunrise_sim::{lan::PlayerSender, save};

const NAMED: &str = "title_test:named";
const PLAIN: &str = "title_test:plain";
const MENU: &str = "title_test:menu";
const POS: (i32, i32, i32) = (1, 64, 1);
const CONN: u32 = 12;

struct TitleMod;
#[mod_api::__subscriptions]
impl Hooks for TitleMod {
    fn blocks(&self, _: &mod_api::RegistrationContext, event: &mut mod_api::BlocksEvent<'_>) {
        for block in [NAMED, PLAIN] {
            event
                .register(mod_api::Block::new(block, "minecraft:stone").with_item(false))
                .unwrap();
        }
    }

    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        r.block_entity_type("named")
            .blocks(&[NAMED])
            .menu_title(title)
            .build();
        r.block_entity_type("plain").blocks(&[PLAIN]).build();
        for block in [NAMED, PLAIN] {
            let block = r.block_key(block);
            r.block_container(
                &block,
                ModContainer {
                    slots: 6,
                    menu: Some(MENU.into()),
                    ..Default::default()
                },
            );
        }
    }
}

/// "Fixed" with the `Fixed` field, else the tier and position, then any custom name.
fn title(host: &dyn LevelHost, event: &BlockEntityMenuTitleEvent<'_>) -> Text {
    assert_eq!(host.block_state(event.pos), Some(event.state));
    if event.data.get_str("Panic").is_some() {
        panic!("the title panics");
    }
    if event.data.get_str("Fixed").is_some() {
        return Text::literal("Fixed");
    }
    let Some(Tag::Int(tier)) = event.data.get_str("Tier") else {
        panic!("the callback reads the saved data");
    };
    let mut title = Text::translate(
        "title_test.tier",
        vec![Text::literal(format!("{tier} at {:?}", event.pos))],
    );
    title.children.extend(event.custom_name.cloned());
    title
}

fn put(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    block: &str,
    fields: &[(&'static str, Tag)],
) {
    let state = game.pack.assets.registry.default_state(block).unwrap();
    lp.common.lv.world.set(POS.0, POS.1, POS.2, state).unwrap();
    let mut row = vec![
        ("id", Tag::String(block.into())),
        ("x", Tag::Int(POS.0)),
        ("y", Tag::Int(POS.1)),
        ("z", Tag::Int(POS.2)),
    ];
    row.extend_from_slice(fields);
    let row = Tag::compound(row);
    let (_, entity) =
        save::decode_block_entity_for_block(&row, block, &Default::default()).unwrap();
    lp.common
        .lv
        .world
        .block_entities
        .replace(POS, entity.clone());
    game.common
        .load_block_name(&mut lp.common, POS, &entity, &row);
}

/// The translation keys, arguments and literals of a sent component, in order.
fn words(text: &serde_json::Value) -> Vec<String> {
    match text {
        serde_json::Value::String(s) => (!s.is_empty()).then(|| s.clone()).into_iter().collect(),
        serde_json::Value::Array(parts) => parts.iter().flat_map(words).collect(),
        serde_json::Value::Object(fields) => ["translate", "text", "with", "extra"]
            .iter()
            .filter_map(|field| fields.get(*field))
            .flat_map(words)
            .collect(),
        _ => Vec::new(),
    }
}

/// The window titles and the action bar lines a guest was sent.
fn told(
    rx: &std::sync::mpsc::Receiver<sunrise_sim::lan::Out>,
) -> (Vec<Vec<String>>, Vec<Vec<String>>) {
    let (mut titles, mut notices) = (Vec::new(), Vec::new());
    for packet in sent(rx) {
        match packet {
            C::OpenScreen(open) => titles.push(words(&tag_to_json(&open.title))),
            C::SystemChat(chat) if chat.overlay => notices.push(words(&tag_to_json(&chat.content))),
            _ => {}
        }
    }
    (titles, notices)
}

fn with_title_mod(
    test: impl FnOnce(
        &mut ServerGame<'_>,
        &mut ServerTurn,
        &std::sync::mpsc::Receiver<sunrise_sim::lan::Out>,
    ),
) {
    let mods: Mods = vec![ModEntry::new("title_test", Box::new(TitleMod))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        api_values::install_parts(&mods).unwrap();
        mod_api::__private::mark_game_thread();
        let base = fixture_root();
        let root =
            sunrise_gameplay_common::game::mods::content_root(&base, &Default::default()).unwrap();
        containers::with_mod_menu_types(
            [(
                MENU.into(),
                "title_test".into(),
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
                        let (tx, rx) = std::sync::mpsc::channel();
                        game.server
                            .lan
                            .as_mut()
                            .unwrap()
                            .hub
                            .update_guest(CONN, |guest| {
                                guest.sender = PlayerSender::new(tx, Arc::default());
                                guest.brand = "sunrise".into();
                                guest.sender.menu_extra_rev =
                                    sunrise_protocol::menu_extra::LIVE_DATA_REVISION;
                            });
                        test(game, lp, &rx);
                    });
                })
            },
        );
    });
}

fn click(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    game.as_player(lp, CONN, |game, lp| {
        game.open_block_effect_menu(lp, [POS.0, POS.1, POS.2]);
    })
    .unwrap();
}

fn player_open(game: &mut ServerGame<'_>, lp: &mut ServerTurn) -> bool {
    let level = game.level(lp, "minecraft:overworld").unwrap();
    let entity = game.block_entity(lp, level, [POS.0, POS.1, POS.2]).unwrap();
    let player = game.player(lp, CONN.into()).unwrap();
    player
        .open_menu(&mut ServerAt { g: game, lp }, entity)
        .unwrap()
}

fn lock(lp: &mut ServerTurn, item: Option<&str>) {
    let lock = item.map_or(Tag::Compound(Default::default()), |item| {
        Tag::compound([("lock", Tag::compound([("items", Tag::String(item.into()))]))])
    });
    lp.common.lv.world.set_block_lock(POS, &lock);
}

#[test]
#[ignore = "daily"]
fn a_mod_block_entity_names_its_own_menu_on_every_open() {
    const TEST: &str = "cut_layout::game::client_side::mod_menu_decisions_tests::block_menu_title::a_mod_block_entity_names_its_own_menu_on_every_open";
    if run_fresh_cases(TEST, "SUNRISE_TEST_BLOCK_MENU_TITLE", &["run"]) {
        return;
    }
    with_title_mod(|game, lp, rx| {
        let name = ("CustomName", Tag::String("Mine".into()));
        // Without a callback: the block's name, then the custom name.
        put(game, lp, PLAIN, &[]);
        click(game, lp);
        put(game, lp, PLAIN, std::slice::from_ref(&name));
        assert_eq!(game.open_block_menu(lp, CONN, POS), MenuOpen::Opened);
        assert_eq!(told(rx).0, [vec!["block.title_test.plain"], vec!["Mine"]]);

        // The callback reads the saved data, the position and the custom name.
        put(game, lp, NAMED, &[("Tier", Tag::Int(3))]);
        click(game, lp);
        put(game, lp, NAMED, &[("Tier", Tag::Int(4)), name.clone()]);
        assert!(player_open(game, lp));
        assert_eq!(
            told(rx).0,
            [
                vec!["title_test.tier", "3 at [1, 64, 1]"],
                vec!["title_test.tier", "4 at [1, 64, 1]", "Mine"]
            ]
        );

        // Its answer wins over the custom name, for a player and for a spectator.
        put(game, lp, NAMED, &[("Fixed", Tag::Byte(1)), name.clone()]);
        click(game, lp);
        let key = game.server.lan.as_ref().unwrap().hub.guests[0].player;
        game.server
            .players
            .get_mut(key)
            .unwrap()
            .mode_parts()
            .set_mode(GameMode::Spectator);
        assert!(player_open(game, lp));
        assert_eq!(told(rx).0, [["Fixed"], ["Fixed"]]);

        // A panic leaves the default title and disables the callback.
        put(game, lp, NAMED, &[("Panic", Tag::Byte(1)), name.clone()]);
        assert!(player_open(game, lp));
        put(game, lp, NAMED, &[("Fixed", Tag::Byte(1)), name.clone()]);
        assert!(player_open(game, lp));
        assert_eq!(told(rx).0, [["Mine"], ["Mine"]]);
    });
}

#[test]
#[ignore = "daily"]
fn a_locked_mod_block_entity_is_named_by_its_own_title() {
    const TEST: &str = "cut_layout::game::client_side::mod_menu_decisions_tests::block_menu_title::a_locked_mod_block_entity_is_named_by_its_own_title";
    if run_fresh_cases(TEST, "SUNRISE_TEST_BLOCK_MENU_LOCKED_TITLE", &["run"]) {
        return;
    }
    with_title_mod(|game, lp, rx| {
        let name = ("CustomName", Tag::String("Mine".into()));
        for (block, fields, title) in [
            (PLAIN, vec![], vec!["block.title_test.plain"]),
            (PLAIN, vec![name.clone()], vec!["Mine"]),
            (
                NAMED,
                vec![("Tier", Tag::Int(5))],
                vec!["title_test.tier", "5 at [1, 64, 1]"],
            ),
            (
                NAMED,
                vec![("Fixed", Tag::Byte(1)), name.clone()],
                vec!["Fixed"],
            ),
        ] {
            let notice: Vec<String> = std::iter::once("container.isLocked")
                .chain(title)
                .map(str::to_owned)
                .collect();
            put(game, lp, block, &fields);
            lock(lp, Some("minecraft:diamond"));
            // A connected player: the use, then a mod's `open_menu`.
            click(game, lp);
            assert!(!player_open(game, lp));
            assert_eq!(
                told(rx),
                (vec![], vec![notice.clone(), notice.clone()]),
                "{block} {fields:?}"
            );
            // The world's own player.
            lp.pl.out.packets.clear();
            game.open_block_effect_menu(lp, [POS.0, POS.1, POS.2]);
            assert_eq!(lp.common.pl.container, None);
            let notices: Vec<_> = lp
                .pl
                .out
                .packets
                .iter()
                .filter_map(|packet| match packet {
                    C::SystemChat(chat) if chat.overlay => Some(words(&tag_to_json(&chat.content))),
                    _ => None,
                })
                .collect();
            assert_eq!(notices, [notice], "{block} {fields:?}");
            lock(lp, None);
        }
    });
}
