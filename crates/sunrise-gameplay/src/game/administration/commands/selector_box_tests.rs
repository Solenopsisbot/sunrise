//! `@e[x,y,z,dx,dy,dz]` tests the box of every entity kind against its own, both open.
use crate::game::native_entity_refs::tests::{
    prepare_entity_ticking_neighborhood, with_resident_game,
};
use sunrise_core::position::ChunkPos;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

#[test]
#[ignore = "daily"]
fn a_box_selector_meets_the_box_of_every_kind() {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            game.set_allow_commands(true);
            game.build_registries();
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            assert!(game.run_command(lp, "scoreboard objectives add box dummy"));
            // The selector's box is 4..7 on each axis.
            for (kind, own, x, found) in [
                ("interaction", "width:2f,height:3f", 5.5, 1),
                ("interaction", "width:2f,height:3f", 3.5, 1),
                ("interaction", "width:2f,height:3f", 3.0, 0),
                ("interaction", "width:2f,height:3f", 7.9, 1),
                ("interaction", "width:2f,height:3f", 8.0, 0),
                // The size it is made with, one by one.
                ("interaction", "", 3.6, 1),
                ("interaction", "", 3.5, 0),
                // No size: only strictly inside.
                ("marker", "", 5.5, 1),
                ("marker", "", 4.0, 0),
                ("marker", "", 7.0, 0),
                ("text_display", "", 4.0, 0),
                ("evoker_fangs", "Warmup:100", 3.8, 1),
                ("pig", "NoAI:1b", 3.8, 1),
                ("eye_of_ender", "", 5.5, 1),
            ] {
                let summon = format!("summon {kind} {x:?} 101 5.5 {{{own}}}");
                assert!(game.run_command(lp, &summon), "{summon}");
                assert!(game.run_command(lp, "scoreboard players set r box -1"));
                let _ = game.run_command(
                    lp,
                    &format!(
                        "execute store result score r box if entity @e[type={kind},x=4,y=100,z=4,dx=2,dy=2,dz=2]"
                    ),
                );
                let seen = game.score.board.score("r", "box").map(|s| s.value);
                assert_eq!(seen, Some(found), "{summon}");
                assert!(game.run_command(lp, &format!("kill @e[type={kind}]")));
            }
        });
    });
}
