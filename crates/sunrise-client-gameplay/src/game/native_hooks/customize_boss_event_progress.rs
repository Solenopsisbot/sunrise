#[cfg(feature = "client")]
use sunrise_client::hud::HudBatch;

#[cfg(feature = "client")]
impl crate::game::ClientGame<'_> {
    /// One boss bar is about to be drawn (`CustomizeGuiOverlayEvent.BossEventProgress`): `x`,
    /// `y` are its top-left corner and `increment` the spacing to the next bar, in GUI pixels,
    /// which a mod may change; `draw` paints under this bar, and `cancel` skips drawing it.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::game) fn native_customize_boss_event_progress(
        &self,
        bar: &mod_api::ClientBossBar,
        gui_width: i32,
        gui_height: i32,
        partial_tick: f32,
        x: &mut i32,
        y: &mut i32,
        increment: &mut i32,
        draw: &mut HudBatch,
        cancel: &mut bool,
    ) {
        self.fire_customize_boss_event_progress(
            bar,
            gui_width,
            gui_height,
            partial_tick,
            x,
            y,
            increment,
            draw,
            cancel,
        );
    }
}
