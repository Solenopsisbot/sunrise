use sunrise_level::particle_options::{ParticleOptions, ParticleType};

/// `ClientLevel.doAddParticle`'s head: the client's mods may move, re-aim, recolour,
/// resize, retime or drop the particle `options` asks for at `pos` with `velocity`
/// before the camera distance check and the Particles setting decide whether it is
/// created. The particle engine calls it through its `particle_add` slot, which
/// `ClientGame::sync_render_hooks` fills only while an enabled mod listens. The edit
/// crosses dispatch as plain data, so each field is validated here independently: an
/// invalid write keeps the game's value for that field without discarding the others.
pub fn native_client_particle_add(
    options: &ParticleOptions,
    edit: &mut mod_api::ParticleOptionsEdit,
    pos: &mut [f64; 3],
    velocity: &mut [f64; 3],
    override_limiter: bool,
    always_show: bool,
    cancel: &mut bool,
) {
    let original = *edit;
    crate::game::native_hooks::fire::fire_client_particle_add(
        options,
        edit,
        pos,
        velocity,
        override_limiter,
        always_show,
        cancel,
    );
    let color_valid = edit.color.iter().all(|c| c.is_finite())
        && (!options.ty.is_item_crumb() || edit.color.iter().all(|c| (0.0..=1.0).contains(c)));
    if !color_valid {
        edit.color = original.color;
    }
    if !edit.to_color.iter().all(|c| c.is_finite()) {
        edit.to_color = original.to_color;
    }
    if !edit.scale.is_finite() {
        edit.scale = original.scale;
    }
    if matches!(
        options.ty,
        ParticleType::Dust | ParticleType::DustColorTransition
    ) {
        edit.scale = edit.scale.clamp(0.01, 4.0);
    }
    if edit.lifetime.is_some_and(|lifetime| lifetime < 1) {
        edit.lifetime = original.lifetime;
    }
}
