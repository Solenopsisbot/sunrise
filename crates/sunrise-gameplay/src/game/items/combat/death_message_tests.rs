//! #8601: `DamageSource.getLocalizedDeathMessage` names any attacking entity
//! (or the direct entity without one), including non-mob, non-player and
//! general entities: its custom name, else its type's name.
use crate::game::ServerGame;
use crate::game::commands_server::world_cmds::{DamageSourceNoteKind, classify_damage_source_note};
use crate::game::native_entity_refs::tests::{
    bind_local_player, fixture_resident_column, with_game_at,
};
use mod_api::{GeneralEntityCategory, GeneralSavePolicy, Hooks, Registrar};
use sunrise_core::geometry::Vec3;
use sunrise_game_data::text::Text;
use sunrise_gameplay_common::game::Dim;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_gameplay_common::game::commands_common::{CommandsCommonGameExt2 as _, Target};
use sunrise_gameplay_common::game::general::{GeneralEntityRecord, GeneralTypeEnvelope};
use sunrise_sim::{lan::playerdata::ints_uuid, motion::PlayerMotion};

struct DeclareDummy;
#[mod_api::__subscriptions]
impl Hooks for DeclareDummy {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        r.declare_general_entity(
            "dummy",
            GeneralEntityCategory::Misc,
            0.8,
            1.9,
            None,
            GeneralSavePolicy::Save,
            true,
            true,
            false,
            None,
            8,
            3,
            1,
            &[],
        )
        .unwrap();
    }
}

fn with_survival_player(
    test: impl FnOnce(&mut ServerGame<'_>, &mut crate::game::server_side::ServerTurn),
) {
    mod_platform::__private::initialize().expect("test registration requires the mod API runtime");
    let _phase = mod_platform::__private::RegistrationGuard::open();
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("mymod", Box::new(DeclareDummy))].into();
    let root = crate::prepared_test_root::prepared_root(&[
        sunrise_core::prepared_test_support::SERVER_INPUTS,
    ]);
    mod_platform::testing::with_mods(mods, || {
        with_game_at(root, |game| {
            game.with_turn(|game, lp| {
                game.native_level_opened(lp, Dim::Overworld);
                game.build_registries();
                fixture_resident_column(&mut lp.common.lv.world, (0, 0));
                let body = Box::new(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)));
                game.with_console_body(lp, body, |game, lp| {
                    bind_local_player(game, lp, 1, 1);
                    lp.common.pl.creative = false;
                    if let Some(p) = lp.common.pl.player.as_mut() {
                        p.set_health(20.0, false).unwrap();
                        p.health.dead = false;
                        p.health.invulnerable_time = 0;
                        p.health.hurt.cooldown = 0;
                        p.events.clear();
                    }
                    test(game, lp);
                });
            })
        })
    });
}

fn spawn_vanilla(
    game: &mut ServerGame<'_>,
    lp: &mut crate::game::server_side::ServerTurn,
    kind: &str,
    uuid: [i32; 4],
    custom_name: Option<&str>,
) -> Target {
    let [a, b, c, d] = uuid;
    let name = custom_name.map_or_else(String::new, |name| format!(",CustomName:\"{name}\""));
    let summon = format!("summon {kind} 0.5 64 0.5 {{UUID:[I;{a},{b},{c},{d}]{name}}}");
    assert!(
        game.as_console(lp, |game, lp| game.run_command(lp, &summon)),
        "{summon}"
    );
    game.target_by_uuid(lp, ints_uuid(uuid))
        .unwrap_or_else(|| panic!("spawned {kind} not found by uuid"))
}

fn spawn_general(
    game: &mut ServerGame<'_>,
    lp: &mut crate::game::server_side::ServerTurn,
    type_key: &str,
    uuid: [i32; 4],
    custom_name: Option<&str>,
) -> Target {
    let tag = GeneralEntityRecord {
        position: [0.5, 64.0, 0.5],
        velocity: [0.0; 3],
        rotation: [0.0, 90.0],
        owner: None,
        custom_name: custom_name.map(Text::literal),
        custom_name_visible: false,
        base: Default::default(),
        on_ground: false,
        fall_distance: 0.0,
        uuid,
        envelope: GeneralTypeEnvelope {
            type_key: type_key.to_owned(),
            payload_version: 1,
            payload_bytes: Vec::new(),
        },
        passengers: Vec::new(),
    }
    .to_tag();
    game.load_listed(lp, type_key, None, None, tag).unwrap();
    game.target_by_uuid(lp, ints_uuid(uuid))
        .unwrap_or_else(|| panic!("spawned general {type_key} not found by uuid"))
}

fn hurt_and_death_message(
    game: &mut ServerGame<'_>,
    lp: &mut crate::game::server_side::ServerTurn,
    ty: &str,
    by: Option<Target>,
    cause: Option<Target>,
) -> serde_json::Value {
    lp.pl.combat.0.start_over();
    if let Some(p) = lp.common.pl.player.as_mut() {
        p.set_health(20.0, false).unwrap();
        p.health.dead = false;
        p.health.invulnerable_time = 0;
        p.health.hurt.cooldown = 0;
        p.events.clear();
    }
    assert!(
        game.hurt_target(lp, Target::Player, 4.0, ty, by, cause, None),
        "hurt_target should accept damage for {ty} by={by:?} cause={cause:?}"
    );
    let events = std::mem::take(&mut lp.common.pl.player.as_mut().unwrap().events);
    game.record_combat(lp, &events);
    game.combat_death_message_for(lp, Text::literal("Victim"))
        .component()
}

/// Every entity kind — item display (`Other`), minecart (`Cart`), arrow
/// (`Projectile`), armor stand (`Stand`), TNT (`Tnt`), general entity
/// (`General`), dragon, player, and direct-entity-only fallbacks — is routed
/// into the combat tracker for `DamageSource.getLocalizedDeathMessage`.
#[test]
fn classify_damage_source_note_covers_every_entity_kind_and_direct_fallback() {
    // Non-living causing entities: noted as Cause { living: false } so both
    // %1$s and %2$s are filled without entering combat.
    for target in [
        Target::Other(10),      // item_display, interaction, marker, etc.
        Target::Cart(11),       // minecart
        Target::Projectile(12), // arrow
        Target::Tnt(13),        // primed TNT
        Target::General(14),    // mod general entity
        Target::Item(15),
        Target::Boat(16),
        Target::Crystal(17),
        Target::DragonPart(18),
    ] {
        assert_eq!(
            classify_damage_source_note(Some(target), Some(target)),
            DamageSourceNoteKind::Cause {
                target,
                living: false,
            },
            "{target:?} as cause"
        );
        // Without a cause, falls back to direct entity.
        assert_eq!(
            classify_damage_source_note(Some(target), None),
            DamageSourceNoteKind::Direct(target),
            "{target:?} as direct-only"
        );
    }

    // Living non-mob causing entities: noted as Cause { living: true }.
    for target in [
        Target::Player,
        Target::Guest(2),
        Target::Stand(20),
        Target::Dragon(21),
    ] {
        assert_eq!(
            classify_damage_source_note(Some(target), Some(target)),
            DamageSourceNoteKind::Cause {
                target,
                living: true,
            },
            "{target:?} as living cause"
        );
        assert_eq!(
            classify_damage_source_note(Some(target), None),
            DamageSourceNoteKind::Direct(target),
            "{target:?} as direct-only"
        );
    }

    // Causing mob is delegated to `hurt_player_from`; direct-only mob is still noted.
    assert_eq!(
        classify_damage_source_note(Some(Target::Projectile(12)), Some(Target::Mob(30))),
        DamageSourceNoteKind::HandledByMob
    );
    assert_eq!(
        classify_damage_source_note(Some(Target::Mob(30)), None),
        DamageSourceNoteKind::Direct(Target::Mob(30))
    );

    // No entity at all.
    assert_eq!(
        classify_damage_source_note(None, None),
        DamageSourceNoteKind::None
    );
}

/// Every non-mob, non-player entity kind (including general entities) fills in
/// both `%1$s` (victim) and `%2$s` (attacker) in `death.attack.mob`: its custom
/// name when present, else its type's translation key.
#[test]
#[ignore = "daily"]
fn non_mob_non_player_attackers_fill_death_message_with_custom_or_type_name() {
    with_survival_player(|game, lp| {
        let cases: &[(&str, &str, &str, bool)] = &[
            (
                "minecraft:item_display",
                "entity.minecraft.item_display",
                "Shiny Display",
                false,
            ),
            (
                "minecraft:minecart",
                "entity.minecraft.minecart",
                "Runaway Cart",
                false,
            ),
            (
                "minecraft:arrow",
                "entity.minecraft.arrow",
                "Stray Bolt",
                false,
            ),
            (
                "minecraft:armor_stand",
                "entity.minecraft.armor_stand",
                "Wooden Dummy",
                true,
            ),
            ("minecraft:tnt", "entity.minecraft.tnt", "Big Boom", false),
        ];

        for (idx, &(kind, expected_key, custom, living)) in cases.iter().enumerate() {
            let base = 8601 + (idx as i32) * 2;
            let unnamed = spawn_vanilla(game, lp, kind, [8601, 0, 0, base], None);
            let death = hurt_and_death_message(
                game,
                lp,
                "minecraft:mob_attack",
                Some(unnamed),
                Some(unnamed),
            );
            assert_eq!(death["translate"], "death.attack.mob", "{kind} unnamed");
            let with = death["with"].as_array().unwrap();
            assert_eq!(with.len(), 2, "{kind} unnamed must fill %1$s and %2$s");
            assert_eq!(with[0]["text"], "Victim");
            assert_eq!(with[1]["translate"], expected_key, "{kind} unnamed");
            assert!(
                !lp.pl.combat.0.in_combat,
                "combat_death_message_for resets in_combat"
            );

            let named = spawn_vanilla(game, lp, kind, [8601, 0, 0, base + 1], Some(custom));
            let death =
                hurt_and_death_message(game, lp, "minecraft:mob_attack", Some(named), Some(named));
            assert_eq!(death["translate"], "death.attack.mob", "{kind} named");
            let with = death["with"].as_array().unwrap();
            assert_eq!(with.len(), 2, "{kind} named must fill %1$s and %2$s");
            assert_eq!(with[0]["text"], "Victim");
            assert_eq!(with[1]["text"], custom, "{kind} named");

            // Non-living entities must not enter combat (`CombatTracker.shouldEnterCombat`).
            lp.pl.combat.0.start_over();
            if let Some(p) = lp.common.pl.player.as_mut() {
                p.set_health(20.0, false).unwrap();
                p.health.dead = false;
                p.health.invulnerable_time = 0;
                p.health.hurt.cooldown = 0;
                p.events.clear();
            }
            assert!(game.hurt_target(
                lp,
                Target::Player,
                4.0,
                "minecraft:mob_attack",
                Some(named),
                Some(named),
                None,
            ));
            let events = std::mem::take(&mut lp.common.pl.player.as_mut().unwrap().events);
            game.record_combat(lp, &events);
            assert_eq!(
                lp.pl.combat.0.in_combat, living,
                "{kind} shouldEnterCombat must match living={living}"
            );
        }

        // General entity: without custom name -> type's translation key, with custom name -> custom name.
        let general_unnamed = spawn_general(game, lp, "mymod:dummy", [8601, 1, 0, 1], None);
        let death = hurt_and_death_message(
            game,
            lp,
            "minecraft:mob_attack",
            Some(general_unnamed),
            Some(general_unnamed),
        );
        assert_eq!(death["translate"], "death.attack.mob");
        let with = death["with"].as_array().unwrap();
        assert_eq!(with.len(), 2, "general unnamed must fill %1$s and %2$s");
        assert_eq!(with[0]["text"], "Victim");
        assert_eq!(with[1]["translate"], "entity.mymod.dummy");

        let general_named = spawn_general(
            game,
            lp,
            "mymod:dummy",
            [8601, 1, 0, 2],
            Some("Brass Automaton"),
        );
        let death = hurt_and_death_message(
            game,
            lp,
            "minecraft:mob_attack",
            Some(general_named),
            Some(general_named),
        );
        assert_eq!(death["translate"], "death.attack.mob");
        let with = death["with"].as_array().unwrap();
        assert_eq!(with.len(), 2, "general named must fill %1$s and %2$s");
        assert_eq!(with[0]["text"], "Victim");
        assert_eq!(with[1]["text"], "Brass Automaton");
    });
}

/// Without a causing entity (`cause = None`), `DamageSource.getLocalizedDeathMessage`
/// falls back to the direct entity's display name for every entity kind.
#[test]
#[ignore = "daily"]
fn direct_entity_without_cause_fills_death_message_for_any_entity() {
    with_survival_player(|game, lp| {
        let cart = spawn_vanilla(game, lp, "minecraft:minecart", [8601, 2, 0, 1], None);
        let death = hurt_and_death_message(game, lp, "minecraft:mob_attack", Some(cart), None);
        assert_eq!(death["translate"], "death.attack.mob");
        let with = death["with"].as_array().unwrap();
        assert_eq!(with.len(), 2);
        assert_eq!(with[0]["text"], "Victim");
        assert_eq!(with[1]["translate"], "entity.minecraft.minecart");

        let arrow = spawn_vanilla(
            game,
            lp,
            "minecraft:arrow",
            [8601, 2, 0, 2],
            Some("Silver Arrow"),
        );
        let death = hurt_and_death_message(game, lp, "minecraft:arrow", Some(arrow), None);
        assert_eq!(death["translate"], "death.attack.arrow");
        let with = death["with"].as_array().unwrap();
        assert_eq!(with.len(), 2);
        assert_eq!(with[0]["text"], "Victim");
        assert_eq!(with[1]["text"], "Silver Arrow");

        let general = spawn_general(
            game,
            lp,
            "mymod:dummy",
            [8601, 2, 0, 3],
            Some("Direct Dummy"),
        );
        let death = hurt_and_death_message(game, lp, "minecraft:mob_attack", Some(general), None);
        assert_eq!(death["translate"], "death.attack.mob");
        let with = death["with"].as_array().unwrap();
        assert_eq!(with.len(), 2);
        assert_eq!(with[0]["text"], "Victim");
        assert_eq!(with[1]["text"], "Direct Dummy");
    });
}

/// `LivingEntity.resolveMobResponsibleForDamage`: a hit whose cause is not living (a minecart),
/// absorbed or blocked whole, leaves the last living attacker remembered.
#[test]
#[ignore = "daily"]
fn a_hit_of_a_cause_that_is_not_living_keeps_the_last_attacker() {
    with_survival_player(|game, lp| {
        let last = Some(((7, Text::literal("zombie")), game.level_data.game_time));
        lp.pl.combat.0.last_hurt_by = last;
        let mut hit = |living| {
            lp.pl.combat.0.pending.clear();
            let name = Text::literal("cause");
            game.note_uncredited_attacker(lp, "minecraft:generic", 11, name, None, living);
            game.commit_pending_hurt_memories(lp, "minecraft:generic", None);
            let last = lp.pl.combat.0.last_hurt_by.as_ref();
            last.map(|((id, _), _)| *id)
        };
        assert_eq!(hit(false), Some(7));
        assert_eq!(hit(true), None, "a living cause without credit replaces it");
    });
}
