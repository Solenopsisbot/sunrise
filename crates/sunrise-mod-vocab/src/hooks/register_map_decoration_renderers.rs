//! The `register_map_decoration_renderers` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Register client renderers for map decoration types (NeoForge's
    /// `RegisterMapDecorationRenderersEvent` and `IMapDecorationRenderer`).
    ///
    /// Registrations are keyed by canonical decoration type ID (`"minecraft:player"`,
    /// `"mymod:beacon"`), not by sprite path, so both vanilla and mod-registered
    /// (`map_decoration_types`) types can be customized. A later registration for the same type
    /// replaces the earlier one. Fired once at client startup after `map_decoration_types`;
    /// unknown or invalid type IDs are logged and ignored. If a listener panics, none of its
    /// registrations take effect.
    #[hook(
        target = "sunrise_gameplay_common::game::native_hooks::register_map_decoration_renderers::native_register_map_decoration_renderers",
        receiver = "associated",
        dispatch = "flat",
        side = "client",
        contract = "listen",
        staged_surface = "renderers",
        context = "registration",
        neoforge = "RegisterMapDecorationRenderersEvent"
    )]
    fn register_map_decoration_renderers(renderers: &mut dyn MapDecorationRenderers);
}
