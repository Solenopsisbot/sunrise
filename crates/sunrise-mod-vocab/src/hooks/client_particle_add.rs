//! Every particle the client is asked to add (`ClientLevel.doAddParticle`).

pub trait Hooks {
    /// A particle is about to enter this client's world (`ClientLevel.doAddParticle`): every
    /// one, whether the server sent it, a block's or entity's ambient tick, an explosion or
    /// another mod's `ClientHost::add_particle` asked for it. `options` is the particle's
    /// type and data, read-only: a mod that wants a different particle cancels this one and
    /// adds its own, and one that only recolours, resizes or retimes it writes `edit`
    /// instead. `edit.color`, `edit.to_color` and `edit.scale` start at the options' values
    /// and are taken where the particle's provider reads them; the kind and its other
    /// parameters stay the game's. `edit.lifetime` starts empty, keeping the lifetime the
    /// provider gives the created particle; set it to a tick count to replace that lifetime.
    /// Each field is taken independently: a non-finite colour keeps the game's colour
    /// without discarding a valid scale or lifetime write, and the same holds per field.
    /// An item crumb's colour must stay finite and in `0..=1` or that field keeps the
    /// game's value. Scale is clamped to `0.01..=4` only for dust and dust colour
    /// transitions; types sharing the scale field for roll (sculk charge), delay (shriek)
    /// or spell power stay unclamped. A lifetime below one tick keeps the provider's.
    /// Typed and mod particle providers do not read the colour or scale fields, so those
    /// edits do not reach them; a lifetime edit still replaces the created particle's
    /// lifetime. Types that spawn through an emitter or starter instead of creating the
    /// particle directly, and a resource pack's GPU particles, keep their own lifetime.
    /// Move the particle by writing `pos`, or change `velocity`. Return [`Flow::Cancel`](mod_api::Flow::Cancel) to drop it before
    /// it is created; a cancelled particle's edits are discarded. Later listeners see
    /// earlier listeners' writes. `override_limiter` and `always_show` are vanilla's flags
    /// for this request; they are not writable. The hook runs before the 32-block camera
    /// distance check and the Particles setting, so a moved particle is checked at the
    /// position the listener left; the setting's random roll is made once, as in vanilla.
    /// A position or velocity left non-finite drops the particle. A panicking listener is
    /// contained and the particle goes on as that listener found it. The listener has no
    /// host: it runs inside the particle engine, so a mod keeps what it needs (a wind, a
    /// limit) in its own state, updated from `client_tick`. With no enabled listener the
    /// cost is one check per particle. Client-side. Diverges from upstream: new hook.
    #[hook(
        receiver = "associated",
        dispatch = "flat",
        side = "client",
        version = 2,
        contract = "cancel",
        out = "cancel",
        cancellable = true
    )]
    fn client_particle_add(
        options: &ParticleOptions,
        edit: &mut ParticleOptionsEdit,
        pos: &mut [f64; 3],
        velocity: &mut [f64; 3],
        override_limiter: bool,
        always_show: bool,
        cancel: &mut bool,
    );
}
