use super::*;
use std::cell::Cell;

thread_local! {
    static IN_FLUID_TOOLTIP: Cell<bool> = const { Cell::new(false) };
}

/// Held while `fluid_tooltip` listeners run; dropping it, on unwind too, lets the event fire again.
struct FluidTooltipGuard;

impl FluidTooltipGuard {
    /// None while the event is already being dispatched on this thread.
    fn enter() -> Option<Self> {
        if IN_FLUID_TOOLTIP.replace(true) {
            None
        } else {
            Some(Self)
        }
    }
}

impl Drop for FluidTooltipGuard {
    fn drop(&mut self) {
        IN_FLUID_TOOLTIP.set(false);
    }
}

impl crate::game::ClientGame<'_> {
    /// `stack`'s tooltip lines: the game's own, as `fluid_tooltip` listeners left them. A query
    /// from inside such a listener gets the game's own.
    pub fn fluid_tooltip_lines(
        &self,
        lp: &crate::game::ClientTurn,
        stack: &FluidStack,
    ) -> Vec<(Text, u32)> {
        let advanced = self.options_advanced_tooltips();
        let mut lines = sunrise_client::fluid_tooltip::lines(stack, advanced);
        if mod_api::__private::listened(mod_api::HookId::FluidTooltip)
            && let Some(_guard) = FluidTooltipGuard::enter()
        {
            use sunrise_gameplay_common::game::api_values::{TryIntoApi, TryIntoEngine};
            if let Ok(mut snapshot) = lines.try_into_api() {
                self.native_fluid_tooltip(
                    lp,
                    mod_api::__private::FluidTooltipCall {
                        stack,
                        advanced,
                        player: self.client_local_player(),
                        lines: &mut snapshot,
                    },
                );
                if let Ok(replacement) = snapshot.try_into_engine(&()) {
                    lines = replacement;
                }
            }
        }
        lines
    }

    /// The fluid tooltip API for a mod's own GUI, with the same base lines and listeners as draws.
    pub(in crate::game) fn fluid_resource_tooltip(
        &self,
        lp: &crate::game::ClientTurn,
        stack: &FluidStack,
    ) -> Option<Vec<(mod_api::Text, u32)>> {
        self.client
            .remote
            .as_ref()
            .filter(|remote| remote.logged_in)?;
        use sunrise_gameplay_common::game::api_values::TryIntoApi;
        self.fluid_tooltip_lines(lp, stack)
            .into_iter()
            .map(|(text, color)| text.try_into_api().map(|text| (text, color)))
            .collect::<Result<Vec<_>, _>>()
            .ok()
    }

    /// `stack`'s tooltip at `x`, `y`, laid out and drawn as every tooltip is.
    pub(in crate::game) fn draw_fluid_tooltip(
        &self,
        lp: &mut crate::game::ClientTurn,
        batch: &mut HudBatch,
        stack: &FluidStack,
        x: f32,
        y: f32,
    ) {
        self.draw_tooltip_lines(lp, batch, &self.fluid_tooltip_lines(lp, stack), x, y);
    }

    /// Fluid `fluid` (`minecraft:water`, `mymod:oil`) drawn as a square with its top left at `at`, `size`
    /// GUI pixels wide (16 in a slot): the sprite its look names (`data/<mod>/sunrise/fluid/<name>.json`)
    /// tinted with its colour, else a flat square of the colour, which vanilla water and lava have. What a
    /// recipe viewer draws for a fluid stack; the slot and the amount are the mod's.
    pub(in crate::game) fn native_fluid(
        &self,
        batch: &mut HudBatch,
        fluid: &str,
        at: [f32; 2],
        size: f32,
    ) {
        let look = sunrise_sim::mod_content::fluid_look(fluid);
        let tint = crate::game::native_panel_recipes::fluid_tint(
            fluid,
            look.as_ref().and_then(|l| l.tint),
        );
        let dst = [at[0], at[1], size, size];
        let sprite = look
            .and_then(|l| l.sprite)
            .and_then(|s| self.gui_sprite_pixels(&s).map(|size| (s, size)));
        if let Some((name, px)) = sprite {
            self.native_sprite(batch, &name, [0.0, 0.0, px[0], px[1]], dst, Some(tint));
        } else {
            let [a, r, g, b] = tint.to_be_bytes();
            batch.fill(
                &self.client.gui.atlas,
                dst[0],
                dst[1],
                dst[2],
                dst[3],
                rgba(r, g, b, a),
            );
        }
    }
}

/// Helpers for native mods, kept as stable as the hook points.
// Native mods use these; nothing in Sunrise does.
impl crate::game::ClientGame<'_> {
    /// Fluid `fluid`'s name as the lang names it (`fluid_type.<mod>.<name>`, vanilla's by its block),
    /// else its path in words.
    pub(in crate::game) fn fluid_name(&self, fluid: &str) -> String {
        sunrise_client::fluid_tooltip::fluid_name(fluid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{ClientHost, FluidTooltipEvent, Hooks, ModEntry, Mods};
    use std::sync::{Arc, Mutex};
    use sunrise_gameplay_common::game::SideGame as _;

    struct AppendLine(Arc<Mutex<Option<(bool, Option<u128>)>>>);

    #[mod_api::__subscriptions]
    impl Hooks for AppendLine {
        fn fluid_tooltip(&self, host: &dyn ClientHost, event: &mut FluidTooltipEvent<'_>) {
            let nested = event.stack.tooltip(host).expect("a live client world");
            assert_eq!(nested.len(), 3, "a nested query gets the game's own lines");
            *self.0.lock().unwrap() =
                Some((event.advanced, event.player.map(|player| player.uuid())));
            event
                .lines
                .push((mod_api::Text::literal("Tank 3"), 0xff55ffff));
        }
    }

    #[test]
    fn a_nested_fluid_tooltip_is_not_dispatched_and_an_unwind_resets_the_guard() {
        let outer = FluidTooltipGuard::enter().expect("the first query dispatches");
        assert!(FluidTooltipGuard::enter().is_none());
        assert!(
            FluidTooltipGuard::enter().is_none(),
            "a refused query leaves the guard set"
        );
        drop(outer);
        let unwound = std::panic::catch_unwind(|| {
            let _guard = FluidTooltipGuard::enter().expect("dropping the guard resets it");
            panic!("listener");
        });
        assert!(unwound.is_err());
        assert!(FluidTooltipGuard::enter().is_some());
    }

    /// A mod GUI gets the same lines and listener context as the game's fluid slot; it refuses
    /// the request before a client world is connected.
    #[test]
    #[ignore = "daily"]
    fn a_mod_gui_gets_fluid_tooltip_lines_and_context() {
        let seen = Arc::new(Mutex::new(None));
        let mods: Mods = vec![ModEntry::new(
            "fluid-tips",
            Box::new(AppendLine(Arc::clone(&seen))),
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            crate::game::native_entity_refs::tests::with_client_game(|game| {
                game.with_here(|game, lp| {
                    let stack = FluidStack::new(
                        mod_api::__private::fluid_key("minecraft:water").unwrap(),
                        750,
                    );
                    assert!(stack.tooltip(&game.at_ref(lp)).is_none());
                    assert!(seen.lock().unwrap().is_none());

                    game.client.title.0 = None;
                    let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
                    game.connect_local(lp, pipe, "Steve").unwrap();
                    let remote = game.client.remote.as_mut().unwrap();
                    remote.logged_in = true;
                    remote.entity_id = 7;
                    remote.profile = 42;
                    game.bind_local_replica(mod_api::EntityId::new(7).unwrap(), 42, true)
                        .expect("the local player is admitted");
                    game.client.settings.file.set(
                        "advancedItemTooltips",
                        sunrise_client::options_file::V::Bool(true),
                    );
                    let advanced = game.options_advanced_tooltips();
                    let player = game.client_local_player().map(|player| player.uuid());
                    assert!(advanced);
                    assert_eq!(player, Some(42));

                    let at = game.at_ref(lp);
                    let host: &dyn mod_api::Host = &at;
                    let lines = stack.tooltip(&at).expect("a live client world");
                    let plain = lines
                        .into_iter()
                        .map(|(text, color)| (host.text_string(&text), color))
                        .collect::<Vec<_>>();
                    assert_eq!(
                        plain,
                        [
                            ("Water".to_owned(), u32::MAX),
                            (
                                "750 mB".to_owned(),
                                sunrise_client::hud::rgba(170, 170, 170, 255)
                            ),
                            (
                                "minecraft:water".to_owned(),
                                sunrise_client::hud::rgba(85, 85, 85, 255),
                            ),
                            ("Tank 3".to_owned(), 0xff55ffff),
                        ]
                    );
                    assert_eq!(*seen.lock().unwrap(), Some((advanced, player)));
                });
            });
        });
    }
}
