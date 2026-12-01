#![cfg(test)]

#[cfg(test)]
mod tests {
    use mod_api::Hand;
    use sunrise_core::geometry::Vec3;
    use sunrise_gameplay::game::native_entity_refs::tests::with_resident_game;
    use sunrise_gameplay_common::game::held_items::HeldItemsGameExt1;
    use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1;
    use sunrise_gameplay_common::game::native_living_blocking::NativeLivingBlockingGameExt1;
    use sunrise_items::items::ItemStack;
    use sunrise_sim::mobs::Mob;

    /// A raised shield blocks after vanilla's 5-tick delay (`block_delay_seconds` 0.25), in
    /// either hand, for the player as the damage path sees it and for a mob; a bow in use, an
    /// unraised shield and a lowered one don't.
    #[test]
    #[ignore = "daily"]
    fn a_raised_shield_blocks_after_its_delay_for_a_player_and_a_mob() {
        use sunrise_items::equipment::OFFHAND;
        with_resident_game(|game| {
            sunrise_gameplay::game::native_entity_refs::tests::resolve_parts(game).unwrap();
            game.player = Some(sunrise_sim::motion::PlayerMotion::new(
                game.motion,
                Vec3::ZERO,
            ));
            sunrise_gameplay::game::native_entity_refs::tests::bind_local_player(game, 20, 123);
            game.server_set_acting_use(true);
            let player = game.living(game.entity(20).unwrap()).unwrap();
            let shield = ItemStack::new("minecraft:shield", 1);
            let delay = game.blocks_attacks(&shield).unwrap().delay_seconds;
            assert_eq!(delay, 0.25, "vanilla's shield");

            for hand in [Hand::Main, Hand::Off] {
                game.selected = 0;
                (game.inventory[0], game.offhand) = match hand {
                    Hand::Main => (Some(shield.clone()), None),
                    Hand::Off => (None, Some(shield.clone())),
                };
                assert_eq!(game.living_is_blocking(player), Some(false), "not raised");
                assert!(game.living_start_using_item(player, hand));
                for tick in 0..5 {
                    assert_eq!(
                        game.living_is_blocking(player),
                        Some(false),
                        "{hand:?} {tick}"
                    );
                    game.tick_using_server();
                }
                assert_eq!(game.living_is_blocking(player), Some(true), "{hand:?}");
                let hit = game.player_blocking(None, "minecraft:mob_attack", false);
                assert!(hit.is_some(), "the damage path blocks too");
                assert!(game.living_release_using_item(player));
                assert_eq!(game.living_is_blocking(player), Some(false), "lowered");
            }
            game.offhand = Some(ItemStack::new("minecraft:bow", 1));
            assert!(game.living_start_using_item(player, Hand::Off));
            for _ in 0..10 {
                game.tick_using_server();
            }
            assert_eq!(
                game.living_is_blocking(player),
                Some(false),
                "a bow blocks nothing"
            );

            let kind = game
                .res
                .mob_types()
                .get("minecraft:zombie")
                .unwrap()
                .clone();
            game.entities.mobs.push(Mob::new(12, kind, Vec3::ZERO, 0.0));
            let zombie = game.living(game.entity(12).unwrap()).unwrap();
            let mob = game.entities.mobs.len() - 1;
            game.entities.mobs[mob]
                .extra
                .set_slot_stack(OFFHAND, Some(shield));
            assert_eq!(game.living_is_blocking(zombie), Some(false));
            assert!(game.living_start_using_item(zombie, Hand::Off));
            game.entities.mobs[mob].extra.using_item = 5;
            assert_eq!(
                game.living_is_blocking(zombie),
                Some(false),
                "4 ticks of use"
            );
            game.entities.mobs[mob].extra.using_item = 6;
            assert_eq!(
                game.living_is_blocking(zombie),
                Some(true),
                "5 ticks of use"
            );
            assert!(game.living_release_using_item(zombie));
            assert_eq!(game.living_is_blocking(zombie), Some(false));
        });
    }

    /// A raised shield, raised once for a player at the origin facing +z.
    fn raised_shield(game: &mut sunrise_gameplay::game::ServerGame<'_>) -> mod_api::LivingRef {
        use sunrise_core::geometry::Vec3;
        use sunrise_gameplay::game::native_entity_refs::tests::{bind_local_player, resolve_parts};
        use sunrise_items::items::ItemStack;
        use sunrise_sim::motion::PlayerMotion;

        resolve_parts(game).unwrap();
        game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO));
        bind_local_player(game, 20, 123);
        game.server_set_acting_use(true);
        let player = game.living(game.entity(20).unwrap()).unwrap();
        game.selected = 0;
        game.inventory[0] = None;
        game.offhand = Some(ItemStack::new("minecraft:shield", 1));
        assert!(game.living_start_using_item(player, Hand::Off));
        for _ in 0..5 {
            game.tick_using_server();
        }
        assert_eq!(game.living_is_blocking(player), Some(true));
        player
    }

    /// `BlocksAttacks.resolveBlockedDamage` ahead of the hit: a 10-damage melee hit from +z
    /// (yaw 0 faces +z) is stopped whole and wears `ItemDamageFunction`'s 1 + 1 × 10 off the
    /// shield; 2 damage is stopped whole but stays below its threshold of 3; a hit from behind
    /// or with no source position is stopped not at all, as is a lowered shield's.
    #[test]
    #[ignore = "daily"]
    fn resolve_blocked_damage_is_the_hit_s_own_resolution() {
        use mod_api::BlockedHit;
        with_resident_game(|game| {
            let player = raised_shield(game);
            let front = Some([0.0, 0.0, 3.0]);
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, front),
                Some(BlockedHit {
                    blocked: 10.0,
                    damage: 0.0,
                    shield_damage: 11,
                })
            );
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:mob_attack", 2.0, None, front),
                Some(BlockedHit {
                    blocked: 2.0,
                    damage: 0.0,
                    shield_damage: 0,
                })
            );
            let behind = Some([0.0, 0.0, -3.0]);
            let nothing = Some(BlockedHit {
                blocked: 0.0,
                damage: 10.0,
                shield_damage: 0,
            });
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, behind),
                nothing,
                "a hit from behind"
            );
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, None),
                nothing,
                "a source with no position"
            );
            assert_eq!(game.offhand.as_ref().unwrap().damage, 0, "a read only");
            assert!(game.living_release_using_item(player));
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, front),
                None,
                "a lowered shield"
            );
        });
    }

    /// `BlocksAttacks.hurtBlockingItem`: the cost `resolve_blocked_damage` predicted is the one
    /// the item pays, once, and the same one the hit itself wears off it — the player lost no
    /// health to the 10 it stopped.
    #[test]
    #[ignore = "daily"]
    fn hurt_blocking_item_charges_the_predicted_wear_once() {
        use sunrise_core::geometry::Vec3;
        use sunrise_sim::mobs::Mob;
        with_resident_game(|game| {
            let player = raised_shield(game);
            let front = Some([0.0, 0.0, 3.0]);
            let predicted = player
                .resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, front)
                .unwrap();
            assert_eq!(predicted.shield_damage, 11);
            let health = player.health(game).unwrap();
            assert!(player.hurt_blocking_item(game, predicted.blocked, predicted.shield_damage));
            assert_eq!(game.offhand.as_ref().unwrap().damage, 11);
            assert_eq!(player.health(game), Some(health), "a wear deals no damage");

            // The hit's own `applyItemBlocking` wears the same amount.
            let kind = game
                .res
                .mob_types()
                .get("minecraft:zombie")
                .unwrap()
                .clone();
            game.entities
                .mobs
                .push(Mob::new(12, kind, Vec3::new(0.0, 0.0, 3.0), 0.0));
            let zombie = game.entity(12).unwrap();
            assert_eq!(
                player
                    .entity()
                    .hurt(game, "minecraft:mob_attack", 10.0, Some(zombie), None),
                Some(true)
            );
            assert_eq!(game.offhand.as_ref().unwrap().damage, 22);
            assert_eq!(player.health(game), Some(health), "the shield took it all");
        });
    }
}
