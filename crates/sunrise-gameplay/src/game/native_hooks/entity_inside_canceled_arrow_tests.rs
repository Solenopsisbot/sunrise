use std::sync::{Arc, Mutex};
use sunrise_core::geometry::Vec3;
use sunrise_gameplay_common::game::test_fixtures::run_fresh_cases;
use sunrise_sim::projectiles::{Projectile, ProjectileKind};

type Contacts = Arc<Mutex<Vec<(u32, [i32; 3])>>>;

#[derive(Clone, Default)]
struct Canceler {
    contacts: Contacts,
    impacts: Arc<Mutex<usize>>,
}

#[mod_api::sunrise_part]
impl mod_api::FluidPart for Canceler {
    fn fluid_entity_inside(
        &self,
        _: mod_api::LevelRandomSide<'_>,
        event: &mut mod_api::FluidEntityInsideEvent<'_>,
    ) {
        let contacts = self.contacts.clone();
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        event.apply(mod_api::InsideEffect::LavaIgnite);
        event.run_after(mod_api::InsideEffect::LavaIgnite, move |entity| {
            contacts.lock().unwrap().push((entity.id(), pos));
        });
    }
}

#[mod_api::__subscriptions]
impl mod_api::Hooks for Canceler {
    fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        r.declare_world_fluid("oil", mod_api::WorldFluid::default());
        r.fluid_part("oily:oil", self.clone());
    }

    fn projectile_impact(
        &self,
        _: &mut dyn mod_api::ServerHost,
        _: &mut mod_api::ProjectileImpactEvent<'_>,
    ) -> mod_api::Flow {
        *self.impacts.lock().unwrap() += 1;
        mod_api::Flow::Cancel
    }
}

#[test]
#[ignore = "daily"]
fn a_canceled_arrow_impact_keeps_the_fluid_contacts_up_to_the_hit() {
    let name = std::thread::current();
    if run_fresh_cases(
        name.name().unwrap(),
        "SUNRISE_CANCELED_ARROW_FLUID_CHILD",
        &["sweep"],
    ) {
        return;
    }
    mod_platform::__private::test_platform::install();
    let probe = Canceler::default();
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("oily", Box::new(probe.clone()))].into();
    mod_platform::__private::install(mods.clone());
    sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
    let root = sunrise_gameplay_common::game::mods::content_root(
        &crate::prepared_test_root::prepared_root(&[]),
        &Default::default(),
    )
    .unwrap();
    crate::game::native_entity_refs::tests::with_game_at(root.prepared().into(), |game| {
        game.with_turn(|game, lp| {
            game.options.dedicated = Some(Vec::new());
            let registry = game.pack.assets.registry;
            let oil = registry.default_state("oily:oil").unwrap();
            let stone = registry.default_state("minecraft:stone").unwrap();
            lp.common
                .lv
                .world
                .chunks
                .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
            lp.common.lv.world.set(1, 100, 0, oil).unwrap();
            lp.common.lv.world.set(2, 100, 0, oil).unwrap();
            lp.common.lv.world.set(3, 100, 0, stone).unwrap();
            let arrow = Projectile::new(
                ProjectileKind::Arrow {
                    base_damage: 2.0,
                    critical: false,
                    effect: None,
                },
                Vec3::new(0.5, 100.25, 0.5),
                None,
            );
            let (key, id) = game
                .add_projectile(
                    lp,
                    arrow,
                    Vec3::new(3.0, 0.0, 0.0),
                    sunrise_sim::save::Constructed::from_random(
                        sunrise_core::random::EntityRandom::own(
                            sunrise_core::random::LegacyRandom::new(41),
                        ),
                    ),
                )
                .unwrap();
            sunrise_sim::block_contact::in_level(
                sunrise_sim::parallel::TickThread::mint(),
                Some("minecraft:overworld"),
                || game.tick_projectile_body(lp, key).unwrap(),
            );
            assert_eq!(*probe.impacts.lock().unwrap(), 1);
            assert_eq!(
                *probe.contacts.lock().unwrap(),
                [(id, [1, 100, 0]), (id, [2, 100, 0])],
                "each cell before the canceled hit is told once"
            );
            let flown = lp.common.lv.bodies.projectiles.get(key).unwrap();
            assert!(flown.arrow.as_ref().unwrap().fire_ticks >= 300);
            assert!(!flown.stuck, "the canceled hit did not land");
            assert!(lp.common.lv.store.base(key).unwrap().position().x > 3.0);
        });
    });
}
