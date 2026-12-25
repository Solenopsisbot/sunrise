use crate::content::game_rules::VANILLA_GAME_RULES;
use crate::testing::FakeHost;
use crate::{GameRuleDecl, GameRuleDefault, GameRuleValue, LevelReadError, LevelRef};

/// A handle of another dimension on the fake's epoch: the fake does not hold that level.
fn other_level(level: LevelRef) -> LevelRef {
    LevelRef::new(level.epoch(), crate::DimensionKey::NETHER)
}

#[test]
fn a_default_fake_level_answers_vanilla_rules_and_the_journal_puts_a_written_one_back() {
    let mut host = FakeHost::new();
    let level = host.level.level();
    assert_eq!(
        level.game_rule(&host, "minecraft:keep_inventory"),
        Ok(Some(GameRuleValue::Bool(false)))
    );
    assert_eq!(
        level.game_rule(&host, "water_source_conversion"),
        Ok(Some(GameRuleValue::Bool(true)))
    );
    assert_eq!(
        level.game_rule(&host, "random_tick_speed"),
        Ok(Some(GameRuleValue::Int(3)))
    );
    // `max_minecart_speed` arrives with the minecart improvements feature.
    assert_eq!(level.game_rule(&host, "max_minecart_speed"), Ok(None));
    assert_eq!(level.game_rule(&host, "test:absent"), Ok(None));
    assert_eq!(
        other_level(level).game_rule(&host, "pvp"),
        Err(LevelReadError::Stale)
    );

    assert!(level.set_game_rule(&mut host, "keep_inventory", GameRuleValue::Bool(true)));
    assert_eq!(
        level.game_rule(&host, "minecraft:keep_inventory"),
        Ok(Some(GameRuleValue::Bool(true)))
    );
    // `/gamerule` refuses the other kind, a value outside the rule's range and a rule it has not.
    assert!(!level.set_game_rule(&mut host, "keep_inventory", GameRuleValue::Int(1)));
    assert!(!level.set_game_rule(
        &mut host,
        "max_snow_accumulation_height",
        GameRuleValue::Int(9)
    ));
    assert!(!level.set_game_rule(&mut host, "test:absent", GameRuleValue::Bool(true)));
    assert!(!other_level(level).set_game_rule(&mut host, "pvp", GameRuleValue::Bool(false)));

    host.with_test_transaction(|host, _| {
        assert!(level.set_game_rule(host, "pvp", GameRuleValue::Bool(false)));
        assert_eq!(
            level.game_rule(host, "pvp"),
            Ok(Some(GameRuleValue::Bool(false)))
        );
        (false, ())
    });
    assert_eq!(
        level.game_rule(&host, "pvp"),
        Ok(Some(GameRuleValue::Bool(true)))
    );
    // A write outside a transaction, and an aborted one, leave the committed rules alone.
    assert_eq!(
        level.game_rule(&host, "keep_inventory"),
        Ok(Some(GameRuleValue::Bool(true)))
    );
    host.with_test_transaction(|host, _| {
        level.set_game_rule(host, "keep_inventory", GameRuleValue::Bool(false));
        (true, ())
    });
    assert_eq!(
        level.game_rule(&host, "keep_inventory"),
        Ok(Some(GameRuleValue::Bool(false)))
    );
}

/// Declares the two rules this load has, after vanilla's, and answers their keys.
fn install_declared_rules() -> (crate::BoolGameRuleKey, crate::IntGameRuleKey) {
    let first = u32::try_from(VANILLA_GAME_RULES.len()).unwrap();
    crate::parts::install_input(crate::parts::installation::InstalledInput {
        game_rules: vec![
            GameRuleDecl {
                name: "test:active".into(),
                category: "minecraft:misc".into(),
                default: GameRuleDefault::Bool(true),
            },
            GameRuleDecl {
                name: "test:cap".into(),
                category: "minecraft:misc".into(),
                default: GameRuleDefault::Int {
                    default: 8,
                    min: 0,
                    max: 64,
                },
            },
        ],
        game_rule_slots: vec![first, first + 1],
        ..Default::default()
    });
    // A key holds the declaration's token slot, not its position in the registry.
    (
        crate::__private::parts_installation::bool_game_rule_key(0),
        crate::__private::parts_installation::int_game_rule_key(1),
    )
}

#[test]
fn a_fake_level_answers_a_declared_rule_through_its_typed_key() {
    let (active, cap) = install_declared_rules();
    let mut host = FakeHost::new();
    let level = host.level.level();
    assert_eq!(level.game_rule_bool(&host, active), Some(true));
    assert_eq!(
        level.game_rule(&host, "test:cap"),
        Ok(Some(GameRuleValue::Int(8)))
    );
    // A rule of the other kind read through a boolean key answers nothing.
    assert_eq!(
        level.game_rule_bool(
            &host,
            crate::__private::parts_installation::bool_game_rule_key(
                crate::__private::parts_installation::bool_game_rule_key_slot(active) + 1
            )
        ),
        None
    );

    assert!(level.set_game_rule(&mut host, "test:cap", GameRuleValue::Int(12)));
    assert_eq!(level.game_rule_int(&host, cap), Some(12));
    assert!(!level.set_game_rule(&mut host, "test:cap", GameRuleValue::Int(65)));
    assert!(!level.set_game_rule(&mut host, "test:active", GameRuleValue::Int(0)));
    assert!(level.set_game_rule(&mut host, "test:active", GameRuleValue::Bool(false)));
    assert_eq!(level.game_rule_bool(&host, active), Some(false));

    let mut rules = Vec::new();
    let end = level
        .visit_game_rules(&host, &mut |id, value| {
            rules.push((id.to_owned(), value));
            core::ops::ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(end, core::ops::ControlFlow::Continue(()));
    assert!(rules.contains(&("test:active".to_owned(), GameRuleValue::Bool(false))));
    assert!(rules.contains(&("test:cap".to_owned(), GameRuleValue::Int(12))));
    assert!(rules.contains(&(
        "minecraft:keep_inventory".to_owned(),
        GameRuleValue::Bool(false)
    )));
    // A visitor that breaks stops the walk.
    let mut visited = 0;
    let stopped = level
        .visit_game_rules(&host, &mut |_, _| {
            visited += 1;
            core::ops::ControlFlow::Break(())
        })
        .unwrap();
    assert_eq!(stopped, core::ops::ControlFlow::Break(()));
    assert_eq!(visited, 1);
    assert_eq!(
        other_level(level)
            .visit_game_rules(&host, &mut |_, _| core::ops::ControlFlow::Continue(())),
        Err(LevelReadError::Stale)
    );
}

#[test]
fn a_fake_host_answers_a_fluids_registry_id_from_the_table_it_resolved() {
    use crate::prelude::BlockStatesHost;
    let mut host = FakeHost::new();
    host.registries
        .resolve_fluids(["minecraft:water", "test:brine"])
        .unwrap();
    let water = host.fluid_key("minecraft:water").unwrap();
    assert_eq!(water.id(&host), Some("minecraft:water"));
    // The same table the other direction reads: a fluid's key back to its id.
    let brine = host.fluid_key("test:brine").unwrap();
    assert_eq!(
        crate::content::registry_keys::fluid_id(brine),
        Some("test:brine")
    );
}
