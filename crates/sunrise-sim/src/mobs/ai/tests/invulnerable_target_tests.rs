use super::*;
use crate::mobs::world::with_prepared_test_world;

/// `Mob.getTarget` answers with none while its target is invulnerable, and nothing takes one as its target.
/// The target already taken is not forgotten: it counts again when it can be hurt.
#[test]
#[ignore = "daily"]
fn a_mob_that_cant_be_hurt_is_no_target() {
    let mob = |id: u32, species: Species| {
        let mut kind = (*crate::mobs::sensor_scan_tests::kind()).clone();
        kind.species = species;
        let m = Mob::new(std::sync::Arc::new(kind), 0.0);
        let base = crate::mobs::living::test_base(&m, id, Vec3::ZERO);
        let synced = MobSyncedWork::for_mob(&m, None);
        (m, base, synced)
    };
    let (mut hunter, ..) = mob(1, Species::Zombie);
    hunter.ai.target = Some(Who::Mob(2));
    for invulnerable in [false, true, false] {
        let (prey, mut base, synced) = mob(2, Species::Villager);
        base.flags.set(BaseFlags::INVULNERABLE, invulnerable);
        let seen = prey.seen(
            &base,
            synced.read(),
            &crate::mobs::EmptyRides,
            None,
            &crate::items::Items::empty(),
        );
        assert_eq!(seen.seen_as_enemy(), !invulnerable);
        with_prepared_test_world(&[seen], |w, _| {
            assert_eq!(hunter.target_info(w).is_some(), !invulnerable);
        });
    }
}
