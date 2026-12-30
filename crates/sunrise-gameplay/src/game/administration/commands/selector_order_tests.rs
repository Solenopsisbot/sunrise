//! The order `@e` and `@n` list entities in, as vanilla 26.3 `EntitySelector.addEntities` finds
//! them: with a search box, `EntitySectionStorage` order (sections, then the order each entity
//! joined its section); with none, `EntityLookup` order (the order they were added to the level).
//! Players are in both like any other entity. A selector of players only lists them as
//! `EntitySelector.findPlayers` does: in join order, or in the order they joined the level.
use crate::game::native_entity_refs::tests::{prepare_entity_ticking_neighborhood, with_game_at};
use crate::game::native_guest_turn_tests as guests;
use crate::game::server_side::{Dim, ServerTurn};
use sunrise_core::geometry::Vec3;
use sunrise_core::nbt::Tag;
use sunrise_core::position::ChunkPos;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

type Game<'a> = crate::game::ServerGame<'a>;

/// A server level with a stone floor at y 63, entity-ticking around the origin, and no player.
fn with_level(test: impl FnOnce(&mut Game<'_>, &mut ServerTurn)) {
    let root = crate::prepared_test_root::prepared_root(&[
        sunrise_core::prepared_test_support::SERVER_INPUTS,
        sunrise_core::prepared_test_support::WORLDGEN_INPUTS,
    ]);
    with_game_at(root, |game| {
        game.options.dedicated = Some(Vec::new());
        game.with_turn(|game, lp| {
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            game.build_registries();
            run(game, lp, "forceload add -16 -16 15 15");
            game.sync_tick_chunks(lp);
            assert!(game.entity_ticking_area(lp)(8, 8));
            run(game, lp, "fill 4 63 4 12 63 12 stone");
            test(game, lp);
        });
    });
}

/// [`with_level`] on a server with the players `conns`, joined in that order but in no level
/// until [`enter`].
fn with_players(conns: &[u32], test: impl FnOnce(&mut Game<'_>, &mut ServerTurn)) {
    with_level(|game, lp| {
        guests::open_fixture_hub(game, lp);
        for &conn in conns {
            guests::add_fixture_guest(game, conn);
        }
        test(game, lp);
    });
}

/// Adds the player `conn` to the level in place at `at`, tagged `tag`.
fn enter(game: &mut Game<'_>, lp: &mut ServerTurn, conn: u32, tag: &str, at: [f64; 3]) {
    let at = Vec3::new(at[0], at[1], at[2]);
    let motion = sunrise_sim::motion::PlayerMotion::new(game.motion, at);
    guests::give_admitted_guest_body(game, lp, conn, motion, false);
    run(game, lp, &format!("tag guest{conn} add {tag}"));
}

/// Run `command` as the console, which must succeed.
fn run(game: &mut Game<'_>, lp: &mut ServerTurn, command: &str) {
    assert!(
        game.as_console(lp, |g, lp| g.run_command(lp, command)),
        "{command}"
    );
}

/// Summon a `kind` at `at` tagged `tag`, with the further `nbt` fields.
fn summon(game: &mut Game<'_>, lp: &mut ServerTurn, tag: &str, kind: &str, at: &str, nbt: &str) {
    let command = format!("summon minecraft:{kind} {at} {{Tags:[\"{tag}\"]{nbt}}}");
    run(game, lp, &command);
}

/// The tags of what `selector` lists at `origin`, in the order `/execute as` runs them.
fn listed(game: &mut Game<'_>, lp: &mut ServerTurn, origin: &str, selector: &str) -> Vec<String> {
    run(game, lp, "data modify storage test:order seen set value []");
    // An empty selection fails the command.
    let command = format!(
        "execute positioned {origin} as {selector} run data modify storage test:order seen append from entity @s Tags[0]"
    );
    game.as_console(lp, |g, lp| g.run_command(lp, &command));
    let seen = game.score.storage.get("test:order").get("seen").cloned();
    let Some(Tag::List(tags)) = seen else {
        panic!("the list, got {seen:?}");
    };
    tags.into_iter()
        .map(|tag| match tag {
            Tag::String(tag) => tag.to_string().expect("a UTF-16 tag"),
            other => panic!("a tag, got {other:?}"),
        })
        .collect()
}

const SPOT: &str = "8.5 64 8.5";

#[test]
#[ignore = "daily"]
fn items_on_one_spot_keep_their_order_across_ticks_merges_and_respawns() {
    with_level(|game, lp| {
        let item = |game: &mut Game<'_>, lp: &mut ServerTurn, tag: &str, id: &str, more: &str| {
            let nbt = format!(",Item:{{id:\"minecraft:{id}\",{more}}}");
            summon(game, lp, tag, "item", SPOT, &nbt);
        };
        item(game, lp, "a", "stone", "count:1");
        item(game, lp, "b", "dirt", "count:1");
        item(game, lp, "c", "stone", "count:5");
        item(game, lp, "d", "oak_log", "count:1");
        const NEAR: &str = "@e[type=item,distance=..3]";
        let mut merged = false;
        for tick in 0..100 {
            let near = listed(game, lp, SPOT, NEAR);
            // The larger stone stack absorbs `a`; nothing else moves.
            merged |= near.len() == 3;
            let expected: &[&str] = if merged {
                &["b", "c", "d"]
            } else {
                &["a", "b", "c", "d"]
            };
            assert_eq!(near, expected, "tick {tick}");
            assert_eq!(listed(game, lp, SPOT, "@e[type=item]"), expected);
            game.tick_server(lp, false).unwrap();
        }
        assert!(merged, "the stone stacks merged");

        run(game, lp, "kill @e[tag=b]");
        item(game, lp, "e", "redstone", "count:1");
        assert_eq!(listed(game, lp, SPOT, NEAR), ["c", "d", "e"]);

        summon(
            game,
            lp,
            "f",
            "item",
            SPOT,
            ",Age:5998s,Item:{id:\"minecraft:gold_ingot\",count:1}",
        );
        assert_eq!(listed(game, lp, SPOT, NEAR), ["c", "d", "e", "f"]);
        for _ in 0..5 {
            game.tick_server(lp, false).unwrap();
        }
        assert_eq!(listed(game, lp, SPOT, NEAR), ["c", "d", "e"], "despawned");

        item(game, lp, "g", "emerald", "count:1");
        for tick in 0..20 {
            assert_eq!(
                listed(game, lp, SPOT, NEAR),
                ["c", "d", "e", "g"],
                "tick {tick}"
            );
            game.tick_server(lp, false).unwrap();
        }
    });
}

#[test]
#[ignore = "daily"]
fn every_entity_kind_on_one_spot_is_listed_in_the_order_it_was_added() {
    with_level(|game, lp| {
        const AT: &str = "8.5 68 8.5";
        // Unlike the order the storage families are walked in.
        let kinds = [
            ("armor_stand", ""),
            ("tnt", ",fuse:20000s"),
            ("item", ",Item:{id:\"minecraft:stone\",count:1}"),
            ("arrow", ""),
            ("pig", ",NoAI:1b"),
            ("experience_orb", ""),
            ("minecart", ""),
            ("marker", ""),
            ("oak_boat", ""),
            ("item_display", ""),
            (
                "falling_block",
                ",Time:1,BlockState:{Name:\"minecraft:sand\"}",
            ),
            ("interaction", ""),
            ("snowball", ""),
            ("trident", ""),
            ("end_crystal", ""),
            ("area_effect_cloud", ",Duration:100000"),
            ("zombie", ",NoAI:1b"),
        ];
        for (kind, more) in kinds {
            summon(game, lp, kind, kind, AT, &format!(",NoGravity:1b{more}"));
        }
        let mut expected: Vec<&str> = kinds.iter().map(|(kind, _)| *kind).collect();
        for tick in 0..20 {
            for selector in ["@e[distance=..6]", "@e"] {
                assert_eq!(
                    listed(game, lp, AT, selector),
                    expected,
                    "{selector} at tick {tick}"
                );
            }
            game.tick_server(lp, false).unwrap();
        }

        // A new entity goes last, whichever storage slot it takes.
        for kind in ["armor_stand", "minecart", "arrow"] {
            run(game, lp, &format!("kill @e[tag={kind}]"));
            expected.retain(|&tag| tag != kind);
        }
        for (tag, kind) in [("late_arrow", "arrow"), ("late_stand", "armor_stand")] {
            summon(game, lp, tag, kind, AT, ",NoGravity:1b");
            expected.push(tag);
        }
        for selector in ["@e[distance=..6]", "@e"] {
            // A killed mob-like entity can linger through its death; only the living are listed.
            assert_eq!(listed(game, lp, AT, selector), expected, "{selector}");
        }
    });
}

#[test]
#[ignore = "daily"]
fn a_search_box_lists_by_section_and_no_box_by_addition_with_ties_keeping_that_order() {
    with_level(|game, lp| {
        const ORIGIN: &str = "0.0 66.0 0.0";
        // `a`, `b` and `c` are equally far from the origin, `e` is nearer and `d` farther.
        for (tag, at) in [
            ("a", "1.5 66 1.5"),
            ("b", "1.5 66 -1.5"),
            ("c", "-1.5 66 1.5"),
            ("d", "1.5 62 1.5"),
            ("e", "1.25 66 1.25"),
        ] {
            summon(game, lp, tag, "marker", at, "");
        }
        // Section x -1 first; in x 0, z 0 before z -1, and y 3 before y 4.
        let sections = ["c", "d", "a", "e", "b"];
        let added = ["a", "b", "c", "d", "e"];
        for (selector, expected) in [
            ("@e[distance=..10]", &sections[..]),
            ("@e[x=-8,y=60,z=-8,dx=16,dy=16,dz=16]", &sections[..]),
            ("@e", &added[..]),
            // Limited to the level, with no search box.
            ("@e[x=0]", &added[..]),
            ("@e[distance=0..]", &added[..]),
            ("@e[distance=..10,limit=2]", &["c", "d"]),
            ("@e[limit=2]", &["a", "b"]),
            ("@e[distance=..10,sort=arbitrary,limit=3]", &["c", "d", "a"]),
            ("@e[distance=..10,sort=nearest]", &["e", "c", "a", "b", "d"]),
            ("@e[sort=nearest]", &["e", "a", "b", "c", "d"]),
            (
                "@e[distance=..10,sort=furthest]",
                &["d", "c", "a", "b", "e"],
            ),
            ("@e[sort=furthest]", &["d", "a", "b", "c", "e"]),
            ("@n[distance=..10,tag=!e]", &["c"]),
            ("@n[tag=!e]", &["a"]),
        ] {
            assert_eq!(listed(game, lp, ORIGIN, selector), expected, "{selector}");
        }

        const NEAR: &str = "@e[distance=..20]";
        run(game, lp, "tp @e[tag=a] 1.75 66 1.75");
        assert_eq!(listed(game, lp, ORIGIN, NEAR), sections, "the same section");
        run(game, lp, "tp @e[tag=a] 1.5 82 1.5");
        assert_eq!(listed(game, lp, ORIGIN, NEAR), ["c", "d", "e", "a", "b"]);
        run(game, lp, "tp @e[tag=a] 1.5 66 1.5");
        assert_eq!(
            listed(game, lp, ORIGIN, NEAR),
            ["c", "d", "e", "a", "b"],
            "it joined the section anew, after `e`"
        );
        assert_eq!(listed(game, lp, ORIGIN, "@e"), added);
    });
}

#[test]
#[ignore = "daily"]
fn a_selector_of_players_never_reads_the_other_entities() {
    with_level(|game, lp| {
        summon(game, lp, "a", "marker", SPOT, "");
        // `scores=` tracks every entity it reads.
        let mut tracked = |selector: &str| {
            let command = format!("execute if entity {selector}");
            game.as_console(lp, |g, lp| g.run_command(lp, &command));
            lp.common.lv.persist.scored_entities.len()
        };
        for selector in [
            "@a[scores={none=1}]",
            "@p[scores={none=1}]",
            "@r[scores={none=1}]",
            "@e[type=player,scores={none=1}]",
            "@e[level=0..,scores={none=1}]",
        ] {
            assert_eq!(tracked(selector), 0, "{selector}");
        }
        assert_eq!(tracked("@e[scores={none=1}]"), 1);
    });
}

#[test]
#[ignore = "daily"]
fn a_player_is_listed_among_the_entities_in_the_order_it_was_added() {
    with_players(&[12], |game, lp| {
        const ORIGIN: &str = "0.0 66.0 0.0";
        summon(game, lp, "a", "marker", "1.5 66 1.5", "");
        summon(game, lp, "b", "marker", "1.5 66 -1.5", "");
        enter(game, lp, 12, "p", [-1.5, 66.0, 1.5]);
        summon(game, lp, "c", "marker", "-1.5 66 1.5", "");
        summon(game, lp, "d", "marker", "1.25 66 1.25", "");
        // Section x -1 first; in x 0, z 0 before z -1.
        let sections = ["p", "c", "a", "d", "b"];
        for (selector, expected) in [
            ("@e", &["a", "b", "p", "c", "d"][..]),
            ("@e[x=0]", &["a", "b", "p", "c", "d"]),
            ("@e[limit=3]", &["a", "b", "p"]),
            ("@e[distance=..10]", &sections),
            ("@e[x=-8,y=60,z=-8,dx=16,dy=16,dz=16]", &sections),
            // `a`, `b`, `c` and the player are equally far.
            ("@e[sort=nearest]", &["d", "a", "b", "p", "c"]),
            ("@e[sort=furthest]", &["a", "b", "p", "c", "d"]),
            ("@e[distance=..10,sort=nearest]", &["d", "p", "c", "a", "b"]),
            (
                "@e[distance=..10,sort=furthest]",
                &["p", "c", "a", "b", "d"],
            ),
            ("@n[tag=!d]", &["a"]),
            ("@n[distance=..10,tag=!d]", &["p"]),
        ] {
            assert_eq!(listed(game, lp, ORIGIN, selector), expected, "{selector}");
        }
    });
}

#[test]
#[ignore = "daily"]
fn a_player_joins_a_section_after_the_entities_already_in_it() {
    with_players(&[12], |game, lp| {
        const ORIGIN: &str = "0.0 66.0 0.0";
        const NEAR: &str = "@e[distance=..40]";
        enter(game, lp, 12, "p", [1.5, 66.0, 1.5]);
        for (tag, at) in [
            ("a", "2.5 66 2.5"),
            ("b", "2.5 66 -2.5"),
            ("c", "-2.5 66 2.5"),
            ("d", "2.5 82 2.5"),
        ] {
            summon(game, lp, tag, "marker", at, "");
        }
        for (to, expected) in [
            ("1.75 66 1.75", ["c", "p", "a", "d", "b"]),
            ("1.5 82 1.5", ["c", "a", "d", "p", "b"]),
            ("1.5 66 -1.5", ["c", "a", "d", "b", "p"]),
            ("-1.5 66 1.5", ["c", "p", "a", "d", "b"]),
            // Back where it began, now after `a`.
            ("1.5 66 1.5", ["c", "a", "p", "d", "b"]),
        ] {
            run(game, lp, &format!("tp guest12 {to}"));
            assert_eq!(listed(game, lp, ORIGIN, NEAR), expected, "at {to}");
            assert_eq!(listed(game, lp, ORIGIN, "@e"), ["p", "a", "b", "c", "d"]);
        }
    });
}

#[test]
#[ignore = "daily"]
fn players_alone_are_listed_as_they_joined_the_server_or_the_level() {
    with_players(&[12, 13], |game, lp| {
        const ORIGIN: &str = "0.0 66.0 0.0";
        enter(game, lp, 13, "second", [1.5, 66.0, 1.5]);
        summon(game, lp, "a", "marker", "1.5 66 1.5", "");
        // A lower section than `second` is in.
        enter(game, lp, 12, "first", [-1.5, 66.0, 1.5]);
        let (joined, entered) = (["first", "second"], ["second", "first"]);
        for (selector, expected) in [
            ("@a", &joined[..]),
            ("@e[type=player]", &joined),
            ("@e[gamemode=!spectator]", &joined),
            ("@a[sort=nearest]", &joined),
            ("@p", &["first"]),
            ("@a[distance=..10]", &entered),
            ("@a[x=0]", &entered),
            ("@e[type=player,distance=..10]", &entered),
            ("@p[distance=..10]", &["second"]),
            ("@e", &["second", "a", "first"]),
            ("@e[distance=..10]", &["first", "second", "a"]),
            ("@e[type=!marker,distance=..10]", &joined),
        ] {
            assert_eq!(listed(game, lp, ORIGIN, selector), expected, "{selector}");
        }
    });
}

#[test]
#[ignore = "daily"]
fn each_level_lists_its_own_players_among_its_entities() {
    with_players(&[12, 13], |game, lp| {
        const ORIGIN: &str = "0.0 66.0 0.0";
        const NETHER: &str = "0.0 66.0 0.0 in minecraft:the_nether";
        game.set_root_dim(lp, Dim::Nether).unwrap();
        prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
        game.server
            .lan
            .as_mut()
            .unwrap()
            .hub
            .guests
            .update_connection(12, |guest| {
                guest.dimension = Dim::Nether.id().to_owned();
            });
        enter(game, lp, 12, "under", [1.5, 66.0, 1.5]);
        game.set_root_dim(lp, Dim::Overworld).unwrap();
        summon(game, lp, "a", "marker", "1.5 66 1.5", "");
        enter(game, lp, 13, "over", [1.5, 66.0, 1.5]);
        summon(game, lp, "b", "marker", "1.5 66 1.5", "");
        let every: Vec<&str> = game
            .loaded_level_order(lp)
            .into_iter()
            .flat_map(|dim| match dim {
                Dim::Overworld => &["a", "over", "b"][..],
                Dim::Nether => &["under"],
                _ => &[],
            })
            .copied()
            .collect();
        assert_eq!(listed(game, lp, ORIGIN, "@e"), every);
        for origin in [ORIGIN, NETHER] {
            assert_eq!(listed(game, lp, origin, "@a"), ["under", "over"]);
        }
        for (origin, all, players) in [
            (ORIGIN, &["a", "over", "b"][..], ["over"]),
            (NETHER, &["under"], ["under"]),
        ] {
            assert_eq!(listed(game, lp, origin, "@e[distance=..10]"), all);
            assert_eq!(listed(game, lp, origin, "@a[distance=..10]"), players);
        }
        // The player who runs the command is in their own level only.
        game.as_player(lp, 13, |game, lp| {
            for selector in ["@a[distance=..10]", "@e[distance=..10]"] {
                assert_eq!(listed(game, lp, NETHER, selector), ["under"], "{selector}");
            }
            assert_eq!(
                listed(game, lp, ORIGIN, "@e[distance=..10]"),
                ["a", "over", "b"]
            );
        })
        .unwrap();
    });
}
