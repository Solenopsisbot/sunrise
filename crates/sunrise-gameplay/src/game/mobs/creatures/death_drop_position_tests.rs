//! Where a dying mob's drops appear: `spawnAtLocation` and `ExperienceOrb.award(position())`, both at its feet.
use super::*;
use crate::game::native_entity_refs::tests::with_game;
use sunrise_sim::store::{
    base::{DEFAULT_MAX_AIR, EntityBase},
    cold::ColdBase,
};

const TABLE: &str =
    r#"{"pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:diamond"}]}]}"#;

/// The loot table drop, the equipment drop and the experience orbs of a player kill all start at the mob's `y`.
#[test]
#[ignore = "daily"]
fn death_drops_and_experience_start_at_the_mobs_feet() {
    // Install is idempotent and a test binary outside `deps/` needs it explicitly.
    mod_platform::__private::test_platform::install();
    let files = vec![(
        "loot_table/minecraft:entities/zombie".to_owned(),
        vec![TABLE.as_bytes().to_vec()],
    )];

    with_game(|game| {
        game.with_turn(|game, lp| {
            super::vehicle_loot_tests::install_loot(game, &files);
            let zombie = game
                .res
                .mob_types()
                .get("minecraft:zombie")
                .unwrap()
                .clone();
            let mut victim = Mob::new(zombie, 0.0);
            victim.last_damage = Some(sunrise_sim::health::CommittedBlow::synthetic(
                sunrise_sim::mobs::Damage::fall(),
                0,
            ));
            victim.ai.last_hurt_by_player = 100;
            victim
                .extra
                .set_main_hand_stack(Some(ItemStack::new("minecraft:stick", 1)));
            // A preserved slot always drops and adds no experience.
            victim.extra.drop_chances = Some(Box::new([2.0; 8]));
            let feet = Vec3::new(4.5, 200.0, 0.5);
            let base = EntityBase::new(
                mod_api::EntityId::new(70).unwrap(),
                victim.kind.type_key,
                [0, 0, 0, 70],
                feet,
                DEFAULT_MAX_AIR,
            );
            let key = game.admit_new_mob(lp, base, ColdBase::new(), victim);
            let body = lp.common.lv.bodies.mobs.get(key).unwrap().clone();
            let base = lp.common.lv.store.base(key).copied().unwrap();
            let synced =
                crate::game::server_side::creatures_server::borrowed_tick::lend_mob_synced(
                    &lp.common.lv.store,
                    key,
                )
                .unwrap();
            game.mob_die(lp, &body, &base, synced.read());

            let position = |key| lp.common.lv.store.base(key).unwrap().position();
            let mut items: Vec<(String, Vec3)> = lp
                .common
                .lv
                .bodies
                .items
                .iter()
                .map(|(key, item)| (item.stack.item.to_string(), position(key)))
                .collect();
            items.sort_by(|a, b| a.0.cmp(&b.0));
            assert_eq!(
                items,
                [
                    ("minecraft:diamond".to_owned(), feet),
                    ("minecraft:stick".to_owned(), feet),
                ]
            );
            let mut experience = 0;
            for (key, orb) in lp.common.lv.bodies.orbs.iter() {
                assert_eq!(position(key), feet, "an experience orb");
                experience += i64::from(orb.value) * i64::from(orb.count);
            }
            assert_eq!(experience, 5, "an adult zombie's experience");
        })
    });
}
