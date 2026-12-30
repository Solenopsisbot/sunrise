//! `EnderDragon.aiStep` places the body and the wings, runs `knockBack` and `hurt`, then places the
//! head, the neck and the tail and runs `checkWalls`: the head bites where the last tick left it and
//! breaks the blocks where it is now.
use super::{dragon_body, dragon_body_mut};
use sunrise_core::geometry::Vec3;
use sunrise_core::position::ChunkPos;
use sunrise_gameplay::game::server_side::ServerTurn;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_gameplay_common::game::creatures::SpawnSite;
use sunrise_gameplay_common::game::dragon_common::Phase;
use sunrise_sim::motion::PlayerMotion;

/// The health of the villager summoned as entity `n` of this test.
fn health(lp: &ServerTurn, n: i32) -> f32 {
    let store = &lp.common.lv.store;
    let (key, _) = lp
        .common
        .lv
        .bodies
        .mobs
        .iter()
        .find(|&(key, _)| store.base(key).unwrap().uuid == [51775, 0, 0, n])
        .expect("the summoned villager");
    sunrise_sim::mobs::mob_synced_ref(store, key)
        .unwrap()
        .health()
}

/// Holds the dragon still over (8.5, 8.5), facing `yaw`: a phase that just began hovers where the
/// dragon is, so its next tick does not turn it.
fn hover(lp: &mut ServerTurn, yaw: f32) {
    let dragon = dragon_body_mut(lp).unwrap();
    dragon.position = Vec3::new(8.5, 100.0, 8.5);
    dragon.velocity = Vec3::ZERO;
    (dragon.yaw, dragon.yaw_accel) = (yaw, 0.0);
    dragon.history = [(100.0, yaw); 64];
    dragon.phase = Phase::Hover { target: None };
}

#[test]
#[ignore = "daily"]
fn the_head_bites_where_it_was_and_breaks_blocks_where_it_is() {
    use sunrise_gameplay::game::native_entity_refs::tests as fixture;
    fixture::with_game(|game| {
        game.with_turn(|game, lp| {
            fixture::prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            game.build_registries();
            game.set_allow_commands(true);
            game.hold_console_body(
                lp,
                Box::new(PlayerMotion::new(game.motion, Vec3::new(8.5, 200.0, 8.5))),
            );
            assert!(game.run_command(lp, "forceload add -16 -16 16 16"));
            game.sync_tick_chunks(lp);
            super::discard_dragon(game, lp);
            let at = [8.5, 100.0, 8.5];
            game.spawn_mob_spawned(lp, "minecraft:ender_dragon", at, SpawnSite::Raw)
                .expect("the dragon");
            // Facing north its head is over z 2, and facing south over z 15.
            hover(lp, 0.0);
            game.tick_entities_walk(lp, true).unwrap();
            let head = |lp: &ServerTurn| dragon_body(lp).unwrap().part_geometry(0).0.z;
            assert!((head(lp) - 2.0).abs() < 0.1);

            // Each villager is in reach of one head and past the wings' zones.
            for (n, z) in [(1, 0.9), (2, 16.1)] {
                assert!(game.run_command(
                    lp,
                    &format!(
                        "summon villager 8.5 100 {z} {{NoAI:1b,NoGravity:1b,UUID:[I;51775,0,0,{n}]}}"
                    )
                ));
            }
            for z in [2, 14] {
                assert!(game.run_command(lp, &format!("setblock 8 100 {z} minecraft:dirt")));
            }
            let dirt = lp.common.lv.world.block(8, 100, 2);
            let full = health(lp, 1);
            hover(lp, 180.0);

            game.tick_entities_walk(lp, true).unwrap();
            assert!((head(lp) - 15.0).abs() < 0.1);
            assert!(health(lp, 1) < full, "bitten where the head was");
            assert_eq!(health(lp, 2), full, "not yet bitten where it is now");
            let block = |lp: &ServerTurn, z| lp.common.lv.world.block(8, 100, z);
            assert_eq!(block(lp, 2), dirt, "the old head breaks nothing");
            assert_ne!(block(lp, 14), dirt, "the new head breaks its block");

            let bitten = health(lp, 1);
            game.tick_entities_walk(lp, true).unwrap();
            assert_eq!(health(lp, 1), bitten);
            assert!(health(lp, 2) < full, "bitten one tick later");
        });
    });
}
