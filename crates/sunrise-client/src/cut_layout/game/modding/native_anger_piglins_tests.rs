//! `PlayerRef::anger_nearby_piglins`: which piglins `PiglinAi.angerNearbyPiglins` turns on the
//! player, with and without `only_if_seen`.
use mod_api::PlayerRef;
use sunrise_command::args::GameMode;
use sunrise_core::geometry::Vec3;
use sunrise_core::position::ChunkPos;
use sunrise_gameplay::game::ServerGame;
use sunrise_gameplay::game::native_entity_refs::tests::{
    bind_local_player, prepare_entity_ticking_neighborhood, with_game_at,
};
use sunrise_gameplay::game::native_guest_turn_tests::{give_admitted_guest_body, with_guests_at};
use sunrise_gameplay::game::server_side::integrated::Serving;
use sunrise_gameplay::game::server_side::{ServerAt, ServerTurn};
use sunrise_gameplay_common::game::Dim;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_gameplay_common::game::native_server::NativeServerGameExt1 as _;
use sunrise_items::items::ItemStack;
use sunrise_sim::mobs::{Species, Who, piglin};
use sunrise_sim::motion::PlayerMotion;

const UUID: u128 = 123;

/// A survival player in golden boots on a stone floor, in reach of every piglin summoned here.
fn with_player(test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn, PlayerRef)) {
    with_game_at(crate::prepared_test_root::prepared_root(&[]), |game| {
        game.server.serving = Some(Serving::fixture(0));
        game.with_turn(|game, lp| {
            game.build_registries();
            game.set_allow_commands(true);
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            run(game, lp, "difficulty normal");
            run(game, lp, "fill 0 99 0 15 99 15 stone");
            let body = PlayerMotion::new(game.motion, Vec3::new(8.5, 100.0, 8.5));
            game.hold_console_body(lp, Box::new(body));
            bind_local_player(game, lp, 7, UUID);
            game.set_game_mode(lp, GameMode::Survival);
            lp.common.pl.armor[3] = Some(ItemStack::new("minecraft:golden_boots", 1));
            let player = game.player(lp, UUID).unwrap();
            test(game, lp, player);
        });
    });
}

fn run(game: &mut ServerGame<'_>, lp: &mut ServerTurn, command: &str) {
    assert!(game.run_command(lp, command), "{command}");
}

fn summon(game: &mut ServerGame<'_>, lp: &mut ServerTurn, at: &str, tags: &str) {
    run(
        game,
        lp,
        &format!("summon minecraft:piglin {at} {{NoAI:1b,PersistenceRequired:1b{tags}}}"),
    );
}

/// Gives every piglin in place the memories of a first sensor scan, which `NoAI` withholds.
fn let_piglins_scan(lp: &mut ServerTurn) {
    for key in lp.common.lv.bodies.mobs.species_keys(Species::Piglin) {
        let m = lp.common.lv.bodies.mobs.get_mut(key).unwrap();
        m.extra.piglin.scanned = true;
    }
}

/// The feet Z of each piglin whose `ANGRY_AT` names `uuid`, adults with that player as their
/// target and babies without one; every piglin in place is then calmed.
fn take_angry_at(lp: &mut ServerTurn, uuid: u128) -> Vec<f64> {
    let named = Some(Some(sunrise_sim::lan::playerdata::uuid_ints(uuid)));
    let mut at = Vec::new();
    for key in lp.common.lv.bodies.mobs.species_keys(Species::Piglin) {
        let z = lp.common.lv.store.base(key).unwrap().position().z;
        let m = lp.common.lv.bodies.mobs.get_mut(key).unwrap();
        let target = m.ai.target.take();
        let angry_at = m.extra.piglin.guarded_angry_at.take();
        if angry_at.is_some() && angry_at == named {
            assert_eq!(piglin::angry_at(m), Some(600));
            assert_eq!(target, (!m.is_baby()).then_some(Who::Player));
            at.push(z);
        }
        m.extra.anger = 0;
    }
    at.sort_by(f64::total_cmp);
    at
}

/// The feet Z of each piglin turned on the player, which are then calmed.
fn angered(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    player: PlayerRef,
    only_if_seen: bool,
) -> Vec<f64> {
    assert!(player.anger_nearby_piglins(&mut ServerAt { g: game, lp }, only_if_seen));
    take_angry_at(lp, UUID)
}

/// One piglin in the open at Z 4.5 and one behind a stone wall at Z 12.5.
fn summon_open_and_walled(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    summon(game, lp, "8.5 100 4.5", "");
    summon(game, lp, "8.5 100 12.5", "");
    run(game, lp, "fill 5 100 10 11 103 10 stone");
    let_piglins_scan(lp);
}

#[test]
#[ignore = "daily"]
fn a_wall_calms_a_piglin_only_when_sight_is_asked() {
    with_player(|game, lp, player| {
        summon_open_and_walled(game, lp);
        assert_eq!(angered(game, lp, player, false), [4.5, 12.5]);
        assert_eq!(angered(game, lp, player, true), [4.5]);
        run(game, lp, "fill 5 100 10 11 103 10 air");
        assert_eq!(angered(game, lp, player, true), [4.5, 12.5], "wall removed");
    });
}

/// `Sensor.isEntityAttackableIgnoringLineOfSight` measures 16 blocks from feet to feet, so the
/// corners of the searched box are out of reach.
#[test]
#[ignore = "daily"]
fn an_idle_piglin_that_could_attack_is_angered_and_a_baby_only_remembers() {
    with_player(|game, lp, player| {
        summon(game, lp, "8.5 100 -7.0", "");
        summon(game, lp, "-3.5 100 -3.5", "");
        summon(game, lp, "8.5 100 5.5", ",IsBaby:1b");
        assert_eq!(angered(game, lp, player, false), [-7.0, 5.5]);
        run(game, lp, "difficulty peaceful");
        assert!(angered(game, lp, player, false).is_empty(), "Peaceful");
    });
}

#[test]
#[ignore = "daily"]
fn a_creative_or_spectator_player_angers_no_piglin() {
    with_player(|game, lp, player| {
        summon_open_and_walled(game, lp);
        for mode in [GameMode::Creative, GameMode::Spectator] {
            game.set_game_mode(lp, mode);
            for only_if_seen in [false, true] {
                assert!(angered(game, lp, player, only_if_seen).is_empty());
            }
        }
        game.set_game_mode(lp, GameMode::Survival);
        assert_eq!(angered(game, lp, player, false), [4.5, 12.5]);
        let stale = mod_api::__private::game::player_ref(
            mod_api::WorldEpoch::new(u64::MAX),
            player.record(),
            UUID,
        );
        assert!(!stale.anger_nearby_piglins(&mut ServerAt { g: game, lp }, false));
    });
}

/// `BehaviorUtils.canSee` reads a memory only a brain tick writes, so a `NoAI` piglin sees nobody.
#[test]
#[ignore = "daily"]
fn a_piglin_sees_the_player_only_after_its_sensors_scanned() {
    with_player(|game, lp, player| {
        summon(game, lp, "8.5 100 4.5", "");
        run(
            game,
            lp,
            "summon minecraft:piglin 8.5 100 12.5 {PersistenceRequired:1b,IsImmuneToZombification:1b}",
        );
        assert!(angered(game, lp, player, true).is_empty(), "no scan yet");
        for _ in 0..21 {
            game.tick_creatures(lp).unwrap();
        }
        take_angry_at(lp, UUID);
        assert_eq!(angered(game, lp, player, true).len(), 1, "the ticking one");
        assert_eq!(angered(game, lp, player, false).len(), 2);
    });
}

/// Two joined survival players, 12 at Z 8.5 and 13 at Z 1.5, each acting only when named.
fn with_joined(test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn, [PlayerRef; 2])) {
    with_guests_at(crate::prepared_test_root::prepared_root(&[]), |game| {
        game.server.serving = Some(Serving::fixture(0));
        game.with_turn(|game, lp| {
            game.build_registries();
            game.set_allow_commands(true);
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            run(game, lp, "difficulty normal");
            for (conn, z) in [(12, 8.5), (13, 1.5)] {
                let body = PlayerMotion::new(game.motion, Vec3::new(8.5, 100.0, z));
                give_admitted_guest_body(game, lp, conn, body, true);
                let guests = &mut game.server.lan.as_mut().unwrap().hub.guests;
                let index = guests.connection_index(conn).unwrap();
                guests.update(index, |guest| guest.loaded = true);
            }
            run(game, lp, "gamemode survival @a");
            let players = [12, 13].map(|uuid| game.player(lp, uuid).unwrap());
            test(game, lp, players);
        });
    });
}

fn anger(game: &mut ServerGame<'_>, lp: &mut ServerTurn, player: PlayerRef, only_if_seen: bool) {
    assert!(player.anger_nearby_piglins(&mut ServerAt { g: game, lp }, only_if_seen));
}

/// `PiglinAi.angerNearbyPiglins` searches `Player.level()`, whichever level is in place.
#[test]
#[ignore = "daily"]
fn only_piglins_in_the_players_own_level_are_angered() {
    with_joined(|game, lp, [player, _]| {
        summon(game, lp, "8.5 100 6.5", "");
        let_piglins_scan(lp);
        game.set_root_dim(lp, Dim::Nether).unwrap();
        prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
        summon(game, lp, "8.5 100 6.5", "");
        let_piglins_scan(lp);
        for only_if_seen in [false, true] {
            assert_eq!(lp.common.lv.dim(), Dim::Nether);
            anger(game, lp, player, only_if_seen);
            assert!(take_angry_at(lp, 12).is_empty(), "same spot, other level");
            game.set_root_dim(lp, Dim::Overworld).unwrap();
            assert_eq!(take_angry_at(lp, 12), [6.5], "the player's level");
            anger(game, lp, player, only_if_seen);
            assert_eq!(take_angry_at(lp, 12), [6.5], "their level in place");
            game.set_root_dim(lp, Dim::Nether).unwrap();
            assert!(take_angry_at(lp, 12).is_empty());
        }
    });
}

/// `LivingEntity.isAlliedTo` holds for a joined player as for the world's own.
#[test]
#[ignore = "daily"]
fn a_piglin_on_a_joined_players_team_stays_calm() {
    with_joined(|game, lp, [player, _]| {
        summon(game, lp, "8.5 100 6.5", "");
        run(game, lp, "team add gold");
        run(game, lp, "team join gold @e[type=minecraft:piglin]");
        anger(game, lp, player, false);
        assert_eq!(take_angry_at(lp, 12), [6.5], "the player has no team");
        run(game, lp, "team join gold guest12");
        anger(game, lp, player, false);
        assert!(take_angry_at(lp, 12).is_empty(), "allied");
        run(game, lp, "team leave guest12");
        anger(game, lp, player, false);
        assert_eq!(take_angry_at(lp, 12), [6.5], "left the team");
    });
}

/// `universal_anger` names `NEAREST_VISIBLE_ATTACKABLE_PLAYER`, and the causing player only
/// where there is none; each piglin is bound to the player it was turned on.
#[test]
#[ignore = "daily"]
fn universal_anger_names_the_nearest_player_a_piglin_can_attack() {
    with_joined(|game, lp, [player, _]| {
        summon(game, lp, "8.5 100 4.5", "");
        let_piglins_scan(lp);
        anger(game, lp, player, false);
        assert_eq!(take_angry_at(lp, 12), [4.5], "the rule is off");
        run(game, lp, "gamerule universal_anger true");
        let key = lp.common.lv.bodies.mobs.species_keys(Species::Piglin)[0];
        let bound = |game: &ServerGame<'_>, lp: &ServerTurn| {
            let hub = &game.server.lan.as_ref().unwrap().hub;
            let selected = lp.common.lv.bodies.living(key)?.selected?;
            hub.guests.by_incarnation(selected).map(|g| g.conn)
        };
        let mut case = |setup: &str, undo: &str, named: u128| {
            if !setup.is_empty() {
                run(game, lp, setup);
            }
            anger(game, lp, player, false);
            assert_eq!(bound(game, lp), Some(named as u32), "{setup}");
            assert_eq!(take_angry_at(lp, named), [4.5], "{setup}");
            if !undo.is_empty() {
                run(game, lp, undo);
            }
        };
        case("", "", 13);
        case(
            "effect give guest13 minecraft:invisibility infinite",
            "effect clear guest13",
            12,
        );
        case("gamemode creative guest13", "gamemode survival guest13", 12);
        case("team add gold", "", 13);
        case("team join gold @e[type=minecraft:piglin]", "", 13);
        case("team join gold guest13", "team leave guest13", 12);
        case(
            "fill 5 100 3 11 103 3 stone",
            "fill 5 100 3 11 103 3 air",
            12,
        );
        // A creative player still turns the piglins on someone else.
        case("gamemode creative guest12", "", 13);
        run(game, lp, "gamemode creative guest13");
        anger(game, lp, player, false);
        assert!(take_angry_at(lp, 12).is_empty() && take_angry_at(lp, 13).is_empty());
        run(game, lp, "gamemode survival @a");
        run(game, lp, "difficulty peaceful");
        anger(game, lp, player, false);
        assert!(take_angry_at(lp, 13).is_empty(), "Peaceful");
    });
}
