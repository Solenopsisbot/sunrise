//! Server-side mod entity-selector filtering (`@allies`, NeoForge's `EntitySelectorManager`).
use super::commands::Target;
use crate::game::ServerGame;
use sunrise_command::args::Selector;

impl ServerGame<'_> {
    /// What a selector found, in listed order; for a mod's token, only what its type keeps.
    pub(in crate::game) fn native_selector_kept(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        s: &Selector,
        selected: Vec<(Target, f64)>,
    ) -> Vec<(Target, f64)> {
        let Some(token) = &s.token else {
            return selected;
        };
        let Some((owner, selector)) = mod_api::__private::entity_selector_type(token) else {
            return Vec::new();
        };
        if !owner.is_enabled() {
            return Vec::new();
        }
        let Ok(source) = self.native_command_origin(lp, self.common.ui.registries.permission)
        else {
            return Vec::new();
        };
        let mut kept = Vec::new();
        for (target, distance) in selected {
            if !owner.is_enabled() {
                break;
            }
            let Some(entity) = self.native_command_entity_target(lp, target) else {
                continue;
            };
            let host: &mut dyn mod_api::ServerHost = &mut crate::game::server_side::ServerAt {
                g: &mut *self,
                lp: &mut *lp,
            };
            match owner.call("entity_selector", "entity_selector.matches", || {
                selector.matches(host, &source, entity)
            }) {
                Ok(true) => kept.push((target, distance)),
                Ok(false) => {}
                Err(why) => {
                    log::warn!("entity selector @{token} failed: {why}");
                    if !owner.is_enabled() {
                        break;
                    }
                }
            }
        }
        kept
    }
}
