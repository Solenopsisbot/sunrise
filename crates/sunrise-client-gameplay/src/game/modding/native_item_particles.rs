//! Reuse the game's stack model resolution for mod particle requests.
use crate::game::ClientGame;
use sunrise_items::items::ItemStack;
use sunrise_level::particle_options::ParticleOptions;

impl ClientGame<'_> {
    pub fn item_particle_options(
        &self,
        lp: &crate::game::ClientTurn,
        stack: &ItemStack,
    ) -> Option<ParticleOptions> {
        Some(self.item_particle(lp, stack))
    }

    /// Attach resolved item-fragment sprites while keeping a registered type's identity intact.
    pub(in crate::game) fn resolved_particle_options<'a>(
        &self,
        lp: &crate::game::ClientTurn,
        options: &'a ParticleOptions,
    ) -> Option<std::borrow::Cow<'a, ParticleOptions>> {
        use std::borrow::Cow;
        use sunrise_gameplay_common::game::api_values::TryIntoEngine;
        let Some(value) = &options.typed_particle else {
            return Some(Cow::Borrowed(options));
        };
        if !self.client.particles.0.is_item_fragment(value.key()) {
            return Some(Cow::Borrowed(options));
        }
        let Some(stack) = mod_api::__private::item_stack_of(value) else {
            log::warn!(
                "particle {:?} is bound to the item-fragment provider but carries no item stack; not drawn",
                value.key()
            );
            return None;
        };
        let stack = match stack.try_into_engine(self.common.res.items()) {
            Ok(stack) => stack,
            Err(error) => {
                log::warn!(
                    "particle {:?} carries an item stack that does not resolve; not drawn: {error:?}",
                    value.key()
                );
                return None;
            }
        };
        let item = self.item_particle(lp, &stack);
        Some(Cow::Owned(ParticleOptions {
            item: item.item,
            source: item.source,
            ..options.clone()
        }))
    }
}
