//! A container's `lock` and a hopper's cooldown are kept beside the block entity's model: they
//! follow it when an item places it and when `/clone` copies it.
use crate::game::{ServerGame, game_tests::tests::server_game};
use sunrise_command::args::GameMode;
use sunrise_core::nbt::{Tag, parse_snbt};
use sunrise_core::position::BlockPos;
use sunrise_gameplay_common::game::{Hit, chat_common::ChatCommonGameExt1 as _};

type Turn = crate::game::server_side::ServerTurn;

fn lock(lp: &Turn, x: i32) -> Option<Tag> {
    lp.common.lv.world.block_lock((x, 200, 2)).cloned()
}

fn items(id: &str) -> Option<Tag> {
    Some(
        parse_snbt(&format!("{{items:\"minecraft:{id}\"}}"))
            .unwrap()
            .0,
    )
}

/// Uses `item` on the stone below 2 200 2.
pub(super) fn place(game: &mut ServerGame<'_>, lp: &mut Turn, item: &str) {
    // Refused when nothing is there yet.
    game.run_command(lp, "setblock 2 200 2 air");
    let stack = sunrise_items::item_data::parse_stack(item).unwrap();
    *game.held_mut(&mut lp.common) = stack;
    let hit = Hit {
        pos: [2, 199, 2],
        face: [0, 1, 0],
        point: [2.5, 200.0, 2.5],
        inside: false,
    };
    assert!(game.use_hand(lp, Some(&hit)).unwrap());
}

#[test]
#[ignore = "daily"]
fn a_lock_follows_a_container_through_an_item_and_a_clone() {
    sunrise_gameplay_common::game::in_own_process(
        "game::server_side::block_items_server::container_lock_tests::a_lock_follows_a_container_through_an_item_and_a_clone",
        || {
            let mut resources = None;
            let mut fixture = server_game(&mut resources);
            let game = fixture.game_mut();
            game.with_turn(|game, lp| {
                game.build_registries();
                game.set_allow_commands(true);
                game.set_mode(lp, GameMode::Creative);
                lp.common.lv.world.chunks.insert(
                    (0, 0),
                    std::sync::Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)),
                );
                lp.common
                    .lv
                    .block_ticks
                    .add_empty_chunk(BlockPos::new(0, 0, 0).chunk())
                    .unwrap();
                assert!(game.run_command(lp, "forceload add 0 0"));
                assert!(game.run_command(lp, "fill 0 199 0 15 199 15 stone"));

                for block in ["chest", "hopper", "beacon"] {
                    place(game, lp, &format!(
                        "{{id:\"minecraft:{block}\",count:1,components:{{\"minecraft:lock\":{{items:\"minecraft:stick\"}}}}}}"
                    ));
                    assert_eq!(lock(lp, 2), items("stick"), "{block} placed");
                    assert!(game.run_command(lp, "clone 2 200 2 2 200 2 4 200 2"));
                    assert_eq!(lock(lp, 4), items("stick"), "{block} cloned");

                    // Over a container with another lock, and from one with none.
                    let locked = format!("setblock 6 200 2 {block}{{lock:{{items:\"minecraft:dirt\"}}}}");
                    assert!(game.run_command(lp, &locked));
                    assert!(game.run_command(lp, "clone 6 200 2 6 200 2 4 200 2"));
                    assert_eq!(lock(lp, 4), items("dirt"), "{block} cloned over");
                    place(game, lp, &format!("{{id:\"minecraft:{block}\",count:1}}"));
                    assert_eq!(lock(lp, 2), None, "{block} placed without");
                    assert!(game.run_command(lp, "clone 2 200 2 2 200 2 4 200 2"));
                    assert_eq!(lock(lp, 4), None, "{block} cloned without");
                    for x in [4, 6] {
                        assert!(game.run_command(lp, &format!("setblock {x} 200 2 air")));
                    }
                }

                assert!(game.run_command(lp, "setblock 2 200 2 air"));
                assert!(game.run_command(lp, "setblock 2 200 2 hopper{TransferCooldown:7}"));
                assert!(game.run_command(lp, "clone 2 200 2 2 200 2 4 200 2"));
                let cooldown = |x| lp.lv.hoppers.get(&(x, 200, 2)).map(|hopper| hopper.cooldown);
                assert_eq!((cooldown(2), cooldown(4)), (Some(7), Some(7)));
            });
        },
    );
}
