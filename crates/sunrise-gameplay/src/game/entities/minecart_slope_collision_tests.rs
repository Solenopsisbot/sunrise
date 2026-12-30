//! Which blocks of a slope stop a minecart, with `minecart_improvements` (`MinecartCollisionContext`) and without. The expected positions are a vanilla 26.3 server's on the same track.
use crate::game::{
    ServerGame, lava_cauldron_contact_tests::with_new_minecarts,
    native_entity_refs::tests::with_resident_game, server_side::ServerTurn,
};
use sunrise_core::geometry::Vec3;
use sunrise_sim::store::key::EntityKey;

/// A track with one slope, on its own column or row, and the minecart sent along it.
struct Lane {
    name: &'static str,
    /// The slope's block and shape.
    slope: ([i32; 3], &'static str),
    /// The horizontal direction the slope climbs in.
    up: [i32; 2],
    /// A stone put on the track.
    wall: Option<[i32; 3]>,
    start: [f64; 3],
    motion: [f64; 3],
}

const LANES: [Lane; 6] = [
    Lane {
        name: "south",
        slope: ([4, 200, 0], "ascending_south"),
        up: [0, 1],
        wall: None,
        start: [4.5, 200.1, -1.5],
        motion: [0.0, 0.0, 0.4],
    },
    Lane {
        name: "north",
        slope: ([6, 200, 0], "ascending_north"),
        up: [0, -1],
        wall: None,
        start: [6.5, 200.1, 2.5],
        motion: [0.0, 0.0, -0.4],
    },
    Lane {
        name: "east",
        slope: ([5, 200, 12], "ascending_east"),
        up: [1, 0],
        wall: None,
        start: [3.5, 200.1, 12.5],
        motion: [0.4, 0.0, 0.0],
    },
    Lane {
        name: "west",
        slope: ([6, 200, 14], "ascending_west"),
        up: [-1, 0],
        wall: None,
        start: [8.5, 200.1, 14.5],
        motion: [-0.4, 0.0, 0.0],
    },
    Lane {
        name: "south into a wall on the upper track",
        slope: ([8, 200, 0], "ascending_south"),
        up: [0, 1],
        wall: Some([8, 201, 1]),
        start: [8.5, 200.1, -1.5],
        motion: [0.0, 0.0, 0.4],
    },
    Lane {
        name: "down into a wall on the lower side",
        slope: ([10, 200, 0], "ascending_south"),
        up: [0, 1],
        wall: Some([10, 200, -1]),
        start: [10.5, 201.1, 2.5],
        motion: [0.0, 0.0, -0.4],
    },
];

/// Lay `lane`'s track, four rails on stone to each side of the slope, and summon its minecart.
fn start_lane(game: &mut ServerGame<'_>, lp: &mut ServerTurn, lane: &Lane) -> EntityKey {
    let registry = &game.pack.assets.registry;
    let stone = registry.default_state("minecraft:stone").unwrap();
    let rail = |shape: &str| {
        let rail = registry.default_state("minecraft:rail").unwrap();
        let mut state = registry.state(rail).unwrap().clone();
        state.properties.insert("shape".into(), shape.into());
        registry.id(&state).unwrap()
    };
    let straight = if lane.up[0] == 0 {
        "north_south"
    } else {
        "east_west"
    };
    let ([x, y, z], slope) = lane.slope;
    for along in -4..=4 {
        let at = [x + along * lane.up[0], z + along * lane.up[1]];
        let level = if along > 0 { y + 1 } else { y };
        let shape = if along == 0 { slope } else { straight };
        let world = &mut lp.common.lv.world;
        world.set(at[0], level - 1, at[1], stone).unwrap();
        world.set(at[0], level, at[1], rail(shape)).unwrap();
    }
    if let Some([x, y, z]) = lane.wall {
        lp.common.lv.world.set(x, y, z, stone).unwrap();
    }
    let [x, y, z] = lane.motion;
    let nbt = format!("{{Motion:[{x:?}d,{y:?}d,{z:?}d]}}");
    game.summon_with_nbt(lp, "minecraft:minecart", lane.start, &nbt)
        .unwrap()
        .expect("summon the minecart");
    let id = game.server.next_entity;
    let carts = lp.common.lv.bodies.carts.iter();
    carts
        .map(|(key, _)| key)
        .find(|&key| lp.common.lv.store.base(key).unwrap().id.get() == id)
        .expect("the summoned minecart")
}

/// Send a minecart along each lane and compare where it is after ticks 6 and 8.
fn assert_lanes(game: &mut ServerGame<'_>, lp: &mut ServerTurn, expected: [[[f64; 3]; 2]; 6]) {
    for (lane, expected) in LANES.iter().zip(expected) {
        let cart = start_lane(game, lp, lane);
        for tick in 1..=8 {
            game.tick_cart_body(lp, cart).unwrap();
            let [x, y, z] = match tick {
                6 => expected[0],
                8 => expected[1],
                _ => continue,
            };
            let at = lp.common.lv.store.base(cart).unwrap().position();
            let expected = Vec3::new(x, y, z);
            assert!(
                at.distance(expected) < 1.0e-9,
                "{} after tick {tick}: {at:?} is not {expected:?}",
                lane.name
            );
        }
    }
}

/// With the experiment on, a cart goes through the block its slope climbs to, whichever way the slope faces, but not through a block on the track above or one on the slope's lower side.
#[test]
#[ignore = "daily"]
fn a_new_minecart_passes_only_the_block_its_slope_climbs_to() {
    with_resident_game(|game| {
        with_new_minecarts(game);
        game.with_turn(|game, lp| {
            let expected = [
                [
                    [4.5, 200.75836050836153, 0.6583705083612953],
                    [4.5, 201.1, 1.2541365765124322],
                ],
                [
                    [6.5, 200.75836050836153, 0.34162949163870465],
                    [6.5, 201.1, -0.2541365765124324],
                ],
                [
                    [5.658370508361295, 200.75836050836153, 12.5],
                    [6.254136576512432, 201.1, 12.5],
                ],
                [
                    [6.341629491638705, 200.75836050836153, 14.5],
                    [5.745863423487568, 201.1, 14.5],
                ],
                [
                    [8.5, 200.75836050836153, 0.5099999904632568],
                    [8.5, 201.0832234287292, 0.5099999904632568],
                ],
                [
                    [10.5, 200.59001000953648, 0.49000000953674316],
                    [10.5, 200.59001000953648, 0.49000000953674316],
                ],
            ];
            assert_lanes(game, lp, expected);
        });
    });
}

/// Without the experiment, the same carts keep the ordinary collisions.
#[test]
#[ignore = "daily"]
fn an_old_minecart_keeps_its_collisions_on_a_slope() {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            let expected = [
                [
                    [4.5, 200.69457676164, 0.6320767616400003],
                    [4.5, 201.0625, 1.1202446413140843],
                ],
                [
                    [6.5, 200.69457676164, 0.3679232383599997],
                    [6.5, 201.0625, -0.12024464131408438],
                ],
                [
                    [5.6320767616400005, 200.69457676164, 12.5],
                    [6.120244641314085, 201.0625, 12.5],
                ],
                [
                    [6.367923238359999, 200.69457676164, 14.5],
                    [5.879755358685916, 201.0625, 14.5],
                ],
                [
                    [8.5, 200.57249999046326, 0.5099999904632568],
                    [8.5, 200.54898436546327, 0.48648436546325685],
                ],
                [
                    [10.5, 200.34891863356, 0.2864186335600006],
                    [10.5, 200.0, -0.4399050612222227],
                ],
            ];
            assert_lanes(game, lp, expected);
        });
    });
}
