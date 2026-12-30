//! `level.place_feature` through the public handle: a tree placed as `/place feature` places it,
//! a feature with no room, and a literal test for each refusal.

use mod_api::{LevelRef, PlaceFeatureRefusal, PlacedFeaturePlacement, WorldEpoch};
use std::sync::Arc;
use sunrise_gameplay::game::native_entity_refs::tests::{with_game, with_game_at};
use sunrise_level::chunk::Chunk;

/// The 3x3 chunks around (100, 100): a dirt floor at y 63 under open air, or, with `buried`,
/// stone from y 63 up to y 90.
fn ground(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
    buried: bool,
) {
    // As a world opens, its live features are installed (`prepare_world`).
    game.install_live_features();
    let registry = &game.pack.assets.registry;
    let dirt = registry.default_state("minecraft:dirt").unwrap();
    let stone = registry.default_state("minecraft:stone").unwrap();
    for dz in -1..=1 {
        for dx in -1..=1 {
            let mut chunk = Chunk::empty(100 + dx, 100 + dz);
            for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                chunk.set(x, 63, z, dirt.0);
                if buried {
                    for y in 63..=90 {
                        chunk.set(x, y, z, stone.0);
                    }
                }
            }
            lp.common
                .lv
                .world
                .chunks
                .insert((100 + dx, 100 + dz), Arc::new(chunk));
        }
    }
}

/// The middle of chunk (100, 100), one above the floor.
const AT: [i32; 3] = [1608, 64, 1608];

/// Direct placement using the level's live random and no top feature.
fn level_random() -> PlacedFeaturePlacement<'static> {
    PlacedFeaturePlacement::new(None, None)
}

fn stale(level: LevelRef) -> LevelRef {
    LevelRef::new(WorldEpoch::new(level.epoch().get() + 1), level.dimension())
}

/// An oak placed on open ground puts its log at the position, as `/place feature minecraft:oak`.
#[test]
#[ignore = "daily"]
fn a_tree_is_placed_as_the_command_places_it() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            ground(game, lp, false);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            assert_eq!(
                level.place_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak",
                    AT
                ),
                Ok(true)
            );
            let log = lp.common.lv.world.block(AT[0], AT[1], AT[2]);
            assert_eq!(game.res.facts().get(log).name.as_ref(), "minecraft:oak_log");
        });
    });
}

/// A tree buried in stone reports failure, `Ok(false)`, and this one set no block: the stone is
/// untouched.
#[test]
#[ignore = "daily"]
fn a_feature_with_no_room_places_nothing() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            ground(game, lp, true);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            let before = lp.common.lv.world.block(AT[0], AT[1], AT[2]);
            assert_eq!(
                level.place_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak",
                    AT
                ),
                Ok(false)
            );
            assert_eq!(lp.common.lv.world.block(AT[0], AT[1], AT[2]), before);
        });
    });
}

/// An id that is not a feature, or has no namespace, is `UnknownFeature`.
#[test]
#[ignore = "daily"]
fn an_unknown_feature_is_refused_by_name() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            ground(game, lp, false);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            for id in ["mymod:no_such_tree", "oak", "minecraft:oak_log"] {
                assert_eq!(
                    level.place_feature(
                        &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                        id,
                        AT
                    ),
                    Err(PlaceFeatureRefusal::UnknownFeature),
                    "{id}"
                );
            }
            assert_eq!(
                game.res
                    .facts()
                    .get(lp.common.lv.world.block(AT[0], AT[1], AT[2]))
                    .name
                    .as_ref(),
                "minecraft:air"
            );
        });
    });
}

/// A position whose chunk ring is not all loaded, or out of height, is `NotLoaded`.
#[test]
#[ignore = "daily"]
fn unloaded_chunks_are_refused_by_name() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            ground(game, lp, false);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            // Chunk (101, 100) is loaded, but (102, 100) of its ring is not.
            assert_eq!(
                level.place_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak",
                    [1624, 64, 1608]
                ),
                Err(PlaceFeatureRefusal::NotLoaded)
            );
            assert_eq!(
                level.place_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak",
                    [AT[0], 10_000, AT[2]]
                ),
                Err(PlaceFeatureRefusal::NotLoaded)
            );
        });
    });
}

/// A handle of an earlier open is `Stale`; a level open but not installed is entered, and its
/// own unloaded chunks are `NotLoaded`.
#[test]
#[ignore = "daily"]
fn stale_and_other_levels_are_refused_by_name() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            ground(game, lp, false);
            let overworld = game.level(lp, "minecraft:overworld").unwrap();
            assert_eq!(
                stale(overworld).place_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak",
                    AT
                ),
                Err(PlaceFeatureRefusal::Stale)
            );
            game.set_root_dim(lp, sunrise_gameplay_common::game::Dim::Nether)
                .unwrap();
            assert_eq!(
                overworld.place_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak",
                    AT
                ),
                Ok(true)
            );
        });
    });
}

/// `oak_checked` is `oak` behind a `would_survive` filter for an oak sapling: on dirt it places, and
/// on stone the filter leaves no position, so it answers `Ok(false)` and writes nothing.
#[test]
#[ignore = "daily"]
fn a_placed_feature_runs_its_modifiers_before_the_feature() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            ground(game, lp, false);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            assert_eq!(
                level.place_placed_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak_checked",
                    AT,
                    level_random()
                ),
                Ok(true)
            );
            let log = lp.common.lv.world.block(AT[0], AT[1], AT[2]);
            assert_eq!(game.res.facts().get(log).name.as_ref(), "minecraft:oak_log");
        });
    });
    with_game(|game| {
        game.with_turn(|game, lp| {
            ground(game, lp, true);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            let before = lp.common.lv.world.block(AT[0], AT[1], AT[2]);
            assert_eq!(
                level.place_placed_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak_checked",
                    AT,
                    level_random()
                ),
                Ok(false)
            );
            assert_eq!(lp.common.lv.world.block(AT[0], AT[1], AT[2]), before);
        });
    });
}

/// Iceberg blue has rarity 200, in-square, biome: seed 5133 passes rarity;
/// seed 0 rejects it. Only the reached filter refuses, after the expected draws.
#[test]
#[ignore = "daily"]
fn a_biome_filter_refuses_only_when_reached() {
    use sunrise_core::random::{LegacyRandom, LevelRandom, RandomSource};
    for (seed, reached) in [(5133, true), (0, false)] {
        with_game(|game| {
            game.with_turn(|game, lp| {
                ground(game, lp, false);
                let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
                *lp.common.lv.world.random.get_mut() =
                    LevelRandom::for_level(LegacyRandom::new(seed));
                let before = lp.common.lv.world.chunks.clone();
                assert_eq!(
                    level.place_placed_feature(
                        &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                        "minecraft:iceberg_blue",
                        AT,
                        level_random()
                    ),
                    if reached {
                        Err(PlaceFeatureRefusal::BiomeFilter)
                    } else {
                        Ok(false)
                    }
                );
                // Compare every resident block: no feature writes preceded the filter.
                assert_eq!(lp.common.lv.world.chunks.len(), before.len());
                for (pos, chunk) in &before {
                    let after = &lp.common.lv.world.chunks[pos];
                    for y in sunrise_level::chunk::MIN_Y
                        ..sunrise_level::chunk::MIN_Y + sunrise_level::chunk::HEIGHT
                    {
                        for z in 0..16 {
                            for x in 0..16 {
                                assert_eq!(after.get(x, y, z), chunk.get(x, y, z));
                            }
                        }
                    }
                }
                let mut expected = LegacyRandom::new(seed);
                let rarity = expected.next_float();
                assert_eq!(rarity < 1.0 / 200.0, reached);
                if reached {
                    expected.next_int_bound(16).unwrap();
                    expected.next_int_bound(16).unwrap();
                }
                let actual = lp.common.lv.world.random.get();
                assert_eq!(
                    (actual.state(), actual.cached_gaussian()),
                    <(u64, Option<f64>)>::from(&expected)
                );
            });
        });
    }
}

/// Borrowed RNG drives placement modifiers and feature bodies deterministically without advancing the level stream.
#[test]
#[ignore = "daily"]
fn a_caller_random_places_instead_of_the_level_stream() {
    use mod_api::LegacyRandomSource;
    use sunrise_core::random::{LegacyRandom, RandomSource};
    let root = crate::prepared_test_root::prepared_root(&[]);
    with_game_at(root.clone(), |game| {
        game.with_turn(|game, lp| {
            ground(game, lp, false);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            // Seed 5133 passes `rarity_filter` and draws two `in_square` offsets before reaching `minecraft:biome`.
            *lp.common.lv.world.random.get_mut() =
                sunrise_core::random::LevelRandom::for_level(LegacyRandom::new(5133));
            let level_before = {
                let rng = lp.common.lv.world.random.get();
                (rng.state(), rng.cached_gaussian())
            };
            let mut caller = LegacyRandomSource::new(5133);
            assert_eq!(
                level.place_placed_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:iceberg_blue",
                    AT,
                    PlacedFeaturePlacement::new(Some(&mut caller), None),
                ),
                Err(PlaceFeatureRefusal::BiomeFilter)
            );
            let mut expected = LegacyRandom::new(5133);
            assert!(expected.next_float() < 1.0 / 200.0);
            expected.next_int_bound(16).unwrap();
            expected.next_int_bound(16).unwrap();
            assert_eq!(
                <(u64, Option<f64>)>::from(&caller),
                <(u64, Option<f64>)>::from(&expected)
            );
            assert_eq!(
                {
                    let rng = lp.common.lv.world.random.get();
                    (rng.state(), rng.cached_gaussian())
                },
                level_before
            );
        })
    });
    // Successful feature-body placement (`minecraft:oak_checked`) consumes the caller stream deterministically and leaves `lp.common.lv.world.random` untouched.
    let mut placed_a = Vec::new();
    let mut caller_a_after = (0_u64, None);
    with_game_at(root.clone(), |game| {
        game.with_turn(|game, lp| {
            ground(game, lp, false);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            *lp.common.lv.world.random.get_mut() =
                sunrise_core::random::LevelRandom::for_level(LegacyRandom::new(12345));
            let level_before = {
                let rng = lp.common.lv.world.random.get();
                (rng.state(), rng.cached_gaussian())
            };
            let mut caller = LegacyRandomSource::new(42);
            let caller_before = <(u64, Option<f64>)>::from(&caller);
            assert_eq!(
                level.place_placed_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak_checked",
                    AT,
                    PlacedFeaturePlacement::new(Some(&mut caller), None),
                ),
                Ok(true)
            );
            assert_eq!(
                game.res
                    .facts()
                    .get(lp.common.lv.world.block(AT[0], AT[1], AT[2]))
                    .name
                    .as_ref(),
                "minecraft:oak_log"
            );
            caller_a_after = <(u64, Option<f64>)>::from(&caller);
            assert_ne!(caller_a_after, caller_before);
            assert_eq!(
                {
                    let rng = lp.common.lv.world.random.get();
                    (rng.state(), rng.cached_gaussian())
                },
                level_before
            );
            for y in 63..=80 {
                for dz in -4..=4 {
                    for dx in -4..=4 {
                        placed_a.push(lp.common.lv.world.block(AT[0] + dx, y, AT[2] + dz));
                    }
                }
            }
        })
    });
    with_game_at(root, |game| {
        game.with_turn(|game, lp| {
            ground(game, lp, false);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            *lp.common.lv.world.random.get_mut() =
                sunrise_core::random::LevelRandom::for_level(LegacyRandom::new(99999));
            let level_before = {
                let rng = lp.common.lv.world.random.get();
                (rng.state(), rng.cached_gaussian())
            };
            let mut caller = LegacyRandomSource::new(42);
            assert_eq!(
                level.place_placed_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak_checked",
                    AT,
                    PlacedFeaturePlacement::new(Some(&mut caller), None),
                ),
                Ok(true)
            );
            assert_eq!(<(u64, Option<f64>)>::from(&caller), caller_a_after);
            assert_eq!(
                {
                    let rng = lp.common.lv.world.random.get();
                    (rng.state(), rng.cached_gaussian())
                },
                level_before
            );
            let mut placed_b = Vec::new();
            for y in 63..=80 {
                for dz in -4..=4 {
                    for dx in -4..=4 {
                        placed_b.push(lp.common.lv.world.block(AT[0] + dx, y, AT[2] + dz));
                    }
                }
            }
            assert_eq!(placed_a, placed_b);
        })
    });
}

/// Named top feature checks active generator-adjusted biome generation settings, while unknown or non-placed ids return `UnknownFeature`.
#[test]
#[ignore = "daily"]
fn a_top_feature_is_checked_against_the_biome() {
    use mod_api::LegacyRandomSource;
    use sunrise_world::worldgen::{generator::FlatSettings, live::GeneratorBiomeSettings};
    with_game_at(crate::prepared_test_root::prepared_root(&[]), |game| {
        game.with_turn(|game, lp| {
            ground(game, lp, false);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            // Pin `minecraft:plains` across `AT` and `in_square` offsets so biome membership is deterministic.
            for dx in (-4..=20).step_by(4) {
                for dy in (-4..=4).step_by(4) {
                    for dz in (-4..=20).step_by(4) {
                        let _ = level.set_biome(
                            &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                            [AT[0] + dx, AT[1] + dy, AT[2] + dz],
                            "minecraft:plains",
                        );
                    }
                }
            }
            assert_eq!(
                level.place_placed_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:freeze_top_layer",
                    AT,
                    PlacedFeaturePlacement::new(None, Some("minecraft:freeze_top_layer")),
                ),
                Ok(true)
            );
            assert_eq!(
                level.place_placed_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:freeze_top_layer",
                    AT,
                    PlacedFeaturePlacement::new(None, Some("minecraft:iceberg_blue")),
                ),
                Ok(false)
            );
            // Seed 5133 reaches `iceberg_blue`'s biome filter, which denies placement on `minecraft:plains` with `Ok(false)`.
            let mut caller = LegacyRandomSource::new(5133);
            assert_eq!(
                level.place_placed_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:iceberg_blue",
                    AT,
                    PlacedFeaturePlacement::new(Some(&mut caller), Some("minecraft:iceberg_blue")),
                ),
                Ok(false)
            );
            // Switching to classic superflat (`features: false, lakes: false`) omits raw `plains` features from the biome filter.
            lp.common.lv.world.generator = Some(sunrise_level::world::LevelGenerator {
                id: mod_api::Identifier::parse("minecraft:flat").unwrap(),
                biome_settings: GeneratorBiomeSettings::Flat {
                    settings: FlatSettings {
                        layers: vec![
                            ("minecraft:bedrock".into(), 1),
                            ("minecraft:grass_block".into(), 1),
                        ],
                        biome: "minecraft:plains".into(),
                        structure_overrides: Some(Vec::new()),
                        features: false,
                        lakes: false,
                    },
                    level_height: lp.common.lv.world.shape.height,
                },
            });
            assert_eq!(
                level.place_placed_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:freeze_top_layer",
                    AT,
                    PlacedFeaturePlacement::new(None, Some("minecraft:freeze_top_layer")),
                ),
                Ok(false)
            );
            for (placed, top) in [
                ("minecraft:iceberg_blue", "mymod:no_such_feature"),
                ("minecraft:iceberg_blue", "minecraft:azalea_tree"),
            ] {
                assert_eq!(
                    level.place_placed_feature(
                        &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                        placed,
                        AT,
                        PlacedFeaturePlacement::new(None, Some(top)),
                    ),
                    Err(PlaceFeatureRefusal::UnknownFeature),
                    "{top}"
                );
            }
        })
    });
}

/// Registry-exclusive feature ids must not resolve through the other registry.
#[test]
#[ignore = "daily"]
fn a_placed_feature_id_is_checked_in_its_own_registry() {
    with_game(|game| {
        game.with_turn(|game, lp| {
            ground(game, lp, false);
            let level = game.level(lp, lp.common.lv.dim().id()).unwrap();
            for id in ["mymod:no_such_tree", "oak_checked", "minecraft:azalea_tree"] {
                assert_eq!(
                    level.place_placed_feature(
                        &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                        id,
                        AT,
                        level_random()
                    ),
                    Err(PlaceFeatureRefusal::UnknownFeature),
                    "{id}"
                );
            }
            assert_eq!(
                level.place_feature(
                    &mut sunrise_gameplay::game::server_side::ServerAt { g: game, lp },
                    "minecraft:oak_checked",
                    AT
                ),
                Err(PlaceFeatureRefusal::UnknownFeature)
            );
        });
    });
}

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
