use sunrise_gameplay::game::commands::items::Slot;
use {
    crate::game::load_resources, crate::settings::Settings, sunrise_gameplay_common::game::Options,
    sunrise_gameplay_common::game::Progress,
};

pub(crate) fn with_game(check: impl FnOnce(&mut sunrise_gameplay::game::ServerGame<'_>)) {
    let root = std::path::PathBuf::from(std::env::var_os("SUNRISE_TEST_RESOURCES").unwrap());
    let scratch = tempfile::tempdir().unwrap();
    let settings = Settings::default();
    let loaded = load_resources(
        sunrise_assets::resource_source::ResourceRoot::directory(root.clone()),
        Vec::new(),
        None,
        &root,
        &settings,
        std::time::Instant::now(),
        false,
        sunrise_gameplay_common::game::execution_role::ExecutionRole::IntegratedServer,
        &Progress::new(),
        &mut |_, _| unreachable!(),
    )
    .unwrap();
    let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
    options.resources = root.clone();
    options.game_dir = Some(scratch.path().to_path_buf());
    options.execution_role =
        sunrise_gameplay_common::game::execution_role::ExecutionRole::IntegratedServer;
    let mut game = sunrise_gameplay::game::ServerGame::new(
        &loaded.resources,
        loaded.pack,
        options,
        settings.sim_settings(),
        None,
        crate::game::profile_resolver,
    )
    .unwrap();
    game.with_turn(|game, lp| {
        game.build_registries();

        game.set_allow_commands(true);
        lp.common.lv.world.chunks.insert(
            (0, 0),
            std::sync::Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)),
        );
        lp.common
            .lv
            .block_ticks
            .add_empty_chunk(sunrise_core::position::ChunkPos::new(0, 0))
            .unwrap();
        assert!(game.run_command(lp, "forceload add 0 0"));
    });
    check(&mut game);
}

#[test]
#[ignore = "daily"]
fn item_replace_jukebox_accepts_music_disc_cat() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            assert!(game.run_command(lp, "setblock 4 200 4 jukebox"));
            assert!(game.run_command(
                lp,
                "item replace block 4 200 4 container.0 with minecraft:music_disc_cat"
            ));
            assert_eq!(
                game.slot_get(lp, &Slot::Block([4, 200, 4], 0))
                    .map(|s| (s.item.to_string(), s.count)),
                Some(("minecraft:music_disc_cat".into(), 1))
            );
        });
    });
}

#[test]
#[ignore = "daily"]
fn loot_empty_replace_jukebox_preserves_music_disc_13() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            assert!(game.run_command(lp, "setblock 4 200 4 jukebox"));
            assert!(game.run_command(
                lp,
                "item replace block 4 200 4 container.0 with minecraft:music_disc_13"
            ));
            assert_eq!(
                game.slot_get(lp, &Slot::Block([4, 200, 4], 0))
                    .unwrap()
                    .item
                    .as_ref(),
                "minecraft:music_disc_13"
            );
            assert!(game.run_command(
                lp,
                r#"loot replace block 4 200 4 container.0 1 loot {"pools":[]}"#
            ));
            assert_eq!(
                game.slot_get(lp, &Slot::Block([4, 200, 4], 0))
                    .map(|s| (s.item.to_string(), s.count)),
                Some(("minecraft:music_disc_13".into(), 1))
            );
        });
    });
}

#[test]
#[ignore = "daily"]
fn loot_replace_furnace_fuel_refuses_non_fuel() {
    with_game(|game| {
        game.with_turn(|game, lp| {
        assert!(game.run_command(lp, "setblock 4 200 4 furnace"));
        assert!(game.run_command(lp, "item replace block 4 200 4 container.1 with minecraft:coal 3"));
        assert!(game.run_command(lp, r#"loot replace block 4 200 4 container.1 1 loot {"pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:diamond"}]}]}"#));
        assert_eq!(
            game.slot_get(lp, &Slot::Block([4, 200, 4], 1))
                .map(|s| (s.item.to_string(), s.count)),
            Some(("minecraft:coal".into(), 3))
        );
    });
    });
}

#[test]
#[ignore = "daily"]
fn item_commands_bypass_block_acceptance() {
    with_game(|game| {
        game.with_turn(|game, lp| {
        for slot in [1, 2] {
            // Destroy first so repeated rows also place a fresh container.
            assert!(game.run_command(lp, "setblock 4 200 4 furnace destroy"));
            assert!(game.run_command(lp, &format!(
                "item replace block 4 200 4 container.{slot} with minecraft:diamond 2"
            )));
            assert_eq!(
                game.slot_get(lp, &Slot::Block([4, 200, 4], slot))
                    .map(|s| (s.item.to_string(), s.count)),
                Some(("minecraft:diamond".into(), 2))
            );
            assert!(game.run_command(lp, &format!(
                r#"item modify block 4 200 4 container.{slot} {{"type":"minecraft:set_count","count":3}}"#
            )));
            assert_eq!(
                game.slot_get(lp, &Slot::Block([4, 200, 4], slot))
                    .map(|s| (s.item.to_string(), s.count)),
                Some(("minecraft:diamond".into(), 3))
            );
        }
        for modify in [false, true] {
            assert!(game.run_command(lp, "setblock 4 200 4 jukebox destroy"));
            assert!(game.run_command(
                lp, "item replace block 4 200 4 container.0 with minecraft:music_disc_cat"
            ));
            let command = if modify {
                r#"item modify block 4 200 4 container.0 {"type":"minecraft:set_count","count":0}"#
            } else {
                "item replace block 4 200 4 container.0 with minecraft:air"
            };
            assert!(game.run_command(lp, command));
            assert!(game.slot_get(lp, &Slot::Block([4, 200, 4], 0)).is_none());
        }
    })
    });
}

#[test]
#[ignore = "daily"]
fn empty_loot_preserves_restricted_slots_but_clears_chest() {
    with_game(|game| {
        game.with_turn(|game, lp| {
        for (block, slot, item) in [
            ("furnace", 1, "coal"),
            ("furnace", 2, "iron_ingot"),
            ("brewing_stand", 0, "potion"),
            ("chiseled_bookshelf", 0, "book"),
            ("crafter{disabled_slots:[I;0]}", 0, "diamond"),
            ("chest", 0, "diamond"),
        ] {
            // An unchanged block state makes `setblock ... replace` fail.
            assert!(game.run_command(lp, &format!("setblock 4 200 4 {block} destroy")));
            assert!(game.run_command(lp, &format!(
                "item replace block 4 200 4 container.{slot} with minecraft:{item}"
            )));
            assert!(game.run_command(lp, &format!(
                r#"loot replace block 4 200 4 container.{slot} 1 loot {{"pools":[]}}"#
            )));
            let actual = game
                .slot_get(lp, &Slot::Block([4, 200, 4], slot))
                .map(|s| (s.item.to_string(), s.count));
            let expected = if block == "chest" {
                None
            } else {
                Some((format!("minecraft:{item}"), 1))
            };
            assert_eq!(actual, expected, "{block} slot {slot}");
        }
        assert!(game.run_command(lp, "setblock 4 200 4 chest destroy"));
        assert!(game.run_command(lp, r#"loot replace block 4 200 4 container.0 1 loot {"pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:diamond"}]}]}"#));
        assert_eq!(
            game.slot_get(lp, &Slot::Block([4, 200, 4], 0))
                .map(|s| (s.item.to_string(), s.count)),
            Some(("minecraft:diamond".into(), 1))
        );
    });
    });
}

/// `loot replace` with a `mine` source takes a drop only into a slot that accepts it
/// (`Container.canPlaceItem`): a furnace's fuel slot takes the coal an ore drops, refuses the
/// raw iron another ore drops and keeps what it held, while the input slot takes the raw iron.
#[test]
#[ignore = "daily"]
fn loot_replace_mine_fills_an_accepting_slot_and_leaves_a_refusing_one() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            let slot = |game: &mut sunrise_gameplay::game::ServerGame<'_>,
                        lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
                        n| {
                game.slot_get(lp, &Slot::Block([4, 200, 4], n))
                    .map(|s| (s.item.to_string(), s.count))
            };
            assert!(game.run_command(lp, "setblock 4 200 4 furnace"));
            // Accepts: a diamond pickaxe mines one coal out of coal ore, and coal is fuel.
            assert!(game.run_command(lp, "setblock 6 200 4 coal_ore"));
            assert!(game.run_command(
                lp,
                "loot replace block 4 200 4 container.1 1 mine 6 200 4 minecraft:diamond_pickaxe"
            ));
            assert_eq!(slot(game, lp, 1), Some(("minecraft:coal".into(), 1)));
            // Refuses: iron ore drops raw iron, which is not fuel; the coal stays.
            assert!(game.run_command(lp, "setblock 6 200 4 iron_ore"));
            assert!(game.run_command(
                lp,
                "loot replace block 4 200 4 container.1 1 mine 6 200 4 minecraft:diamond_pickaxe"
            ));
            assert_eq!(slot(game, lp, 1), Some(("minecraft:coal".into(), 1)));
            // The same drop goes into the input slot, which takes anything.
            assert!(game.run_command(
                lp,
                "loot replace block 4 200 4 container.0 1 mine 6 200 4 minecraft:diamond_pickaxe"
            ));
            assert_eq!(slot(game, lp, 0), Some(("minecraft:raw_iron".into(), 1)));
        });
    });
}

/// The same for a `kill` source: a sheared sheep's loot is mutton, which a furnace's input slot
/// takes and its fuel slot refuses, leaving the coal there.
#[test]
#[ignore = "daily"]
fn loot_replace_kill_fills_an_accepting_slot_and_leaves_a_refusing_one() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            let slot = |game: &mut sunrise_gameplay::game::ServerGame<'_>,
                        lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
                        n| {
                game.slot_get(lp, &Slot::Block([4, 200, 4], n))
                    .map(|s| (s.item.to_string(), s.count))
            };
            assert!(game.run_command(lp, "setblock 4 200 4 furnace"));
            assert!(game.run_command(lp, "summon minecraft:sheep 8 200 8 {Sheared:1b,NoAI:1b}"));
            assert!(game.run_command(
                lp,
                "item replace block 4 200 4 container.1 with minecraft:coal 3"
            ));
            // Refuses: mutton is not fuel.
            assert!(game.run_command(
                lp,
                "loot replace block 4 200 4 container.1 1 kill @e[type=minecraft:sheep,limit=1]"
            ));
            assert_eq!(slot(game, lp, 1), Some(("minecraft:coal".into(), 3)));
            // Accepts: the input slot takes the mutton (one or two of it).
            assert!(game.run_command(
                lp,
                "loot replace block 4 200 4 container.0 1 kill @e[type=minecraft:sheep,limit=1]"
            ));
            let (item, count) = slot(game, lp, 0).expect("the input slot took the drop");
            assert_eq!(item, "minecraft:mutton");
            assert!((1..=2).contains(&count), "{count}");
        });
    });
}

/// `with_prepared_game` with the world's tables loaded, so that `/loot` can roll.
pub(super) fn with_loot_game(check: impl FnOnce(&mut sunrise_gameplay::game::ServerGame<'_>)) {
    let _publication = sunrise_sim::datapack_net::isolate_server_publication();
    with_prepared_game(|game| {
        game.with_turn(|game, lp| game.reload_datapacks(lp, true, &[]).unwrap());
        check(game);
    });
}

/// An inline table that drops one stack of each of `items`, in order.
fn drops(items: &[&str]) -> String {
    let pools: Vec<String> = items
        .iter()
        .map(|item| {
            format!(r#"{{rolls:1,entries:[{{type:"minecraft:item",name:"minecraft:{item}"}}]}}"#)
        })
        .collect();
    format!("{{pools:[{}]}}", pools.join(","))
}

/// The message of `loot replace <target> loot <items>` and the result `execute store` kept: -7
/// when the command ended without one.
pub(super) fn loot_replace(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
    target: &str,
    items: &[&str],
) -> (String, i32) {
    loot_replace_from(game, lp, target, &drops(items))
}

/// `loot_replace` with the inline `table`.
fn loot_replace_from(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
    target: &str,
    table: &str,
) -> (String, i32) {
    game.run_command(lp, "scoreboard objectives add lr dummy");
    assert!(game.run_command(lp, "scoreboard players set r lr -7"));
    game.server.chat_capture = Some(Vec::new());
    game.run_command(
        lp,
        &format!("execute store result score r lr run loot replace {target} loot {table}"),
    );
    let said = game.server.chat_capture.take().unwrap();
    assert_eq!(said.len(), 1, "{target}: {said:?}");
    (
        said[0].plain(),
        game.score.board.score("r", "lr").unwrap().value,
    )
}

/// What each slot of the block at 4 200 4 holds, without the namespace.
fn held(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
    slots: std::ops::Range<usize>,
) -> Vec<String> {
    slots
        .map(|i| {
            game.slot_get(lp, &Slot::Block([4, 200, 4], i))
                .map_or_else(String::new, |s| s.item.replace("minecraft:", ""))
        })
        .collect()
}

const UNEXPECTED: &str = "An unexpected error occurred while trying to execute that command";

/// `LootCommand.blockReplace` checks the first slot only: a range past the last one writes the
/// slots there are, an empty stack where the drops ran out, and then the container's index
/// exception ends the command with no result.
#[test]
#[ignore = "daily"]
fn loot_replace_block_past_the_last_slot_writes_the_slots_and_fails() {
    with_loot_game(|game| {
        game.with_turn(|game, lp| {
            let stones = ["stone"; 5];
            for (range, items, expected, message, result) in [
                (
                    "container.4 5",
                    &stones[..],
                    ["dirt", "dirt", "dirt", "dirt", "stone"],
                    UNEXPECTED,
                    -7,
                ),
                (
                    "container.2 10",
                    &stones[..1],
                    ["dirt", "dirt", "stone", "", ""],
                    UNEXPECTED,
                    -7,
                ),
                (
                    "container.2 3",
                    &stones[..1],
                    ["dirt", "dirt", "stone", "", ""],
                    "Dropped 3 items",
                    3,
                ),
                // Without a count, the range is as long as the drops.
                (
                    "container.4",
                    &stones[..2],
                    ["dirt", "dirt", "dirt", "dirt", "stone"],
                    UNEXPECTED,
                    -7,
                ),
                (
                    "container.4 0",
                    &stones[..1],
                    ["dirt"; 5],
                    "Dropped 0 items",
                    0,
                ),
            ] {
                assert!(game.run_command(lp, "setblock 4 200 4 hopper destroy"));
                for slot in 0..5 {
                    assert!(game.run_command(
                        lp,
                        &format!("item replace block 4 200 4 container.{slot} with dirt 2")
                    ));
                }
                let said = loot_replace(game, lp, &format!("block 4 200 4 {range}"), items);
                assert_eq!(said, (message.to_owned(), result), "{range}");
                assert_eq!(held(game, lp, 0..5), expected, "{range}");
            }
        });
    });
}

/// The first slot is refused by its number, whatever the count, and a block that is no
/// container by its position.
#[test]
#[ignore = "daily"]
fn loot_replace_block_names_the_slot_the_container_does_not_have() {
    with_loot_game(|game| {
        game.with_turn(|game, lp| {
            for (block, range, message) in [
                ("hopper", "container.5 1", "The target does not have slot 5"),
                ("hopper", "container.5 0", "The target does not have slot 5"),
                ("hopper", "inventory.0 1", "The target does not have slot 9"),
                (
                    "hopper",
                    "weapon.mainhand 1",
                    "The target does not have slot 98",
                ),
                (
                    "jukebox",
                    "container.1 1",
                    "The target does not have slot 1",
                ),
                (
                    "decorated_pot",
                    "container.1 1",
                    "The target does not have slot 1",
                ),
                (
                    "stone",
                    "container.0 1",
                    "Target position 4, 200, 4 is not a container",
                ),
                (
                    "ender_chest",
                    "hotbar.0 1",
                    "Target position 4, 200, 4 is not a container",
                ),
            ] {
                assert!(game.run_command(lp, &format!("setblock 4 200 4 {block} destroy")));
                let said = loot_replace(game, lp, &format!("block 4 200 4 {range}"), &["stone"]);
                assert_eq!(said, (message.to_owned(), 0), "{block} {range}");
            }
            // `hotbar.8` is slot 8 of any container, and slot 9 comes after it.
            assert!(game.run_command(lp, "setblock 4 200 4 chest destroy"));
            let said = loot_replace(game, lp, "block 4 200 4 hotbar.8 2", &["stone", "dirt"]);
            assert_eq!(said, ("Dropped 2 items".to_owned(), 2));
            assert_eq!(held(game, lp, 7..11), ["", "stone", "dirt", ""]);
        });
    });
}

/// Past the last slot each container does what its own `canPlaceItem` and `setItem` do: most
/// throw, a brewing stand and a chiseled bookshelf only for an item they take, and a jukebox
/// never.
#[test]
#[ignore = "daily"]
fn loot_replace_block_past_the_last_slot_follows_each_container() {
    with_loot_game(|game| {
        game.with_turn(|game, lp| {
            let failed = (UNEXPECTED, -7);
            let none = ("Dropped 0 items", 0);
            for (block, range, item, expected) in [
                ("chest", "container.26 2", "stone", failed),
                ("shulker_box", "container.26 2", "stone", failed),
                ("furnace", "container.2 2", "stone", failed),
                ("furnace", "container.2 1", "stone", none),
                ("crafter", "container.8 2", "stone", failed),
                ("oak_shelf", "container.2 2", "stone", failed),
                ("brewing_stand", "container.4 3", "stone", none),
                ("brewing_stand", "container.4 3", "potion", failed),
                ("chiseled_bookshelf", "container.5 2", "stone", none),
                ("chiseled_bookshelf", "container.5 2", "book", failed),
                ("jukebox", "container.0 3", "stone", none),
                (
                    "jukebox",
                    "container.0 3",
                    "music_disc_cat",
                    ("Dropped 3 items", 3),
                ),
                (
                    "jukebox",
                    "container.0 2147483647",
                    "music_disc_cat",
                    ("Dropped 3 items", 3),
                ),
            ] {
                assert!(game.run_command(lp, &format!("setblock 4 200 4 {block} destroy")));
                let said = loot_replace(game, lp, &format!("block 4 200 4 {range}"), &[item; 3]);
                assert_eq!(
                    said,
                    (expected.0.to_owned(), expected.1),
                    "{block} {range} {item}"
                );
            }
            assert_eq!(held(game, lp, 0..1), ["music_disc_cat"]);
        });
    });
}

/// `JukeboxBlockEntity.canPlaceItem` asks for the stack's `jukebox_playable`, in the jukebox's
/// slot and past it: a disc without it is refused, and any item with it is taken.
#[test]
#[ignore = "daily"]
fn loot_replace_block_offers_a_jukebox_the_stacks_own_song() {
    with_loot_game(|game| {
        game.with_turn(|game, lp| {
            for (item, components, expected, holds) in [
                (
                    "stone",
                    r#"{"minecraft:jukebox_playable":"minecraft:cat"}"#,
                    ("Dropped 2 items", 2),
                    "stone",
                ),
                (
                    "music_disc_cat",
                    r#"{"!minecraft:jukebox_playable":{}}"#,
                    ("Dropped 0 items", 0),
                    "",
                ),
            ] {
                assert!(game.run_command(lp, "setblock 4 200 4 jukebox destroy"));
                let table = format!(
                    r#"{{"pools":[{{"rolls":2,"entries":[{{"type":"minecraft:item","name":"minecraft:{item}","modifier":{{"type":"minecraft:set_components","components":{components}}}}}]}}]}}"#
                );
                let said = loot_replace_from(game, lp, "block 4 200 4 container.0 2", &table);
                assert_eq!(said, (expected.0.to_owned(), expected.1), "{item}");
                assert_eq!(held(game, lp, 0..1), [holds], "{item}");
            }
        });
    });
}

/// A single chest ends at `inventory.17`: slot 26 is written before the index exception ends the
/// command, however long the range is.
#[test]
#[ignore = "daily"]
fn loot_replace_block_fills_a_chests_last_slot_and_then_fails() {
    with_loot_game(|game| {
        game.with_turn(|game, lp| {
            for count in [2, i32::MAX] {
                assert!(game.run_command(lp, "setblock 4 200 4 chest destroy"));
                let target = format!("block 4 200 4 inventory.17 {count}");
                let said = loot_replace(game, lp, &target, &["stone", "dirt"]);
                assert_eq!(said, (UNEXPECTED.to_owned(), -7), "{count}");
                assert_eq!(held(game, lp, 25..27), ["", "stone"], "{count}");
            }
        });
    });
}

/// A decorated pot has one slot and counts every stack offered to another.
#[test]
#[ignore = "daily"]
fn loot_replace_block_counts_every_stack_offered_to_a_pot() {
    with_loot_game(|game| {
        game.with_turn(|game, lp| {
            let catalog = game.res.shared_items();
            let item = |lp: &sunrise_gameplay::game::server_side::ServerTurn| {
                sunrise_gameplay_common::game::spill_common::saved_entity(
                    &lp.common.lv.world,
                    [4, 200, 4],
                )
                .and_then(|tag| {
                    sunrise_sim::save::item_from_nbt(tag.get("item")?, &catalog)
                        .map(|s| s.item.to_string())
                })
            };
            assert!(game.run_command(lp, "setblock 4 200 4 decorated_pot"));
            for (count, items, message, result, holds) in [
                (
                    1,
                    &["stone"][..],
                    "Dropped 1 [Stone]",
                    1,
                    Some("minecraft:stone"),
                ),
                (
                    4,
                    &["dirt", "stone"],
                    "Dropped 4 items",
                    4,
                    Some("minecraft:dirt"),
                ),
                (1, &[], "Dropped 0 [Air]", 1, None),
                (
                    i32::MAX,
                    &["stone"],
                    "Dropped 2147483647 items",
                    i32::MAX,
                    Some("minecraft:stone"),
                ),
            ] {
                let target = format!("block 4 200 4 container.0 {count}");
                let said = loot_replace(game, lp, &target, items);
                assert_eq!(said, (message.to_owned(), result), "{count}");
                assert_eq!(item(lp).as_deref(), holds, "{count}");
            }
        });
    });
}

/// `LootCommand.setSlots` counts slots up by number and passes over one the entity does not
/// have, so a range past an entity's slots still succeeds.
#[test]
#[ignore = "daily"]
fn loot_replace_entity_passes_over_the_slots_an_entity_does_not_have() {
    with_loot_game(|game| {
        game.with_turn(|game, lp| {
            for (entity, range, items, message, result) in [
                // 98 and 99 are the hands; 100 to 102 refuse a pumpkin, 103 is the head.
                (
                    "armor_stand",
                    "weapon.mainhand 9",
                    &["carved_pumpkin"; 9][..],
                    "Dropped 3 items",
                    3,
                ),
                (
                    "armor_stand",
                    "armor.feet 10",
                    &["carved_pumpkin"; 9],
                    "Dropped 1 [Carved Pumpkin]",
                    1,
                ),
                (
                    "armor_stand",
                    "container.0 1",
                    &["stone"],
                    "Dropped 0 items",
                    0,
                ),
                (
                    "zombie",
                    "container.0 2147483647",
                    &["stone"],
                    "Dropped 8 items",
                    8,
                ),
                (
                    "chest_minecart",
                    "container.26 5",
                    &["stone"; 5],
                    "Dropped 1 [Stone]",
                    1,
                ),
                (
                    "chest_minecart",
                    "container.27 1",
                    &["stone"],
                    "Dropped 0 items",
                    0,
                ),
                (
                    "chest_minecart",
                    "hotbar.8 2",
                    &["stone"; 2],
                    "Dropped 2 items",
                    2,
                ),
            ] {
                assert!(game.run_command(
                    lp,
                    &format!(r#"summon {entity} 4 200 4 {{Tags:["t"],NoGravity:1b}}"#)
                ));
                let said = loot_replace(game, lp, &format!("entity @e[tag=t] {range}"), items);
                assert_eq!(said, (message.to_owned(), result), "{entity} {range}");
                assert!(game.run_command(lp, "kill @e[tag=t]"));
                game.run_command(lp, "tag @e[tag=t] remove t");
            }
            // One target without the slot does not stop the next.
            for entity in ["armor_stand", "chest_minecart"] {
                assert!(game.run_command(
                    lp,
                    &format!(r#"summon {entity} 4 200 4 {{Tags:["t"],NoGravity:1b}}"#)
                ));
            }
            let said = loot_replace(game, lp, "entity @e[tag=t] container.26 2", &["stone"; 2]);
            assert_eq!(said, ("Dropped 1 [Stone]".to_owned(), 1));
        });
    });
}

fn with_prepared_game(check: impl FnOnce(&mut sunrise_gameplay::game::ServerGame<'_>)) {
    let root = crate::prepared_test_root::prepared_root(&[]);
    let scratch = tempfile::tempdir().unwrap();
    let settings = Settings::default();
    let loaded = load_resources(
        sunrise_assets::resource_source::ResourceRoot::directory(root.clone()),
        Vec::new(),
        None,
        &root,
        &settings,
        std::time::Instant::now(),
        false,
        sunrise_gameplay_common::game::execution_role::ExecutionRole::IntegratedServer,
        &Progress::new(),
        &mut |_, _| unreachable!(),
    )
    .unwrap();
    let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
    options.resources = root.clone();
    options.game_dir = Some(scratch.path().to_path_buf());
    options.execution_role =
        sunrise_gameplay_common::game::execution_role::ExecutionRole::IntegratedServer;
    let mut game = sunrise_gameplay::game::ServerGame::new(
        &loaded.resources,
        loaded.pack,
        options,
        settings.sim_settings(),
        None,
        crate::game::profile_resolver,
    )
    .unwrap();
    game.with_turn(|game, lp| {
        game.build_registries();
        game.set_allow_commands(true);
        lp.common.lv.world.chunks.insert(
            (0, 0),
            std::sync::Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)),
        );
        lp.common
            .lv
            .block_ticks
            .add_empty_chunk(sunrise_core::position::ChunkPos::new(0, 0))
            .unwrap();
        assert!(game.run_command(lp, "forceload add 0 0"));
    });
    check(&mut game);
}

/// `HopperBlockEntity.setItem` and `AbstractFurnaceBlockEntity.setItem` (when overwriting
/// slot 0 with the same item & components) omit `setChanged()`, so `/item replace block`
/// does not schedule an adjacent comparator until a later neighbor update arrives, while
/// `/loot insert` explicitly calls `container.setChanged()` and updates immediately.
#[test]
#[ignore = "daily"]
fn hopper_and_furnace_item_replace_comparator_notifications_match_vanilla() {
    use sunrise_core::{
        position::BlockPos,
        ticks::{TickArea, TickTypeId},
    };
    use sunrise_gameplay_common::game::GameGameExt1 as _;
    let _publication = sunrise_sim::datapack_net::isolate_server_publication();
    with_prepared_game(|game| {
        game.with_turn(|game, lp| {
            game.reload_datapacks(lp, true, &[]).unwrap();
            let output = |lp: &sunrise_gameplay::game::server_side::ServerTurn, pos: BlockPos| {
                lp.common
                    .lv
                    .block_ticks
                    .comparator_outputs
                    .get(&pos)
                    .copied()
                    .unwrap_or(0)
            };
            let scheduled = |game: &sunrise_gameplay::game::ServerGame<'_>,
                             lp: &sunrise_gameplay::game::server_side::ServerTurn,
                             pos: BlockPos| {
                let state = lp.common.lv.world.block(pos.x, pos.y, pos.z);
                let kind = TickTypeId(u32::from(game.res.behaviours().block(state).0));
                lp.common.lv.block_ticks.blocks.has_scheduled(pos, kind)
            };
            let tick = |game: &mut sunrise_gameplay::game::ServerGame<'_>,
                        lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
                        pos: BlockPos| {
                lp.common
                    .lv
                    .block_ticks
                    .blocks
                    .clear_area(TickArea::new(pos, pos));
                game.with_level(lp, |b, level, ticks| {
                    b.scheduled_block_tick(level, ticks, pos)
                });
            };

            assert!(game.run_command(lp, "fill 2 199 3 14 199 7 minecraft:stone"));

            // 1. Hopper + /item replace block: no comparator tick until a neighbor update,
            // while still marking the chunk modified for save persistence.
            let hopper_comp = BlockPos::new(4, 200, 5);
            assert!(game.run_command(lp, "setblock 4 200 4 minecraft:hopper"));
            assert!(game.run_command(lp, "setblock 4 200 5 minecraft:comparator[facing=north]"));
            tick(game, lp, hopper_comp);
            assert_eq!(output(lp, hopper_comp), 0);
            assert!(!scheduled(game, lp, hopper_comp));

            lp.common.lv.world.modified.clear();
            assert!(game.run_command(
                lp,
                "item replace block 4 200 4 container.0 with minecraft:stone 64"
            ));
            assert!(lp.common.lv.world.modified.contains(&(0, 0)));
            assert!(!scheduled(game, lp, hopper_comp));
            assert_eq!(output(lp, hopper_comp), 0);
            assert!(game.run_command(lp, "setblock 4 200 6 minecraft:stone"));
            assert!(scheduled(game, lp, hopper_comp));
            tick(game, lp, hopper_comp);
            assert_eq!(output(lp, hopper_comp), 3);

            // 2. Hopper + /loot insert: LootCommand calls container.setChanged() immediately.
            let loot_hopper_comp = BlockPos::new(8, 200, 5);
            assert!(game.run_command(lp, "setblock 8 200 4 minecraft:hopper"));
            assert!(game.run_command(lp, "setblock 8 200 5 minecraft:comparator[facing=north]"));
            tick(game, lp, loot_hopper_comp);
            assert!(!scheduled(game, lp, loot_hopper_comp));

            assert!(game.run_command(lp, "loot insert 8 200 4 loot minecraft:blocks/stone"));
            assert!(scheduled(game, lp, loot_hopper_comp));
            tick(game, lp, loot_hopper_comp);
            assert_eq!(output(lp, loot_hopper_comp), 1);

            // 3. Chest + /item replace block: BaseContainerBlockEntity calls setChanged().
            let chest_comp = BlockPos::new(10, 200, 5);
            assert!(game.run_command(lp, "setblock 10 200 4 minecraft:chest"));
            assert!(game.run_command(lp, "setblock 10 200 5 minecraft:comparator[facing=north]"));
            tick(game, lp, chest_comp);
            assert!(!scheduled(game, lp, chest_comp));

            assert!(game.run_command(
                lp,
                "item replace block 10 200 4 container.0 with minecraft:stone 64"
            ));
            assert!(scheduled(game, lp, chest_comp));
            tick(game, lp, chest_comp);
            assert_eq!(output(lp, chest_comp), 1);

            // 4. Furnace slot 0: new item triggers comparator; same item & components does not,
            // while still marking the chunk modified for save persistence.
            let furnace_comp = BlockPos::new(12, 200, 5);
            assert!(game.run_command(lp, "setblock 12 200 4 minecraft:furnace"));
            assert!(game.run_command(lp, "setblock 12 200 5 minecraft:comparator[facing=north]"));
            tick(game, lp, furnace_comp);
            assert!(!scheduled(game, lp, furnace_comp));

            assert!(game.run_command(
                lp,
                "item replace block 12 200 4 container.0 with minecraft:iron_ore 1"
            ));
            assert!(scheduled(game, lp, furnace_comp));
            tick(game, lp, furnace_comp);
            assert_eq!(output(lp, furnace_comp), 1);

            lp.common.lv.world.modified.clear();
            assert!(game.run_command(
                lp,
                "item replace block 12 200 4 container.0 with minecraft:iron_ore 64"
            ));
            assert!(lp.common.lv.world.modified.contains(&(0, 0)));
            assert!(!scheduled(game, lp, furnace_comp));
            assert_eq!(output(lp, furnace_comp), 1);

            assert!(game.run_command(lp, "setblock 12 200 6 minecraft:stone"));
            assert!(scheduled(game, lp, furnace_comp));
            tick(game, lp, furnace_comp);
            assert_eq!(output(lp, furnace_comp), 5);
        });
    });
}

use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
