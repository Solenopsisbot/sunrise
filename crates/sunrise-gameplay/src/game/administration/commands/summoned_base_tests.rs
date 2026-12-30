//! What `/summon` gives an area effect cloud and an ominous item spawner beyond their own fields (`Entity.load`).
use crate::game::{
    ServerGame,
    commands::data::{DataRef, entity_key},
    native_entity_refs::tests::{prepare_entity_ticking_neighborhood, with_game_at},
    persist::EntitySnapshot,
    server_side::ServerTurn,
};
use std::collections::HashSet;
use sunrise_core::nbt::Tag;
use sunrise_core::position::ChunkPos;
use sunrise_core::prepared_test_support::{SERVER_INPUTS, WORLDGEN_INPUTS};
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_gameplay_common::game::commands_common::{CommandsCommonGameExt2 as _, Target};
use sunrise_sim::store::{
    base::SHARED_FLAG_GLOWING, classes_generated::OminousItemSpawnerC, entity_store::SyncBits,
    occupant::ServerOccupant,
};

fn tags(tag: Option<&Tag>) -> Vec<String> {
    let Some(Tag::List(tags)) = tag else {
        return Vec::new();
    };
    let mut names: Vec<_> = tags
        .iter()
        .map(|t| match t {
            Tag::String(name) => name.to_string_lossy(),
            other => panic!("{other:?}"),
        })
        .collect();
    names.sort_unstable();
    names
}

/// The compound `/data get` shows and, for a kind that saves, the one its chunk is saved with.
fn shown_and_saved(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    t: Target,
) -> (Tag, Option<Tag>) {
    let read = game.data_of(lp, &DataRef::Entity(t)).unwrap();
    let uuid = sunrise_sim::entity_nbt::uuid(&read);
    let (chunks, failed) =
        game.snapshot_entity_chunks(lp, &HashSet::from([(0, 0)]), EntitySnapshot::Save);
    assert!(failed.is_empty());
    let saved = chunks
        .iter()
        .flat_map(|(_, tags)| tags)
        .find(|tag| sunrise_sim::entity_nbt::uuid(tag) == uuid)
        .cloned();
    (read, saved)
}

fn shown_and_saved_tags(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    t: Target,
) -> [Vec<String>; 2] {
    let (read, saved) = shown_and_saved(game, lp, t);
    let saved = saved.expect("saved with its chunk");
    [tags(read.get("Tags")), tags(saved.get("Tags"))]
}

#[test]
#[ignore = "daily"]
fn a_summoned_cloud_and_item_spawner_keep_their_tags_and_name() {
    let root = crate::prepared_test_root::prepared_root(&[WORLDGEN_INPUTS, SERVER_INPUTS]);
    with_game_at(root, |game| {
        game.with_turn(|game, lp| {
            for (kind, own) in [
                ("minecraft:area_effect_cloud", "Duration:600"),
                (
                    "minecraft:ominous_item_spawner",
                    r#"spawn_item_after_ticks:500L,item:{id:"minecraft:stone",count:1}"#,
                ),
            ] {
                let nbt = format!(r#"{{{own},Tags:["a","b"],CustomName:"Cloudy",Glowing:1b}}"#);
                let t = game
                    .summon_with_nbt(lp, kind, [4.5, 200.0, 4.5], &nbt)
                    .unwrap()
                    .expect("it is live");
                assert_eq!(game.target_base_name(lp, t).plain(), "Cloudy", "{kind}");
                assert_eq!(
                    shown_and_saved_tags(game, lp, t),
                    [["a", "b"], ["a", "b"]],
                    "{kind}"
                );
                let base = entity_key(lp, t.entity_id().unwrap())
                    .and_then(|key| lp.common.lv.store.base(key))
                    .unwrap();
                assert!(
                    base.synced().shared_flag(SHARED_FLAG_GLOWING),
                    "{kind} glows"
                );
                game.with_live_tags(lp, t, |live| live.remove(&"a".into()));
                assert_eq!(shown_and_saved_tags(game, lp, t), [["b"], ["b"]], "{kind}");
            }
        });
    });
}

/// `Entity.processPortalCooldown`: every kind whose tick runs `Entity.baseTick` counts down, the others keep what they were loaded with.
#[test]
#[ignore = "daily"]
fn a_portal_cooldown_counts_down_in_every_ticking_entity() {
    let root = crate::prepared_test_root::prepared_root(&[WORLDGEN_INPUTS, SERVER_INPUTS]);
    let item = r#"item:{id:"minecraft:stone"}"#;
    let kinds = [
        ("area_effect_cloud", "Duration:600".to_owned(), 41),
        (
            "ominous_item_spawner",
            format!("spawn_item_after_ticks:500L,{item}"),
            41,
        ),
        ("end_crystal", String::new(), 41),
        ("arrow", String::new(), 41),
        ("trident", String::new(), 41),
        ("eye_of_ender", String::new(), 41),
        ("tnt", String::new(), 41),
        ("falling_block", "Time:1".to_owned(), 41),
        ("evoker_fangs", "Warmup:100".to_owned(), 41),
        ("ender_dragon", "NoAI:1b".to_owned(), 41),
        ("lightning_bolt", String::new(), 41),
        ("snowball", String::new(), 41),
        ("armor_stand", String::new(), 41),
        ("marker", String::new(), 44),
        ("painting", String::new(), 44),
    ];
    let count = |tag: &Tag| match tag.get("PortalCooldown") {
        Some(Tag::Int(count)) => *count,
        other => panic!("{other:?}"),
    };
    with_game_at(root, |game| {
        game.options.dedicated = Some(Vec::new());
        game.with_turn(|game, lp| {
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            game.build_registries();
            assert!(game.as_console(lp, |g, lp| g.run_command(lp, "forceload add 0 0")));
            game.sync_tick_chunks(lp);
            for (kind, own, left) in &kinds {
                let nbt = format!("{{NoGravity:1b,PortalCooldown:44,{own}}}").replace(",}", "}");
                let t = game
                    .summon_with_nbt(lp, &format!("minecraft:{kind}"), [4.5, 200.0, 4.5], &nbt)
                    .unwrap()
                    .expect("it is live");
                let (shown, _) = shown_and_saved(game, lp, t);
                assert_eq!(count(&shown), 44, "{kind}");
                for _ in 0..3 {
                    game.begin_level_entity_walk(lp);
                    game.server.ticked_entities_through = u32::MAX;
                    game.tick_entities_walk(lp, true).unwrap();
                    game.find_entity_portals(lp);
                }
                let (shown, saved) = shown_and_saved(game, lp, t);
                assert_eq!(count(&shown), *left, "{kind} after three ticks");
                if let Some(saved) = saved {
                    assert_eq!(count(&saved), *left, "{kind} saved");
                }
                assert!(game.as_console(lp, |g, lp| g.run_command(lp, "kill @e[type=!player]")));
                game.tick_entities_walk(lp, true).unwrap();
            }
        });
    });
}

/// `Entity.forceSetRotation` and `Entity.teleport`: `/rotate` and `/tp` turn every kind, and the turn is saved.
#[test]
#[ignore = "daily"]
fn rotate_and_tp_turn_every_entity() {
    let root = crate::prepared_test_root::prepared_root(&[WORLDGEN_INPUTS, SERVER_INPUTS]);
    let kinds = [
        ("area_effect_cloud", "Duration:600"),
        (
            "ominous_item_spawner",
            r#"spawn_item_after_ticks:500L,item:{id:"minecraft:stone"}"#,
        ),
        ("end_crystal", "NoGravity:1b"),
        ("evoker_fangs", "Warmup:100"),
        ("ender_dragon", "NoAI:1b"),
        ("item", r#"Item:{id:"minecraft:stone"}"#),
        ("experience_orb", "Value:1s"),
        ("arrow", "NoGravity:1b"),
        ("trident", "NoGravity:1b"),
        ("snowball", "NoGravity:1b"),
        ("firework_rocket", "LifeTime:300"),
        ("tnt", "fuse:200s"),
        ("falling_block", "Time:1"),
        ("eye_of_ender", "NoGravity:1b"),
        ("lightning_bolt", "NoGravity:1b"),
        ("item_frame", "Facing:3b"),
        ("glow_item_frame", "Facing:0b"),
        ("painting", r#"facing:1b,variant:"minecraft:kebab""#),
        ("cushion", "NoGravity:1b"),
        ("leash_knot", "NoGravity:1b"),
    ];
    with_game_at(root, |game| {
        game.options.dedicated = Some(Vec::new());
        game.with_turn(|game, lp| {
            game.build_registries();
            for (kind, own) in kinds {
                let nbt = format!(r#"{{{own},Rotation:[10f,5f],Tags:["turned"]}}"#);
                let t = game
                    .summon_with_nbt(lp, &format!("minecraft:{kind}"), [4.5, 200.0, 4.5], &nbt)
                    .unwrap()
                    .expect("it is live");
                for (command, turned) in [
                    ("rotate @e[tag=turned,limit=1] 70 -10", [70.0, -10.0]),
                    (
                        "tp @e[tag=turned,limit=1] 6.5 201 6.5 -30 20",
                        [-30.0, 20.0],
                    ),
                ] {
                    assert!(
                        game.as_console(lp, |g, lp| g.run_command(lp, command)),
                        "{kind}: {command}"
                    );
                    assert_eq!(game.target_rotation(lp, t), turned, "{kind}: {command}");
                    let turned = sunrise_sim::save::floats(&turned);
                    let (shown, saved) = shown_and_saved(game, lp, t);
                    assert_eq!(shown.get("Rotation"), Some(&turned), "{kind}: {command}");
                    if let Some(saved) = saved {
                        assert_eq!(saved.get("Rotation"), Some(&turned), "{kind} saved");
                    }
                }
                assert!(game.as_console(lp, |g, lp| g.run_command(lp, "kill @e[tag=turned]")));
            }
        });
    });
}

/// `BlockAttachedEntity.setPos` picks a block; a frame, painting or knot then stands at its own place on it, and its box with it.
#[test]
#[ignore = "daily"]
fn a_block_attached_entity_stands_at_its_place_on_the_block_it_is_sent_to() {
    let root = crate::prepared_test_root::prepared_root(&[WORLDGEN_INPUTS, SERVER_INPUTS]);
    with_game_at(root, |game| {
        game.options.dedicated = Some(Vec::new());
        game.with_turn(|game, lp| {
            game.build_registries();
            for (kind, own, place) in [
                ("item_frame", "Facing:3b", [7.5, 201.5, 6.03125]),
                ("painting", "facing:0b", [7.5, 201.5, 6.03125]),
                ("leash_knot", "NoGravity:1b", [7.5, 201.375, 6.5]),
                ("cushion", "NoGravity:1b", [7.9, 201.9, 6.1]),
            ] {
                let t = game
                    .summon_with_nbt(
                        lp,
                        &format!("minecraft:{kind}"),
                        [4.5, 200.0, 4.5],
                        &format!(r#"{{{own},Tags:["sent"]}}"#),
                    )
                    .unwrap()
                    .expect("it is live");
                assert!(game.as_console(lp, |g, lp| {
                    g.run_command(lp, "tp @e[tag=sent,limit=1] 7.9 201.9 6.1")
                }));
                let place = sunrise_sim::save::doubles(&place);
                let (shown, saved) = shown_and_saved(game, lp, t);
                assert_eq!(shown.get("Pos"), Some(&place), "{kind}");
                // `EntityTypes.LEASH_KNOT` is never saved.
                assert_eq!(saved.is_none(), kind == "leash_knot", "{kind}");
                if let Some(saved) = saved {
                    assert_eq!(saved.get("Pos"), Some(&place), "{kind} saved");
                }
                assert!(game.as_console(lp, |g, lp| g.run_command(lp, "kill @e[tag=sent]")));
            }
        });
    });
}

/// `EntityDataAccessor.setData`: `Entity.load` runs on the live entity, for the kinds that rest too.
#[test]
#[ignore = "daily"]
fn data_merge_loads_resting_entities() {
    let root = crate::prepared_test_root::prepared_root(&[WORLDGEN_INPUTS, SERVER_INPUTS]);
    let kinds = [
        ("end_crystal", "", "beam_target", "[I;1,2,3]"),
        ("ender_dragon", "NoAI:1b,", "Health", "20f"),
        ("cushion", "", "color", "\"red\""),
        (
            "ominous_item_spawner",
            r#"item:{id:"minecraft:stone"},"#,
            "spawn_item_after_ticks",
            "300L",
        ),
    ];
    let base = [
        ("Motion", "[0.1d,0.2d,0.3d]"),
        ("Rotation", "[30f,12f]"),
        ("Glowing", "1b"),
        ("TicksFrozen", "12"),
        ("fall_distance", "2.5d"),
        ("PortalCooldown", "44"),
        ("Pos", "[5.5d,201.0d,6.5d]"),
        ("Tags", "[\"merged\"]"),
    ];
    with_game_at(root, |game| {
        game.options.dedicated = Some(Vec::new());
        game.with_turn(|game, lp| {
            game.build_registries();
            for (kind, own, field, value) in kinds {
                let t = game
                    .summon_with_nbt(
                        lp,
                        &format!("minecraft:{kind}"),
                        [4.5, 200.0, 4.5],
                        &format!("{{{own}Air:77s}}"),
                    )
                    .unwrap()
                    .expect("it is live");
                let key = entity_key(lp, t.entity_id().unwrap()).unwrap();
                let rest = lp.common.lv.store.level_at_rest().unwrap();
                lp.common.lv.store.ack_sync(&rest, key, SyncBits::NEEDS);
                let fields: Vec<_> = base
                    .into_iter()
                    .chain([(field, value)])
                    .map(|(name, value)| (name, format!("{name}:{value}")))
                    .collect();
                let list = fields.iter().map(|f| f.1.as_str()).collect::<Vec<_>>();
                let command = format!(
                    "data merge entity @e[type={kind},limit=1] {{{},bogus:1b}}",
                    list.join(",")
                );
                assert!(
                    game.as_console(lp, |g, lp| g.run_command(lp, &command)),
                    "{command}"
                );
                let sync = lp.common.lv.store.sync(key).unwrap();
                assert!(sync.contains(SyncBits::NEEDS), "{kind} sends its pose");
                let (shown, saved) = shown_and_saved(game, lp, t);
                let want = sunrise_core::nbt::parse_snbt(&format!("{{{}}}", list.join(",")))
                    .unwrap()
                    .0;
                for tag in [Some(shown), saved].into_iter().flatten() {
                    for (name, _) in &fields {
                        assert_eq!(tag.get(name), want.get(name), "{kind}: {name}");
                    }
                    assert_eq!(tag.get("Air"), Some(&Tag::Short(77)), "{kind}");
                    assert_eq!(tag.get("bogus"), None, "{kind}");
                }
                if kind == "ominous_item_spawner" {
                    let command = format!(
                        r#"data merge entity @e[type={kind},limit=1] {{item:{{id:"minecraft:dirt",count:5}}}}"#
                    );
                    assert!(game.as_console(lp, |g, lp| g.run_command(lp, &command)));
                    let mut edit = game.edit_server(lp);
                    let mut synced = edit.synced(ServerOccupant::Entity(key)).unwrap();
                    let view = synced.view::<OminousItemSpawnerC>().unwrap();
                    let shown = view.get_identified(OminousItemSpawnerC::DATA_ITEM);
                    assert_eq!(shown.value().count(), 5, "setItem shows the new item");
                }
            }
        });
    });
}
