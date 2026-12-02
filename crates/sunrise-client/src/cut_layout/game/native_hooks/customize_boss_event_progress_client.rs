#![cfg(test)]
#[cfg(test)]
pub(crate) mod customize_boss_event_progress_tests {
    use crate::game::server_side::native_entity_refs::tests::with_client_game;
    use mod_api::{
        BossBarColor, ClientHost, CustomizeBossEventProgressEvent, Flow, Hooks, ModEntry,
    };
    use mod_platform::testing::with_mods;
    use std::sync::{Arc, Mutex};
    use sunrise_client::hud::HudBatch;
    use sunrise_core::nbt::Tag;
    use sunrise_protocol::packets::play::{BossAction, BossEvent};

    /// A marker fill's ARGB: a fill's vertex colour is the same value both ways.
    pub const MARKER: u32 = 0xFFFF_00FF;

    /// `(uuid, colour, gui width, gui height, partial tick, x, y, increment)`.
    pub type Seen = Arc<Mutex<Vec<(u128, BossBarColor, i32, i32, f32, i32, i32, i32)>>>;

    /// Pink, blue and red bars, in that order, half full.
    pub fn add_bars(game: &mut sunrise_client_gameplay::game::ClientGame<'_>) {
        for (id, color) in [(1, 0), (2, 1), (3, 2)] {
            let packet = BossEvent {
                id,
                action: BossAction::Add {
                    name: Tag::String(format!("bar {id}").as_str().into()),
                    progress: 0.5,
                    color,
                    overlay: 0,
                    darken: false,
                    music: false,
                    fog: false,
                },
            };
            game.client.boss_overlay.apply(&packet, 0);
        }
    }

    /// Spaces the pink bar 30 pixels from the next, hides the blue one, moves the red one
    /// 10 pixels right and draws a marker under each bar, logging what it was told.
    pub struct Rearrange(pub Seen);

    #[mod_api::__subscriptions]
    impl Hooks for Rearrange {
        fn customize_boss_event_progress(
            &self,
            _: &dyn ClientHost,
            event: &mut CustomizeBossEventProgressEvent<'_>,
        ) -> Flow {
            let bar = event.bar;
            let (x, y) = (event.x, event.y);
            self.0.lock().unwrap().push((
                bar.uuid,
                bar.color,
                event.gui_width,
                event.gui_height,
                event.partial_tick,
                x,
                y,
                event.increment,
            ));
            event.draw.fill([x as f32, y as f32, 4.0, 4.0], MARKER);
            match bar.color {
                BossBarColor::Pink => event.increment = 30,
                BossBarColor::Blue => return Flow::Cancel,
                _ => event.x += 10,
            }
            Flow::Continue
        }
    }

    /// Every painted quad as `(width, height, top-left corner, colour)`, in draw order.
    fn quads(batch: &HudBatch) -> Vec<(f32, f32, [f32; 2], u32)> {
        batch
            .vertices
            .as_chunks::<6>()
            .0
            .iter()
            .map(|v| {
                let [x, y] = v[0].pos;
                let [right, bottom] = v[2].pos;
                (right - x, bottom - y, [x, y], v[0].color)
            })
            .collect()
    }

    /// The top-left corner of each bar's 182 by 5 background sprite, in draw order.
    fn backgrounds(batch: &HudBatch) -> Vec<[f32; 2]> {
        quads(batch)
            .into_iter()
            .filter(|(w, h, _, _)| *w == 182.0 && *h == 5.0)
            .map(|(_, _, at, _)| at)
            .collect()
    }

    /// The vertex index of every marker fill, in draw order.
    fn markers(batch: &HudBatch) -> Vec<usize> {
        quads(batch)
            .into_iter()
            .enumerate()
            .filter(|(_, (w, h, _, color))| *w == 4.0 && *h == 4.0 && *color == MARKER)
            .map(|(quad, _)| quad * 6)
            .collect()
    }

    /// The vertex index of every background sprite, in draw order.
    fn background_vertices(batch: &HudBatch) -> Vec<usize> {
        quads(batch)
            .into_iter()
            .enumerate()
            .filter(|(_, (w, h, _, _))| *w == 182.0 && *h == 5.0)
            .map(|(quad, _)| quad * 6)
            .collect()
    }

    fn paint(game: &sunrise_client_gameplay::game::ClientGame<'_>) -> HudBatch {
        let mut batch = HudBatch::scratch([480, 270]);
        game.draw_boss_bars(&mut batch);
        batch
    }

    /// `CustomizeGuiOverlayEvent.BossEventProgress`: with no mod the bars sit 19 pixels apart
    /// from y = 12; a mod hears each bar at vanilla's place with the GUI size and partial tick,
    /// hides one, spaces the next and moves another without touching the rest, and its marker
    /// paints under that bar.
    #[test]
    #[ignore = "daily"]
    fn a_client_mod_hides_and_spaces_boss_bars() {
        let (w, h) = (480, 270);
        let left = w / 2 - 91;
        with_client_game(|game| {
            add_bars(game);
            assert_eq!(
                backgrounds(&paint(game)),
                [
                    [left as f32, 12.0],
                    [left as f32, 31.0],
                    [left as f32, 50.0],
                ]
            );
        });
        let seen = Seen::default();
        let mods: mod_api::Mods = vec![ModEntry::new(
            "rearrange",
            Box::new(Rearrange(Arc::clone(&seen))),
        )]
        .into();
        with_mods(mods, || {
            with_client_game(|game| {
                add_bars(game);
                let partial = game.common.clock.fraction() as f32;
                let batch = paint(game);
                assert_eq!(
                    backgrounds(&batch),
                    [[left as f32, 12.0], [(left + 10) as f32, 61.0]]
                );
                // A marker is drawn under each bar: the pink bar's and the red bar's land
                // before their own background, and the cancelled blue bar's draws at all.
                let markers = markers(&batch);
                let backgrounds = background_vertices(&batch);
                assert_eq!(markers.len(), 3);
                assert_eq!(backgrounds.len(), 2);
                assert!(markers[0] < backgrounds[0], "pink marker under its bar");
                assert!(markers[1] < backgrounds[1], "blue marker has no bar");
                assert!(markers[2] < backgrounds[1], "red marker under its bar");
                assert_eq!(
                    *seen.lock().unwrap(),
                    [
                        (1, BossBarColor::Pink, w, h, partial, left, 12, 19),
                        (2, BossBarColor::Blue, w, h, partial, left, 42, 19),
                        (3, BossBarColor::Red, w, h, partial, left, 61, 19),
                    ]
                );
            });
        });
    }

    /// A boss bar whose name cannot convert into the mod API text form still draws its vanilla
    /// widgets untouched and skips dispatching `customize_boss_event_progress`.
    #[test]
    #[ignore = "daily"]
    fn an_unconvertible_boss_bar_keeps_vanilla_draws_without_dispatch() {
        if crate::game::server_side::native_entity_refs::tests::run_fresh_cases(
            "cut_layout::game::client_side::native_hooks_client::customize_boss_event_progress::customize_boss_event_progress_tests::an_unconvertible_boss_bar_keeps_vanilla_draws_without_dispatch",
            "SUNRISE_BOSS_BAR_CONVERSION_CHILD",
            &["malformed-profile"],
        ) {
            return;
        }
        with_client_game(|game| {
            // Inject a malformed local component without the packet codec. Its UUID has
            // three words instead of the four required by vanilla's UUIDUtil.CODEC.
            let name = Tag::compound([
                ("object", Tag::String("player".into())),
                (
                    "player",
                    Tag::compound([
                        ("name", Tag::String("Steve".into())),
                        ("id", Tag::IntArray(vec![1, 2, 3])),
                    ]),
                ),
            ]);
            game.client.boss_overlay.apply(
                &BossEvent {
                    id: 1,
                    action: BossAction::Add {
                        name,
                        progress: 1.0,
                        color: 0,
                        overlay: 0,
                        darken: false,
                        music: false,
                        fog: false,
                    },
                },
                0,
            );
            assert!(matches!(
                sunrise_gameplay_common::game::api_values::TryIntoApi::try_into_api(
                    &game.client.boss_overlay.mod_bar(0, 0).unwrap().name
                ),
                Err(mod_api::text::TextFormError::Malformed)
            ));
            let vanilla = paint(game);
            assert!(!backgrounds(&vanilla).is_empty());
            let seen = Seen::default();
            let mods: mod_api::Mods = vec![ModEntry::new(
                "rearrange",
                Box::new(Rearrange(Arc::clone(&seen))),
            )]
            .into();
            with_mods(mods, || {
                assert_eq!(quads(&paint(game)), quads(&vanilla));
                assert!(seen.lock().unwrap().is_empty());
            });
        });
    }
}
