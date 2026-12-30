use super::*;

impl crate::game::ClientGame<'_> {
    pub(in crate::game) fn window_hovered(&self) -> bool {
        self.client.window_hovered
    }

    pub(in crate::game) fn window_occluded(&self) -> bool {
        self.client.window_occluded
    }

    /// The same screen identifier provided to screen hooks.
    pub(in crate::game) fn observed_screen_id(
        &self,
        lp: &crate::game::ClientTurn,
    ) -> Option<ScreenId> {
        self.observed_screen_view(lp).map(|view| ScreenId {
            id: view.id.to_owned(),
        })
    }

    /// Identity of the open screen instance (`ScreenState::identity`): new on
    /// every screen open and replacement, kept across resize and widget
    /// rebuilds, and given back to a screen when the overlay over it closes.
    /// `None` exactly when `observed_screen_id` is `None`.
    pub(in crate::game) fn current_screen_instance(
        &self,
        lp: &crate::game::ClientTurn,
    ) -> Option<mod_api::ScreenInstanceId> {
        self.observed_screen_view(lp)
            .map(|_| mod_api::ScreenInstanceId::from_raw(self.client.screen_state.0.identity))
    }
    /// The last window focus state reported by the window system.
    pub(in crate::game) fn window_focused(&self) -> bool {
        self.client.focused
    }
}
