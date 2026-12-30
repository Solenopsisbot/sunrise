//! `/ride`: mounting keeps the rider's view (`ServerPlayer.startRiding`
//! teleports with `Relative.ROTATION`), a mob that boards a mount after its
//! player takes the seat after the player (`Entity.addPassenger` puts a player
//! first), and getting off follows the vehicle's own
//! `getDismountLocationForPassenger`.
use sunrise_core::geometry::Aabb;
use sunrise_core::geometry::Vec3;
use sunrise_gameplay::game::server_side::mounts::{
    DISMOUNT_POSES, DismountWorld, Mount, Rider, boat_dismount_location, dismount_location,
};
use sunrise_gameplay_common::game::side_ops::player::PlayerSideGameExt as _;
use sunrise_sim::mobs::{Mob, Species};
use sunrise_sim::motion::PlayerMotion;
use sunrise_sim::pose::Pose;
use sunrise_sim::store::key::EntityKey;
use sunrise_sim::store::occupant::ServerOccupant;
use sunrise_world::living_air::escape_vector;

/// A stone floor whose top is y 64, and the blocks listed above it.
struct Ground {
    solid: Vec<[i32; 3]>,
    water: Vec<[i32; 3]>,
}

impl Ground {
    fn with(blocks: &[[i32; 3]]) -> Self {
        Self {
            solid: blocks.to_vec(),
            water: Vec::new(),
        }
    }
    fn solid(&self, p: [i32; 3]) -> bool {
        p[1] == 63 || self.solid.contains(&p)
    }
}

impl DismountWorld for Ground {
    fn water(&self, p: [i32; 3]) -> bool {
        self.water.contains(&p)
    }
    fn lava(&self, _: [i32; 3]) -> bool {
        false
    }
    /// `BlockGetter.getBlockFloorHeight`: a full block is its own top, the
    /// block above one is the floor at 0, and air over air has none.
    fn floor_height(&self, p: [i32; 3]) -> f64 {
        if self.solid(p) {
            1.0
        } else if self.solid([p[0], p[1] - 1, p[2]]) {
            0.0
        } else {
            f64::NEG_INFINITY
        }
    }
    fn can_dismount_to(&self, bounds: Aabb) -> bool {
        let (lo, hi) = (bounds.min_position(), bounds.max_position());
        let cells = |a: f64, b: f64| a.floor() as i32..=(b - 1.0e-7).floor() as i32;
        !cells(lo.x, hi.x)
            .any(|x| cells(lo.y, hi.y).any(|y| cells(lo.z, hi.z).any(|z| self.solid([x, y, z]))))
    }
}

/// A mount of `species`, `width` wide and `height` tall, standing at `at`.
fn mount(species: Species, width: f32, height: f64, at: [f64; 3], yaw: f32) -> Mount {
    let half = f64::from(width) / 2.0;
    Mount {
        species,
        position: Vec3::new(at[0], at[1], at[2]),
        bounds: Aabb::new(
            Vec3::new(at[0] - half, at[1], at[2] - half),
            Vec3::new(at[0] + half, at[1] + height, at[2] + half),
        ),
        width,
        yaw,
    }
}

/// A right-handed player facing `yaw`.
fn player(yaw: f32) -> Rider {
    Rider {
        yaw,
        width: 0.6,
        poses: DISMOUNT_POSES
            .iter()
            .map(|&pose| (pose, pose.dimensions(1.0)))
            .collect(),
        main_arm_left: false,
    }
}

/// `Entity.getDismountLocationForPassenger`: a zombie has no rule of its own,
/// so the rider comes out on top of its box, not beside it.
#[test]
fn getting_off_a_zombie_lands_on_its_top() {
    let zombie = mount(Species::Zombie, 0.6, 1.95, [0.5, 64.0, 0.5], 0.0);
    let (at, pose) = dismount_location(&zombie, &player(0.0), &Ground::with(&[]));
    assert_eq!(at, Vec3::new(0.5, 64.0 + 1.95, 0.5));
    assert_eq!(pose, None);
}

/// `AbstractHorse.getDismountLocationForPassenger`: a block in the main hand's
/// column sends the rider up onto it, not round to the other side.
#[test]
fn getting_off_a_horse_steps_up_on_its_main_hand_side() {
    let width = 1.4f32;
    let horse = mount(Species::Horse, width, 1.6, [0.5, 64.0, 0.5], 0.0);
    let ground = Ground::with(&[[-1, 64, 0]]);
    let (at, pose) = dismount_location(&horse, &player(0.0), &ground);
    // Right hand of a south-facing horse: one block west, at the edge of the
    // square its box spans.
    let step = escape_vector(f64::from(width), f64::from(0.6f32), 90.0);
    assert!((step.x + 1.000_005).abs() < 1.0e-6, "{step:?}");
    assert!(step.z.abs() < 1.0e-6, "{step:?}");
    assert_eq!(at, Vec3::new(0.5 + step.x, 65.0, 0.5 + step.z));
    assert_eq!(pose, Some(Pose::Standing));
}

/// `Animal.getDismountLocationForPassenger`: the blocks round the pig in its
/// own facing's order, at its own height.
#[test]
fn getting_off_a_pig_steps_to_the_block_beside_its_facing() {
    let pig = mount(Species::Pig, 0.9, 0.9, [0.5, 64.0, 0.5], 0.0);
    let ground = Ground::with(&[[-1, 64, 0]]);
    let (at, pose) = dismount_location(&pig, &player(0.0), &ground);
    // Facing south: the right-hand block is west and taken, so the left one.
    assert_eq!(at, Vec3::new(1.5, 64.0, 0.5));
    assert_eq!(pose, Some(Pose::Standing));
}

/// Where a boat at 0.5 `y` 0.5 lets a player facing south off: its box is 0.5625 tall.
fn off_boat(y: f64, ground: &Ground) -> (Vec3, Option<Pose>) {
    let position = Vec3::new(0.5, y, 0.5);
    boat_dismount_location(position, y + 0.5625, &player(0.0), ground)
}

/// South of a boat at 0.5 0.5, half its diagonal and half the player away.
fn beside_boat(y: f64) -> Vec3 {
    let reach = f64::from(1.375_f32 * std::f32::consts::SQRT_2);
    let step = escape_vector(reach, f64::from(0.6_f32), 0.0);
    assert!((step.z - 1.272_28).abs() < 1.0e-4, "{step:?}");
    Vec3::new(0.5 + step.x, y, 0.5 + step.z)
}

/// `AbstractBoat.getDismountLocationForPassenger`: the floor of the block at the boat's rim, else
/// the floor of the block below it, and nothing lower.
#[test]
fn getting_off_a_boat_steps_to_the_floor_at_its_rim_or_one_below() {
    let flat = Ground::with(&[]);
    let standing = Some(Pose::Standing);
    assert_eq!(off_boat(64.0, &flat), (beside_boat(64.0), standing));
    assert_eq!(off_boat(65.0, &flat), (beside_boat(64.0), standing));
    let bank = Ground::with(&[[0, 64, 1]]);
    assert_eq!(off_boat(65.0, &bank), (beside_boat(65.0), standing));
    let two_down = (Vec3::new(0.5, 66.5625, 0.5), None);
    assert_eq!(off_boat(66.0, &flat), two_down);
}

/// With no room beside it, or water in the block below the rim, a boat lets its rider off on top.
#[test]
fn getting_off_a_boat_with_no_place_beside_it_lands_on_its_top() {
    let top = (Vec3::new(0.5, 65.5625, 0.5), None);
    let wall = Ground::with(&[[0, 64, 1], [0, 65, 1]]);
    assert_eq!(off_boat(65.0, &wall), top);
    let mut shallows = Ground::with(&[]);
    shallows.water.push([0, 64, 1]);
    assert_eq!(off_boat(65.0, &shallows), top);
    // Water at the rim itself is not asked about.
    shallows.water = vec![[0, 65, 1]];
    assert_eq!(off_boat(65.0, &shallows).0, beside_boat(64.0));
}

/// `Player.getDismountPoses`: under a ceiling the rider comes out crouching or crawling, and a mob,
/// which only stands, comes out on top.
#[test]
fn getting_off_a_boat_under_a_ceiling_takes_a_lower_pose() {
    let low = Ground::with(&[[0, 65, 1]]);
    let (at, pose) = off_boat(65.0, &low);
    assert_eq!((at, pose), (beside_boat(64.0), Some(Pose::Swimming)));
    let mut standing = player(0.0);
    standing.poses.truncate(1);
    let position = Vec3::new(0.5, 65.0, 0.5);
    assert_eq!(
        boat_dismount_location(position, 65.5625, &standing, &low),
        (Vec3::new(0.5, 65.5625, 0.5), None)
    );
}

/// The local player standing at 8.5 64 8.5, able to run commands.
fn scene(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
) {
    game.build_registries();
    game.set_allow_commands(true);
    lp.common
        .pl
        .player
        .set_live(PlayerMotion::new(game.motion, Vec3::new(8.5, 64.0, 8.5)));
}

const GHAST: &str = "0000ca3e-0000-0000-0000-000000000007";
const PIG: &str = "0000ca3e-0000-0000-0000-000000000008";
/// These are daily tests: the daily run gives them prepared resources.
const RESOURCES: &str = "set SUNRISE_TEST_RESOURCES to prepared resources";

fn entity_key(lp: &sunrise_gameplay::game::server_side::ServerTurn, id: u32) -> Option<EntityKey> {
    lp.common
        .lv
        .store
        .by_id(mod_api::EntityId::new(id)?)?
        .entity_key()
}

fn mob(lp: &sunrise_gameplay::game::server_side::ServerTurn, id: u32) -> &Mob {
    lp.common
        .lv
        .bodies
        .mobs
        .get(entity_key(lp, id).unwrap())
        .unwrap()
}

fn mob_mut(lp: &mut sunrise_gameplay::game::server_side::ServerTurn, id: u32) -> &mut Mob {
    let key = entity_key(lp, id).unwrap();
    lp.common.lv.bodies.mobs.get_mut(key).unwrap()
}

fn at(lp: &sunrise_gameplay::game::server_side::ServerTurn, id: u32) -> Vec3 {
    let key = entity_key(lp, id).unwrap();
    lp.common.lv.store.base(key).unwrap().position()
}

/// Summons the happy ghast of `GHAST` at 8.5 64 8.5 and returns its id.
fn ghast(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
) -> u32 {
    assert!(game.run_command(
        lp,
        "summon minecraft:happy_ghast 8.5 64 8.5 {Tame:1b,NoAI:1b,UUID:[I;51774,0,0,7]}"
    ));
    let key = lp
        .common
        .lv
        .bodies
        .mobs
        .iter()
        .find(|(_, m)| m.species() == Species::HappyGhast)
        .map(|(key, _)| key)
        .expect("the happy ghast");
    game.with_mob_turn(lp, key, |t| t.base.yaw = 0.0);
    lp.common.lv.store.base(key).unwrap().id.get()
}

/// `ServerPlayer.startRiding`: the teleport is `Relative.ROTATION` with no
/// delta, so the player's view is the one it had.
#[test]
#[ignore = "daily"]
fn a_ride_mount_keeps_the_players_view() {
    let mut resources = None;
    let mut game =
        crate::game::server_side::mounts::tests::server_game(&mut resources).expect(RESOURCES);
    game.with_turn(|game, lp| {
        scene(game, lp);
        let id = ghast(game, lp);
        lp.common.pl.yaw = 90.0;
        assert!(game.run_command(lp, &format!("ride @s mount {GHAST}")));
        assert_eq!(game.side_player_vehicle(lp), Some(id));
        assert_eq!(
            lp.common.pl.yaw, 90.0,
            "the mount's yaw is not the player's"
        );
    });
}

/// `HappyGhast.doPlayerRide` is `player.startRiding(this)` and nothing else,
/// so right-clicking a harnessed one keeps the view too (unlike a horse's
/// `AbstractHorse.doPlayerRide`, which turns the rider first).
#[test]
#[ignore = "daily"]
fn a_click_on_a_harnessed_ghast_keeps_the_players_view() {
    let mut resources = None;
    let mut game =
        crate::game::server_side::mounts::tests::server_game(&mut resources).expect(RESOURCES);
    game.with_turn(|game, lp| {
        scene(game, lp);
        let id = ghast(game, lp);
        let key = entity_key(lp, id).expect("the ghast");
        mob_mut(lp, id)
            .extra
            .set_body(Some("minecraft:white_harness".into()));
        lp.common.pl.yaw = 90.0;
        assert!(game.interact_mount(lp, key, "minecraft:air"));
        assert_eq!(game.side_player_vehicle(lp), Some(id));
        assert_eq!(
            lp.common.pl.yaw, 90.0,
            "the ghast's yaw is not the player's"
        );
    });
}

/// `Entity.addPassenger`: the player is the first passenger, so the pig that
/// boards after it takes the second of `EntityType.HAPPY_GHAST`'s seats,
/// `(-1.7, 4.0, 0.0)`: on a ghast facing yaw 0, 1.7 west of its centre.
#[test]
#[ignore = "daily"]
fn a_mob_that_boards_a_happy_ghast_after_its_player_takes_the_next_seat() {
    let mut resources = None;
    let mut game =
        crate::game::server_side::mounts::tests::server_game(&mut resources).expect(RESOURCES);
    game.with_turn(|game, lp| {
        scene(game, lp);
        let id = ghast(game, lp);
        assert!(game.run_command(lp, &format!("ride @s mount {GHAST}")));
        assert!(game.run_command(
            lp,
            "summon minecraft:pig 4.5 64 8.5 {NoAI:1b,UUID:[I;51774,0,0,8]}"
        ));
        assert!(game.run_command(lp, &format!("ride {PIG} mount {GHAST}")));
        game.tick_entities_walk(lp, true).unwrap();
        let pig_key = lp
            .common
            .lv
            .bodies
            .mobs
            .iter()
            .find(|(_, m)| m.species() == Species::Pig)
            .map(|(key, _)| key)
            .expect("the pig");
        assert_eq!(
            lp.common
                .lv
                .store
                .riding()
                .vehicle_of(ServerOccupant::Entity(pig_key))
                .and_then(|v| v.entity_key()),
            entity_key(lp, id),
            "the pig rides the ghast"
        );
        let ghast = at(lp, id);
        let pig = lp.common.lv.store.base(pig_key).unwrap().position();
        assert_eq!(pig.x, ghast.x - 1.7, "the left seat, not the player's");
        assert_eq!(pig.z, ghast.z);
    });
}

/// Boards the pigs of `PIG`'s UUID block (`UUID:[I;51774,0,0,n]`) one after another with `/ride`.
fn ride_pigs(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    lp: &mut sunrise_gameplay::game::server_side::ServerTurn,
    count: u32,
) {
    for n in 0..count {
        let uuid = format!("0000ca3e-0000-0000-0000-{:012x}", 0x10 + n);
        assert!(game.run_command(
            lp,
            &format!(
                "summon minecraft:pig 4.5 64 8.5 {{NoAI:1b,UUID:[I;51774,0,0,{}]}}",
                0x10 + n
            )
        ));
        assert!(game.run_command(lp, &format!("ride {uuid} mount {GHAST}")));
    }
}

/// `HappyGhast.canAddPassenger`: `getPassengers().size() < 4`, so a click with four aboard
/// seats no one; `/ride` forces and is not asked.
#[test]
#[ignore = "daily"]
fn a_click_on_a_full_happy_ghast_seats_no_fifth_rider() {
    let mut resources = None;
    let mut game =
        crate::game::server_side::mounts::tests::server_game(&mut resources).expect(RESOURCES);
    game.with_turn(|game, lp| {
        scene(game, lp);
        let id = ghast(game, lp);
        ride_pigs(game, lp, 4);
        let key = entity_key(lp, id).expect("the ghast");
        mob_mut(lp, id)
            .extra
            .set_body(Some("minecraft:white_harness".into()));
        assert_eq!(
            game.seated_passengers(lp, id).len(),
            4,
            "/ride is not capped"
        );
        assert!(game.interact_mount(lp, key, "minecraft:air"));
        assert_eq!(
            game.side_player_vehicle(lp),
            None,
            "the fifth rider is refused"
        );
        assert_eq!(game.seated_passengers(lp, id).len(), 4);
    });
}

/// `HappyGhast.BABY_DIMENSIONS` scale the attachments by `0.2375F`: a pig in the second seat of a
/// ghastling sits `1.7 * 0.2375` west of it, not 1.7.
#[test]
#[ignore = "daily"]
fn a_mob_on_a_ghastling_sits_at_the_scaled_seat() {
    let mut resources = None;
    let mut game =
        crate::game::server_side::mounts::tests::server_game(&mut resources).expect(RESOURCES);
    game.with_turn(|game, lp| {
        scene(game, lp);
        assert!(game.run_command(
            lp,
            "summon minecraft:happy_ghast 8.5 64 8.5 {Tame:1b,NoAI:1b,Age:-24000,UUID:[I;51774,0,0,7]}"
        ));
        let key = lp
            .common
            .lv
            .bodies
            .mobs
            .iter()
            .find(|(_, m)| m.species() == Species::HappyGhast)
            .map(|(key, _)| key)
            .expect("the ghastling");
        game.with_mob_turn(lp, key, |t| t.base.yaw = 0.0);
        let id = lp.common.lv.store.base(key).unwrap().id.get();
        assert!(mob(lp, id).is_baby());
        assert!(game.run_command(lp, &format!("ride @s mount {GHAST}")));
        assert!(game.run_command(
            lp,
            "summon minecraft:pig 4.5 64 8.5 {NoAI:1b,UUID:[I;51774,0,0,8]}"
        ));
        assert!(game.run_command(lp, &format!("ride {PIG} mount {GHAST}")));
        game.tick_entities_walk(lp, true).unwrap();
        let ghast = at(lp, id);
        let pig_key = lp
            .common
            .lv
            .bodies
            .mobs
            .iter()
            .find(|(_, m)| m.species() == Species::Pig)
            .map(|(key, _)| key)
            .expect("the pig");
        let pig = lp.common.lv.store.base(pig_key).unwrap().position();
        assert_eq!(pig.x, ghast.x - 1.7 * f64::from(0.2375_f32));
        assert_eq!(pig.z, ghast.z);
    });
}

/// `/ride @s dismount`, `/ride <mob> dismount` and an ejection run the boat's own search
/// against the level's blocks, whatever the boat: a floor one block below the rim is stepped down
/// to, a floor at the rim is stepped onto, and a wall leaves the rider on top.
#[test]
#[ignore = "daily"]
fn getting_off_a_boat_uses_the_levels_floor_one_block_below_its_rim() {
    let mut resources = None;
    let mut fixture = super::camel_jump_tests::game(&mut resources);
    fixture.game_mut().with_turn(|game, lp| {
        assert!(game.run_command(lp, "summon pig 6.5 100 6.5 {NoAI:1b,UUID:[I;51774,0,0,8]}"));
        let pig = lp
            .common
            .lv
            .bodies
            .mobs
            .iter()
            .find(|(_, m)| m.species() == Species::Pig)
            .map(|(key, _)| key)
            .expect("the pig");
        let beside = beside_boat(0.0).z + 8.0;
        for boat in ["oak_boat", "oak_chest_boat", "bamboo_raft"] {
            for (floor, wall, y, z) in [
                (98, false, 99.0, beside),
                (99, false, 100.0, beside),
                (98, true, 100.5625, 8.5),
                (97, false, 100.5625, 8.5),
            ] {
                let case = format!("{boat} floor {floor} wall {wall}");
                assert!(game.run_command(lp, "fill 4 96 4 12 104 12 air"));
                assert!(game.run_command(lp, &format!("fill 4 {floor} 4 12 {floor} 12 stone")));
                if wall {
                    assert!(game.run_command(lp, "fill 4 99 9 12 101 9 stone"));
                }
                assert!(game.run_command(
                    lp,
                    &format!("summon {boat} 8.5 100 8.5 {{NoGravity:1b,Tags:[\"c\"]}}")
                ));
                let boat_key = lp.common.lv.bodies.boats.iter().next().unwrap().0;
                lp.common.pl.yaw = 0.0;
                // Off by `/ride`, then by `Entity.ejectPassengers`.
                for eject in [false, true] {
                    assert!(game.run_command(lp, "ride @s mount @n[tag=c]"), "{case}");
                    if eject {
                        game.eject_boat_riders(lp, boat_key);
                    } else {
                        assert!(game.run_command(lp, "ride @s dismount"), "{case}");
                    }
                    assert_eq!(game.side_player_vehicle(lp), None, "{case}");
                    let player = lp.common.pl.player.as_ref().unwrap().position;
                    assert_eq!((player.x, player.y), (8.5, y), "{case}");
                    assert!((player.z - z).abs() < 1.0e-9, "{case}: {player:?}");

                    assert!(game.run_command(lp, &format!("ride {PIG} mount @n[tag=c]")));
                    game.with_mob_turn(lp, pig, |t| t.base.yaw = 0.0);
                    if eject {
                        game.eject_boat_riders(lp, boat_key);
                    } else {
                        assert!(game.run_command(lp, &format!("ride {PIG} dismount")));
                    }
                    let pig = lp.common.lv.store.base(pig).unwrap().position();
                    assert_eq!((pig.x, pig.y), (8.5, y), "{case}: the pig");
                    assert_eq!(pig.z > 9.0, z > 9.0, "{case}: the pig {pig:?}");
                }
                assert!(game.run_command(lp, "kill @e[tag=c]"));
                game.native_removals_flush(lp);
                assert_eq!(lp.common.lv.bodies.boats.iter().count(), 0, "{case}");
            }
        }
    });
}

use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
