use super::*;

/// Collect client map decoration renderer registrations (`RegisterMapDecorationRenderersEvent`).
pub fn native_register_map_decoration_renderers(
    context: &mod_api::RegistrationContext,
    renderers: &mut mod_api::MapDecorationRendererRegistry,
) {
    crate::game::native_hooks::fire::fire_register_map_decoration_renderers(context, |listen| {
        renderers.register_listener(listen)
    });
}
