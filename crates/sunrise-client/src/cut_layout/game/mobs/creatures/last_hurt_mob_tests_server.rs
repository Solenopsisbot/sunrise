use mod_api::{EntityRef, LivingRef};
use std::sync::Arc;
use sunrise_core::geometry::Vec3;
use sunrise_gameplay::game::creatures::last_hurt_mob_tests::MOB;
use sunrise_gameplay::game::creatures::last_hurt_mob_tests::MOB_AGE;
use sunrise_gameplay::game::creatures::last_hurt_mob_tests::PIG;
use sunrise_gameplay::game::creatures::last_hurt_mob_tests::PLAYER;
use sunrise_gameplay::game::creatures::last_hurt_mob_tests::PLAYER_AGE;
use sunrise_gameplay::game::creatures::last_hurt_mob_tests::WOLF;
use sunrise_gameplay::game::creatures::last_hurt_mob_tests::add_mob;
use sunrise_gameplay::game::creatures::last_hurt_mob_tests::arrow;
use sunrise_gameplay::game::creatures::last_hurt_mob_tests::living;
use sunrise_gameplay::game::creatures::last_hurt_mob_tests::shoot;
use sunrise_gameplay_common::game::Dim;
use sunrise_level::chunk::Chunk;
use sunrise_sim::mobs::Damage;
use sunrise_sim::mobs::Mob;
use sunrise_sim::mobs::MobEvent;
use sunrise_sim::mobs::Who;
use sunrise_sim::motion::PlayerMotion;
use sunrise_sim::projectiles::ProjectileKind;
use {
    sunrise_gameplay::game::native_entity_refs::tests::bind_local_player,
    sunrise_gameplay::game::native_entity_refs::tests::run_fresh_cases,
    sunrise_gameplay::game::native_entity_refs::tests::with_game,
};

#[test]
#[ignore = "daily"]
fn last_hurt_mob_follows_the_attacking_entity() {
    const CASE: &str = "SUNRISE_LAST_HURT_MOB_CASE";
    if run_fresh_cases(
        "cut_layout::game::server_side::creatures_server::last_hurt_mob_tests::last_hurt_mob_follows_the_attacking_entity",
        CASE,
        &[
            "arrow",
            "wind_charge",
            "melee",
            "spear_order",
            "other_level",
            "wolf",
        ],
    ) {
        return;
    }
    with_game(|game| {
        game.enter_level(Dim::Overworld).unwrap();
        game.options.dedicated = Some(Vec::new());
        game.world
            .chunks
            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        assert!(game.entity_ticking_area()(1, 0));
        game.world.game_time = 6000;
        game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 80.0, 0.5)));
        bind_local_player(game, PLAYER, 123);
        game.player.as_mut().unwrap().health.tick_count = PLAYER_AGE;
        add_mob(game, PIG, "minecraft:pig", 4.0);
        let player = living(game, PLAYER);
        let pig = game.entity(PIG).unwrap();
        assert_eq!(player.entity().tick_count(game), Some(PLAYER_AGE));
        assert_eq!(player.last_hurt_mob(game), None);
        assert_eq!(living(game, PIG).last_hurt_mob(game), None);

        match std::env::var(CASE).unwrap().as_str() {
            "arrow" => {
                game.entities.mobs[0].invulnerable_flag = true;
                let health = game.entities.mobs[0].health;
                shoot(game, Who::Player, arrow());
                assert_eq!(
                    game.entities.mobs[0].health, health,
                    "the pig refused damage"
                );
                assert_eq!(player.last_hurt_mob(game), Some((pig, PLAYER_AGE)));
                game.player.as_mut().unwrap().health.tick_count += 200;
                game.tick_mob_effects();
                assert_eq!(
                    player.last_hurt_mob(game),
                    Some((pig, PLAYER_AGE)),
                    "no expiry"
                );
                game.entities.mobs[0].health = 0.0;
                assert_eq!(
                    player.last_hurt_mob(game),
                    None,
                    "dead targets read as absent immediately"
                );
                game.tick_mob_effects();
                game.entities.mobs[0].health = health;
                assert_eq!(
                    player.last_hurt_mob(game),
                    None,
                    "the player's base tick cleared it"
                );
                let stale = LivingRef::new(EntityRef::new(player.entity().epoch(), 111));
                assert_eq!(stale.last_hurt_mob(game), None);
            }
            "wind_charge" => {
                add_mob(game, MOB, "minecraft:breeze", 2.0);
                game.entities.mobs[1].age = MOB_AGE;
                game.entities.mobs[0].invulnerable_flag = true;
                let health = game.entities.mobs[0].health;
                shoot(game, Who::Mob(MOB), ProjectileKind::BreezeWindCharge);
                let breeze = living(game, MOB);
                assert_eq!(
                    game.entities.mobs[0].health, health,
                    "the pig refused damage"
                );
                assert_eq!(breeze.entity().tick_count(game), Some(MOB_AGE as i32));
                assert_eq!(breeze.last_hurt_mob(game), Some((pig, MOB_AGE as i32)));
                assert_eq!(
                    player.last_hurt_mob(game),
                    None,
                    "the shooter was the breeze"
                );
                game.entities.mobs[0].health = 0.0;
                assert_eq!(breeze.last_hurt_mob(game), None);
                game.tick_creature_entities().unwrap();
                let breeze = game
                    .entities
                    .mobs
                    .iter()
                    .find(|m| m.core.id == MOB)
                    .unwrap();
                assert_eq!(breeze.last_hurt_mob, None, "the mob's base tick cleared it");
            }
            "melee" => {
                game.entities.mobs[0].invulnerable_flag = true;
                game.server.attack_ticks = 20;
                game.attack_mob(0);
                assert_eq!(
                    player.last_hurt_mob(game),
                    None,
                    "a refused hit cannot set it"
                );
                game.entities.mobs[0].invulnerable_flag = false;
                game.server.attack_ticks = 20;
                game.attack_mob(0);
                assert_eq!(player.last_hurt_mob(game), Some((pig, PLAYER_AGE)));

                add_mob(game, MOB, "minecraft:zombie", 3.0);
                game.entities.mobs[1].age = MOB_AGE;
                let zombie = living(game, MOB);
                let swing = MobEvent::AttackMob {
                    target: PIG,
                    amount: 1.0,
                    source: Damage::mob(MOB, [3.0, 80.0, 0.5]),
                    remember_target: true,
                };
                game.entities.mobs[0].invulnerable_flag = true;
                game.handle_mob_events(vec![swing.clone()]).unwrap();
                assert_eq!(zombie.last_hurt_mob(game), None);
                game.entities.mobs[0].invulnerable_flag = false;
                game.entities.mobs[0].invulnerable = 0;
                game.handle_mob_events(vec![swing]).unwrap();
                assert_eq!(zombie.last_hurt_mob(game), Some((pig, MOB_AGE as i32)));
            }
            "spear_order" => {
                add_mob(game, MOB, "minecraft:zombie", 3.0);
                game.entities.mobs[1].age = MOB_AGE;
                let zombie = living(game, MOB);
                let stab = |target, contact, attempted_damage, otherwise_affected| {
                    vec![MobEvent::StabMemory {
                        attacker: MOB,
                        target,
                        contact,
                        attempted_damage,
                        otherwise_affected,
                    }]
                };
                // The pig was the second contact; the player's row, the first contact, is
                // delivered after it with that player's actions and must not overwrite it.
                game.handle_mob_events(stab(Who::Mob(PIG), 1, false, true))
                    .unwrap();
                game.handle_mob_events(stab(Who::Player, 0, false, true))
                    .unwrap();
                assert_eq!(zombie.last_hurt_mob(game), Some((pig, MOB_AGE as i32)));
                // A later contact whose only effect was a refused hurt writes nothing.
                game.server.combat.0.hit_landed = false;
                game.handle_mob_events(stab(Who::Player, 2, true, false))
                    .unwrap();
                assert_eq!(zombie.last_hurt_mob(game), Some((pig, MOB_AGE as i32)));
                // A later contact that pushed the player is the last one.
                game.handle_mob_events(stab(Who::Player, 2, false, true))
                    .unwrap();
                assert_eq!(
                    zombie.last_hurt_mob(game),
                    Some((player.entity(), MOB_AGE as i32))
                );
            }
            "other_level" => {
                game.server.attack_ticks = 20;
                game.attack_mob(0);
                assert_eq!(player.last_hurt_mob(game), Some((pig, PLAYER_AGE)));
                game.enter_level(Dim::Nether).unwrap();
                game.tick_mob_effects();
                assert_eq!(
                    game.player.as_ref().unwrap().health.last_hurt_mob,
                    Some((PIG, PLAYER_AGE)),
                    "the pig is alive in the level the player left"
                );
                game.enter_level(Dim::Overworld).unwrap();
                assert_eq!(player.last_hurt_mob(game), Some((pig, PLAYER_AGE)));
            }
            "wolf" => {
                add_mob(game, WOLF, "minecraft:wolf", 1.5);
                let owner = game.acting_uuid();
                let wolf = &mut game.entities.mobs[1];
                sunrise_sim::mobs::tame::set_tame(wolf, true);
                wolf.extra.owner = Some(owner);
                wolf.no_ai = false;
                game.tick_creature_entities().unwrap();
                assert!(
                    game.entities
                        .mobs
                        .iter()
                        .find(|m| m.core.id == WOLF)
                        .unwrap()
                        .ai
                        .target
                        .is_none()
                );
                shoot(game, Who::Player, arrow());
                for _ in 0..2 {
                    game.tick_creature_entities().unwrap();
                }
                let wolf = game
                    .entities
                    .mobs
                    .iter()
                    .find(|m| m.core.id == WOLF)
                    .unwrap();
                assert_eq!(wolf.ai.target, Some(Who::Mob(PIG)));
            }
            case => panic!("unexpected fixture case {case}"),
        }
    });
}

use sunrise_gameplay_common::game::creatures::ModGameExt1 as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;

/// A later mob reads the record the attacker set in its own turn: the borrowed pass settles a
/// landed hit (and `setLastHurtMob` with it) before the next mob ticks, and a refused hit leaves
/// the previous record alone.
const SAME_PASS_ZOMBIE: u32 = 81;
const SAME_PASS_PIG: u32 = 82;
const SAME_PASS_OBSERVER: u32 = 83;
const SAME_PASS_OLD_TARGET: u32 = 84;

struct SamePassProbe {
    attacker: u32,
    observer: u32,
    seen: std::sync::Arc<std::sync::Mutex<Vec<Option<(u32, i32)>>>>,
}

#[mod_api::__subscriptions]
impl mod_api::Hooks for SamePassProbe {
    fn entity_tick_pre(
        &self,
        host: mod_api::HostSide<'_>,
        event: &mut mod_api::EntityTickPreEvent<'_>,
    ) -> mod_api::Flow {
        if let mod_api::HostSide::Server(host) = host
            && event.entity == self.observer
        {
            let record = host
                .entity(self.attacker)
                .and_then(|entity| host.living(entity))
                .and_then(|living| living.last_hurt_mob(host))
                .map(|(target, tick)| (target.id(), tick));
            self.seen.lock().unwrap().push(record);
        }
        mod_api::Flow::Continue
    }
}

fn push_same_pass_mob(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    id: u32,
    kind: &str,
    x: f64,
    ai: bool,
) {
    let kind = game.res.mob_types().get(kind).unwrap().clone();
    let mut mob = Mob::new(id, kind, Vec3::new(x, 80.0, 0.5), 0.0);
    mob.no_ai = !ai;
    mob.no_gravity = true;
    mob.ground.on_ground = true;
    game.entities.mobs.push(mob);
}

fn run_same_pass_case(
    refused: bool,
    previous: Option<u32>,
) -> (Option<(u32, i32)>, Option<(u32, i32)>) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "same-pass-last-hurt",
        Box::new(SamePassProbe {
            attacker: SAME_PASS_ZOMBIE,
            observer: SAME_PASS_OBSERVER,
            seen: seen.clone(),
        }),
    )]
    .into();
    let mut observed = None;
    let mut recorded = None;
    mod_platform::testing::with_mods(mods, || {
        with_game(|game| {
            game.enter_level(Dim::Overworld).unwrap();
            game.options.dedicated = Some(Vec::new());
            game.world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            assert!(game.entity_ticking_area()(1, 0));
            game.world.game_time = 6000;
            // The attacker, its victim, the observer that runs after both, and a live body the
            // refused hit must keep remembering.
            push_same_pass_mob(game, SAME_PASS_ZOMBIE, "minecraft:zombie", 1.0, true);
            push_same_pass_mob(game, SAME_PASS_PIG, "minecraft:pig", 2.0, false);
            push_same_pass_mob(game, SAME_PASS_OLD_TARGET, "minecraft:pig", 10.0, false);
            push_same_pass_mob(game, SAME_PASS_OBSERVER, "minecraft:pig", 3.0, false);
            let zombie = game
                .entities
                .mobs
                .iter_mut()
                .find(|mob| mob.core.id == SAME_PASS_ZOMBIE)
                .unwrap();
            zombie.ai.target = Some(Who::Mob(SAME_PASS_PIG));
            zombie.last_hurt_mob = previous.map(|id| (id, 7));
            game.entities
                .mobs
                .iter_mut()
                .find(|mob| mob.core.id == SAME_PASS_PIG)
                .unwrap()
                .invulnerable_flag = refused;

            game.tick_creature_entities().unwrap();
            observed = seen.lock().unwrap().first().copied().flatten();
            recorded = game
                .entities
                .mobs
                .iter()
                .find(|mob| mob.core.id == SAME_PASS_ZOMBIE)
                .unwrap()
                .last_hurt_mob;
        });
    });
    (observed, recorded)
}

#[test]
#[ignore = "daily"]
fn a_later_mob_sees_the_target_the_attacker_hit_in_the_same_pass() {
    let (observed, recorded) = run_same_pass_case(false, None);
    assert_eq!(
        observed.map(|(id, _)| id),
        Some(SAME_PASS_PIG),
        "the observer's goal read the target in the attacker's own turn"
    );
    assert_eq!(recorded.map(|(id, _)| id), Some(SAME_PASS_PIG));
    assert_eq!(
        observed.map(|(_, tick)| tick),
        recorded.map(|(_, tick)| tick),
        "the observer read the timestamp the attacker wrote"
    );
}

#[test]
#[ignore = "daily"]
fn a_refused_hit_leaves_the_previous_target_in_the_same_pass() {
    let (observed, recorded) = run_same_pass_case(true, Some(SAME_PASS_OLD_TARGET));
    assert_eq!(
        observed,
        Some((SAME_PASS_OLD_TARGET, 7)),
        "a refused hit leaves the previous record for the later goal"
    );
    assert_eq!(recorded, Some((SAME_PASS_OLD_TARGET, 7)));
}
