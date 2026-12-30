//! `/data get entity` on a player reads the live body (`Entity.saveWithoutId`, `FoodData.addAdditionalSaveData`).
use crate::game::native_entity_refs::tests::with_resident_game;
use sunrise_core::geometry::Vec3;
use sunrise_core::nbt::Tag;
use sunrise_sim::motion::PlayerMotion;

#[test]
#[ignore = "daily"]
fn a_players_data_follows_its_live_body() {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            let motion = game.motion;
            lp.common
                .pl
                .player
                .set_live(PlayerMotion::new(motion, Vec3::new(8.5, 200.0, 8.5)));
            for (exhaustion, timer, frozen) in [(0.105_f32, 7, 12), (3.5, 0, 0)] {
                let body = lp.common.pl.player.as_mut().unwrap();
                body.health.food.exhaustion = exhaustion;
                body.health.food.timer = timer;
                body.ticks_frozen = frozen;
                let tag = game.player_nbt(lp).unwrap();
                for (key, expected) in [
                    (
                        "foodExhaustionLevel",
                        Some(Tag::Float(exhaustion.to_bits())),
                    ),
                    ("foodTickTimer", Some(Tag::Int(timer))),
                    ("TicksFrozen", (frozen > 0).then_some(Tag::Int(frozen))),
                ] {
                    assert_eq!(tag.get(key), expected.as_ref(), "{key}");
                }
            }
            lp.common.pl.player.clear();
        });
    });
}
