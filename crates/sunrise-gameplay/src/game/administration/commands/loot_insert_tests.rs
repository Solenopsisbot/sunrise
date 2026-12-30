//! `LootCommand.blockDistribute` into a decorated pot (a `ContainerSingleItem`) and into a full container.
use crate::game::native_entity_refs::tests::{
    prepare_entity_ticking_neighborhood, with_resident_game,
};
use sunrise_core::position::ChunkPos;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

/// An inline table of one stack of forty stone.
const FORTY_STONE: &str = "loot {pools:[{rolls:1,entries:[{type:\"minecraft:item\",name:\"minecraft:stone\",modifier:{type:\"minecraft:set_count\",count:40}}]}]}";

type Game<'a> = crate::game::ServerGame<'a>;
type Turn = crate::game::server_side::ServerTurn;

/// The stored result of `command`.
fn run(game: &mut Game<'_>, lp: &mut Turn, command: &str) -> i32 {
    assert!(game.run_command(lp, "scoreboard players set r li -1"));
    let _ = game.run_command(
        lp,
        &format!("execute store result score r li run {command}"),
    );
    game.score
        .board
        .score("r", "li")
        .map_or(i32::MIN, |s| s.value)
}

/// `stack` in every slot of the hopper.
fn fill_hopper(game: &mut Game<'_>, lp: &mut Turn, stack: &str) {
    for slot in 0..5 {
        let replace = format!("item replace block 6 70 4 container.{slot} with {stack}");
        assert_eq!(run(game, lp, &replace), 1, "{replace}");
    }
}

#[test]
#[ignore = "daily"]
fn loot_insert_fills_a_pot_and_counts_a_full_stack_as_distributed() {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            game.set_allow_commands(true);
            game.load_server_loot();
            game.build_registries();
            assert!(game.run_command(lp, "scoreboard objectives add li dummy"));

            assert!(game.run_command(lp, "setblock 4 70 4 decorated_pot"));
            let insert = format!("loot insert 4 70 4 {FORTY_STONE}");
            for held in [40, 64, 64] {
                assert_eq!(run(game, lp, &insert), 1);
                assert_eq!(run(game, lp, "data get block 4 70 4 item.count"), held);
            }
            assert_eq!(
                run(
                    game,
                    lp,
                    "item replace block 4 70 4 container.0 with dirt 3"
                ),
                1
            );
            assert_eq!(run(game, lp, "data get block 4 70 4 item.count"), 3);
            // The stack's own `max_stack_size` is the limit.
            assert_eq!(
                run(
                    game,
                    lp,
                    "item replace block 4 70 4 container.0 with stone[max_stack_size=16] 10"
                ),
                1
            );
            let small = "loot insert 4 70 4 loot {pools:[{rolls:1,entries:[{type:\"minecraft:item\",name:\"minecraft:stone\",modifier:[{type:\"minecraft:set_count\",count:10},{type:\"minecraft:set_components\",components:{\"minecraft:max_stack_size\":16}}]}]}]}";
            assert_eq!(run(game, lp, small), 1);
            assert_eq!(run(game, lp, "data get block 4 70 4 item.count"), 16);
            assert_eq!(
                run(
                    game,
                    lp,
                    "item replace block 4 70 4 container.0 with dirt 3"
                ),
                1
            );
            // Another item in the slot: nothing is distributed.
            assert_eq!(run(game, lp, &insert), 0);

            assert!(game.run_command(lp, "setblock 6 70 4 hopper"));
            fill_hopper(game, lp, "stone 64");
            assert_eq!(
                run(game, lp, &format!("loot insert 6 70 4 {FORTY_STONE}")),
                1
            );
            fill_hopper(game, lp, "dirt 64");
            assert_eq!(
                run(game, lp, &format!("loot insert 6 70 4 {FORTY_STONE}")),
                0
            );
        });
    });
}
