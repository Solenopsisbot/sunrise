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

    /// Boot a server game from `prepared_test_root` with ticking origin columns.
    fn with_prepared_resident_game(test: impl FnOnce(&mut sunrise_gameplay::game::ServerGame<'_>)) {
        let root = crate::prepared_test_root::prepared_root(&[]);
        sunrise_gameplay::game::native_entity_refs::tests::with_game_at(root, |game| {
            sunrise_gameplay::game::native_entity_refs::tests::prepare_entity_ticking_neighborhood(
                game,
                sunrise_core::position::ChunkPos::new(0, 0),
            );
            test(game);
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

    /// Preview mirrors `applyItemBlocking` + `resolveBlockedDamage` and distinguishes skipped hits from zero reduction.
    #[test]
    #[ignore = "daily"]
    fn resolve_blocked_damage_is_the_hit_s_own_resolution() {
        use mod_api::BlockedHit;
        with_prepared_resident_game(|game| {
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
                "a hit from behind reaches hurtBlockingItem with zero reduction"
            );
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, None),
                nothing,
                "a source with no position reaches hurtBlockingItem with zero reduction"
            );
            // Nonpositive, non-finite, and bypassed hits skip the item before wear.
            for damage in [0.0, -4.0, f32::NAN, f32::INFINITY] {
                assert_eq!(
                    player.resolve_blocked_damage(
                        game,
                        "minecraft:mob_attack",
                        damage,
                        None,
                        front
                    ),
                    None,
                    "nonpositive or non-finite damage {damage}"
                );
            }
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:out_of_world", 10.0, None, front),
                None,
                "a bypassed damage type skips the item"
            );
            // Custom item that wears even at zero reduction separates skipped hits from reached zero-reduction hits.
            let mut custom = ItemStack::new("minecraft:shield", 1);
            let component = serde_json::json!({
                "block_delay_seconds": 0.0,
                "damage_reductions": [{"horizontal_blocking_angle": 90.0, "base": 0.0, "factor": 1.0}],
                "item_damage": {"threshold": 0.0, "base": 1.0, "factor": 0.0},
                "bypassed_by": "#minecraft:bypasses_shield",
            });
            custom.data_mut().set_other(
                "minecraft:blocks_attacks",
                Some(sunrise_game_data::scoreboard::json_to_tag(&component)),
            );
            game.offhand = Some(custom);
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, behind),
                Some(BlockedHit {
                    blocked: 0.0,
                    damage: 10.0,
                    shield_damage: 1,
                }),
                "reached hit from behind still predicts component wear"
            );
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:out_of_world", 10.0, None, front),
                None,
                "bypassed hit never predicts wear"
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

    /// `BlocksAttacks.hurtBlockingItem` applies explicit wear, zero wear, negative-sentinel recompute, break, and matches live full-block hurt.
    #[test]
    #[ignore = "daily"]
    fn hurt_blocking_item_charges_the_predicted_wear_once() {
        use sunrise_core::geometry::Vec3;
        use sunrise_sim::mobs::Mob;
        with_prepared_resident_game(|game| {
            let player = raised_shield(game);
            let front = Some([0.0, 0.0, 3.0]);
            let predicted = player
                .resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, front)
                .unwrap();
            assert_eq!(predicted.shield_damage, 11);
            let health = player.health(game).unwrap();
            assert!(player.hurt_blocking_item(game, predicted.blocked, predicted.shield_damage));
            assert_eq!(game.offhand.as_ref().unwrap().damage, 11);
            assert_eq!(game.stats.get("used", "minecraft:shield"), 1);
            assert_eq!(player.health(game), Some(health), "a wear deals no damage");

            // Zero `shield_damage` counts `ITEM_USED` without recomputing `ItemDamageFunction`.
            assert!(player.hurt_blocking_item(game, 10.0, 0));
            assert_eq!(game.offhand.as_ref().unwrap().damage, 11);
            assert_eq!(game.stats.get("used", "minecraft:shield"), 2);

            // Negative `shield_damage` recomputes `ItemDamageFunction` from `blocked`.
            assert!(player.hurt_blocking_item(game, 10.0, -1));
            assert_eq!(game.offhand.as_ref().unwrap().damage, 22);
            assert_eq!(game.stats.get("used", "minecraft:shield"), 3);

            // The hit's own `applyItemBlocking` wears the same amount and returns `false` on a full block.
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
                Some(false)
            );
            assert_eq!(game.offhand.as_ref().unwrap().damage, 33);
            assert_eq!(player.health(game), Some(health), "the shield took it all");

            // Breaking the raised shield clears active use and empties the hand.
            let max_damage = game.res.items().get("minecraft:shield").unwrap().max_damage;
            game.offhand.as_mut().unwrap().damage = max_damage - 1;
            assert!(player.hurt_blocking_item(game, 1.0, 1));
            assert!(game.offhand.is_none());
            assert_eq!(game.living_is_blocking(player), Some(false));
        });
    }

    /// Preview and wear use the same authoritative yaw as live blocking for both a rotated local player and an inactive LAN guest.
    #[test]
    #[ignore = "daily"]
    fn resolve_and_wear_match_yaw_for_rotated_local_player_and_lan_guest() {
        use mod_api::BlockedHit;
        use std::sync::{
            Arc,
            atomic::{AtomicI32, AtomicUsize},
        };
        use sunrise_protocol::packets::configuration::ClientInformation;
        use sunrise_sim::lan::{Joined, NetConfig, PlayerSender, guest::Guest, hub::HubConfig};
        with_prepared_resident_game(|game| {
            let player = raised_shield(game);
            // Turn the local player to face -z (yaw 180) with no backing guest record.
            game.yaw = 180.0;
            let pos_z = Some([0.0, 0.0, 3.0]);
            let neg_z = Some([0.0, 0.0, -3.0]);
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, pos_z),
                Some(BlockedHit {
                    blocked: 0.0,
                    damage: 10.0,
                    shield_damage: 0,
                }),
                "+z is behind a local player facing yaw 180"
            );
            assert_eq!(
                player.resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, neg_z),
                Some(BlockedHit {
                    blocked: 10.0,
                    damage: 0.0,
                    shield_damage: 11,
                }),
                "-z is in front of a local player facing yaw 180"
            );

            // Verify live hurt matches the rotated local player's preview on -z.
            let kind = game
                .res
                .mob_types()
                .get("minecraft:zombie")
                .unwrap()
                .clone();
            game.entities
                .mobs
                .push(Mob::new(30, kind, Vec3::new(0.0, 0.0, -3.0), 0.0));
            let front_zombie = game.entity(30).unwrap();
            let health = player.health(game).unwrap();
            assert_eq!(
                player
                    .entity()
                    .hurt(game, "minecraft:mob_attack", 10.0, Some(front_zombie), None),
                Some(false)
            );
            assert_eq!(player.health(game), Some(health));
            assert_eq!(game.offhand.as_ref().unwrap().damage, 11);

            // Add an inactive LAN guest facing -x (`yaw = 90.0`) with divergent `head_yaw = 0.0`.
            game.lan_host(
                sunrise_gameplay::game::server_side::lan::LanSettings {
                    port: 0,
                    guest_commands: false,
                    force_game_mode: false,
                },
                NetConfig {
                    listen: false,
                    announce: false,
                    ..NetConfig::lan(0, String::new(), 2)
                },
                HubConfig {
                    default_game_mode: 0,
                    guest_commands: false,
                    force_game_mode: false,
                    hardcore: false,
                    view_distance: 2,
                    simulation_distance: 2,
                    dimension: game.dim.id().to_owned(),
                    allow_flight: true,
                    seed: 0,
                    max_players: 2,
                    integrated: true,
                    levels: game.server.level_shapes.clone(),
                    level_seeds: game.server.levels.0.runtime.seeds(),
                },
            )
            .unwrap();
            let (tx, _rx) = std::sync::mpsc::channel();
            let mut guest_record = Guest::new(
                Joined {
                    conn: 42,
                    uuid: 4242,
                    name: "shield_guest".into(),
                    properties: Vec::new(),
                    info: ClientInformation::new(8),
                    brand: String::new(),
                    sender: PlayerSender::new(tx, Arc::new(AtomicUsize::new(0))),
                    latency: Arc::new(AtomicI32::new(0)),
                    address: "127.0.0.1:1".parse().unwrap(),
                    expected: false,
                },
                42,
                [0.0, 0.0, 0.0],
                10,
            );
            guest_record.placed = true;
            guest_record.yaw = 90.0;
            guest_record.head_yaw = 0.0;
            game.server
                .lan
                .as_mut()
                .unwrap()
                .hub
                .guests
                .push(guest_record);
            game.reset_entity_residency();
            game.as_guest(42, |game| {
                game.selected = 0;
                game.inventory[0] = None;
                game.offhand = Some(ItemStack::new("minecraft:shield", 1));
            })
            .unwrap();
            let guest = game.living(game.entity(42).unwrap()).unwrap();
            assert!(game.living_start_using_item(guest, Hand::Off));
            game.as_guest(42, |game| {
                for _ in 0..5 {
                    game.tick_using_server();
                }
            })
            .unwrap();
            assert_eq!(game.living_is_blocking(guest), Some(true));

            // Keep `head_yaw` divergent from `yaw` to prove preview uses `Guest.yaw` like `turns_server`.
            game.server.lan.as_mut().unwrap().hub.update_guest(42, |g| {
                g.yaw = 90.0;
                g.head_yaw = 0.0;
            });
            let neg_x = Some([-3.0, 0.0, 0.0]);
            assert_eq!(
                guest.resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, neg_x),
                Some(BlockedHit {
                    blocked: 10.0,
                    damage: 0.0,
                    shield_damage: 11,
                }),
                "-x is in front of a guest facing yaw 90"
            );
            assert_eq!(
                guest.resolve_blocked_damage(game, "minecraft:mob_attack", 10.0, None, pos_z),
                Some(BlockedHit {
                    blocked: 10.0,
                    damage: 0.0,
                    shield_damage: 11,
                }),
                "+z is exactly on the inclusive 90-degree edge of the guest's shield"
            );
            let behind_guest = Some([3.0, 0.0, 3.0]);
            assert_eq!(
                guest.resolve_blocked_damage(
                    game,
                    "minecraft:mob_attack",
                    10.0,
                    None,
                    behind_guest
                ),
                Some(BlockedHit {
                    blocked: 0.0,
                    damage: 10.0,
                    shield_damage: 0,
                }),
                "+x/+z is behind yaw 90 but in front of head_yaw 0"
            );

            // Guest wear resolves the raised item inside `for_player` and charges the guest's shield.
            assert!(guest.hurt_blocking_item(game, 10.0, 11));
            let guest_damage = game
                .as_guest(42, |game| game.offhand.as_ref().unwrap().damage)
                .unwrap();
            assert_eq!(guest_damage, 11);

            // Replacing the guest's offhand with a non-blocking stack stops wear inside `for_player`.
            game.as_guest(42, |game| {
                game.offhand = Some(ItemStack::new("minecraft:stone", 1));
            })
            .unwrap();
            assert!(!guest.hurt_blocking_item(game, 10.0, 11));
        });
    }

    /// Direct entity validation checks epoch/residency, signed pierce on arrows and tridents, `EntityRef::hurt` piercing parity, and player-only mob wear.
    #[test]
    #[ignore = "daily"]
    fn resolve_blocked_damage_validates_direct_arrow_and_mob_wear_is_player_only() {
        use mod_api::{BlockedHit, EntityRef, WorldEpoch};
        use sunrise_items::equipment::OFFHAND;
        use sunrise_sim::projectiles::{Projectile, ProjectileKind};
        with_prepared_resident_game(|game| {
            let player = raised_shield(game);
            let front = Some([0.0, 0.0, 3.0]);

            // Live piercing arrow (pierce = 1) skips blocking in both preview and `EntityRef::hurt`.
            let mut piercing_arrow = Projectile::new(
                ProjectileKind::Arrow {
                    base_damage: 2.0,
                    critical: false,
                    effect: None,
                },
                Vec3::new(0.0, 0.0, 3.0),
                None,
            );
            piercing_arrow.core.id = 51;
            piercing_arrow.arrow.as_mut().unwrap().pierce = 1;
            game.entities.projectiles.push(piercing_arrow);
            game.reset_entity_residency();
            let piercing_arrow_ref = game.entity(51).unwrap();
            assert_eq!(
                player.resolve_blocked_damage(
                    game,
                    "minecraft:arrow",
                    10.0,
                    Some(piercing_arrow_ref),
                    front,
                ),
                None,
                "a piercing arrow skips the blocking item"
            );

            // Stale `EntityRef` carrying the live piercing arrow's reused numeric ID must be ignored.
            let stale_reused = EntityRef::new(
                WorldEpoch::new(piercing_arrow_ref.epoch().get().wrapping_add(1)),
                piercing_arrow_ref.id(),
            );
            assert_eq!(
                player.resolve_blocked_damage(
                    game,
                    "minecraft:arrow",
                    10.0,
                    Some(stale_reused),
                    front,
                ),
                Some(BlockedHit {
                    blocked: 10.0,
                    damage: 0.0,
                    shield_damage: 11,
                }),
                "a stale handle with a reused piercing arrow ID does not pierce"
            );

            // `EntityRef::hurt` forwards piercing arrows just as preview predicts.
            let health_before = player.health(game).unwrap();
            assert_eq!(
                player
                    .entity()
                    .hurt(game, "minecraft:arrow", 4.0, Some(piercing_arrow_ref), None,),
                Some(true)
            );
            assert!(player.health(game).unwrap() < health_before);
            assert_eq!(game.offhand.as_ref().unwrap().damage, 0);

            // Negative signed pierce byte (`-1i8 as u8 == 255`) does not pierce.
            let mut neg_pierce_arrow = Projectile::new(
                ProjectileKind::Arrow {
                    base_damage: 2.0,
                    critical: false,
                    effect: None,
                },
                Vec3::new(0.0, 0.0, 3.0),
                None,
            );
            neg_pierce_arrow.core.id = 52;
            neg_pierce_arrow.arrow.as_mut().unwrap().pierce = (-1_i8) as u8;
            game.entities.projectiles.push(neg_pierce_arrow);

            // Mob trident (`ProjectileKind::Trident`, an `AbstractArrow`) with pierce > 0 skips blocking.
            let mut piercing_trident =
                Projectile::new(ProjectileKind::Trident, Vec3::new(0.0, 0.0, 3.0), None);
            piercing_trident.core.id = 53;
            piercing_trident.arrow.as_mut().unwrap().pierce = 1;
            game.entities.projectiles.push(piercing_trident);
            game.reset_entity_residency();

            let neg_arrow_ref = game.entity(52).unwrap();
            let trident_ref = game.entity(53).unwrap();
            assert_eq!(
                player.resolve_blocked_damage(
                    game,
                    "minecraft:arrow",
                    10.0,
                    Some(neg_arrow_ref),
                    front,
                ),
                Some(BlockedHit {
                    blocked: 10.0,
                    damage: 0.0,
                    shield_damage: 11,
                }),
                "negative signed pierce level does not pierce"
            );
            assert_eq!(
                player.resolve_blocked_damage(
                    game,
                    "minecraft:trident",
                    10.0,
                    Some(trident_ref),
                    front,
                ),
                None,
                "a piercing AbstractArrow trident skips the blocking item"
            );

            // Vanilla `BlocksAttacks.hurtBlockingItem` is player-only: mobs block by `head_yaw` with 0 wear and never take wear or negative repair.
            let kind = game
                .res
                .mob_types()
                .get("minecraft:zombie")
                .unwrap()
                .clone();
            let mut mob = Mob::new(60, kind, Vec3::ZERO, 0.0);
            mob.head_yaw = 180.0;
            let mut mob_shield = ItemStack::new("minecraft:shield", 1);
            mob_shield.damage = 10;
            mob.extra.set_slot_stack(OFFHAND, Some(mob_shield));
            game.entities.mobs.push(mob);
            game.reset_entity_residency();
            let zombie = game.living(game.entity(60).unwrap()).unwrap();
            assert!(game.living_start_using_item(zombie, Hand::Off));
            let mob_index = game
                .entities
                .mobs
                .iter()
                .position(|m| m.core.id == 60)
                .unwrap();
            game.entities.mobs[mob_index].extra.using_item = 6;
            assert_eq!(game.living_is_blocking(zombie), Some(true));
            assert_eq!(
                zombie.resolve_blocked_damage(
                    game,
                    "minecraft:mob_attack",
                    10.0,
                    None,
                    Some([0.0, 0.0, -3.0]),
                ),
                Some(BlockedHit {
                    blocked: 10.0,
                    damage: 0.0,
                    shield_damage: 0,
                }),
                "mob preview uses head_yaw and reports 0 player-only wear"
            );
            assert!(!zombie.hurt_blocking_item(game, 10.0, 11));
            assert!(!zombie.hurt_blocking_item(game, 10.0, -5));
            assert_eq!(
                game.entities.mobs[mob_index]
                    .extra
                    .slot_stack(OFFHAND)
                    .unwrap()
                    .damage,
                10,
                "mob shield is neither damaged nor repaired"
            );
        });
    }
}
