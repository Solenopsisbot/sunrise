//! The `register_particle_providers` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Registers client particle providers (sprite-set factories and vanilla's item-fragment provider).
    #[notes = r#"## Particle providers

Register a common `ParticleType<T>` in `Hooks::register`, supplying its map and stream codecs.
`Hooks::register_particle_providers` registers the client factory with
`event.providers.register_sprite_set(ty, |sprites| Provider::new(sprites))`. The matching sprite
list is `assets/<namespace>/particles/<path>.json`. Spawn using `ty.options(value)`; a unit type
uses `ParticleMapCodec::unit()`, `ParticleStreamCodec::wire()` and `ty.options(())`.

The provider's `create_particle` receives a `ParticleSpawn<T>` containing a borrowed typed value,
client level, position, auxiliary inputs and provider RNG, plus a writable `ParticleTickView`.
It can edit the initialized particle and returns an owned `CustomParticle`, or `None` to decline.
The engine still owns the camera-distance, Particles-setting and group admission rules.
The instance's fields are its private state. It gets a live view on each tick; the default
runs `Particle.tick`. An override can advance age separately, move the particle and remove it.
Render output never decides whether a particle is alive. No instance or view crosses the network.

`CustomParticle::extract` borrows the particle and the current frame. The default submits the
normal quad with its sprite, lighting and interpolated pose. An override can emit zero or
more independently placed opaque or translucent quads. An invalid quad is omitted; a failed
callback does not commit that call's geometry. Resource reload does not replay the hook.

## The item-fragment provider

`event.providers.register_special_item(ty)` binds a registered `ParticleType<ItemStack>` to
vanilla's item-fragment provider (NeoForge's `registerSpecial(type, new BreakingItemParticle.Provider())`
over `ItemParticleOption`): every spawn draws one small tumbling crumb of the stack the type's
options carry, reusing Sunrise's existing `minecraft:item` (`BreakingItemParticle`) path for crumb
shape, motion, reload and missing-sprite behavior. Register the type with
`ParticleStreamCodec::item_stack()` so stacks cross peers by canonical item identifier, count,
damage and component patch rather than local `ItemKey` slots. The client resolves that stack's
ground model when the particle spawns, so resource packs and the stack's component overrides choose
the sprites. The provider needs no `particles/<path>.json`, binds no factory, receives no
`create_particle`, preserves the registered custom key through `client_particle_add` and Polytone
matching, and draws its crumbs untinted. Spawn it with `ty.options(stack)`, or from
`ParticleOptions::item_stack(ty.key(), stack)` against the registered key; invalid, oversized or
mismatched-type stacks are refused, and GUI scenes refuse both forms as `SceneError::BadParticle`.
A type takes one provider, so a later `register_sprite_set` or `register_special_item` for the
same type replaces the earlier binding."#]
    #[hook(
        target = "sunrise_gameplay_common::game::native_hooks::register_particle_providers::native_register_particle_providers",
        receiver = "associated",
        dispatch = "flat",
        side = "client",
        version = 4,
        contract = "listen",
        staged_surface = "providers",
        context = "registration",
        neoforge = "RegisterParticleProvidersEvent"
    )]
    fn register_particle_providers(providers: &mut dyn ParticleProviders);
}
