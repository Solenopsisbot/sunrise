//! `AbstractBoat.positionRider` turns the mobs it seats: `calculatePassengerBodyYRot` faces them as
//! the boat does, and an `Animal` a quarter to the side, by its id's parity, once
//! `getPassengers().size() == getMaxPassengers()`. `getDismountLocationForPassenger` then lets the
//! passenger out the way it faces.
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use sunrise_core::geometry::Vec3;
use sunrise_core::position::ChunkPos;
use sunrise_gameplay::game::{ServerGame, server_side::ServerTurn};
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_sim::{
    motion::PlayerMotion,
    store::{key::EntityKey, occupant::ServerOccupant},
};

const BOAT_YAW: f32 = 30.0;

/// Runs `test` over a stone floor whose top is y 64.
fn scene(test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn)) {
    sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
        game.with_turn(|game, lp| {
            sunrise_gameplay::game::native_entity_refs::tests::prepare_entity_ticking_neighborhood(
                game,
                lp,
                ChunkPos::new(0, 0),
            );
            game.build_registries();
            game.set_allow_commands(true);
            game.hold_console_body(
                lp,
                Box::new(PlayerMotion::new(game.motion, Vec3::new(2.5, 64.0, 2.5))),
            );
            assert!(game.run_command(lp, "forceload add 0 0"));
            game.sync_tick_chunks(lp);
            assert!(game.run_command(lp, "fill 0 63 0 15 63 15 minecraft:stone"));
            test(game, lp);
        });
    });
}

fn uuid(n: u32) -> String {
    format!("0000ca3e-0000-0000-0000-{n:012x}")
}

/// Summons `kind` as entity `n` of this test.
fn summon(game: &mut ServerGame<'_>, lp: &mut ServerTurn, n: u32, kind: &str, yaw: f32) {
    assert!(game.run_command(
        lp,
        &format!(
            "summon minecraft:{kind} 8.5 64 8.5 {{NoAI:1b,Rotation:[{yaw:?}f,0f],UUID:[I;51774,0,0,{n}]}}"
        )
    ));
}

/// Boat 1 of kind `boat` with `riders` as entities 2, 3, …, after one tick.
fn boat_with(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    boat: &str,
    yaw: f32,
    riders: &[&str],
) {
    summon(game, lp, 1, boat, yaw);
    for (n, rider) in (2..).zip(riders) {
        summon(game, lp, n, rider, 0.0);
        assert!(game.run_command(lp, &format!("ride {} mount {}", uuid(n), uuid(1))));
    }
    game.tick_entities_walk(lp, true).unwrap();
}

/// Entity `n`: its key, id and yaw.
fn entity(lp: &ServerTurn, n: u32) -> (EntityKey, u32, f32) {
    let store = &lp.common.lv.store;
    lp.common
        .lv
        .bodies
        .mobs
        .iter()
        .map(|(key, _)| (key, store.base(key).unwrap()))
        .find(|(_, base)| base.uuid == [51774, 0, 0, n as i32])
        .map(|(key, base)| (key, base.id.get(), base.yaw))
        .expect("the summoned mob")
}

/// The quarter turn of an animal with id `id` in a full boat.
fn quarter(id: u32) -> f32 {
    if id.is_multiple_of(2) { 90.0 } else { 270.0 }
}

fn assert_sideways(lp: &ServerTurn, n: u32) {
    let (key, id, yaw) = entity(lp, n);
    let mob = lp.common.lv.bodies.mobs.get(key).unwrap();
    assert_eq!(yaw, BOAT_YAW + quarter(id));
    assert_eq!(mob.body_yaw, yaw);
    let head = sunrise_core::mth::wrap_degrees_f32(yaw - mob.head_yaw);
    assert!(head.abs() <= mob.kind.max_head_y_rot, "head {head} off");
}

#[test]
#[ignore = "daily"]
fn an_animal_sits_sideways_alone_in_a_chest_boat() {
    scene(|game, lp| {
        boat_with(game, lp, "oak_chest_boat", BOAT_YAW, &["pig"]);
        assert_sideways(lp, 2);
    });
}

#[test]
#[ignore = "daily"]
fn two_animals_sit_sideways_in_a_boat() {
    scene(|game, lp| {
        boat_with(game, lp, "oak_boat", BOAT_YAW, &["pig", "pig"]);
        assert_ne!(
            entity(lp, 2).1 % 2,
            entity(lp, 3).1 % 2,
            "one id of each parity"
        );
        assert_sideways(lp, 2);
        assert_sideways(lp, 3);
    });
}

#[test]
#[ignore = "daily"]
fn an_animal_alone_in_a_boat_and_a_monster_beside_one_face_as_the_boat_does() {
    scene(|game, lp| {
        boat_with(game, lp, "oak_boat", BOAT_YAW, &["pig"]);
        assert_eq!(entity(lp, 2).2, BOAT_YAW);
    });
    scene(|game, lp| {
        boat_with(game, lp, "oak_boat", BOAT_YAW, &["zombie", "pig"]);
        assert_eq!(entity(lp, 2).2, BOAT_YAW);
        assert_sideways(lp, 3);
    });
}

/// `EntityTypeTags.CAN_TURN_IN_BOATS` holds the breeze alone.
#[test]
#[ignore = "daily"]
fn a_mob_that_can_turn_in_boats_keeps_its_own_facing() {
    scene(|game, lp| {
        boat_with(game, lp, "oak_boat", BOAT_YAW, &["breeze"]);
        assert_eq!(entity(lp, 2).2, 0.0);
    });
}

/// Takes the entity it names off its vehicle before that entity's tick, which it lets run.
struct DismountBeforeTick(Arc<AtomicU32>);

#[mod_api::__subscriptions]
impl mod_api::Hooks for DismountBeforeTick {
    fn entity_tick_pre(
        &self,
        host: mod_api::HostSide<'_>,
        event: &mut mod_api::EntityTickPreEvent<'_>,
    ) -> mod_api::Flow {
        if event.entity == self.0.load(Ordering::Relaxed)
            && let mod_api::HostSide::Server(host) = host
        {
            let rider = host.entity(event.entity).unwrap();
            assert!(rider.stop_riding(host));
        }
        mod_api::Flow::Continue
    }
}

/// `Entity.rideTick` positions the rider only while `isPassenger` still holds after its tick.
#[test]
#[ignore = "daily"]
fn a_mob_a_hook_takes_off_the_boat_before_its_tick_keeps_its_own_facing() {
    let target = Arc::new(AtomicU32::new(0));
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "dismount-before-tick",
        Box::new(DismountBeforeTick(target.clone())),
    )]
    .into();
    mod_platform::testing::with_mods(mods, || {
        scene(|game, lp| {
            summon(game, lp, 1, "oak_boat", BOAT_YAW);
            summon(game, lp, 2, "pig", 0.0);
            assert!(game.run_command(lp, &format!("ride {} mount {}", uuid(2), uuid(1))));
            let (key, id, _) = entity(lp, 2);
            target.store(id, Ordering::Relaxed);
            game.tick_entities_walk(lp, true).unwrap();
            let riding = lp.common.lv.store.riding();
            assert_eq!(riding.vehicle_of(ServerOccupant::Entity(key)), None);
            assert_eq!(entity(lp, 2).2, 0.0);
            assert_eq!(lp.common.lv.bodies.mobs.get(key).unwrap().head_yaw, 0.0);
        });
    });
}

#[test]
#[ignore = "daily"]
fn an_animal_gets_out_of_a_full_boat_to_the_side_and_of_a_boat_with_room_to_the_front() {
    for (boat, sideways) in [("oak_chest_boat", true), ("oak_boat", false)] {
        scene(|game, lp| {
            boat_with(game, lp, boat, 0.0, &["pig"]);
            let (key, id, yaw) = entity(lp, 2);
            let turn = if sideways { quarter(id) } else { 0.0 };
            assert_eq!(yaw, turn);
            assert!(game.run_command(lp, &format!("ride {} dismount", uuid(2))));
            let at = lp.common.lv.store.base(key).unwrap().position();
            let (x, z) = (at.x - 8.5, at.z - 8.5);
            // `getCollisionHorizontalEscapeVector`: half the boat's widened box and half the pig's.
            let reach = f64::from(1.375_f32 * 2.0_f32.sqrt()) / 2.0 + f64::from(0.9_f32) / 2.0;
            let expected = match turn {
                90.0 => (-reach, 0.0),
                270.0 => (reach, 0.0),
                _ => (0.0, reach),
            };
            assert!(
                (x - expected.0).abs() < 1.0e-3 && (z - expected.1).abs() < 1.0e-3,
                "{boat}: out by {x}, {z}, not {expected:?}"
            );
            assert_eq!(at.y, 64.0);
        });
    }
}
