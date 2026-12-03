//! Reuse the game's stack model resolution for mod particle requests.
use crate::game::ClientGame;
use sunrise_items::items::ItemStack;
use sunrise_level::particle_options::ParticleOptions;

impl ClientGame<'_> {
    pub fn item_particle_options(&self, stack: &ItemStack) -> Option<ParticleOptions> {
        Some(self.item_particle(stack))
    }

    /// The options this client draws for a request: a type bound to vanilla's item-fragment
    /// provider (`ParticleProviders::register_special_item`) becomes vanilla's item crumb options
    /// for the stack its value carries, the stack's ground model resolved through this client's
    /// packs and the stack's components. `None` when such a request's stack cannot be drawn here.
    /// Every other request, a vanilla crumb already resolved to its sprites included, passes
    /// through as it came.
    pub(in crate::game) fn resolved_particle_options<'a>(
        &self,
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
        let stack = mod_api::__private::item_stack_of(value)?;
        let stack = stack.try_into_engine(self.common.res.items()).ok()?;
        Some(Cow::Owned(ParticleOptions {
            override_limiter: options.override_limiter,
            ..self.item_particle(&stack)
        }))
    }
}
