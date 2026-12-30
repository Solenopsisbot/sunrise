//! The render crate's mod hook slots (`sunrise_client_render::mod_hooks`), filled while a mod listens.
use crate::game::ClientGame;
use mod_api::HookId;
use sunrise_client_render::mod_hooks::{ModHooks, ParticleAdd, ParticleOutcome};
use sunrise_level::particle_options::ParticleOptions;

impl ClientGame<'_> {
    /// Fill the render crate's particle hook slot while an enabled mod of this window
    /// listens to `client_particle_add`, and clear it otherwise. Run once per client
    /// tick, so a mod switched off or unloaded stops costing the hook from the next
    /// tick on; the dispatch itself already skips a switched-off mod in between.
    pub(in crate::game) fn sync_render_hooks(&mut self) {
        let window = self.common.native_window();
        let listened = window && mod_api::__private::enabled_listened(HookId::ClientParticleAdd);
        self.client.particles.0.set_mod_hooks(ModHooks {
            particle_add: listened.then_some(particle_add as ParticleAdd),
        });
    }
}

/// [`ModHooks::particle_add`]: `client_particle_add`, dropping on cancel and otherwise
/// returning the validated edit, or keeping the particle when nothing was written.
fn particle_add(
    options: &ParticleOptions,
    pos: &mut [f64; 3],
    velocity: &mut [f64; 3],
    override_limiter: bool,
    always_show: bool,
) -> ParticleOutcome {
    let mut edit =
        mod_api::ParticleOptionsEdit::new(options.color, options.to_color, options.scale);
    let mut cancel = false;
    crate::game::native_hooks::client_particle_add::native_client_particle_add(
        options,
        &mut edit,
        pos,
        velocity,
        override_limiter,
        always_show,
        &mut cancel,
    );
    if cancel {
        ParticleOutcome::Drop
    } else if edit.color == options.color
        && edit.to_color == options.to_color
        && edit.scale == options.scale
        && edit.lifetime.is_none()
    {
        ParticleOutcome::Keep
    } else {
        ParticleOutcome::Edit {
            color: edit.color,
            to_color: edit.to_color,
            scale: edit.scale,
            lifetime: edit.lifetime,
        }
    }
}
