#[cfg(feature = "client")]
use sunrise_client::hud::HudBatch;

/// The hook points. Each does nothing in Sunrise.
#[cfg(feature = "client")]
impl crate::game::ClientGame<'_> {
    /// The in-game chat is about to be drawn (`CustomizeGuiOverlayEvent.Chat`): `x`, `y` are its
    /// bottom-left corner in GUI pixels, which a mod may move; `draw` paints under the chat.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::game) fn native_customize_chat_overlay(
        &self,
        gui_width: i32,
        gui_height: i32,
        partial_tick: f32,
        focused: bool,
        x: &mut i32,
        y: &mut i32,
        draw: &mut HudBatch,
    ) {
        self.fire_customize_chat_overlay(gui_width, gui_height, partial_tick, focused, x, y, draw);
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod customize_chat_overlay_tests {
    use mod_api::{ClientHost, CustomizeChatOverlayEvent, Hooks};
    use std::sync::{Arc, Mutex};
    use sunrise_client::hud::{HudBatch, HudVertex};

    /// A marker fill's ARGB: a fill's vertex colour is the same value both ways.
    pub const MARKER: u32 = 0xFFFF_00FF;

    pub type Seen = Arc<Mutex<Vec<(i32, i32, f32, bool, i32, i32)>>>;

    /// Lifts the chat 100 GUI pixels, drawing a marker under it and logging what it was told.
    pub struct Lift(pub Seen);

    #[mod_api::__subscriptions]
    impl Hooks for Lift {
        fn customize_chat_overlay(
            &self,
            _: &dyn ClientHost,
            event: &mut CustomizeChatOverlayEvent,
        ) {
            let (gui_width, gui_height, partial_tick, focused) = (
                event.gui_width,
                event.gui_height,
                event.partial_tick,
                event.focused,
            );
            let (x, y) = (event.x, event.y);
            self.0
                .lock()
                .unwrap()
                .push((gui_width, gui_height, partial_tick, focused, x, y));
            event.draw.fill([x as f32, y as f32, 4.0, 4.0], MARKER);
            event.y -= 100;
        }
    }

    /// The top of what the chat draws in GUI pixels, the batch's GUI scale, and its vertices.
    pub fn chat_draw(game: &mut crate::game::ClientGame<'_>) -> (Option<f32>, f32, Vec<HudVertex>) {
        let mut batch = HudBatch::scratch([1280, 720]);
        game.draw_chat(&mut batch);
        let top = batch.vertices.iter().map(|v| v.pos[1]).reduce(f32::min);
        (top, batch.scale, batch.vertices)
    }
}
