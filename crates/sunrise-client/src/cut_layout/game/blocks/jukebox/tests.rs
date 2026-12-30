//! Jukeboxes against `JukeboxBlock`, `JukeboxBlockEntity` and `JukeboxPlayable`:
//! what a load brings back of a saved song, the `BLOCK_CHANGE` of an insert and
//! of an eject, and which click the `has_record` state allows.
use std::sync::Arc;
use sunrise_items::items::ItemStack;
use sunrise_level::{
    chunk::Chunk,
    containers::{BlockEntity, Jukebox},
};
use sunrise_sim::mobs::Who;
use sunrise_world::registry::BlockStateId;

/// The game events posted while `f` runs, as `(event, position, source)`.
fn record(f: impl FnOnce()) -> Vec<(&'static str, [f64; 3], Option<Who>)> {
    sunrise_gameplay_common::game::side_ops::events::TEST_POSTED_EVENTS
        .with(|e| *e.borrow_mut() = Some(Vec::new()));
    f();
    sunrise_gameplay_common::game::side_ops::events::TEST_POSTED_EVENTS
        .with(|e| e.borrow_mut().take().unwrap_or_default())
}

/// A windowless integrated-server game from the prepared resources with a
/// resident chunk; `None` without them.
fn with_game<R>(f: impl FnOnce(&mut sunrise_gameplay::game::ServerGame<'_>) -> R) -> Option<R> {
    let root = std::path::PathBuf::from(std::env::var_os("SUNRISE_TEST_RESOURCES")?);
    let mut answer = None;
    sunrise_gameplay::game::native_entity_refs::tests::with_game_at(root, |game| {
        game.with_turn(|game, lp| {
            game.options.dedicated = Some(Vec::new());
            lp.common
                .lv
                .world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        });
        answer = Some(f(game));
    });
    answer
}

fn click(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
    pos: [i32; 3],
    held: Option<&ItemStack>,
) -> bool {
    use mod_api::InteractionResult;
    use sunrise_world::level::UseBranch;
    let state = lp.common.lv.world.block(pos[0], pos[1], pos[2]);
    let result = game.use_jukebox(lp, pos, state, held, UseBranch::ItemOn);
    if result == Some(InteractionResult::TryWithEmptyHand) {
        game.use_jukebox(lp, pos, state, held, UseBranch::WithoutItem)
            == Some(InteractionResult::Success)
    } else {
        result == Some(InteractionResult::Success)
    }
}

const AT: [f64; 3] = [0.5, 64.5, 0.5];

/// The jukebox at (0, 64, 0) in the state `record` names; its state id.
fn place_jukebox(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
    record: bool,
) -> BlockStateId {
    let registry = game.pack.assets.registry;
    let mut state = registry
        .state(registry.default_state("minecraft:jukebox").unwrap())
        .unwrap()
        .clone();
    state.properties.insert(
        "has_record".into(),
        if record { "true" } else { "false" }.into(),
    );
    let id = registry.id(&state).unwrap();
    lp.common.lv.world.set(0, 64, 0, id).unwrap();
    id
}

/// A jukebox block entity as a save writes it, loaded back into the world at
/// (0, 64, 0): `RecordItem` and, with a `clock`, `ticks_since_song_started`.
fn load_saved(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
    clock: Option<i64>,
) {
    let clock = clock.map_or(String::new(), |n| format!("ticks_since_song_started:{n}L,"));
    let (tag, _) = sunrise_core::nbt::parse_snbt(&format!(
        "{{id:\"minecraft:jukebox\",x:0,y:64,z:0,\
         RecordItem:{{id:\"minecraft:music_disc_11\",count:1,}},{clock}}}"
    ))
    .unwrap();
    let (pos, mut model) =
        sunrise_sim::save::decode_block_entity(&tag, &Default::default()).unwrap();
    sunrise_gameplay_common::game::jukebox_common::settle_loaded_song(
        &mut model,
        None,
        game.items(),
    );
    lp.common.lv.world.block_entities.insert(pos, model);
}

/// `JukeboxBlockEntity.setTheItem` posts `BLOCK_CHANGE` with the state the
/// block now has, and `JukeboxPlayable.tryInsertIntoJukebox` then posts the
/// same change again with the player as its source (against the state the
/// click found). `popOutTheItem` -> `setTheItem(EMPTY)` posts one on the way
/// out, before the song's own `JUKEBOX_STOP_PLAY`. A sculk sensor beside a
/// jukebox heard neither insert nor eject: only the song's end.
#[test]
#[ignore = "daily"]
fn an_insert_posts_two_block_changes_and_an_eject_one() {
    let Some((inserted, popped)) = with_game(|game| {
        game.with_turn(|game, lp| {
            place_jukebox(game, lp, false);
            let disc = ItemStack::new("minecraft:music_disc_cat", 1);
            let inserted = record(|| {
                assert!(click(game, lp, [0, 64, 0], Some(&disc)), "the disc goes in");
            });
            let popped = record(|| {
                assert!(
                    click(game, lp, [0, 64, 0], None),
                    "the empty hand pops it out"
                );
            });
            (inserted, popped)
        })
    }) else {
        return;
    };
    assert_eq!(
        inserted,
        vec![
            ("minecraft:block_change", AT, None),
            ("minecraft:block_change", AT, Some(Who::Player)),
        ],
        "the slot's change, then the player's"
    );
    assert_eq!(
        popped,
        vec![
            ("minecraft:block_change", AT, None),
            ("minecraft:jukebox_stop_play", AT, None),
        ],
        "the record leaves the block before its song stops"
    );
}

/// `JukeboxBlock.useWithoutItem` only pops when the state says a record is
/// there, and `popOutTheItem` pops nothing from an empty slot; `useItemOn`
/// only inserts when it says there is none, and replacing the slot's item is
/// `setTheItem`'s own doing. Sunrise decided both by the slot.
#[test]
#[ignore = "daily"]
fn the_has_record_state_decides_both_clicks() {
    let Some((ignored, replaced)) = with_game(|game| {
        game.with_turn(|game, lp| {
            // has_record with nothing in the slot: the click pops nothing and the
            // disc stays in hand, so the state stays as it is.
            let recorded = place_jukebox(game, lp, true);
            lp.common
                .lv
                .world
                .block_entities
                .insert((0, 64, 0), BlockEntity::Jukebox(Jukebox::default()));
            let disc = ItemStack::new("minecraft:music_disc_cat", 1);
            let ignored = record(|| {
                assert!(
                    click(game, lp, [0, 64, 0], Some(&disc)),
                    "the click is consumed"
                );
            });
            assert_eq!(
                lp.common.lv.world.block(0, 64, 0),
                recorded,
                "keeps its record"
            );
            assert!(
                game.jukebox(&lp.common, [0, 64, 0])
                    .unwrap()
                    .record()
                    .is_none(),
                "the held disc is not inserted"
            );

            // No record in the state with a disc in the slot: the held one replaces
            // it (`JukeboxBlockEntity.setTheItem`), it does not eject the old one.
            place_jukebox(game, lp, false);
            let old = ItemStack::new("minecraft:music_disc_13", 1);
            lp.common.lv.world.block_entities.insert(
                (0, 64, 0),
                BlockEntity::Jukebox(Jukebox {
                    items: [Some(old)],
                    ..Default::default()
                }),
            );
            let replaced = record(|| {
                assert!(click(game, lp, [0, 64, 0], Some(&disc)), "the disc goes in");
            });
            let j = game.jukebox(&lp.common, [0, 64, 0]).unwrap();
            assert_eq!(&*j.record().unwrap().item, "minecraft:music_disc_cat");
            assert!(j.playing, "the new disc plays");
            (ignored, replaced)
        })
    }) else {
        return;
    };
    assert!(ignored.is_empty(), "nothing happened: {ignored:?}");
    assert_eq!(
        replaced,
        vec![
            ("minecraft:block_change", AT, None),
            ("minecraft:block_change", AT, Some(Who::Player)),
        ],
        "the old disc is replaced, not popped out"
    );
}

/// `JukeboxBlockEntity.loadAdditional` hands a saved clock to
/// `JukeboxSongPlayer.setSongWithoutPlaying`: a song under its length comes
/// back playing, without `play`'s level event 1010 and its "Now Playing", a
/// clock past the song's end is dropped without a `JUKEBOX_STOP_PLAY`, and a
/// record saved without a clock is no song at all.
#[test]
#[ignore = "daily"]
fn a_saved_song_comes_back_without_its_sound() {
    let Some(cases) = with_game(|game| {
        game.with_turn(|game, lp| {
            place_jukebox(game, lp, true);
            let signal =
                |game: &sunrise_gameplay::game::ServerGame<'_>,
                 lp: &sunrise_gameplay::game::server_side::ServerTurn| {
                    let p = sunrise_core::position::BlockPos::new(0, 64, 0);
                    sunrise_gameplay_common::game::jukebox_common::jukebox_signals(
                        &lp.common.lv.world,
                        game.items(),
                        p,
                    )
                    .unwrap()
                    .0
                };
            game.server.audio_capture_active = true;
            let mut cases = Vec::new();
            for clock in [Some(41), Some(10_000), None, Some(0)] {
                load_saved(game, lp, clock);
                game.server.lan_songs.clear();
                let events = record(|| game.tick_jukebox(lp, (0, 64, 0)));
                let j = game.jukebox(&lp.common, [0, 64, 0]).unwrap();
                cases.push((
                    clock,
                    (j.playing, j.ticks, j.song_clock_present),
                    signal(game, lp),
                    !game.server.lan_songs.is_empty(),
                    events,
                ));
            }
            cases
        })
    }) else {
        return;
    };
    let at = |clock: Option<i64>| cases.iter().find(|c| c.0 == clock).unwrap();
    // Mid-song and at its start: the clock goes on, at 15, quietly; only the
    // twenty-tick chatter of a song that is running.
    assert_eq!(at(Some(41)).1, (true, 42, true), "the clock goes on");
    assert_eq!(at(Some(41)).2, 15);
    assert!(!at(Some(41)).3, "nothing says \"Now Playing\" on a load");
    assert!(at(Some(41)).4.is_empty(), "{:?}", at(Some(41)).4);
    assert_eq!(at(Some(0)).1, (true, 1, true));
    assert!(!at(Some(0)).3, "a clock saved at its start stays quiet");
    assert_eq!(
        at(Some(0)).4,
        vec![("minecraft:jukebox_play", AT, None)],
        "the first tick's game event is vanilla's"
    );
    // Past the end: gone, and silent about going.
    assert_eq!(at(Some(10_000)).1, (false, 0, false));
    assert_eq!(at(Some(10_000)).2, 0, "a dropped song powers nothing");
    assert!(at(Some(10_000)).4.is_empty(), "{:?}", at(Some(10_000)).4);
    // A record saved without a clock: no song, no signal, no event.
    assert_eq!(at(None).1, (false, 0, false));
    assert_eq!(at(None).2, 0);
    assert!(!at(None).3, "a record alone starts no song");
    assert!(at(None).4.is_empty(), "{:?}", at(None).4);
}

/// `JukeboxSongPlayer.setSongWithoutPlaying` sets nothing once `JukeboxSong.hasFinished`, so no load waits for a tick.
#[test]
#[ignore = "daily"]
fn a_finished_clock_loads_no_song_on_a_frozen_server() {
    use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
    sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
        game.with_turn(|game, lp| {
            lp.common.lv.world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            game.build_registries();
            game.set_allow_commands(true);
            assert!(game.run_command(lp, "forceload add 0 0"));
            assert!(game.run_command(lp, "tick freeze"));
            let at = [0, 200, 0];
            let signals = |game: &sunrise_gameplay::game::ServerGame<'_>,
                           lp: &sunrise_gameplay::game::server_side::ServerTurn| {
                sunrise_gameplay_common::game::jukebox_common::jukebox_signals(
                    &lp.common.lv.world,
                    game.items(),
                    sunrise_core::position::BlockPos::new(0, 200, 0),
                )
                .unwrap()
            };
            let clock = |game: &sunrise_gameplay::game::ServerGame<'_>,
                         lp: &sunrise_gameplay::game::server_side::ServerTurn| {
                let tag = game.block_entity_nbt(lp, at).unwrap();
                sunrise_sim::save::number(tag.get("ticks_since_song_started"))
            };
            let set = |game: &mut sunrise_gameplay::game::ServerGame<'_>,
                       lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
                       data: &str| {
                game.run_command(lp, "setblock 0 200 0 air");
                let command = format!("setblock 0 200 0 jukebox[has_record=true]{{{data}}}");
                assert!(game.run_command(lp, &command), "{command}");
            };
            let disc = "RecordItem:{id:\"minecraft:music_disc_11\",count:1}";
            let song = game.items().songs.get("minecraft:11").unwrap().clone();
            let end = song.length_ticks + 20;
            for (ticks, want) in [
                (-5, Some(-5)),
                (0, Some(0)),
                (end - 1, Some(end - 1)),
                (end, None),
                (end + 1, None),
                (100_000, None),
            ] {
                set(game, lp, &format!("{disc},ticks_since_song_started:{ticks}L"));
                assert_eq!(clock(game, lp), want, "setblock {ticks}");
                let power = if want.is_some() { 15 } else { 0 };
                assert_eq!(signals(game, lp), (power, song.comparator), "{ticks}");
                let kept = "execute if block 0 200 0 jukebox[has_record=true]";
                assert!(game.run_command(lp, kept), "{ticks}");
            }
            for record in [
                "",
                "RecordItem:{id:\"minecraft:stone\",count:1},",
                "RecordItem:{id:\"minecraft:music_disc_11\",count:1,components:{\"!minecraft:jukebox_playable\":{}}},",
            ] {
                set(game, lp, &format!("{record}ticks_since_song_started:5L"));
                assert_eq!(clock(game, lp), None, "{record}");
            }
            let custom = "RecordItem:{id:\"minecraft:stick\",count:1,components:{\"minecraft:jukebox_playable\":\"minecraft:11\"}}";
            for (ticks, want) in [(end - 1, Some(end - 1)), (end, None)] {
                set(game, lp, &format!("{custom},ticks_since_song_started:{ticks}L"));
                assert_eq!(clock(game, lp), want, "custom disc {ticks}");
            }

            set(game, lp, &format!("{disc},ticks_since_song_started:41L"));
            for (command, want) in [
                ("data merge block 0 200 0 {ticks_since_song_started:100000L}", Some(41)),
                ("data remove block 0 200 0 ticks_since_song_started", Some(41)),
                ("data merge block 0 200 0 {ticks_since_song_started:42L}", Some(42)),
                ("data merge block 0 200 0 {RecordItem:{id:\"minecraft:stone\"}}", None),
            ] {
                assert!(game.run_command(lp, command), "{command}");
                assert_eq!(clock(game, lp), want, "{command}");
            }
        });
    });
}

/// `JukeboxBlockEntity.loadAdditional` runs before the chunk is in the level: the first read finds no finished song.
#[test]
#[ignore = "daily"]
fn a_finished_clock_is_gone_from_a_saved_chunk_as_forceload_returns() {
    use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
    use sunrise_level::{chunk_streamer::ChunkStreamer, testgen::TestTerrain};
    use sunrise_sim::save::{Persistent, SaveDir};
    sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
        game.with_turn(|game, lp| {
            lp.common
                .lv
                .world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            game.build_registries();
            game.set_allow_commands(true);
            let state = place_jukebox(game, lp, true);
            let song = game.items().songs.get("minecraft:11").unwrap().clone();
            let end = song.length_ticks + 20;

            let scratch = tempfile::tempdir().unwrap();
            let registry = game.pack.assets.registry;
            let biomes = game.res.biomes();
            let save = Arc::new(SaveDir::new(
                scratch.path().to_owned(),
                lp.common.lv.world.shape,
                Some(game.res.shared_items()),
            ));
            let mut chunk = Chunk::empty(20, 22);
            for (y, ticks) in [(200, end - 1), (210, end)] {
                chunk.set(1, y, 2, state.0);
                let jukebox = Jukebox {
                    items: [Some(ItemStack::new("minecraft:music_disc_11", 1))],
                    ticks,
                    song_clock_present: true,
                    playing: true,
                };
                chunk
                    .block_entities
                    .push(((321, y, 354), BlockEntity::Jukebox(jukebox)));
            }
            save.save(&[Arc::new(chunk)], registry, biomes).unwrap();
            let mut streaming = ChunkStreamer::new(
                Arc::new(Persistent {
                    inner: Arc::new(TestTerrain::new(registry, biomes).unwrap()),
                    save,
                    registry: game.pack.assets.clone(),
                    biomes: biomes.clone(),
                }),
                game.pack.chunk_context.clone(),
                1,
            );
            streaming.radius = -1;
            let previous = std::mem::replace(&mut lp.lv.streaming, streaming);

            assert!(!lp.common.lv.world.chunks.contains_key(&(20, 22)));
            assert!(game.run_command(lp, "forceload add 321 354"));
            for (y, playing) in [(200, true), (210, false)] {
                let read = format!("data get block 321 {y} 354 ticks_since_song_started");
                assert_eq!(game.run_command(lp, &read), playing, "{read}");
                let record = format!("data get block 321 {y} 354 RecordItem");
                assert!(game.run_command(lp, &record), "{record}");
                let signals = sunrise_gameplay_common::game::jukebox_common::jukebox_signals(
                    &lp.common.lv.world,
                    game.items(),
                    sunrise_core::position::BlockPos::new(321, y, 354),
                );
                let power = if playing { 15 } else { 0 };
                assert_eq!(signals, Some((power, song.comparator)), "{y}");
            }
            lp.lv.streaming = previous;
        });
    });
}

/// `JukeboxBlockEntity.loadAdditional` asks the world's registries: a pack's own song, or its length for a vanilla one.
#[test]
#[ignore = "daily"]
fn a_loaded_clock_is_checked_against_the_worlds_pack_songs() {
    use sunrise_core::nbt::Tag;
    use sunrise_gameplay::game::world_loading::WorldRequest;
    use sunrise_sim::save::{SaveTables, WorldGen, WorldPreset};
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let song = |seconds: f32, comparator: i32| {
        format!(
            r#"{{"sound_event":"minecraft:music_disc.cat","description":"tune","length_in_seconds":{seconds:.1},"comparator_output":{comparator}}}"#
        )
    };
    for (file, text) in [
        (
            "datapacks/songs/pack.mcmeta",
            r#"{"pack":{"description":"songs"}}"#.to_owned(),
        ),
        (
            "datapacks/songs/data/test/jukebox_song/tune.json",
            song(100.0, 7),
        ),
        (
            "datapacks/songs/data/minecraft/jukebox_song/11.json",
            song(1.0, 11),
        ),
        (
            "datapacks.json",
            r#"{"enabled":["file/songs"],"disabled":[]}"#.to_owned(),
        ),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let flat = WorldGen {
        preset: WorldPreset::Flat,
        ..WorldGen::default()
    };
    sunrise_sim::save::write_world_gen_settings(root, 1, flat).unwrap();
    sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
        game.with_turn(|game, lp| {
            let rules = Arc::new(sunrise_game_data::gamerules::RuleRegistry::vanilla());
            let mut request =
                WorldRequest::new("test", Some("test"), Some(1), true, None, rules).unwrap();
            request.save_root = root.to_owned();
            game.load_world(lp, request).unwrap();
            assert!(!game.res.items().songs.contains_key("test:tune"));

            let registry = game.pack.assets.registry;
            let mut state = registry
                .state(registry.default_state("minecraft:jukebox").unwrap())
                .unwrap()
                .clone();
            state.properties.insert("has_record".into(), "true".into());
            let state = registry.id(&state).unwrap();
            let mut tune = ItemStack::new("minecraft:stick", 1);
            tune.data_mut().set_other(
                "minecraft:jukebox_playable",
                Some(Tag::String("test:tune".into())),
            );
            let eleven = ItemStack::new("minecraft:music_disc_11", 1);
            // Songs of 2000 and 20 ticks, each finished a second past its end.
            let cases = [
                (200, &tune, 2019, Some(2019), 7),
                (210, &tune, 2020, None, 7),
                (220, &eleven, 39, Some(39), 11),
                (230, &eleven, 40, None, 11),
            ];
            let mut chunk = Chunk::empty(60, 60);
            for (y, record, ticks, ..) in cases {
                chunk.set(1, y, 2, state.0);
                let jukebox = Jukebox {
                    items: [Some(record.clone())],
                    ticks,
                    song_clock_present: true,
                    playing: true,
                };
                chunk
                    .block_entities
                    .push(((961, y, 962), BlockEntity::Jukebox(jukebox)));
            }
            let save = lp.lv.save.0.clone();
            save.tables
                .get_or_init(|| Arc::new(SaveTables::new(&game.pack.assets)));
            save.save(&[Arc::new(chunk)], registry, game.res.biomes())
                .unwrap();

            assert!(!lp.common.lv.world.chunks.contains_key(&(60, 60)));
            assert!(game.run_command(lp, "forceload add 961 962"));
            for (y, _, _, want, comparator) in cases {
                let tag = game.block_entity_nbt(lp, [961, y, 962]).unwrap();
                let clock = sunrise_sim::save::number(tag.get("ticks_since_song_started"));
                assert_eq!(clock, want, "{y}");
                let signals = sunrise_gameplay_common::game::jukebox_common::jukebox_signals(
                    &lp.common.lv.world,
                    game.items(),
                    sunrise_core::position::BlockPos::new(961, y, 962),
                );
                let power = if want.is_some() { 15 } else { 0 };
                assert_eq!(signals, Some((power, comparator)), "{y}");
            }
            // `/data` loads through the same registries.
            for (y, ticks, want) in [(210, 100, 100), (220, 40, 39)] {
                let merge =
                    format!("data merge block 961 {y} 962 {{ticks_since_song_started:{ticks}L}}");
                assert!(game.run_command(lp, &merge), "{merge}");
                let tag = game.block_entity_nbt(lp, [961, y, 962]).unwrap();
                let clock = sunrise_sim::save::number(tag.get("ticks_since_song_started"));
                assert_eq!(clock, Some(want), "{merge}");
            }
        });
    });
}

/// The same three cases on the load path itself, which needs no resources: only
/// a saved clock brings a song back, and it comes back unstarted.
#[test]
fn only_a_saved_clock_brings_a_song_back() {
    let load = |clock: Option<i64>| {
        let clock = clock.map_or(String::new(), |n| format!("ticks_since_song_started:{n}L,"));
        let (tag, _) = sunrise_core::nbt::parse_snbt(&format!(
            "{{id:\"minecraft:jukebox\",x:0,y:64,z:0,\
             RecordItem:{{id:\"minecraft:music_disc_11\",count:1,}},{clock}}}"
        ))
        .unwrap();
        match sunrise_sim::save::decode_block_entity(&tag, &Default::default())
            .unwrap()
            .1
        {
            BlockEntity::Jukebox(j) => j,
            other => panic!("not a jukebox: {other:?}"),
        }
    };
    let mid = load(Some(41));
    assert_eq!(mid.ticks, 41);
    assert!(
        mid.playing && mid.song_clock_present,
        "a saved clock brings the song back"
    );
    let unclocked = load(None);
    assert_eq!(
        unclocked.record().map(|r| &*r.item),
        Some("minecraft:music_disc_11")
    );
    assert_eq!(unclocked.ticks, 0);
    assert!(
        !unclocked.playing && !unclocked.song_clock_present,
        "a record alone is no song"
    );
}

use sunrise_gameplay_common::game::tables::GameItems as _;
