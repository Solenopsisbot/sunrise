//! Commands that act on an entity of another dimension than the source's (`CommandSourceStack` and `EntitySelector`
//! reach every level), read in that entity's own level.
use crate::game::native_entity_refs::tests::{
    prepare_entity_ticking_neighborhood, with_resident_game,
};
use sunrise_core::position::ChunkPos;
use sunrise_gameplay_common::game::Dim;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

type Game<'a> = crate::game::ServerGame<'a>;
type Turn = crate::game::server_side::ServerTurn;

/// The stored result of `command`, run in the overworld.
fn run(game: &mut Game<'_>, lp: &mut Turn, command: &str) -> i32 {
    assert!(game.run_command(lp, "scoreboard players set r od -1"));
    let _ = game.run_command(
        lp,
        &format!("execute store result score r od run {command}"),
    );
    game.score
        .board
        .score("r", "od")
        .map_or(i32::MIN, |s| s.value)
}

#[test]
#[ignore = "daily"]
fn commands_reach_an_entity_of_another_dimension() {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            game.set_allow_commands(true);
            game.build_registries();
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            assert!(game.run_command(lp, "scoreboard objectives add od dummy"));
            assert!(game.run_command(lp, "team add od"));
            assert!(game.run_command(lp, "summon minecart 2 100 2 {Tags:[\"here\"],NoGravity:1b}"));
            game.set_root_dim(lp, Dim::Nether).unwrap();
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            for summon in [
                "summon pig 4 100 4 {Tags:[\"far\"],NoAI:1b,NoGravity:1b,Rotation:[30f,10f]}",
                "summon minecart 6 100 6 {Tags:[\"cart\"],NoGravity:1b}",
            ] {
                assert!(game.run_command(lp, summon), "{summon}");
            }
            game.set_root_dim(lp, Dim::Overworld).unwrap();

            let far = "@e[tag=far,limit=1]";
            for (command, result) in [
                // The entity as the source, in its own level.
                ("execute as FAR run tag @s add self", 1),
                ("execute if entity @e[tag=self]", 1),
                ("execute at FAR if dimension the_nether", 1),
                (
                    "execute at FAR positioned ~ ~ ~ if entity @e[tag=far,distance=..0.1]",
                    1,
                ),
                ("execute positioned as FAR if dimension overworld", 1),
                // Tags, effects, teams and scores.
                ("tag FAR add more", 1),
                ("tag FAR add more", 0),
                ("tag FAR list", 3),
                ("tag FAR remove more", 1),
                ("effect give FAR speed 30", 1),
                ("effect clear FAR", 1),
                ("effect clear FAR", 0),
                ("team join od FAR", 1),
                ("scoreboard players set FAR od 4", 4),
                ("scoreboard players get FAR od", 4),
                ("rotate FAR 90 20", 1),
                ("data get entity FAR Rotation[0]", 90),
                ("data get entity FAR Rotation[1]", 20),
                // Both in the Nether ride; one in each dimension do not.
                ("ride FAR mount @e[tag=cart,limit=1]", 1),
                ("execute as FAR on vehicle if entity @s[tag=cart]", 1),
                ("ride FAR dismount", 1),
                ("ride FAR mount @e[tag=here,limit=1]", 0),
                ("ride FAR dismount", 0),
            ] {
                assert_eq!(
                    run(game, lp, &command.replace("FAR", far)),
                    result,
                    "{command}"
                );
            }
            // One UUID in two levels: a selector takes the first level's, a score holder both.
            let twin = "00000000-0000-0000-0000-000000000059";
            for (dim, x) in [(Dim::Nether, 9), (Dim::Overworld, 8)] {
                game.set_root_dim(lp, dim).unwrap();
                let twin = format!(
                    "summon minecart {x} 100 8 {{NoGravity:1b,Tags:[\"twin\"],UUID:[I;0,0,0,89]}}"
                );
                assert!(game.run_command(lp, &twin));
            }
            // This fixture opened the levels in its own order.
            let first = match game.loaded_level_order(lp)[0] {
                Dim::Overworld => 8,
                _ => 9,
            };
            for dim in [Dim::Overworld, Dim::Nether] {
                game.set_root_dim(lp, dim).unwrap();
                for (command, result) in [
                    ("execute if entity @e[tag=twin]", 2),
                    ("data get entity UUID Pos[0]", first),
                    ("scoreboard players set UUID od 4", 8),
                    ("scoreboard players add UUID od 1", 11),
                    ("scoreboard players add 0-0-0-0-59 od 1", 15),
                ] {
                    let command = command.replace("UUID", twin);
                    assert_eq!(run(game, lp, &command), result, "{dim:?}: {command}");
                }
            }
            game.set_root_dim(lp, Dim::Overworld).unwrap();
            // The team message names the entity, not its UUID.
            game.server.chat_capture = Some(Vec::new());
            assert!(game.run_command(lp, &format!("team join od {far}")));
            let said = game.server.chat_capture.take().unwrap();
            assert!(said.iter().any(|m| m.plain().contains("Pig")), "{said:?}");
        });
    });
}
