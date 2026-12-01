//! `projectile_launch`: the moment a shot or throw put a projectile into the
//! level, with its shooter, its weapon and the launch speed vanilla gave it.
#![cfg(test)]

use crate::game::native_entity_refs::tests::{bind_local_player, with_game};
use mod_api::{
    ArrowLooseEvent, EntityJoinLevelEvent, Flow, Hooks, ModEntry, ProjectileLaunchEvent, ServerHost,
};
use std::sync::{Arc, Mutex};
use sunrise_core::geometry::Vec3;
use sunrise_gameplay_common::game::creatures::ModGameExt1 as _;
use sunrise_items::items::ItemStack;
use sunrise_sim::{
    mobs::{MobEvent, Who},
    motion::PlayerMotion,
    projectiles::{Projectile, ProjectileKind},
};

/// One `projectile_launch` a listener heard.
#[derive(Clone, Debug, PartialEq)]
struct Shot {
    shooter: Option<u32>,
    projectile: u32,
    weapon: Option<String>,
    weapon_count: Option<u32>,
    force: f32,
}

/// Records each launch and can veto the bow's own `arrow_loose` or a
/// projectile's join, so the tests can prove a suppressed shot reports nothing.
struct Probe {
    shots: Arc<Mutex<Vec<Shot>>>,
    veto_arrow_loose: bool,
    veto_join: Option<&'static str>,
}

#[mod_api::__subscriptions]
impl Hooks for Probe {
    fn projectile_launch(&self, host: &mut dyn ServerHost, event: &mut ProjectileLaunchEvent<'_>) {
        // The projectile is live: narrow it and, for an arrow, change its base
        // damage through the server host.
        let projectile = host
            .projectile(event.projectile)
            .expect("a freshly launched projectile resolves");
        if projectile.base_damage(host).is_some() {
            assert!(projectile.set_base_damage(host, 5.0));
            assert_eq!(projectile.base_damage(host), Some(5.0));
        }
        self.shots.lock().unwrap().push(Shot {
            shooter: event.shooter.map(|shooter| shooter.id()),
            projectile: event.projectile.id(),
            weapon: event.weapon.map(|weapon| {
                mod_api::__private::item_key_id(weapon.item())
                    .expect("a launched stack names a registered item")
                    .to_string()
            }),
            weapon_count: event.weapon.map(|weapon| weapon.count()),
            force: event.force,
        });
    }

    fn arrow_loose(&self, _: &mut dyn ServerHost, _: &mut ArrowLooseEvent<'_>) -> Flow {
        if self.veto_arrow_loose {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn entity_join_level(
        &self,
        _: &mut dyn ServerHost,
        event: &mut EntityJoinLevelEvent<'_>,
    ) -> Flow {
        if self.veto_join.is_some_and(|kind| event.kind == kind) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }
}

/// A server, one hosted player on entity id 11, and the recording probe.
fn with_probe(
    veto_arrow_loose: bool,
    veto_join: Option<&'static str>,
    check: impl FnOnce(&mut crate::game::ServerGame<'_>, &Arc<Mutex<Vec<Shot>>>),
) {
    let shots = Arc::new(Mutex::new(Vec::new()));
    let probe = Probe {
        shots: shots.clone(),
        veto_arrow_loose,
        veto_join,
    };
    let mods = vec![ModEntry::new("launch-probe", Box::new(probe))].into();
    mod_platform::testing::with_mods(mods, || {
        with_game(|game| {
            game.world
                .chunks
                .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
            game.player = Some(PlayerMotion::new(game.motion, Vec3::new(4.5, 80.0, 4.5)));
            bind_local_player(game, 11, 123);
            game.set_mode_id(0);
            game.server.next_entity = 100;
            game.creative = false;
            check(game, &shots);
        })
    });
}

/// A fully drawn bow fires one arrow: the launch names the shooting player, the
/// live arrow, the bow and the `power * 3.0` launch speed, and the listener can
/// change the arrow through the host.
#[test]
#[ignore = "daily"]
fn a_bow_shot_reports_its_shooter_arrow_bow_and_force() {
    with_probe(false, None, |game, shots| {
        let bow = ItemStack::new("minecraft:bow", 1);
        let selected = game.selected;
        game.inventory[selected] = Some(bow.clone());
        game.inventory[9] = Some(ItemStack::new("minecraft:arrow", 4));
        game.release_bow(&bow, 20);
        let shots = shots.lock().unwrap();
        assert_eq!(shots.len(), 1, "{shots:?}");
        let shot = &shots[0];
        assert_eq!(shot.shooter, Some(11));
        assert_eq!(shot.weapon.as_deref(), Some("minecraft:bow"));
        assert_eq!(shot.force, 3.0);
        // The reported projectile is the live arrow, with the damage the
        // listener wrote through the host.
        let arrow = game
            .entities
            .projectiles
            .iter()
            .find(|p| p.core.id == shot.projectile)
            .expect("the reported id is in the level");
        let ProjectileKind::Arrow { base_damage, .. } = &arrow.kind else {
            panic!("a bow shot an arrow");
        };
        assert_eq!(*base_damage, 5.0);
    });
}

/// A Multishot bow launches its three arrows in one release: one launch per
/// arrow, each naming the same shooter and bow.
#[test]
#[ignore = "daily"]
fn a_multishot_bow_fires_one_launch_per_arrow() {
    with_probe(false, None, |game, shots| {
        let mut bow = ItemStack::new("minecraft:bow", 1);
        bow.enchant("minecraft:multishot", 1);
        let selected = game.selected;
        game.inventory[selected] = Some(bow.clone());
        game.inventory[9] = Some(ItemStack::new("minecraft:arrow", 4));
        game.release_bow(&bow, 20);
        let shots = shots.lock().unwrap();
        assert_eq!(shots.len(), 3, "{shots:?}");
        assert!(shots.iter().all(|shot| shot.shooter == Some(11)));
        assert!(
            shots
                .iter()
                .all(|shot| shot.weapon.as_deref() == Some("minecraft:bow"))
        );
        let ids: Vec<u32> = shots.iter().map(|shot| shot.projectile).collect();
        assert!(
            game.entities
                .projectiles
                .iter()
                .all(|p| ids.contains(&p.core.id))
        );
    });
}

/// A cancelled `arrow_loose` and an `entity_join_level` veto (for an arrow, a
/// thrown trident or a dispensed firework rocket) stop the projectile before it
/// joins, so `projectile_launch` never fires.
#[test]
#[ignore = "daily"]
fn a_cancelled_loose_or_a_vetoed_join_fires_no_launch() {
    for (veto_arrow_loose, veto_join) in [(true, None), (false, Some("minecraft:arrow"))] {
        with_probe(veto_arrow_loose, veto_join, |game, shots| {
            let bow = ItemStack::new("minecraft:bow", 1);
            let selected = game.selected;
            game.inventory[selected] = Some(bow.clone());
            game.inventory[9] = Some(ItemStack::new("minecraft:arrow", 4));
            game.release_bow(&bow, 20);
            assert!(
                shots.lock().unwrap().is_empty(),
                "veto_arrow_loose={veto_arrow_loose} veto_join={veto_join:?}"
            );
            assert!(game.entities.projectiles.is_empty());
        });
    }
    with_probe(false, Some("minecraft:trident"), |game, shots| {
        let selected = game.selected;
        game.inventory[selected] = Some(ItemStack::new("minecraft:trident", 1));
        game.release_trident(20);
        assert!(shots.lock().unwrap().is_empty());
        assert!(game.entities.tridents.is_empty());
    });
    with_probe(false, Some("minecraft:firework_rocket"), |game, shots| {
        let rocket = ItemStack::new("minecraft:firework_rocket", 3);
        game.shoot_projectile_item(
            Vec3::new(0.5, 64.5, 0.5),
            [0.0, 0.0, 1.0],
            &rocket,
            0.5,
            1.0,
        );
        assert!(shots.lock().unwrap().is_empty());
        assert!(game.entities.rockets.is_empty());
    });
}

/// A thrown item and a dispensed shot both report: the player's wind charge
/// names the thrower and the item at `1.5`, and the dispenser's snowball names
/// no shooter, a single dispensed stack, and the dispenser's own power.
#[test]
#[ignore = "daily"]
fn a_thrown_item_and_a_dispenser_report_their_launch() {
    with_probe(false, None, |game, shots| {
        let wind_charge = ItemStack::new("minecraft:wind_charge", 1);
        let selected = game.selected;
        game.inventory[selected] = Some(wind_charge.clone());
        assert!(game.throw_wind_charge(&wind_charge).unwrap());
        let dispensed = ItemStack::new("minecraft:snowball", 5);
        game.shoot_projectile_item(
            Vec3::new(0.5, 64.5, 0.5),
            [0.0, 0.0, 1.0],
            &dispensed,
            1.1,
            6.0,
        );
        let shots = shots.lock().unwrap();
        assert_eq!(shots.len(), 2, "{shots:?}");
        assert_eq!(shots[0].shooter, Some(11));
        assert_eq!(shots[0].weapon.as_deref(), Some("minecraft:wind_charge"));
        assert_eq!(shots[0].force, 1.5);
        assert_eq!(shots[1].shooter, None);
        assert_eq!(shots[1].weapon.as_deref(), Some("minecraft:snowball"));
        assert_eq!(shots[1].weapon_count, Some(1));
        assert_eq!(shots[1].force, 1.1);
    });
}

/// A thrown trident, a dispensed firework rocket and a mob's crossbow firework
/// all resolve as projectiles and report their shooter, weapon and exact launch
/// speed (before spread perturbs velocity).
#[test]
#[ignore = "daily"]
fn a_trident_rocket_and_mob_crossbow_report_their_launch() {
    with_probe(false, None, |game, shots| {
        let selected = game.selected;
        game.inventory[selected] = Some(ItemStack::new("minecraft:trident", 1));
        game.release_trident(20);

        let dispensed_rocket = ItemStack::new("minecraft:firework_rocket", 3);
        game.shoot_projectile_item(
            Vec3::new(0.5, 64.5, 0.5),
            [0.0, 0.0, 1.0],
            &dispensed_rocket,
            0.5,
            1.0,
        );

        let mut mob_arrow = Projectile::new(
            ProjectileKind::Arrow {
                base_damage: 2.0,
                critical: false,
                effect: None,
            },
            Vec3::new(2.5, 65.5, 2.5),
            Some(Who::Mob(42)),
        );
        if let Some(state) = mob_arrow.arrow.as_mut() {
            state.fired_from_weapon = Some(ItemStack::new("minecraft:crossbow", 1));
        }
        mob_arrow.shoot_own([1.0, 0.1, 0.0], 1.6, 14.0);
        game.handle_mob_events(vec![MobEvent::CrossbowShot {
            ammo: ItemStack::new("minecraft:firework_rocket", 1),
            arrow: mob_arrow,
        }])
        .unwrap();

        let shots = shots.lock().unwrap();
        assert_eq!(shots.len(), 3, "{shots:?}");
        assert_eq!(shots[0].shooter, Some(11));
        assert_eq!(shots[0].weapon.as_deref(), Some("minecraft:trident"));
        assert_eq!(shots[0].force, 2.5);
        assert_eq!(shots[1].shooter, None);
        assert_eq!(
            shots[1].weapon.as_deref(),
            Some("minecraft:firework_rocket")
        );
        assert_eq!(shots[1].weapon_count, Some(1));
        assert_eq!(shots[1].force, 0.5);
        assert_eq!(shots[2].shooter, Some(42));
        assert_eq!(shots[2].weapon.as_deref(), Some("minecraft:crossbow"));
        assert_eq!(shots[2].force, 1.6);
    });
}
