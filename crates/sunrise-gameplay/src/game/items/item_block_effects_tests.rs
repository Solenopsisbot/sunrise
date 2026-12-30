//! `Entity.isAffectedByBlocks` over item entities: `ItemEntity.tick` sets `noPhysics` while the item's box meets
//! a collision shape, and `applyEffectsFromBlocks` then runs no `entityInside`, nor does `Entity.move` collide.
use super::*;
use crate::game::native_entity_refs::tests::{prepare_entity_ticking_neighborhood, with_game_at};
use crate::game::server_side::ServerTurn;
use sunrise_core::position::ChunkPos;
use sunrise_core::random::{EntityRandom, LegacyRandom};
use sunrise_gameplay_common::game::Dim;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_sim::store::{base::BaseFlags, key::EntityKey};
use sunrise_world::entity_move::MoverType;

/// The middle of the block under test, at (4, 200, 4).
const FREE: f64 = 4.5;
/// In the same block, with the item's box 0.115 into the stone at (5, 200, 4).
const STUCK: f64 = 4.99;

/// A server level in `dim` that ticks entities in chunk (0, 0), with no player, after `commands`.
fn with_level(
    dim: Dim,
    commands: &[&str],
    test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn),
) {
    let root = crate::prepared_test_root::prepared_root(&[
        sunrise_core::prepared_test_support::SERVER_INPUTS,
        sunrise_core::prepared_test_support::WORLDGEN_INPUTS,
    ]);
    with_game_at(root, |game| {
        game.options.dedicated = Some(Vec::new());
        game.with_turn(|game, lp| {
            if dim != lp.common.lv.dim() {
                game.adopt_level_dim(lp, dim).unwrap();
            }
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            game.build_registries();
            run(game, lp, "forceload add 0 0");
            for command in commands {
                run(game, lp, command);
            }
            game.sync_tick_chunks(lp);
            assert!(game.entity_ticking_area(lp)(4, 4));
            test(game, lp);
        });
    });
}

/// [`with_level`] holding `block` at (4, 200, 4) on stone and beside stone.
fn with_block(dim: Dim, block: &str, test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn)) {
    let block = format!("setblock 4 200 4 {block}");
    let commands = ["setblock 4 199 4 stone", "setblock 5 200 4 stone", &block];
    with_level(dim, &commands, test);
}

fn run(game: &mut ServerGame<'_>, lp: &mut ServerTurn, command: &str) {
    assert!(
        game.as_console(lp, |g, lp| g.run_command(lp, command)),
        "{command}"
    );
}

/// Summon a floating stack of `item` at (`x`, `y`, 4.5); its store key.
fn summon(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    item: &str,
    [x, y]: [f64; 2],
) -> EntityKey {
    let before: Vec<EntityKey> = lp.common.lv.bodies.items.iter().map(|(k, _)| k).collect();
    let nbt = format!(r#"{{Item:{{id:"{item}",count:9}},PickupDelay:0s,NoGravity:1b}}"#);
    game.summon_with_nbt(lp, "minecraft:item", [x, y, 4.5], &nbt)
        .unwrap()
        .expect("the summoned item");
    let mut keys = lp.common.lv.bodies.items.iter().map(|(k, _)| k);
    keys.find(|k| !before.contains(k)).expect("a new item")
}

/// The block, entity and portal phases of one level tick, in `LEVEL_SCHEDULE`'s order.
fn tick(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    game.level_data.game_time += 1;
    game.tick_blocks(lp).unwrap();
    game.tick_block_events(lp).unwrap();
    game.begin_level_entity_walk(lp);
    game.server.ticked_entities_through = u32::MAX;
    game.tick_entities_walk(lp, true).unwrap();
    game.find_entity_portals(lp);
    game.find_end_gateway_portals(lp);
}

fn no_physics(lp: &ServerTurn, item: EntityKey) -> bool {
    let base = lp.common.lv.store.base(item).expect("the item is live");
    base.flags.contains(BaseFlags::NO_PHYSICS)
}

fn id(lp: &ServerTurn, item: EntityKey) -> u32 {
    lp.common.lv.store.base(item).unwrap().id.get()
}

fn property(game: &ServerGame<'_>, lp: &ServerTurn, name: &str) -> String {
    let state = lp.common.lv.world.block(4, 200, 4);
    let def = game.pack.assets.registry.state(state).unwrap();
    def.properties[name].to_string()
}

/// Ticks until the stuck item has left the stone, checking after every tick that `triggered` is false.
fn never_triggers(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    item: EntityKey,
    triggered: impl Fn(&ServerGame<'_>, &ServerTurn) -> bool,
) {
    tick(game, lp);
    assert!(no_physics(lp, item), "the item starts in the stone");
    for n in 0..30 {
        assert!(!triggered(game, lp), "tick {n}");
        tick(game, lp);
    }
    assert!(!no_physics(lp, item), "the item was pushed out");
    assert!(!triggered(game, lp));
}

#[test]
#[ignore = "daily"]
fn an_item_without_physics_presses_no_weighted_plate() {
    let plate = "light_weighted_pressure_plate";
    with_block(Dim::Overworld, plate, |game, lp| {
        let item = summon(game, lp, "minecraft:coal", [STUCK, 200.02]);
        never_triggers(game, lp, item, |g, lp| property(g, lp, "power") != "0");
    });
    with_block(Dim::Overworld, plate, |game, lp| {
        summon(game, lp, "minecraft:coal", [FREE, 200.02]);
        tick(game, lp);
        assert_eq!(property(game, lp, "power"), "1");
    });
}

/// `BasePressurePlateBlock.getEntityCount` has no `noPhysics` check: once another item presses the
/// plate, the stuck one counts too.
#[test]
#[ignore = "daily"]
fn a_pressed_plate_counts_an_item_without_physics() {
    let plate = "light_weighted_pressure_plate";
    with_block(Dim::Overworld, plate, |game, lp| {
        let stuck = summon(game, lp, "minecraft:coal", [STUCK, 200.02]);
        summon(game, lp, "minecraft:stick", [FREE, 200.02]);
        tick(game, lp);
        assert!(no_physics(lp, stuck));
        tick(game, lp);
        assert_eq!(property(game, lp, "power"), "2");
    });
}

#[test]
#[ignore = "daily"]
fn an_item_without_physics_trips_no_tripwire() {
    with_block(Dim::Overworld, "tripwire", |game, lp| {
        let item = summon(game, lp, "minecraft:coal", [STUCK, 200.02]);
        never_triggers(game, lp, item, |g, lp| property(g, lp, "powered") == "true");
    });
    with_block(Dim::Overworld, "tripwire", |game, lp| {
        summon(game, lp, "minecraft:coal", [FREE, 200.02]);
        tick(game, lp);
        assert_eq!(property(game, lp, "powered"), "true");
    });
}

#[test]
#[ignore = "daily"]
fn an_item_without_physics_enters_no_end_portal() {
    with_block(Dim::Overworld, "end_portal", |game, lp| {
        let item = summon(game, lp, "minecraft:coal", [STUCK, 200.5]);
        let id = id(lp, item);
        never_triggers(game, lp, item, |_, lp| {
            lp.lv.portal_states.entities.contains_key(&id)
        });
    });
    with_block(Dim::Overworld, "end_portal", |game, lp| {
        let item = summon(game, lp, "minecraft:coal", [FREE, 200.5]);
        tick(game, lp);
        let id = id(lp, item);
        assert!(lp.lv.portal_states.entities.contains_key(&id));
    });
}

#[test]
#[ignore = "daily"]
fn an_item_without_physics_enters_no_end_gateway() {
    with_block(Dim::End, "end_gateway", |game, lp| {
        let item = summon(game, lp, "minecraft:coal", [STUCK, 200.5]);
        let id = id(lp, item);
        never_triggers(game, lp, item, |g, _| g.end.gateways.contains_key(&id));
    });
    with_block(Dim::End, "end_gateway", |game, lp| {
        let item = summon(game, lp, "minecraft:coal", [FREE, 200.5]);
        tick(game, lp);
        let id = id(lp, item);
        assert!(game.end.gateways.contains_key(&id));
    });
}

/// `WebBlock.entityInside` (`makeStuckInBlock`) and `BubbleColumnBlock.entityInside`.
#[test]
#[ignore = "daily"]
fn an_item_without_physics_is_not_held_by_a_cobweb_or_lifted_by_a_bubble_column() {
    for (x, stuck) in [(STUCK, true), (FREE, false)] {
        with_block(Dim::Overworld, "cobweb", |game, lp| {
            let item = summon(game, lp, "minecraft:coal", [x, 200.3]);
            tick(game, lp);
            assert_eq!(no_physics(lp, item), stuck);
            let held = lp.common.lv.bodies.items.get(item).unwrap().stuck;
            assert_eq!(held == Vec3::ZERO, stuck, "{held:?}");
        });
        with_block(Dim::Overworld, "bubble_column[drag=false]", |game, lp| {
            let item = summon(game, lp, "minecraft:coal", [x, 200.3]);
            tick(game, lp);
            assert_eq!(no_physics(lp, item), stuck);
            let rise = lp.common.lv.store.base(item).unwrap().velocity.y;
            assert_eq!(rise < 0.01, stuck, "{rise}");
        });
    }
}

fn motion(lp: &ServerTurn, item: EntityKey) -> (Vec3, Vec3) {
    let base = lp.common.lv.store.base(item).expect("the item is live");
    (base.position(), base.velocity)
}

/// The moving pistons' phase; the item's position and velocity before and after it.
fn push(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    item: EntityKey,
) -> ((Vec3, Vec3), (Vec3, Vec3)) {
    let before = motion(lp, item);
    game.tick_moving_pistons(lp).unwrap();
    (before, motion(lp, item))
}

/// `Entity.move` with `noPhysics` is `setPos` alone: a retracting piston moves an item stuck in it
/// and leaves its velocity, so the item flies on.
#[test]
#[ignore = "daily"]
fn a_piston_keeps_the_velocity_of_an_item_without_physics() {
    let mut pushes = 0;
    for seed in 0..4 {
        let mut commands = Vec::new();
        for x in [5, 6] {
            for (y, z) in [(199, 4), (201, 4), (200, 3), (200, 5)] {
                commands.push(format!("setblock {x} {y} {z} bedrock"));
            }
        }
        commands.push("setblock 4 200 4 piston[facing=east]".to_owned());
        commands.push("setblock 4 201 4 redstone_block".to_owned());
        let commands: Vec<&str> = commands.iter().map(String::as_str).collect();
        with_level(Dim::Overworld, &commands, |game, lp| {
            for _ in 0..5 {
                tick(game, lp);
                game.tick_moving_pistons(lp).unwrap();
            }
            assert_eq!(property(game, lp, "extended"), "true");
            let item = summon(game, lp, "minecraft:coal", [4.8, 200.4]);
            *lp.common.lv.store.random_mut(item).unwrap() =
                EntityRandom::own(LegacyRandom::new(seed));
            tick(game, lp);
            game.tick_moving_pistons(lp).unwrap();
            assert!(no_physics(lp, item), "the item is in the piston");
            run(game, lp, "setblock 4 201 4 bedrock");
            for _ in 0..4 {
                tick(game, lp);
                let ((from, velocity), (to, after)) = push(game, lp, item);
                if no_physics(lp, item) {
                    assert_ne!(velocity.x, 0.0);
                    assert_eq!(after, velocity, "seed {seed}");
                    pushes += usize::from(from != to);
                }
            }
        });
    }
    assert!(pushes > 0, "the piston moved a stuck item");
}

/// An item with physics still collides: a piston pushes it up to a wall, which stops it.
#[test]
#[ignore = "daily"]
fn a_piston_stops_an_item_with_physics_at_a_wall() {
    let commands = [
        "setblock 6 200 4 bedrock",
        "setblock 4 200 4 piston[facing=east]",
    ];
    with_level(Dim::Overworld, &commands, |game, lp| {
        let item = summon(game, lp, "minecraft:coal", [5.5, 200.4]);
        {
            let mut edit = game.edit_server(lp);
            let (mut actor, _) = edit.turn_view(item).unwrap();
            actor.set_velocity(Vec3::new(0.02, 0.0, 0.0));
        }
        run(game, lp, "setblock 4 201 4 redstone_block");
        for _ in 0..4 {
            tick(game, lp);
            let ((_, velocity), (to, after)) = push(game, lp, item);
            assert!(!no_physics(lp, item));
            if after.x == 0.0 {
                assert!(velocity.x > 0.0, "{velocity:?}");
                assert!((to.x - 5.875).abs() < 1.0e-6, "{to:?}");
                return;
            }
        }
        panic!("the piston never pushed the item to the wall");
    });
}

/// `moveEntityByPiston` calls `applyEffectsFromBlocks` after the move, which skips an item with `noPhysics`.
#[test]
#[ignore = "daily"]
fn a_pushed_item_without_physics_presses_no_plate() {
    for (x, stuck) in [(STUCK, true), (FREE, false)] {
        with_block(
            Dim::Overworld,
            "light_weighted_pressure_plate",
            |game, lp| {
                let item = summon(game, lp, "minecraft:coal", [x, 200.02]);
                tick(game, lp);
                assert_eq!(no_physics(lp, item), stuck);
                let velocity = motion(lp, item).1;
                let step = Vec3::new(0.0, 0.0, -0.0625);
                game.move_listed_entity(lp, item, MoverType::Piston, step);
                assert_eq!(motion(lp, item).1, velocity);
                assert_eq!(property(game, lp, "power") == "0", stuck);
            },
        );
    }
}

/// `Entity.applyEffectsFromBlocks` runs in the entity's own tick, after its move: the ticks a 26.3 server takes to press each block.
#[test]
#[ignore = "daily"]
fn items_arrows_and_tridents_press_blocks_in_their_own_tick() {
    const WEIGHTED: &str = "light_weighted_pressure_plate";
    const FLOATING: &str = r#"{Item:{id:"minecraft:coal"},NoGravity:1b}"#;
    const FALLING: &str = r#"{Item:{id:"minecraft:coal"}}"#;
    const FLYING: &str = "{Motion:[0.7d,0d,0d],NoGravity:1b}";
    const SLANTING: &str = r#"{Item:{id:"minecraft:coal"},Motion:[1.5d,-0.6d,0d]}"#;
    let rows = [
        (WEIGHTED, "minecraft:item", [8.5, 200.02], FLOATING, 1),
        (WEIGHTED, "minecraft:item", [8.5, 200.02], FALLING, 1),
        ("tripwire", "minecraft:item", [8.5, 200.02], FLOATING, 1),
        (
            "oak_pressure_plate",
            "minecraft:arrow",
            [8.5, 200.0625],
            "{}",
            1,
        ),
        (WEIGHTED, "minecraft:item", [8.5, 203.0], FALLING, 12),
        (WEIGHTED, "minecraft:arrow", [8.5, 203.0], "{}", 12),
        ("tripwire", "minecraft:arrow", [8.5, 203.0], "{}", 11),
        ("tripwire", "minecraft:arrow", [6.5, 200.1], FLYING, 2),
        (WEIGHTED, "minecraft:trident", [8.5, 203.0], "{}", 12),
        // The fall comes before the way along x (`Entity.Movement.axisDependentOriginalMovement`).
        ("tripwire", "minecraft:item", [7.5, 201.4], SLANTING, 2),
    ];
    let mut commands = Vec::new();
    for (z, (block, ..)) in rows.iter().enumerate() {
        commands.push(format!("setblock 8 199 {z} stone"));
        commands.push(format!("setblock 8 200 {z} {block}"));
    }
    let commands: Vec<&str> = commands.iter().map(String::as_str).collect();
    with_level(Dim::Overworld, &commands, |game, lp| {
        let at = |lp: &ServerTurn, z: usize| lp.common.lv.world.block(8, 200, z as i32);
        let idle: Vec<_> = (0..rows.len()).map(|z| at(lp, z)).collect();
        for (z, (_, kind, [x, y], nbt, _)) in rows.iter().enumerate() {
            game.summon_with_nbt(lp, kind, [*x, *y, z as f64 + 0.5], nbt)
                .unwrap();
        }
        let mut pressed = [None; 10];
        for n in 1..=14 {
            tick(game, lp);
            for (z, pressed) in pressed.iter_mut().enumerate() {
                if at(lp, z) != idle[z] {
                    pressed.get_or_insert(n);
                }
            }
        }
        assert_eq!(pressed, rows.map(|row| Some(row.4)));
    });
}

/// `AbstractArrow.stepMoveAndHit` applies block effects up to each hit before the hit, so an arrow that ends in a mob has pressed what it flew through; a piercing one goes on to press what lies between two mobs.
#[test]
#[ignore = "daily"]
fn arrows_press_blocks_before_they_hit() {
    const FAST: &str = "{NoGravity:1b,Motion:[3d,0d,0d]}";
    const PIERCING: &str = "{NoGravity:1b,PierceLevel:1b,Motion:[8d,0d,0d]}";
    let commands = [
        "fill 0 199 0 15 199 15 stone",
        "setblock 2 200 2 tripwire",
        "setblock 2 200 5 oak_pressure_plate",
        "setblock 2 200 8 tripwire",
        "setblock 5 200 8 tripwire",
        "setblock 2 200 11 tripwire",
        "setblock 3 200 11 stone",
    ];
    with_level(Dim::Overworld, &commands, |game, lp| {
        let pressed = [(2, 2), (2, 5), (2, 8), (5, 8), (2, 11)];
        let at = |lp: &ServerTurn| pressed.map(|(x, z)| lp.common.lv.world.block(x, 200, z));
        let idle = at(lp);
        for (x, z) in [(3.5, 2.5), (3.5, 5.5), (3.5, 8.5), (7.5, 8.5)] {
            game.summon_with_nbt(lp, "minecraft:cow", [x, 200.0, z], "{NoAI:1b}")
                .unwrap();
        }
        for (z, nbt) in [(2.5, FAST), (5.5, FAST), (8.5, PIERCING), (11.5, FAST)] {
            game.summon_with_nbt(lp, "minecraft:arrow", [1.5, 200.1, z], nbt)
                .unwrap();
        }
        tick(game, lp);
        for ((now, idle), spot) in at(lp).into_iter().zip(idle).zip(pressed) {
            assert_ne!(now, idle, "{spot:?}");
        }
    });
}

/// `AbstractArrow.stepMoveAndHit` applies the block effects of each step before its hit: an arrow spent on a mob in the tick it crosses a block has pressed it, and a tripwire takes whatever crosses it, wherever that stops.
#[test]
#[ignore = "daily"]
fn arrows_and_tridents_press_blocks_on_the_way_to_a_mob() {
    const FAST: &str = "{Motion:[3.0d,0d,0d],NoGravity:1b}";
    const PIERCING: &str = "{Motion:[10.0d,0d,0d],NoGravity:1b,PierceLevel:1b}";
    // From x 4.5, and whether the block is pressed. A piercing arrow stands at its first contact while it hits all on its way: the third mob spends it there, else it goes on to the end.
    let rows: [(&str, i32, &str, &str, &[f64], bool); 5] = [
        ("tripwire", 5, "arrow", FAST, &[7.5], true),
        ("oak_pressure_plate", 6, "arrow", FAST, &[7.5], true),
        ("tripwire", 5, "trident", FAST, &[7.5], true),
        ("tripwire", 8, "arrow", PIERCING, &[6.5, 10.5, 12.5], false),
        ("tripwire", 8, "arrow", PIERCING, &[6.5, 10.5], true),
    ];
    let lane = |row: usize| 1 + 3 * row as i32;
    let mut commands = vec!["fill 0 199 0 15 199 15 stone".to_owned()];
    for (row, (block, x, ..)) in rows.iter().enumerate() {
        commands.push(format!("setblock {x} 200 {} {block}", lane(row)));
    }
    let commands: Vec<&str> = commands.iter().map(String::as_str).collect();
    with_level(Dim::Overworld, &commands, |game, lp| {
        let at =
            |lp: &ServerTurn, row: usize| lp.common.lv.world.block(rows[row].1, 200, lane(row));
        let idle: Vec<_> = (0..rows.len()).map(|row| at(lp, row)).collect();
        for (row, (_, _, kind, nbt, mobs, _)) in rows.iter().enumerate() {
            let z = f64::from(lane(row)) + 0.5;
            for x in *mobs {
                game.summon_with_nbt(lp, "minecraft:pig", [*x, 200.0, z], "{NoAI:1b,Age:0}")
                    .unwrap();
            }
            game.summon_with_nbt(lp, &format!("minecraft:{kind}"), [4.5, 200.1, z], nbt)
                .unwrap();
        }
        tick(game, lp);
        let bodies = &lp.common.lv.bodies;
        let left = bodies.projectiles.iter().count();
        assert_eq!(left, 1, "only the arrow with a mob to spare flies on");
        let (trident, _) = bodies.tridents.iter().next().expect("the trident");
        let stopped = lp.common.lv.store.base(trident).unwrap().position().x;
        assert!(stopped - 0.25 > 6.0, "past the tripwire: {stopped}");
        for (row, idle) in idle.into_iter().enumerate() {
            assert_eq!(at(lp, row) != idle, rows[row].5, "{:?}", rows[row]);
        }
    });
}

/// The plate is pressed before the end crystal behind it is hit, so the bulb it powers is lit though the blast takes the plate.
#[test]
#[ignore = "daily"]
fn arrows_and_tridents_press_blocks_before_a_crystal_explodes() {
    let commands = [
        "fill 0 199 0 15 199 15 obsidian",
        "setblock 12 198 4 copper_bulb",
        "setblock 12 200 4 oak_pressure_plate",
    ];
    for kind in ["minecraft:arrow", "minecraft:trident"] {
        with_level(Dim::Overworld, &commands, |game, lp| {
            // 2 wide, so it begins beside the plate at x 13.
            game.summon_with_nbt(lp, "minecraft:end_crystal", [14.0, 200.0, 4.5], "{}")
                .unwrap();
            let nbt = "{Motion:[3.0d,0d,0d],NoGravity:1b}";
            game.summon_with_nbt(lp, kind, [10.5, 200.1, 4.5], nbt)
                .unwrap();
            tick(game, lp);
            let block = |y| {
                let state = lp.common.lv.world.block(12, y, 4);
                game.pack.assets.registry.state(state).unwrap()
            };
            assert_eq!(block(200).name, "minecraft:air", "{kind}: the blast");
            assert_eq!(block(198).properties["lit"], "true", "{kind}");
        });
    }
}

/// A resting item moves in one tick of four, but a block that comes to it is pressed in the next tick (`applyEffectsFromBlocksForLastMovements`).
#[test]
#[ignore = "daily"]
fn resting_items_press_a_new_block_in_the_next_tick() {
    let rows = [
        "oak_pressure_plate",
        "light_weighted_pressure_plate",
        "tripwire",
    ];
    let spots: Vec<(i32, i32, &str)> = (0..12)
        .map(|n| (1 + 4 * (n % 4), 1 + 4 * (n / 4), rows[n as usize / 4]))
        .collect();
    with_level(
        Dim::Overworld,
        &["fill 0 199 0 15 199 15 stone"],
        |game, lp| {
            for (x, z, _) in &spots {
                let at = [f64::from(*x) + 0.5, 200.0, f64::from(*z) + 0.5];
                let nbt = r#"{Item:{id:"minecraft:coal"}}"#;
                game.summon_with_nbt(lp, "minecraft:item", at, nbt).unwrap();
            }
            for _ in 0..10 {
                tick(game, lp);
            }
            for (x, z, block) in &spots {
                run(game, lp, &format!("setblock {x} 200 {z} {block}"));
            }
            let at = |lp: &ServerTurn| -> Vec<_> {
                let world = &lp.common.lv.world;
                spots
                    .iter()
                    .map(|(x, z, _)| world.block(*x, 200, *z))
                    .collect()
            };
            let idle = at(lp);
            tick(game, lp);
            for ((now, idle), spot) in at(lp).into_iter().zip(idle).zip(&spots) {
                assert_ne!(now, idle, "{spot:?}");
            }
        },
    );
}

/// The same for the thrown projectiles, orbs and boats: a snowball presses the plate over the block it breaks on, and llama spit, which applies no block effects, never does.
#[test]
#[ignore = "daily"]
fn projectiles_orbs_and_boats_press_blocks_in_their_own_tick() {
    const PLATE: &str = "oak_pressure_plate";
    const STILL: &str = "{NoGravity:1b}";
    const FAST: &str = "{NoGravity:1b,Motion:[0.0d,0.0d,1.5d]}";
    let rows = [
        (PLATE, "snowball", 200.6, "{}", Some(5)),
        (PLATE, "snowball", 203.0, "{}", Some(14)),
        (PLATE, "snowball", 200.1, STILL, Some(1)),
        (PLATE, "shulker_bullet", 200.1, STILL, Some(1)),
        (PLATE, "small_fireball", 200.1, STILL, Some(1)),
        (PLATE, "llama_spit", 200.1, STILL, None),
        (PLATE, "experience_orb", 200.6, "{Value:1s}", Some(5)),
        (PLATE, "oak_boat", 200.6, "{}", Some(4)),
        (PLATE, "oak_boat", 203.0, "{}", Some(12)),
        ("tripwire", "snowball", 200.6, "{}", Some(3)),
        ("tripwire", "experience_orb", 200.6, "{Value:1s}", Some(3)),
        ("tripwire", "oak_boat", 200.6, "{}", Some(2)),
        // Out of the block again within the tick: a tripwire takes the entity, a plate looks for it.
        ("tripwire", "snowball", 200.1, FAST, Some(1)),
        (PLATE, "snowball", 200.1, FAST, None),
    ];
    // Four blocks apart, in one chunk: a boat is 1.375 wide.
    let spot = |row: usize| (1 + 4 * (row as i32 % 4), 1 + 4 * (row as i32 / 4));
    let mut commands = vec!["fill 0 199 0 15 199 15 stone".to_owned()];
    for (row, (block, ..)) in rows.iter().enumerate() {
        let (x, z) = spot(row);
        commands.push(format!("setblock {x} 200 {z} {block}"));
    }
    let commands: Vec<&str> = commands.iter().map(String::as_str).collect();
    with_level(Dim::Overworld, &commands, |game, lp| {
        let at = |lp: &ServerTurn, row: usize| {
            let (x, z) = spot(row);
            lp.common.lv.world.block(x, 200, z)
        };
        let idle: Vec<_> = (0..rows.len()).map(|row| at(lp, row)).collect();
        for (row, (_, kind, y, nbt, _)) in rows.iter().enumerate() {
            let (x, z) = spot(row);
            let at = [f64::from(x) + 0.5, *y, f64::from(z) + 0.5];
            game.summon_with_nbt(lp, &format!("minecraft:{kind}"), at, nbt)
                .unwrap();
        }
        let mut pressed = [None; 14];
        for n in 1..=16 {
            tick(game, lp);
            for (row, pressed) in pressed.iter_mut().enumerate() {
                if at(lp, row) != idle[row] {
                    pressed.get_or_insert(n);
                }
            }
        }
        assert_eq!(pressed, rows.map(|row| row.4));
    });
}

/// `Entity.moveTowardsClosestSpace` asks for the live shape: a pulled stone that has arrived is a full block, so the item leaves upwards.
#[test]
#[ignore = "daily"]
fn an_item_in_a_pulled_block_rises_out_of_the_sticky_piston() {
    let rigs: Vec<[i32; 2]> = (0..8)
        .flat_map(|y| [1, 5, 9, 13].map(|z| [200 + 6 * y, z]))
        .collect();
    let mut commands = Vec::new();
    for [y, z] in &rigs {
        let (y0, y1, z0, z1) = (y - 1, y + 1, z - 1, z + 1);
        commands.push(format!("fill 3 {y0} {z0} 7 {y1} {z1} bedrock"));
        commands.push(format!("setblock 4 {y} {z} sticky_piston[facing=east]"));
        commands.push(format!("setblock 5 {y} {z} stone"));
        commands.push(format!("setblock 6 {y} {z} air"));
    }
    let commands: Vec<&str> = commands.iter().map(String::as_str).collect();
    with_level(Dim::Overworld, &commands, |game, lp| {
        let nbt = r#"{Item:{id:"minecraft:coal",count:9},PickupDelay:0s,NoGravity:1b}"#;
        for [y, z] in &rigs {
            let at = [5.5, f64::from(*y) + 0.4, f64::from(*z) + 0.5];
            game.summon_with_nbt(lp, "minecraft:item", at, nbt).unwrap();
        }
        let items: Vec<EntityKey> = lp.common.lv.bodies.items.iter().map(|(k, _)| k).collect();
        for (seed, &item) in items.iter().enumerate() {
            *lp.common.lv.store.random_mut(item).unwrap() =
                EntityRandom::own(LegacyRandom::new(seed as i64));
        }
        // Each item's offset from the piston's corner.
        let offsets = |lp: &ServerTurn| -> Vec<[f64; 2]> {
            let offset = |(&item, [y, _]): (&EntityKey, &[i32; 2])| {
                let at = motion(lp, item).0;
                [at.x - 4.0, at.y - f64::from(*y)]
            };
            items.iter().zip(&rigs).map(offset).collect()
        };
        let advance = |game: &mut ServerGame<'_>, lp: &mut ServerTurn, ticks| {
            for _ in 0..ticks {
                tick(game, lp);
                game.tick_moving_pistons(lp).unwrap();
            }
        };
        let power = |game: &mut ServerGame<'_>, lp: &mut ServerTurn, block| {
            for [y, z] in &rigs {
                run(game, lp, &format!("setblock 4 {} {z} {block}", y + 1));
            }
        };
        advance(game, lp, 1);
        power(game, lp, "redstone_block");
        advance(game, lp, 17);
        power(game, lp, "bedrock");
        advance(game, lp, 2);
        for [x, y] in offsets(lp) {
            assert!((x - 0.865).abs() < 1.0e-4, "dragged into the piston: {x}");
            assert!((y - 0.4).abs() < 1.0e-6, "{y}");
        }
        advance(game, lp, 1);
        for [x, y] in offsets(lp) {
            assert!((0.6..1.15).contains(&x), "{x}");
            assert!((0.49..0.71).contains(&y), "pushed up: {x} {y}");
        }
        advance(game, lp, 40);
        // The same server keeps 1 of 30 at the far wall, x = 2.875.
        let ends = offsets(lp);
        let left = ends.iter().filter(|[_, y]| *y < 1.0).count();
        assert!(left <= 1, "{left} of 32 items are still inside: {ends:.3?}");
    });
}
