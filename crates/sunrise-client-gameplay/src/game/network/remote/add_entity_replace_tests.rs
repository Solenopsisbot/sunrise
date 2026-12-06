#![cfg(all(test, feature = "client"))]
//! `AddEntity` at a held id discards any prior occupant across client tables (#6871).

use super::native_client_session::tests::logged_client;
use super::native_entity_refs::tests::with_game_role_client;
use crate::game::ClientGame;
use sunrise_core::prepared_test_support::{SERVER_INPUTS, STREAMING_INPUTS};
use sunrise_gameplay_common::game::commands_common::Target;
use sunrise_gameplay_common::game::execution_role::ExecutionRole;
use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
use sunrise_protocol::packets::play::{self, Clientbound as C};

fn add_entity(game: &mut ClientGame<'_>, id: i32, uuid: u128, kind: &str) {
    let kind = game
        .client
        .remote
        .as_ref()
        .unwrap()
        .builtin
        .get("minecraft:entity_type")
        .unwrap()
        .id(kind)
        .unwrap();
    game.handle_packet(C::AddEntity(play::AddEntity {
        id,
        uuid,
        kind,
        position: [2.5, 64.0, 2.5],
        velocity: [0.0; 3],
        pitch: 0,
        yaw: 0,
        head_yaw: 0,
        data: 0,
    }))
    .unwrap();
}

/// Every client table holding `id`: one level's stores, whichever kind put a row there.
fn tables_holding(game: &ClientGame<'_>, id: i32) -> Vec<&'static str> {
    let uid = id as u32;
    let mut tables = Vec::new();
    let mut holds = |present: bool, table: &'static str| {
        if present {
            tables.push(table);
        }
    };
    holds(
        game.client
            .remote
            .as_ref()
            .is_some_and(|r| r.general.rows.contains_key(&id)),
        "general",
    );
    holds(game.entities.mobs.iter().any(|m| m.core.id == uid), "mobs");
    holds(
        game.entities.dropped.iter().any(|d| d.core.id == uid),
        "dropped",
    );
    holds(game.entities.orbs.iter().any(|o| o.core.id == uid), "orbs");
    holds(
        game.entities.boats.iter().any(|b| b.core.id == uid),
        "boats",
    );
    holds(
        game.entities.carts.iter().any(|c| c.core.id == uid),
        "carts",
    );
    holds(
        game.entities.armor_stands.iter().any(|a| a.core.id == uid),
        "armor_stands",
    );
    holds(game.entities.tnts.iter().any(|t| t.core.id == uid), "tnts");
    holds(
        game.entities.falling.iter().any(|f| f.core.id == uid),
        "falling",
    );
    holds(
        game.entities.projectiles.iter().any(|p| p.core.id == uid),
        "projectiles",
    );
    holds(
        game.entities.rockets.iter().any(|r| r.core.id == uid),
        "rockets",
    );
    holds(
        game.entities.tridents.iter().any(|t| t.core.id == uid),
        "tridents",
    );
    holds(
        game.entities.crystals.iter().any(|c| c.id == uid),
        "crystals",
    );
    holds(
        game.entities.cushions.iter().any(|c| c.id == uid),
        "cushions",
    );
    holds(
        game.entities.item_frames.iter().any(|f| f.id == uid),
        "item_frames",
    );
    holds(
        game.entities.paintings.iter().any(|p| p.id == uid),
        "paintings",
    );
    holds(
        game.entities.fangs.list.iter().any(|f| f.id == uid),
        "fangs",
    );
    holds(game.entities.bolts.iter().any(|b| b.id == uid), "bolts");
    holds(
        game.entities.ominous_spawners.iter().any(|s| s.id == uid),
        "ominous_spawners",
    );
    holds(
        game.entities.breath_clouds.iter().any(|c| c.id == uid),
        "breath_clouds",
    );
    holds(
        game.entities.dragon.as_ref().is_some_and(|d| d.id == uid),
        "dragon",
    );
    holds(
        game.entities.knots.iter().any(|k| k.id == uid)
            || game.client.remote_knots.contains_key(&uid),
        "knots",
    );
    holds(game.potions.has_thrown(uid), "potions");
    holds(game.end.eye_positions().any(|(eye, _)| eye == uid), "eyes");
    holds(
        game.client.remote_clouds.iter().any(|c| c.id == uid),
        "clouds",
    );
    holds(
        game.client.remote_hooks.iter().any(|h| h.id == uid),
        "hooks",
    );
    holds(game.client.interactions.contains_key(&id), "interactions");
    holds(
        game.client.text_displays.0.contains_key(&id),
        "text_displays",
    );
    holds(
        game.client
            .remote
            .as_ref()
            .is_some_and(|r| r.pending_items.contains_key(&id)),
        "pending_items",
    );
    tables
}

/// A held id belongs only to its new replica after `AddEntity`, detaching vehicle and leash links.
#[test]
#[ignore = "daily"]
fn a_new_entity_at_a_held_id_discards_every_previous_occupant() {
    mod_platform::testing::with_mods(Default::default(), || {
        let root = crate::prepared_test_root::prepared_root(&[
            STREAMING_INPUTS,
            SERVER_INPUTS,
            &["entity-models.json", "gameplay-facts.json"],
        ]);
        with_game_role_client(root, ExecutionRole::Client, |game| {
            let _server = logged_client(game);
            // (old kind, its table, new kind, its table, the target the id resolves to).
            let cases: [(&str, &str, &str, &str, fn(u32) -> Target); 8] = [
                (
                    "minecraft:zombie",
                    "mobs",
                    "minecraft:painting",
                    "paintings",
                    Target::Painting,
                ),
                (
                    "minecraft:painting",
                    "paintings",
                    "minecraft:zombie",
                    "mobs",
                    Target::Mob,
                ),
                (
                    "minecraft:zombie",
                    "mobs",
                    "minecraft:arrow",
                    "projectiles",
                    Target::Projectile,
                ),
                (
                    "minecraft:arrow",
                    "projectiles",
                    "minecraft:zombie",
                    "mobs",
                    Target::Mob,
                ),
                (
                    "minecraft:zombie",
                    "mobs",
                    "minecraft:experience_orb",
                    "orbs",
                    Target::Orb,
                ),
                (
                    "minecraft:zombie",
                    "mobs",
                    "minecraft:armor_stand",
                    "armor_stands",
                    Target::Stand,
                ),
                (
                    "minecraft:zombie",
                    "mobs",
                    "minecraft:item_frame",
                    "item_frames",
                    Target::Frame,
                ),
                (
                    "minecraft:item_frame",
                    "item_frames",
                    "minecraft:zombie",
                    "mobs",
                    Target::Mob,
                ),
            ];
            for (case, (old_kind, old_table, new_kind, new_table, target)) in
                cases.iter().enumerate()
            {
                let id = 701 + case as i32;
                let old_uuid = 0x1000 + id as u128;
                let new_uuid = 0x2000 + id as u128;
                add_entity(game, id, old_uuid, old_kind);
                assert!(
                    tables_holding(game, id).contains(old_table),
                    "{old_kind} should occupy {old_table} before the packet"
                );

                add_entity(game, id, new_uuid, new_kind);
                assert_eq!(
                    tables_holding(game, id),
                    vec![*new_table],
                    "{old_kind} -> {new_kind} left a row behind (#6871)"
                );
                let remote = game.client.remote.as_ref().unwrap();
                assert_eq!(remote.tracked_entity(id).unwrap().0, *new_kind);
                assert_eq!(remote.level_entity_uuids.get(&id), Some(&new_uuid));
                assert_eq!(remote.level_uuids.get(&new_uuid), Some(&id));
                assert_ne!(
                    remote.level_uuids.get(&old_uuid),
                    Some(&id),
                    "the retired {old_kind}'s uuid still names the id"
                );

                let entity = game.entity(id as u32).expect("the new replica resolves");
                assert_eq!(
                    game.native_client_entity_target(entity),
                    Some(target(id as u32))
                );
            }
            // Replacing a passenger clears the surviving vehicle's rider state.
            let (horse_id, rider_id) = (810, 811);
            add_entity(game, horse_id, 0x3810, "minecraft:horse");
            add_entity(game, rider_id, 0x3811, "minecraft:zombie");
            game.handle_packet(C::SetPassengers(play::SetPassengers {
                vehicle: horse_id,
                passengers: vec![rider_id],
            }))
            .unwrap();
            assert_eq!(
                game.common
                    .entities
                    .mobs
                    .iter()
                    .find(|m| m.core.id == horse_id as u32)
                    .unwrap()
                    .extra
                    .rider,
                Some(rider_id as u32)
            );
            add_entity(game, rider_id, 0x4811, "minecraft:painting");
            assert_eq!(
                game.common
                    .entities
                    .mobs
                    .iter()
                    .find(|m| m.core.id == horse_id as u32)
                    .unwrap()
                    .extra
                    .rider,
                None,
                "surviving horse must clear rider after passenger replacement"
            );

            // Replacing a resolved leash holder clears the surviving mob's leash; pending holders survive.
            let (cow_id, holder_id, pending_cow_id, pending_holder_id) = (820, 821, 822, 823);
            add_entity(game, cow_id, 0x3820, "minecraft:cow");
            add_entity(game, holder_id, 0x3821, "minecraft:villager");
            game.handle_packet(C::SetEntityLink(play::SetEntityLink {
                source: cow_id,
                dest: holder_id,
            }))
            .unwrap();
            add_entity(game, pending_cow_id, 0x3822, "minecraft:cow");
            game.handle_packet(C::SetEntityLink(play::SetEntityLink {
                source: pending_cow_id,
                dest: pending_holder_id,
            }))
            .unwrap();
            add_entity(game, holder_id, 0x4821, "minecraft:zombie");
            assert_eq!(
                game.common
                    .entities
                    .mobs
                    .iter()
                    .find(|m| m.core.id == cow_id as u32)
                    .unwrap()
                    .extra
                    .leash,
                None,
                "resolved leash holder eviction must not jump to replacement entity"
            );
            assert_eq!(
                game.common
                    .entities
                    .mobs
                    .iter()
                    .find(|m| m.core.id == pending_cow_id as u32)
                    .unwrap()
                    .extra
                    .leash,
                Some(sunrise_sim::mobs::leash::Holder::Mob(
                    pending_holder_id as u32
                )),
                "pending unresolved holder must stay until it arrives"
            );
        });
    });
}
