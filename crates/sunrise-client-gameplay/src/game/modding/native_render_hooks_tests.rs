//! The render crate's hook slots follow the mods: filled while an enabled mod listens,
//! cleared once it is switched off.
use crate::game::ClientGame;
use crate::game::native_entity_refs::tests::with_client_game;
use mod_api::{ClientParticleAddEvent, Flow, Hooks};
use sunrise_level::particle_options::{ParticleOptions, ParticleType};

struct Gust;
#[mod_api::__subscriptions]
impl Hooks for Gust {
    fn client_particle_add(&self, event: &mut ClientParticleAddEvent<'_>) -> Flow {
        // A particle starting past x=10 gets an invalid lifetime, the rest a valid one.
        event.edit.lifetime = Some(if event.pos[0] > 10.0 { 0 } else { 9 });
        event.edit.color = [f32::NAN, 0.0, 0.0, 1.0];
        event.edit.to_color = [0.0, 1.0, 0.0];
        event.edit.scale = 3.0;
        event.pos[0] += 100.0;
        Flow::Continue
    }
}

#[test]
#[ignore = "daily"]
fn particle_add_slot_follows_the_listening_mod() {
    mod_platform::testing::with_mods(
        vec![mod_api::ModEntry::new("gust", Box::new(Gust))].into(),
        || {
            with_client_game(|game| {
                let added = |game: &mut ClientGame<'_>| {
                    game.sync_render_hooks();
                    game.client.particles.0.requested = Some(Vec::new());
                    let smoke = ParticleOptions::simple(ParticleType::CampfireCosySmoke);
                    game.client
                        .particles
                        .0
                        .add(&smoke, [1.0, 2.0, 3.0], [0.0; 3]);
                    game.client
                        .particles
                        .0
                        .add(&smoke, [50.0, 2.0, 3.0], [0.0; 3]);
                    let requested = game.client.particles.0.requested.take().unwrap();
                    assert_eq!(requested.len(), 2);
                    requested
                        .iter()
                        .map(|(options, pos, _)| {
                            (
                                pos[0],
                                options.color,
                                options.to_color,
                                options.scale,
                                options.lifetime,
                            )
                        })
                        .collect::<Vec<_>>()
                };
                // A non-finite colour keeps the game's; the finite fields are taken,
                // and an invalid lifetime keeps the provider's without dropping them.
                assert_eq!(
                    added(game),
                    vec![
                        (101.0, [1.0; 4], [0.0, 1.0, 0.0], 3.0, Some(9)),
                        (150.0, [1.0; 4], [0.0, 1.0, 0.0], 3.0, None),
                    ]
                );
                assert!(mod_api::__private::set_mod_enabled("gust", false));
                assert_eq!(
                    added(game),
                    vec![
                        (1.0, [1.0; 4], [1.0, 0.0, 0.0], 1.0, None),
                        (50.0, [1.0; 4], [1.0, 0.0, 0.0], 1.0, None),
                    ]
                );
                assert!(mod_api::__private::set_mod_enabled("gust", true));
                assert_eq!(
                    added(game),
                    vec![
                        (101.0, [1.0; 4], [0.0, 1.0, 0.0], 3.0, Some(9)),
                        (150.0, [1.0; 4], [0.0, 1.0, 0.0], 3.0, None),
                    ]
                );
            });
        },
    );
}
