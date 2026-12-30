//! Item predicates over a component type a mod registered: `execute if items` and `/clear`.

#[test]
#[ignore = "daily"]
fn item_predicates_read_a_registered_component_type() {
    // Keep the process-wide component registry out of the rest of the shard.
    sunrise_gameplay_common::game::in_own_process(
        "game::server_side::commands::items::registered_component_predicate_tests::item_predicates_read_a_registered_component_type",
        item_predicates_read_a_registered_component_type_case,
    );
}

fn item_predicates_read_a_registered_component_type_case() {
    use crate::game::game_tests::tests::server_game;
    use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
    sunrise_protocol::item::custom::install(
        1000,
        vec!["example:stored".into(), "example:level".into()],
    )
    .unwrap();
    let mut resources = None;
    let mut fixture = server_game(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        game.build_registries();
        game.set_allow_commands(true);
        let body = sunrise_sim::motion::PlayerMotion::new(
            game.motion,
            sunrise_core::geometry::Vec3::new(2.5, 200.0, 2.5),
        );
        game.hold_console_body(lp, Box::new(body));
        let types = game.ui.registries.ids("minecraft:data_component_type");
        assert!(types.is_sorted(), "sorted component types");
        let mut failed = Vec::new();
        for name in ["example:stored", "example:level"] {
            if types.iter().filter(|id| *id == name).count() != 1 {
                failed.push(format!("{name}: not listed once in the component type registry"));
            }
        }
        lp.common
            .lv
            .block_ticks
            .add_empty_chunk(sunrise_core::position::BlockPos::new(0, 0, 0).chunk())
            .unwrap();
        assert!(game.run_command(lp, "forceload add 0 0 15 15"));
        assert!(game.run_command(lp, "setblock 4 199 4 stone"));
        assert!(game.run_command(lp, "setblock 4 200 4 chest"));
        assert!(game.run_command(
            lp,
            "summon minecraft:zombie 8.5 200 8.5 {NoAI:1b,NoGravity:1b,Tags:[\"holder\"]}"
        ));
        let stacks = [
            r#"stone[example:stored={owner:"a, ]b",parts:[{id:"x",n:3},{id:"y",n:4}],on:1b},example:level=7]"#,
            "stone",
            "stone[example:stored={owner:\"other\"}]",
            "stone[!example:stored]",
        ];
        let places = ["block 4 200 4 container.0", "entity @s container.5", "entity @e[tag=holder] weapon.mainhand"];
        let cases = [
            (r#"example:stored={owner:"a, ]b",parts:[{id:"x",n:3},{id:"y",n:4}],on:1b}"#, [true, false, false, false]),
            (r#"example:stored={on:1b,parts:[{n:3,id:"x"},{n:4,id:"y"}],owner:"a, ]b"}"#, [true, false, false, false]),
            (r#"example:stored={owner:"a, ]b",parts:[{id:"x",n:3},{id:"y",n:5}],on:1b}"#, [false; 4]),
            (r#"example:stored={owner:"a, ]b",parts:[{id:"y",n:4},{id:"x",n:3}],on:1b}"#, [false; 4]),
            (r#"example:stored={owner:"a, ]b"}"#, [false; 4]),
            (r#"example:stored={owner:"other"}"#, [false, false, true, false]),
            (r#"!example:stored={owner:"other"}"#, [true, true, false, true]),
            ("example:stored", [true, false, true, false]),
            ("!example:stored", [false, true, false, true]),
            ("example:stored~{}", [true, false, true, false]),
            ("example:level=7", [true, false, false, false]),
            ("example:level=8", [false; 4]),
            ("example:level~{}", [true, false, false, false]),
            ("!example:level~{}", [false, true, true, true]),
            ("example:level=7,example:stored", [true, false, false, false]),
            ("example:level=8|example:stored", [true, false, true, false]),
        ];
        for (index, stack) in stacks.iter().enumerate() {
            for place in places {
                let (target, slot) = place.rsplit_once(' ').unwrap();
                assert!(
                    game.run_command(lp, &format!("item replace {place} with {stack}")),
                    "{place} {stack}"
                );
                for (term, expected) in &cases {
                    for item in ["stone", "*"] {
                        let slots = if target.starts_with("block") { "container.*" } else { slot };
                        let command = format!("execute if items {target} {slots} {item}[{term}]");
                        if game.run_command(lp, &command) != expected[index] {
                            failed.push(format!("{stack}: {command}, expected {}", expected[index]));
                        }
                    }
                }
            }
        }
        for term in ["example:missing", "example:missing={}", "!example:missing"] {
            let input = format!("*[{term}]");
            let mut reader = sunrise_command::Reader::new(&input);
            let error = sunrise_command::item::parse_predicate(&mut reader, &game.ui.registries)
                .expect_err(term);
            if error.key != "arguments.item.component.unknown" {
                failed.push(format!("{term}: {}", error.key));
            }
        }
        for term in ["example:stored~1", "!example:stored~[]", "example:level~7"] {
            for command in [
                format!("clear @s *[{term}]"),
                format!("execute if items entity @s container.* *[{term}]"),
            ] {
                if game.run_command(lp, &command) {
                    failed.push(format!("{command}: ran with a malformed predicate"));
                }
            }
        }
        assert!(game.run_command(lp, "clear @s"));
        for (slot, stack) in stacks.iter().enumerate() {
            assert!(game.run_command(
                lp,
                &format!("item replace entity @s container.{slot} with {stack}")
            ));
        }
        for (command, expected) in [
            ("clear @s stone[example:level=8]", false),
            ("clear @s stone[example:level=7]", true),
            ("clear @s stone[example:level]", false),
            ("clear @s *[example:stored]", true),
            ("clear @s *[example:stored]", false),
            ("clear @s stone[!example:stored]", true),
            ("clear @s", false),
        ] {
            if game.run_command(lp, command) != expected {
                failed.push(format!("{command}: expected {expected}"));
            }
        }
        assert!(failed.is_empty(), "mismatches: {failed:#?}");
    });
}
