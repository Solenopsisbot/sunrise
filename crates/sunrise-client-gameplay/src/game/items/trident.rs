#[cfg(test)]
pub(in crate::game) mod tests {
    use crate::game::client_side::trident_client::remote_tick;
    use sunrise_core::geometry::{Aabb, Vec3};
    use sunrise_sim::thrown_trident::ThrownTrident;
    use sunrise_sim::{mobs::Who, projectiles::ProjectileWorld};

    struct Air;
    impl ProjectileWorld for Air {
        fn clip(&self, _: Vec3, _: Vec3) -> Option<(Vec3, [i32; 3], [i32; 3])> {
            None
        }
        fn in_water(&self, _: Aabb) -> bool {
            false
        }
        fn targets(&self) -> &[(Who, Aabb)] {
            &[]
        }
    }

    #[test]
    fn remote_trident_waits_for_a_non_self_move_to_leave_its_block() {
        let mut trident = ThrownTrident::remote(1, Vec3::new(0.5, 100.0, 0.5), 0.0, 0.0);
        trident.in_ground = true;
        trident.core.velocity = Vec3::new(1.0, -2.0, 3.0);
        remote_tick(&mut trident, &Air, None);
        assert!(trident.in_ground);
        assert_eq!(trident.core.velocity, Vec3::new(1.0, -2.0, 3.0));
    }

    #[test]
    fn remote_critical_trident_emits_crit_trail_while_flying_and_on_impact_tick() {
        struct Wall;
        impl ProjectileWorld for Wall {
            fn clip(&self, from: Vec3, _: Vec3) -> Option<(Vec3, [i32; 3], [i32; 3])> {
                Some((from, [0, 100, 0], [0, 1, 0]))
            }
            fn in_water(&self, _: Aabb) -> bool {
                false
            }
            fn targets(&self) -> &[(Who, Aabb)] {
                &[]
            }
        }

        let mut flying = ThrownTrident::remote(2, Vec3::new(1.0, 100.0, 2.0), 0.0, 0.0);
        flying.critical = true;
        flying.core.velocity = Vec3::new(0.4, 0.2, -0.4);
        assert_eq!(
            remote_tick(&mut flying, &Air, None),
            Some((Vec3::new(1.0, 100.0, 2.0), Vec3::new(0.4, 0.2, -0.4)))
        );

        // Impact tick emits crit before clearing the flag; next in-ground tick emits nothing.
        assert!(remote_tick(&mut flying, &Wall, None).is_some());
        assert!(!flying.critical);
        assert!(flying.in_ground);
        assert_eq!(remote_tick(&mut flying, &Air, None), None);

        // Stuck in-ground with crit still set emits nothing; Loyalty return (no_physics) emits crit.
        flying.critical = true;
        assert_eq!(remote_tick(&mut flying, &Air, None), None);
        flying.loyalty = 1;
        flying.dealt_damage = true;
        assert!(remote_tick(&mut flying, &Air, Some(Vec3::new(10.0, 102.0, 2.0))).is_some());
    }
}
