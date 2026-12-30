//! `/summon` and `/data merge entity` read `drop_chances` through `DropChances.CODEC`.
use sunrise_core::geometry::Vec3;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_gameplay_common::game::commands_common::{CommandsCommonGameExt2 as _, Target};
use sunrise_sim::mobs::drops::DEFAULT_DROP_CHANCE as D;

const UUID: &str = "0000d09c-0000-0000-0000-000000000001";

#[test]
#[ignore = "daily"]
fn summon_and_data_merge_take_every_numeric_type() {
    sunrise_gameplay_common::game::in_own_process(
        concat!(
            module_path!(),
            "::summon_and_data_merge_take_every_numeric_type"
        )
        .split_once("::")
        .unwrap()
        .1,
        || {
            let mut resources = None;
            let mut fixture = crate::game::game_tests::tests::server_game(&mut resources);
            let game = fixture.game_mut();
            game.with_turn(|game, lp| {
                game.hold_console_body(
                    lp,
                    Box::new(sunrise_sim::motion::PlayerMotion::new(
                        game.motion,
                        Vec3::new(4.5, 200.0, 4.5),
                    )),
                );
                game.build_registries();
                game.set_allow_commands(true);
                assert!(game.run_command(lp, "forceload add 0 0"));
                assert!(game.run_command(lp, "summon zombie 4.5 200 4.5 {UUID:[I;53404,0,0,1],NoAI:1b,NoGravity:1b,drop_chances:{mainhand:2b,offhand:3s,feet:4,legs:5l,chest:0.5f,head:0.25d,body:-1}}"));
                let chances = |game: &crate::game::ServerGame<'_>, lp: &crate::game::server_side::ServerTurn| {
                    let uuid = sunrise_sim::save::uuid_from_text(UUID).unwrap();
                    let Some(Target::Mob(id)) = game.target_with_uuid(lp, uuid) else {
                        panic!("no zombie");
                    };
                    let key = lp
                        .common
                        .lv
                        .store
                        .by_id(mod_api::EntityId::new(id).unwrap())
                        .and_then(|entry| entry.entity_key())
                        .unwrap();
                    *lp.common.lv.bodies.mobs.get(key).unwrap().extra.drop_chances.clone().unwrap()
                };
                assert_eq!(chances(game, lp), [2.0, 3.0, 4.0, 5.0, 0.5, 0.25, D, D]);
                assert!(game.run_command(lp, &format!("data merge entity {UUID} {{drop_chances:{{mainhand:2.0d,offhand:1,feet:1b,legs:-1.0d,chest:2s,head:3l,body:0.5f}}}}")));
                assert_eq!(chances(game, lp), [2.0, 1.0, 1.0, D, 2.0, 3.0, 0.5, D]);
            });
        },
    );
}
