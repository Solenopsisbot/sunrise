use super::*;
use std::sync::{Arc, Mutex};

pub(in crate::game) type Observation = (String, i32, i32, Option<u32>);
pub(in crate::game) struct Probe(pub(in crate::game) Arc<Mutex<Vec<Observation>>>);
// Veto the first death; the next victim must still reach the drop hook.
pub(in crate::game) struct CancelOnce(pub(in crate::game) std::sync::atomic::AtomicBool);
#[mod_api::__subscriptions]
impl mod_api::Hooks for CancelOnce {
    fn living_death(
        &self,
        _: &mut dyn mod_api::ServerHost,
        _: &mut mod_api::LivingDeathEvent<'_>,
    ) -> mod_api::Flow {
        if self.0.swap(false, std::sync::atomic::Ordering::Relaxed) {
            mod_api::Flow::Cancel
        } else {
            mod_api::Flow::Continue
        }
    }
}
#[mod_api::__subscriptions]
impl mod_api::Hooks for Probe {
    fn loot_drops(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::LootDropsEvent<'_, '_>,
    ) {
        let source = event.context.damage_source.unwrap();
        assert!(event.context.tool.is_none(), "entity context has no TOOL");
        let hand = host
            .entity(source.causing as u32)
            .and_then(|entity| host.living(entity))
            .and_then(|living| {
                living.with_hand_item(host, mod_api::Hand::Main, |stack| {
                    (stack.damage(), stack.count())
                })
            });
        if source.causing == 12 {
            assert_eq!(
                hand.map(|(damage, _)| damage),
                Some(31),
                "later listeners read the earlier loot listener's hand edit"
            );
        }
        self.0.lock().unwrap().push((
            source.damage_type.into(),
            source.causing,
            source.direct,
            hand.map(|(_, count)| count),
        ));
    }
}

pub(in crate::game) struct ChangeKillerHand(pub(in crate::game) mod_api::ItemStack);
#[mod_api::__subscriptions]
impl mod_api::Hooks for ChangeKillerHand {
    fn living_death(
        &self,
        host: &mut dyn mod_api::ServerHost,
        _: &mut mod_api::LivingDeathEvent<'_>,
    ) -> mod_api::Flow {
        let entity = host.entity(12).unwrap();
        let living = host.living(entity).unwrap();
        assert!(
            living
                .set_hand_item(host, mod_api::Hand::Main, Some(self.0.clone()))
                .unwrap()
        );
        mod_api::Flow::Continue
    }
    fn loot_drops(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::LootDropsEvent<'_, '_>,
    ) {
        assert!(event.context.tool.is_none());
        let entity = host
            .entity(event.context.damage_source.unwrap().causing as u32)
            .unwrap();
        let living = host.living(entity).unwrap();
        assert_eq!(
            living
                .with_hand_item(host, mod_api::Hand::Main, |stack| stack.project())
                .flatten(),
            Some(self.0.clone()),
            "loot sees the complete stack installed during living_death"
        );
        assert!(
            living
                .set_hand_item(
                    host,
                    mod_api::Hand::Main,
                    Some({
                        let mut later = self.0.clone();
                        later.set_damage(31);
                        later
                    })
                )
                .unwrap()
        );
    }
}

pub(in crate::game) struct Nested;
#[mod_api::__subscriptions]
impl mod_api::Hooks for Nested {
    fn loot_drops(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::LootDropsEvent<'_, '_>,
    ) {
        if event.context.entity.map(|e| e.0) != Some(90) {
            return;
        }
        let source = event.context.damage_source;
        let tool = event.context.tool.cloned();
        assert!(host.commands().run_command("kill @e[type=minecraft:pig]"));
        assert_eq!(event.context.damage_source, source);
        assert_eq!(event.context.tool, tool.as_ref());
    }
}

#[test]
#[ignore = "daily"]
fn death_loot_killer_is_not_the_acting_guest() {
    use crate::game::native_guest_turn_tests::with_guests;
    use sunrise_sim::mobs::Damage;
    with_guests(|game| {
        game.server.next_entity = 1000;
        let loot = sunrise_world::loot::LootData::load(
            &game.options.resources,
            &Default::default(),
            game.res.item_defaults(),
        )
        .unwrap();
        game.server.server_loot.0.set(Some(Arc::new(loot)));
        game.build_registries();
        let mut hand = ItemStack::new("minecraft:diamond_sword", 1);
        hand.damage = 19;
        hand.enchant("minecraft:looting", 2);
        let mut changed = hand.clone();
        changed.damage = 27;
        let expected = changed.try_into_api().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mods = vec![
            mod_api::ModEntry::new("change_hand", Box::new(ChangeKillerHand(expected))),
            mod_api::ModEntry::new("guest_death_loot_probe", Box::new(Probe(seen.clone()))),
        ]
        .into();
        mod_platform::testing::with_mods(mods, || {
            let ty = game
                .res
                .mob_types()
                .get("minecraft:zombie")
                .unwrap()
                .clone();
            for (id, acting) in [(80, Some(13)), (81, None)] {
                game.as_guest(12, |g| {
                    g.common.inventory[g.common.selected] = Some(hand.clone());
                })
                .unwrap();
                let mut victim = Mob::new(id, ty.clone(), Vec3::ZERO, 0.0);
                victim.ai.last_hurt_by_player = 100;
                victim.last_damage = Some((Damage::player([0.0; 3]), 0));
                game.server.last_hurt_by_player.insert(
                    id,
                    sunrise_gameplay_common::game::combat_common::PlayerCredit(12),
                );
                if let Some(conn) = acting {
                    game.as_guest(conn, |g| g.mob_die(&victim)).unwrap();
                } else {
                    assert!(game.server.lan_acting.is_none());
                    game.mob_die(&victim);
                }
            }
        });
        assert_eq!(
            *seen.lock().unwrap(),
            [
                ("minecraft:player_attack".into(), 12, 12, Some(1)),
                ("minecraft:player_attack".into(), 12, 12, Some(1))
            ]
        );
    });
}

#[test]
#[ignore = "daily"]
fn death_loot_nested_death_keeps_outer_context() {
    use crate::game::native_guest_turn_tests::with_guests as with_game;
    use sunrise_sim::mobs::{Damage, DamageKind, Who};
    with_game(|game| {
        let loot = sunrise_world::loot::LootData::load(
            &game.options.resources,
            &Default::default(),
            game.res.item_defaults(),
        )
        .unwrap();
        game.server.server_loot.0.set(Some(Arc::new(loot)));
        let ty = game
            .res
            .mob_types()
            .get("minecraft:zombie")
            .unwrap()
            .clone();
        game.build_registries();
        game.set_allow_commands(true);
        game.world
            .chunks
            .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
        assert!(game.run_command("summon pig 5.5 64 8.5 {NoAI:1b,NoGravity:1b}"));

        let mut killer = Mob::new(41, ty.clone(), Vec3::ZERO, 0.0);
        killer
            .extra
            .set_main_hand_stack(Some(ItemStack::new("minecraft:diamond_sword", 7)));
        game.entities.mobs.push(killer);
        let mut victim = Mob::new(90, ty, Vec3::ZERO, 0.0);
        let mut damage = Damage::of(DamageKind::MobAttack);
        damage.attacker = Some(Who::Mob(41));
        victim.last_damage = Some((damage, 0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mods = vec![
            mod_api::ModEntry::new("nested", Box::new(Nested)),
            mod_api::ModEntry::new("nested_probe", Box::new(Probe(seen.clone()))),
        ]
        .into();
        mod_platform::testing::with_mods(mods, || game.mob_die(&victim));
        assert_eq!(
            *seen.lock().unwrap(),
            [
                ("minecraft:generic_kill".into(), 0, 0, None),
                ("minecraft:mob_attack".into(), 41, 41, Some(7))
            ]
        );
    });
}

#[test]
#[ignore = "daily"]
fn death_loot_uses_call_scoped_source_and_hand() {
    use crate::game::native_entity_refs::tests::{run_fresh_cases, with_resident_game};
    use sunrise_sim::mobs::{Damage, DamageKind, Who};
    if run_fresh_cases(
        "game::server_side::creatures_server::death_loot_context_tests::death_loot_uses_call_scoped_source_and_hand",
        "SUNRISE_DEATH_LOOT_CONTEXT_CHILD",
        &["damage_sources"],
    ) {
        return;
    }
    with_resident_game(|game| {
        let loot = sunrise_world::loot::LootData::load(
            &game.options.resources,
            &Default::default(),
            game.res.item_defaults(),
        )
        .unwrap();
        game.server.server_loot.0.set(Some(Arc::new(loot)));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mods = vec![mod_api::ModEntry::new(
            "death_loot_probe",
            Box::new(Probe(seen.clone())) as Box<dyn mod_api::Hooks>,
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            let ty = game
                .res
                .mob_types()
                .get("minecraft:zombie")
                .unwrap()
                .clone();
            game.player = Some(sunrise_sim::motion::PlayerMotion::new(
                game.motion,
                Vec3::ZERO,
            ));
            crate::game::native_entity_refs::tests::bind_local_player(game, 11, 123);
            // Reserve the fixture's explicit IDs before spawning experience orbs.
            game.server.next_entity = 1000;
            game.common.inventory[game.common.selected] =
                Some(ItemStack::new("minecraft:iron_sword", 2));
            for (id, environmental) in [(68, false), (69, true)] {
                let mut victim = Mob::new(id, ty.clone(), Vec3::ZERO, 0.0);
                victim.ai.last_hurt_by_player = 100;
                game.remember_mob_player_credit(id);
                victim.last_damage = Some((
                    if environmental {
                        Damage::fall()
                    } else {
                        Damage::player([0.0; 3])
                    },
                    0,
                ));
                game.mob_die(&victim);
            }
            let mut killer = Mob::new(41, ty.clone(), Vec3::ZERO, 0.0);
            killer
                .extra
                .set_main_hand_stack(Some(ItemStack::new("minecraft:diamond_sword", 7)));
            game.entities.mobs.push(killer);
            for (id, kind, attacker) in [
                (70, DamageKind::MobAttack, Some(Who::Mob(41))),
                (71, DamageKind::Arrow, Some(Who::Mob(41))),
                (72, DamageKind::Fall, None),
            ] {
                let mut victim = Mob::new(id, ty.clone(), Vec3::ZERO, 0.0);
                let mut damage = Damage::of(kind);
                damage.attacker = attacker;
                victim.last_damage = Some((damage, 0));
                game.mob_die(&victim);
            }
            // Predicate attempts cannot become the source of a later unrelated death.
            for (id, refused) in [(76, false), (77, true)] {
                let mut victim = Mob::new(id, ty.clone(), Vec3::ZERO, 0.0);
                victim.invulnerable_flag = refused;
                victim.last_damage = Some((Damage::fall(), 0));
                game.entities.mobs.push(victim);
                let landed = game.mob_hits_mob(
                    id,
                    if refused { 5.0 } else { 0.0 },
                    Damage::player([0.0; 3]),
                );
                if refused {
                    assert!(!landed);
                }
                let victim = game
                    .entities
                    .mobs
                    .iter_mut()
                    .find(|m| m.core.id == id)
                    .unwrap();
                victim.invulnerable_flag = false;
                victim.invulnerable = 0;
                let before = seen.lock().unwrap().len();
                assert!(game.mob_hits_mob(id, 1000.0, Damage::fall()));
                assert_eq!(
                    seen.lock().unwrap()[before..],
                    [("minecraft:fall".to_owned(), 0, 0, None)],
                );
            }
            // IDs belong to the killing blow, not a lookup of a surviving mob.
            game.entities.mobs.retain(|m| m.core.id != 41);
            let mut victim = Mob::new(73, ty.clone(), Vec3::ZERO, 0.0);
            let mut damage = Damage::of(DamageKind::Arrow);
            damage.attacker = Some(Who::Mob(41));
            victim.last_damage = Some((damage, 0));
            game.mob_die(&victim);
            let mods = vec![
                mod_api::ModEntry::new(
                    "cancel_once",
                    Box::new(CancelOnce(std::sync::atomic::AtomicBool::new(true)))
                        as Box<dyn mod_api::Hooks>,
                ),
                mod_api::ModEntry::new(
                    "cancellation_probe",
                    Box::new(Probe(seen.clone())) as Box<dyn mod_api::Hooks>,
                ),
            ]
            .into();
            mod_platform::testing::with_mods(mods, || {
                let before = seen.lock().unwrap().len();
                game.entities
                    .mobs
                    .push(Mob::new(78, ty.clone(), Vec3::ZERO, 0.0));
                assert!(game.mob_hits_mob(78, 1000.0, Damage::fall()));
                assert_eq!(seen.lock().unwrap().len(), before);
                game.entities.mobs.push(Mob::new(79, ty, Vec3::ZERO, 0.0));
                assert!(game.mob_hits_mob(79, 1000.0, Damage::fall()));
                assert_eq!(seen.lock().unwrap().len(), before + 1);
            });
        });
        assert_eq!(
            *seen.lock().unwrap(),
            [
                ("minecraft:player_attack".into(), 11, 11, Some(2)),
                ("minecraft:fall".into(), 0, 0, None),
                ("minecraft:mob_attack".into(), 41, 41, Some(7)),
                ("minecraft:arrow".into(), 41, 0, Some(7)),
                ("minecraft:fall".into(), 0, 0, None),
                ("minecraft:fall".into(), 0, 0, None),
                ("minecraft:fall".into(), 0, 0, None),
                ("minecraft:arrow".into(), 41, 0, None),
                ("minecraft:fall".into(), 0, 0, None),
            ]
        );
    });
}

use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

pub(in crate::game) struct BlockTool(pub(in crate::game) mod_api::ItemStack);
#[mod_api::__subscriptions]
impl mod_api::Hooks for BlockTool {
    fn loot_drops(
        &self,
        _: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::LootDropsEvent<'_, '_>,
    ) {
        assert!(event.context.damage_source.is_none());
        assert!(event.context.block.is_some());
        assert_eq!(event.context.tool, Some(&self.0));
    }
}
#[test]
#[ignore = "daily"]
fn death_loot_change_preserves_block_tool() {
    crate::game::native_entity_refs::tests::with_game(|game| {
        game.build_registries();
        let mut tool = ItemStack::new("minecraft:diamond_pickaxe", 1);
        tool.damage = 17;
        tool.enchant("minecraft:fortune", 3);
        let expected = tool.try_into_api().unwrap();
        let stone = game
            .pack
            .assets
            .registry
            .default_state("minecraft:stone")
            .unwrap();
        let mods = vec![mod_api::ModEntry::new(
            "block_tool",
            Box::new(BlockTool(expected)),
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            game.native_block_loot([0, 64, 0], stone, None, Some(&tool), None, &mut Vec::new());
        });
    });
}

/// End-to-end death loot score provenance across lethal settlement, removals, `/kill`, `/damage`, falling blocks, creepers, and TNT.
#[test]
#[ignore = "daily"]
fn death_loot_reads_the_direct_damagers_score() {
    use crate::game::commands::Target;
    use crate::game::native_entity_refs::tests::with_game_at;
    use sunrise_core::prepared_test_support::{SERVER_INPUTS, WORLDGEN_INPUTS};
    use sunrise_sim::mobs::{Damage, DamageKind, MobEvent, Species, Who};
    use sunrise_sim::projectiles::{Hit, Projectile, ProjectileKind};
    struct RecordDrops(Arc<Mutex<Vec<(u32, String, i32)>>>);
    #[mod_api::__subscriptions]
    impl mod_api::Hooks for RecordDrops {
        fn loot_drops(
            &self,
            _: &mut dyn mod_api::ServerHost,
            event: &mut mod_api::LootDropsEvent<'_, '_>,
        ) {
            let Some((entity_id, _)) = event.context.entity else {
                return;
            };
            let mut log = self.0.lock().unwrap();
            for stack in event.drops.iter() {
                if let Some(item) = mod_api::__private::item_key_id(stack.item()) {
                    log.push((entity_id, item.to_owned(), stack.count() as i32));
                }
            }
        }
    }
    const DIRECT_SCORE: &str = r#"{"type":"minecraft:entity","pools":[
        {"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:diamond",
         "modifier":{"type":"minecraft:set_count","count":
            {"type":"minecraft:score","target":"direct_attacker","score":"points","fallback":64}}}]}]}"#;
    const DIRECT_ENTITY_SCORES: &str = r#"{"type":"minecraft:entity","pools":[
        {"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:diamond",
         "condition":{"type":"minecraft:entity_scores","entity":"direct_attacker","scores":{"points":3}}}]}]}"#;
    const DIRECT_PRESENT: &str = r#"{"type":"minecraft:entity","pools":[
        {"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:emerald",
         "condition":{"type":"minecraft:entity_scores","entity":"direct_attacker","scores":{}}}]}]}"#;
    const CAUSE_AND_DIRECT: &str = r#"{"type":"minecraft:entity","pools":[
        {"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:gold_ingot",
         "modifier":{"type":"minecraft:set_count","count":
            {"type":"minecraft:score","target":"attacker","score":"points","fallback":64}}}]},
        {"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:diamond",
         "modifier":{"type":"minecraft:set_count","count":
            {"type":"minecraft:score","target":"direct_attacker","score":"points","fallback":64}}}]},
        {"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:stick",
         "condition":{"type":"minecraft:damage_source_properties","predicate":{"is_direct":false}}}]}]}"#;
    const NO_SCORES: &str = r#"{"type":"minecraft:entity","pools":[
        {"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:emerald",
         "modifier":{"type":"minecraft:set_count","count":2}}]}]}"#;
    let root = crate::prepared_test_root::prepared_root(&[WORLDGEN_INPUTS, SERVER_INPUTS]);
    with_game_at(root, |game| {
        game.build_registries();
        game.set_allow_commands(true);
        game.world
            .chunks
            .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
        game.server.next_entity = 1000;
        let files = vec![
            (
                "loot_table/minecraft:test_death_direct_score".to_owned(),
                vec![DIRECT_SCORE.as_bytes().to_vec()],
            ),
            (
                "loot_table/minecraft:test_death_direct_entity_scores".to_owned(),
                vec![DIRECT_ENTITY_SCORES.as_bytes().to_vec()],
            ),
            (
                "loot_table/minecraft:test_death_direct_present".to_owned(),
                vec![DIRECT_PRESENT.as_bytes().to_vec()],
            ),
            (
                "loot_table/minecraft:test_death_cause_and_direct".to_owned(),
                vec![CAUSE_AND_DIRECT.as_bytes().to_vec()],
            ),
            (
                "loot_table/minecraft:test_death_no_scores".to_owned(),
                vec![NO_SCORES.as_bytes().to_vec()],
            ),
        ];
        let loot = Arc::new(
            sunrise_world::loot::LootData::load(
                &game.options.resources,
                &sunrise_world::loot::PackOverlay::new(&files),
                game.res.item_defaults(),
            )
            .unwrap(),
        );
        for id in [
            "minecraft:test_death_direct_score",
            "minecraft:test_death_direct_entity_scores",
            "minecraft:test_death_direct_present",
            "minecraft:test_death_cause_and_direct",
            "minecraft:test_death_no_scores",
        ] {
            assert!(
                loot.has_table(id),
                "overlay loot table failed to load: {id}"
            );
        }
        game.server.server_loot.0.set(Some(loot.clone()));
        assert!(game.run_command("scoreboard objectives add points dummy"));
        assert!(game.run_command("scoreboard objectives add other_obj dummy"));
        let causing = sunrise_sim::save::uuid_text([0, 0, 0, 0x0a]);
        let direct = sunrise_sim::save::uuid_text([0, 0, 0, 0xd1]);
        let boat_holder = sunrise_sim::save::uuid_text([0, 0, 0, 0xb0]);
        let falling_holder = sunrise_sim::save::uuid_text([0, 0, 0, 0xfb]);
        let creeper_holder = sunrise_sim::save::uuid_text([0, 0, 0, 0xc1]);
        let tnt_holder = sunrise_sim::save::uuid_text([0, 0, 0, 0x77]);
        assert!(game.run_command(&format!("scoreboard players set {causing} points 5")));
        assert!(game.run_command(&format!("scoreboard players set {causing} other_obj 99")));
        assert!(game.run_command(&format!("scoreboard players set {direct} points 3")));
        assert!(game.run_command(&format!("scoreboard players set {direct} other_obj 77")));
        assert!(game.run_command(&format!("scoreboard players set {boat_holder} points 7")));
        assert!(game.run_command(&format!("scoreboard players set {falling_holder} points 9")));
        assert!(game.run_command(&format!("scoreboard players set {creeper_holder} points 4")));
        assert!(game.run_command(&format!("scoreboard players set {tnt_holder} points 3")));
        assert!(game.run_command("scoreboard players set unrelated_holder points 42"));
        assert!(game.run_command("scoreboard players set unrelated_holder other_obj 88"));

        // Non-score tables collect nothing from a populated board; score tables collect only what they need.
        assert!(
            game.death_scores_for_roll(
                &loot,
                &["minecraft:test_death_no_scores"],
                &[Some(&direct), Some(&causing)],
            )
            .is_none()
        );
        let targeted = game
            .death_scores_for_roll(
                &loot,
                &["minecraft:test_death_direct_score"],
                &[Some(&direct), Some(&causing)],
            )
            .expect("score table collects needed entries");
        assert!(!targeted.contains_key("unrelated_holder"));
        assert_eq!(targeted[&direct].len(), 1);
        assert_eq!(targeted[&direct]["points"], 3);
        assert!(!targeted[&direct].contains_key("other_obj"));

        let ty = game
            .res
            .mob_types()
            .get("minecraft:zombie")
            .unwrap()
            .clone();
        game.common.persist.uuids.insert(41, [0, 0, 0, 0x0a]);
        game.entities
            .mobs
            .push(Mob::new(41, ty.clone(), Vec3::new(10.0, 64.0, 10.0), 0.0));
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let mods = vec![mod_api::ModEntry::new(
            "record_drops",
            Box::new(RecordDrops(recorded.clone())) as Box<dyn mod_api::Hooks>,
        )]
        .into();
        let rolled_for = |victim_id: u32, item: &str| -> i32 {
            recorded
                .lock()
                .unwrap()
                .iter()
                .filter(|(id, name, _)| *id == victim_id && name == item)
                .map(|(_, _, count)| *count)
                .sum()
        };
        let count_item = |game: &crate::game::ServerGame<'_>, item: &str| -> i32 {
            game.entities
                .dropped
                .iter()
                .filter(|drop| &*drop.stack.item == item)
                .map(|drop| drop.stack.count as i32)
                .sum()
        };
        let spawn_victim = |game: &mut crate::game::ServerGame<'_>,
                            id: u32,
                            at: Vec3,
                            health: f32,
                            table: &str| {
            let mut victim = Mob::new(id, ty.clone(), at, 0.0);
            victim.health = health;
            victim.extra.death_loot_table = Some(table.into());
            game.entities.mobs.push(victim);
        };

        mod_platform::testing::with_mods(mods, || {
            // 1. Normal lethal arrow hit (removed from level before hit settlement) reads arrow score & entity_scores.
            for (victim_id, table, expect_diamonds) in [
                (900, "minecraft:test_death_direct_score", 3),
                (901, "minecraft:test_death_direct_entity_scores", 1),
            ] {
                game.entities.dropped.clear();
                let mut arrow = Projectile::new(
                    ProjectileKind::Arrow {
                        base_damage: 2.0,
                        critical: false,
                        effect: None,
                    },
                    Vec3::new(0.5, 64.0, 0.5),
                    Some(Who::Mob(41)),
                );
                arrow.uuid = Some([0, 0, 0, 0xd1]);
                let arrow_id = game.add_projectile(arrow);
                let arrow = game
                    .entities
                    .projectiles
                    .iter()
                    .find(|shot| shot.core.id == arrow_id)
                    .unwrap()
                    .clone();
                game.entities
                    .projectiles
                    .retain(|shot| shot.core.id != arrow_id);
                spawn_victim(game, victim_id, Vec3::new(0.5, 64.0, 0.5), 2.0, table);
                let mut shot_damage = Damage::of(DamageKind::Arrow).with_direct("minecraft:arrow");
                shot_damage.attacker = Some(Who::Mob(41));
                assert!(game.damage_projectile_with_weapon(
                    &arrow,
                    victim_id,
                    20.0,
                    shot_damage,
                    None
                ));
                assert_eq!(
                    count_item(game, "minecraft:diamond"),
                    expect_diamonds,
                    "{table}"
                );
                assert_eq!(
                    rolled_for(victim_id, "minecraft:diamond"),
                    expect_diamonds,
                    "{table}"
                );
            }

            // 2. Non-score loot table still drops normally with a populated scoreboard.
            game.entities.dropped.clear();
            spawn_victim(
                game,
                902,
                Vec3::new(0.5, 64.0, 0.5),
                2.0,
                "minecraft:test_death_no_scores",
            );
            assert!(game.mob_hits_mob(902, 20.0, Damage::fall()));
            assert_eq!(count_item(game, "minecraft:emerald"), 2);

            // 3. Ownerless wither skull deals entity-free `magic()` and never leaks its skull holder.
            for (victim_id, table, item, expected) in [
                (
                    903,
                    "minecraft:test_death_direct_score",
                    "minecraft:diamond",
                    64,
                ),
                (
                    904,
                    "minecraft:test_death_direct_present",
                    "minecraft:emerald",
                    0,
                ),
            ] {
                game.entities.dropped.clear();
                let mut skull = Projectile::new(
                    ProjectileKind::WitherSkull { dangerous: false },
                    Vec3::new(0.5, 64.0, 0.5),
                    None,
                );
                skull.uuid = Some([0, 0, 0, 0xd1]);
                let skull_id = game.add_projectile(skull);
                let skull = game
                    .entities
                    .projectiles
                    .iter()
                    .find(|shot| shot.core.id == skull_id)
                    .unwrap()
                    .clone();
                spawn_victim(game, victim_id, Vec3::new(0.5, 64.0, 0.5), 2.0, table);
                game.projectile_hit(
                    &skull,
                    Hit::Entity {
                        who: Who::Mob(victim_id),
                        at: Vec3::new(0.5, 64.0, 0.5),
                    },
                )
                .unwrap();
                assert_eq!(
                    rolled_for(victim_id, item),
                    expected,
                    "ownerless wither skull {table}"
                );
            }

            // 4. `/kill` after a non-lethal arrow hit clears prior projectile provenance.
            for (victim_id, table, item, expected) in [
                (
                    905,
                    "minecraft:test_death_direct_score",
                    "minecraft:diamond",
                    64,
                ),
                (
                    906,
                    "minecraft:test_death_direct_present",
                    "minecraft:emerald",
                    0,
                ),
            ] {
                game.entities.dropped.clear();
                let mut arrow = Projectile::new(
                    ProjectileKind::Arrow {
                        base_damage: 2.0,
                        critical: false,
                        effect: None,
                    },
                    Vec3::new(0.5, 64.0, 0.5),
                    Some(Who::Mob(41)),
                );
                arrow.uuid = Some([0, 0, 0, 0xd1]);
                let arrow_id = game.add_projectile(arrow);
                let arrow = game
                    .entities
                    .projectiles
                    .iter()
                    .find(|shot| shot.core.id == arrow_id)
                    .unwrap()
                    .clone();
                spawn_victim(game, victim_id, Vec3::new(0.5, 64.0, 0.5), 20.0, table);
                let mut shot_damage = Damage::of(DamageKind::Arrow).with_direct("minecraft:arrow");
                shot_damage.attacker = Some(Who::Mob(41));
                assert!(game.damage_projectile_with_weapon(
                    &arrow,
                    victim_id,
                    2.0,
                    shot_damage,
                    None
                ));
                assert!(game.kill_target_in_level(Target::Mob(victim_id)));
                assert_eq!(
                    count_item(game, item),
                    expected,
                    "/kill after arrow {table}"
                );
            }

            // 5. `/damage ... by <arrow> from <nonliving>` preserves distinct causing and direct holders.
            game.entities.dropped.clear();
            assert!(game.run_command("summon oak_boat 2.5 64 2.5"));
            let boat_id = game.entities.boats.last().unwrap().core.id;
            game.common.persist.uuids.insert(boat_id, [0, 0, 0, 0xb0]);
            let mut cmd_arrow = Projectile::new(
                ProjectileKind::Arrow {
                    base_damage: 2.0,
                    critical: false,
                    effect: None,
                },
                Vec3::new(2.5, 64.0, 2.5),
                None,
            );
            cmd_arrow.uuid = Some([0, 0, 0, 0xd1]);
            let cmd_arrow_id = game.add_projectile(cmd_arrow);
            spawn_victim(
                game,
                907,
                Vec3::new(2.5, 64.0, 2.5),
                2.0,
                "minecraft:test_death_cause_and_direct",
            );
            assert!(game.hurt_target(
                Target::Mob(907),
                20.0,
                "minecraft:arrow",
                Some(Target::Projectile(cmd_arrow_id)),
                Some(Target::Boat(boat_id)),
                None,
            ));
            assert_eq!(count_item(game, "minecraft:gold_ingot"), 7);
            assert_eq!(count_item(game, "minecraft:diamond"), 3);
            assert_eq!(count_item(game, "minecraft:stick"), 1);

            // 6. Falling-block lethal impact populates both causing and direct holders.
            game.entities.dropped.clear();
            assert!(game.run_command(
                r#"summon falling_block 4.5 64 4.5 {BlockState:{Name:"minecraft:anvil"},HurtEntities:1b,FallHurtAmount:40.0f,FallHurtMax:40}"#
            ));
            let mut falling = game.entities.falling.pop().unwrap();
            falling.fall_distance = 10.0;
            game.common
                .persist
                .uuids
                .insert(falling.core.id, [0, 0, 0, 0xfb]);
            spawn_victim(
                game,
                908,
                Vec3::new(4.5, 64.0, 4.5),
                2.0,
                "minecraft:test_death_cause_and_direct",
            );
            game.falling_block_impact(&mut falling);
            assert_eq!(count_item(game, "minecraft:gold_ingot"), 9);
            assert_eq!(count_item(game, "minecraft:diamond"), 9);
            assert_eq!(count_item(game, "minecraft:stick"), 0);

            // 7. Removed non-charged creeper explosion reconstructs both causing and direct holders.
            game.entities.dropped.clear();
            let creeper_id = 950;
            game.common
                .persist
                .uuids
                .insert(creeper_id, [0, 0, 0, 0xc1]);
            spawn_victim(
                game,
                909,
                Vec3::new(6.5, 64.0, 6.5),
                1.0,
                "minecraft:test_death_cause_and_direct",
            );
            game.handle_mob_events(vec![
                MobEvent::ExplosionSource {
                    mob: creeper_id,
                    charged: false,
                    name: sunrise_game_data::text::Text::literal("Creeper"),
                    in_water: false,
                    kind: "minecraft:creeper".into(),
                },
                MobEvent::Explode([6.5, 64.0, 6.5], 3.0, Species::Creeper, false),
            ])
            .unwrap();
            assert_eq!(rolled_for(909, "minecraft:gold_ingot"), 4);
            assert_eq!(rolled_for(909, "minecraft:diamond"), 4);
            assert_eq!(rolled_for(909, "minecraft:stick"), 0);

            // 8. Discarded PrimedTnt clears its scores before exploding while preserving direct presence.
            game.entities.dropped.clear();
            assert!(game.run_command("summon tnt 8.5 64 8.5 {fuse:1}"));
            let tnt_index = game.entities.tnts.len() - 1;
            let tnt_id = game.entities.tnts[tnt_index].core.id;
            game.common.persist.uuids.insert(tnt_id, [0, 0, 0, 0x77]);
            spawn_victim(
                game,
                910,
                Vec3::new(8.5, 64.0, 8.5),
                1.0,
                "minecraft:test_death_direct_score",
            );
            spawn_victim(
                game,
                911,
                Vec3::new(8.5, 64.0, 8.5),
                1.0,
                "minecraft:test_death_direct_present",
            );
            spawn_victim(
                game,
                912,
                Vec3::new(8.5, 64.0, 8.5),
                1.0,
                "minecraft:test_death_direct_entity_scores",
            );
            game.tick_one_tnt(tnt_index, &[]).unwrap();
            assert!(!game.common.score.board.scores.contains_key(&tnt_holder));
            assert_eq!(rolled_for(910, "minecraft:diamond"), 64);
            assert_eq!(rolled_for(911, "minecraft:emerald"), 1);
            assert_eq!(rolled_for(912, "minecraft:diamond"), 0);
        });
    });
}
