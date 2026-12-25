//! `BlockPart::is_valid_spawn` position-dependent rules and natural monster attempt dispatch (#7743).
use mod_api::{
    BlockPart, EntityTypeKey, Flow, Hooks, Host, IsValidSpawnEvent, PotentialSpawnsEvent,
    Registrar, RegistrationContext, SpawnEntry,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use sunrise_core::{geometry::Vec3, position::BlockPos, random::LegacyRandom};
use sunrise_gameplay::game::native_entity_refs::tests::with_game_at;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_level::chunk::Light;
use sunrise_sim::mobs::{
    Species, spawn_rules,
    spawn_selection::{Category, Event, SpawnCluster, SpawnPlayer, SpawnState},
};
use sunrise_world::food::Difficulty;

/// Refuses spawning on its block where the block above is gold: a formed cell.
struct Formed(EntityTypeKey);

#[mod_api::sunrise_part]
impl BlockPart for Formed {
    fn is_valid_spawn(&self, host: &dyn Host, event: &mut IsValidSpawnEvent) {
        assert_eq!(
            event.entity_type, self.0,
            "the check names the type it would spawn"
        );
        let above = event
            .level
            .block_state(host, [event.pos.x, event.pos.y + 1, event.pos.z]);
        if above.is_some() && above == host.block_state_id("minecraft:gold_block") {
            event.spawnable = false;
        }
    }
}

struct FormedMod;

#[mod_api::__subscriptions]
impl Hooks for FormedMod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let zombie = r.entity_type_key("minecraft:zombie");
        let stone = r.block_key("minecraft:stone");
        r.block_part(stone, Formed(zombie));
    }
}

/// Records every `is_valid_spawn` evaluation on stone and optionally refuses it.
struct RecordingSpawn {
    expected: EntityTypeKey,
    allow: Arc<AtomicBool>,
    calls: Arc<Mutex<Vec<BlockPos>>>,
}

#[mod_api::sunrise_part]
impl BlockPart for RecordingSpawn {
    fn is_valid_spawn(&self, _: &dyn Host, event: &mut IsValidSpawnEvent) {
        assert_eq!(event.entity_type, self.expected);
        assert!(event.spawnable, "stone's declared rule admits a zombie");
        self.calls.lock().unwrap().push(event.pos);
        if !self.allow.load(Ordering::Relaxed) {
            event.spawnable = false;
        }
    }
}

struct RecordingNaturalMod {
    allow: Arc<AtomicBool>,
    calls: Arc<Mutex<Vec<BlockPos>>>,
}

#[mod_api::__subscriptions]
impl Hooks for RecordingNaturalMod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let zombie = r.entity_type_key("minecraft:zombie");
        let stone = r.block_key("minecraft:stone");
        r.block_part(
            stone,
            RecordingSpawn {
                expected: zombie,
                allow: Arc::clone(&self.allow),
                calls: Arc::clone(&self.calls),
            },
        );
    }

    fn potential_spawns(&self, _: &dyn Host, event: &mut PotentialSpawnsEvent<'_>) -> Flow {
        if event.category == "monster" {
            *event.entries = vec![SpawnEntry {
                entity: "minecraft:zombie".into(),
                weight: 1,
                min: 1,
                max: 1,
                constant: true,
            }];
        }
        Flow::Continue
    }
}

/// `BlockState.isValidSpawn` of `pos`, as natural spawning and the nether portal ask it.
fn spawnable_on(
    game: &sunrise_gameplay::game::ServerGame<'_>,
    lp: &sunrise_gameplay::game::server_side::ServerTurn,
    pos: [i32; 3],
) -> bool {
    let view = sunrise_gameplay::game::server_side::ServerAtRef { g: game, lp };
    let w = view.mob_world_base(&[]);
    spawn_rules::is_valid_spawn(
        "minecraft:zombie",
        Species::Zombie,
        &w,
        pos[0],
        pos[1],
        pos[2],
    )
}

#[test]
#[ignore = "daily"]
fn a_block_part_answers_the_spawn_rule_at_its_own_position() {
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("formed", Box::new(FormedMod))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        with_game_at(crate::prepared_test_root::prepared_root(&[]), |game| {
            game.with_turn(|game, lp| {
                // Only an authoritative server asks block parts for is_valid_spawn.
                game.options.dedicated = Some(Vec::new());
                game.build_registries();
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
                let dirt = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:dirt")
                    .unwrap();
                let stone = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:stone")
                    .unwrap();
                let air = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:air")
                    .unwrap();
                let gold = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:gold_block")
                    .unwrap();
                lp.common.lv.world.set(0, 62, 0, dirt).unwrap();
                lp.common.lv.world.set(0, 63, 0, stone).unwrap();
                lp.common.lv.world.set(0, 64, 0, air).unwrap();
                lp.common.lv.world.set(0, 65, 0, air).unwrap();

                assert!(
                    spawnable_on(game, lp, [0, 63, 0]),
                    "stone's own rule admits a zombie over open air"
                );

                // The structure forms: the cell above the stone is part of it.
                lp.common.lv.world.set(0, 64, 0, gold).unwrap();
                assert!(
                    !spawnable_on(game, lp, [0, 63, 0]),
                    "the Part refuses the cell it is part of"
                );

                // Dirt carries no Part: the formed cell above it changes nothing.
                lp.common.lv.world.set(0, 63, 0, gold).unwrap();
                assert!(
                    spawnable_on(game, lp, [0, 62, 0]),
                    "a block with no Part keeps its own rule"
                );

                // The structure comes apart: the Part stops answering no.
                lp.common.lv.world.set(0, 63, 0, stone).unwrap();
                assert!(
                    !spawnable_on(game, lp, [0, 63, 0]),
                    "the formed cell still refuses"
                );
                lp.common.lv.world.set(0, 64, 0, air).unwrap();
                assert!(
                    spawnable_on(game, lp, [0, 63, 0]),
                    "the stone Part admits the cell again once the structure is unformed"
                );
            })
        })
    });
}

#[test]
#[ignore = "daily"]
fn natural_monster_attempt_asks_is_valid_spawn_per_evaluation_and_short_circuits_on_refusal() {
    let allow = Arc::new(AtomicBool::new(true));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "recording-natural",
        Box::new(RecordingNaturalMod {
            allow: Arc::clone(&allow),
            calls: Arc::clone(&calls),
        }),
    )]
    .into();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        with_game_at(crate::prepared_test_root::prepared_root(&[]), |game| {
            game.with_turn(|game, lp| {
            // Only an authoritative server asks block parts for is_valid_spawn.
            game.options.dedicated = Some(Vec::new());
            game.build_registries();
            lp.common.lv.world.health_rules.difficulty = Difficulty::Normal;
            lp.common.pl.player.set_live(sunrise_sim::motion::PlayerMotion::new(
                game.motion,
                Vec3::new(0.5, 64.0, 0.5),
            ));
            for cx in -2..=4 {
                for cz in -2..=4 {
                    let mut chunk = sunrise_level::chunk::Chunk::empty(cx, cz);
                    // Empty sections start in full daylight, which would veto the zombie before the second spawn check.
                    let section = chunk.section_index(64).unwrap();
                    Arc::make_mut(&mut chunk.sections[section]).light = Light::Uniform(0);
                    chunk.lit = true;
                    lp.common.lv.world.chunks.insert((cx, cz), Arc::new(chunk));
                }
            }
            let stone = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone")
                .unwrap();
            for x in 16..64 {
                for z in 16..64 {
                    lp.common.lv.world.set(x, 63, z, stone).unwrap();
                }
            }

            sunrise_gameplay::game::server_side::ServerAtRef{g:game,lp}.with_natural_level(|natural| {
            let players = vec![SpawnPlayer {
                position: [0.5, 64.0, 0.5],
                spectator: false,
            }];

            // Acceptance evaluates the supporting block in isSpawnPositionOk and again in Mob.checkMobSpawnRules.
            let mut state = SpawnState::new(natural, 289, players.clone(), &[], |_, _| true);
            let mut cluster = SpawnCluster::new(
                natural,
                &mut state,
                Category::Monster,
                (2, 2),
                [40, 64, 40],
            )
            .unwrap();
            let mut tried = Vec::new();
            let accepted = cluster.next_candidate(
                natural,
                &mut LegacyRandom::new(42),
                &mut state,
                &mut |event| {
                    if let Event::Try(x, z) = event {
                        tried.push(BlockPos::new(x, 63, z));
                    }
                },
            );
            assert!(
                accepted.is_some(),
                "accepted attempt yields a zombie candidate"
            );
            assert_eq!(tried.len(), 1, "first dark stone attempt succeeds");
            let support = tried[0];
            assert_eq!(
                *calls.lock().unwrap(),
                vec![support, support],
                "natural monster attempt asks is_valid_spawn in both ON_GROUND and checkMobSpawnRules"
            );

            // Refusal short-circuits in isSpawnPositionOk before checkSpawnRules.
            calls.lock().unwrap().clear();
            tried.clear();
            allow.store(false, Ordering::Relaxed);
            let mut state = SpawnState::new(natural, 289, players, &[], |_, _| true);
            let mut cluster = SpawnCluster::new(
                natural,
                &mut state,
                Category::Monster,
                (2, 2),
                [40, 64, 40],
            )
            .unwrap();
            let refused = cluster.next_candidate(
                natural,
                &mut LegacyRandom::new(42),
                &mut state,
                &mut |event| {
                    if let Event::Try(x, z) = event {
                        tried.push(BlockPos::new(x, 63, z));
                    }
                },
            );
            assert!(
                refused.is_none(),
                "refusing part vetoes the natural monster attempt"
            );
            assert!(!tried.is_empty());
            assert_eq!(
                tried[0], support,
                "same seed probes the same supporting block first"
            );
            assert_eq!(
                *calls.lock().unwrap(),
                tried,
                "refusal short-circuits after the first is_valid_spawn evaluation on every attempt"
            );

            // Spawner and trial-spawner reasons bypass isValidSpawn inside Mob.checkMobSpawnRules.
            calls.lock().unwrap().clear();
            let zombie = game.res.mob_types().get("minecraft:zombie").unwrap();
            for reason in [
                spawn_rules::Reason::Spawner,
                spawn_rules::Reason::TrialSpawner,
            ] {
                assert!(spawn_rules::check_spawn_rules(
                    zombie.as_ref().into(),
                    natural,
                    reason,
                    &mut LegacyRandom::new(42),
                    [support.x, 64, support.z],
                ));
            }
            assert!(
                calls.lock().unwrap().is_empty(),
                "spawner reasons bypass BlockState.isValidSpawn in Mob.checkMobSpawnRules"
            ); });
        })
        })
    });
}
