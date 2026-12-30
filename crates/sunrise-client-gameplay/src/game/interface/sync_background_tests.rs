//! Regressions for the typed bindings carried by the upstream sync.
use super::native_entity_refs::tests::with_client_game;
use mod_api::{ClientHost, Flow, Hooks, ModEntry};

mod background {
    use super::*;
    #[derive(Default)]
    struct Background;
    #[mod_api::sunrise_mod]
    impl Hooks for Background {
        fn screen_transparent_background(
            &self,
            host: &dyn ClientHost,
            event: &mut mod_api::ScreenTransparentBackgroundEvent<'_>,
        ) -> Flow {
            if event.screen != "inventory" {
                return Flow::Continue;
            }
            assert!(host.apply_screen_blur());
            assert!(!host.apply_screen_blur());
            event.batch.fill([3.0, 4.0, 5.0, 6.0], 0xff123456);
            Flow::Cancel
        }
    }
}
#[test]
#[ignore = "daily"]
fn cancelled_background_keeps_custom_geometry_and_one_blur_request() {
    mod_platform::testing::with_mods(
        vec![ModEntry::new("background", background::hooks())].into(),
        || {
            with_client_game(|game| {
                game.with_here(|game, lp| {
                    let mut batch = sunrise_client::hud::HudBatch::scratch([800, 600]);
                    game.render_transparent_background(lp, "inventory", &mut batch);
                    assert_eq!(
                        batch.vertices.len(),
                        6,
                        "custom quad only, no vanilla gradient"
                    );
                    assert!(game.client.screen_blur_requested.get());
                    batch.vertices.clear();
                    game.render_transparent_background(lp, "chest", &mut batch);
                    assert_eq!(
                        batch.vertices.len(),
                        6,
                        "uncancelled screen keeps its gradient"
                    );
                    game.client.screen_blur_requested.set(false);
                    game.render_transparent_background(lp, "inventory", &mut batch);
                    assert_eq!(
                        batch.vertices.len(),
                        12,
                        "the next frame may request blur again"
                    );
                })
            })
        },
    );
}

/// `Screen.extractTransparentBackground`: `fillGradient(0, 0, width, height, 0xC0101010, 0xD0101010)`.
#[test]
#[ignore = "daily"]
fn transparent_background_darkens_down_the_whole_screen() {
    with_client_game(|game| {
        game.with_here(|game, lp| {
            let mut batch = sunrise_client::hud::HudBatch::scratch([800, 600]);
            let (width, height) = (batch.width, batch.height);
            game.render_transparent_background(lp, "inventory", &mut batch);
            let drawn: Vec<_> = batch
                .vertices
                .iter()
                .map(|v| (v.pos, v.color.to_le_bytes()))
                .collect();
            let top = [16, 16, 16, 192];
            let bottom = [16, 16, 16, 208];
            assert_eq!(
                drawn,
                [
                    ([0.0, 0.0], top),
                    ([width, 0.0], top),
                    ([width, height], bottom),
                    ([0.0, 0.0], top),
                    ([width, height], bottom),
                    ([0.0, height], bottom),
                ]
            );
            // Over a white wall: 75 at the top edge and 60 at the bottom one.
            let over_white = |[grey, _, _, alpha]: [u8; 4]| {
                let alpha = f32::from(alpha) / 255.0;
                (f32::from(grey) * alpha + 255.0 * (1.0 - alpha)).round()
            };
            assert_eq!([drawn[0].1, drawn[2].1].map(over_white), [75.0, 60.0]);
        })
    });
}
