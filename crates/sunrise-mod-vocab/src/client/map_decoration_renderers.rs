//! Code-defined map decoration renderers, as a client mod registers them in
//! `register_map_decoration_renderers` (NeoForge's `RegisterMapDecorationRenderersEvent` and
//! `IMapDecorationRenderer`).
use crate::{BlockEntityDrawContext, MapInfo};
use std::{collections::BTreeMap, sync::Arc};

/// One map decoration's render state, handed to [`MapDecorationRenderer::render`].
// no wire: passed directly to native client map decoration renderers.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct MapDecorationRenderState<'a> {
    /// Canonical namespaced decoration type ID (e.g. `"minecraft:player"` or `"mymod:beacon"`).
    pub decoration_type: &'a str,
    /// Resolved GUI atlas sprite path for this decoration type.
    pub sprite: &'a str,
    /// Map X coordinate in half-pixels (`-128..=127`).
    pub x: i8,
    /// Map Y coordinate in half-pixels (`-128..=127`).
    pub y: i8,
    /// 4-bit clockwise rotation step (`0..16`, `22.5` degrees per step).
    pub rot: u8,
    /// Optional custom label text attached to the decoration.
    pub name: Option<&'a str>,
    /// Whether this decoration type is shown on framed maps (`MapDecorationType.showOnItemFrame`).
    pub shown_on_frame: bool,
    /// Zero-based draw order index of this decoration on the map.
    pub index: usize,
    /// Packed light supplied to map rendering (matches `draw.light()`).
    pub light: u32,
    /// The map's metadata and whether it is drawn in an item frame (`map.in_frame`).
    pub map: MapInfo<'a>,
}

impl<'a> MapDecorationRenderState<'a> {
    /// Construct a decoration render state for engine dispatch.
    // hidden: only the game's map drawing builds the state it hands a renderer.
    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        decoration_type: &'a str,
        sprite: &'a str,
        x: i8,
        y: i8,
        rot: u8,
        name: Option<&'a str>,
        shown_on_frame: bool,
        index: usize,
        light: u32,
        map: MapInfo<'a>,
    ) -> Self {
        Self {
            decoration_type,
            sprite,
            x,
            y,
            rot,
            name,
            shown_on_frame,
            index,
            light,
            map,
        }
    }
}

/// Renders one map decoration on held and framed maps (NeoForge's `IMapDecorationRenderer`).
pub trait MapDecorationRenderer: Send + Sync + 'static {
    /// Draw `decoration` onto the map through `draw`.
    ///
    /// `draw` starts with the map's pixel pose (`0..128`, Y down, `-Z` toward the viewer) and
    /// `decoration.light`, supporting pose-aware submissions of models, items, text, and custom
    /// quads/cubes. Return `Ok(true)` to suppress vanilla's sprite and label drawing for this
    /// decoration, or `Ok(false)` to keep what was submitted and also let vanilla draw it. On
    /// `Err` or panic, this decoration's submissions are rolled back and vanilla draws it instead.
    fn render(
        &self,
        decoration: &MapDecorationRenderState<'_>,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<bool, String>;
}

/// The map decoration renderer registry handed to `register_map_decoration_renderers`
/// (NeoForge's `RegisterMapDecorationRenderersEvent`).
pub trait MapDecorationRenderers {
    /// Register `renderer` for canonical map decoration type `decoration_type`
    /// (`"minecraft:player"`, `"mymod:beacon"`). A later registration for the same type replaces
    /// the earlier one.
    fn register(&mut self, decoration_type: String, renderer: Arc<dyn MapDecorationRenderer>);
}

// no wire: process-local callback storage; trait objects are invoked through host dispatch.
/// The game's [`MapDecorationRenderers`]: registrations keyed by map decoration type ID.
#[derive(Default)]
// exhaustive: its field is private; the game builds it.
pub struct MapDecorationRendererRegistry {
    renderers: crate::runtime::RegistrationMap<Arc<dyn MapDecorationRenderer>>,
}

const REGISTRATION: (crate::generated::HookId, &str) = (
    crate::generated::HookId::RegisterMapDecorationRenderers,
    "register_map_decoration_renderers",
);

fn normalize_decoration_type(id: String) -> String {
    crate::Identifier::parse(&id).map_or(id, |parsed| parsed.to_string())
}

#[derive(Default)]
struct RendererEdits(crate::runtime::RegistrationEdits<Arc<dyn MapDecorationRenderer>>);

impl MapDecorationRenderers for RendererEdits {
    fn register(&mut self, decoration_type: String, renderer: Arc<dyn MapDecorationRenderer>) {
        self.0
            .insert(normalize_decoration_type(decoration_type), renderer);
    }
}

impl MapDecorationRenderers for MapDecorationRendererRegistry {
    fn register(&mut self, decoration_type: String, renderer: Arc<dyn MapDecorationRenderer>) {
        self.renderers.finish(
            REGISTRATION,
            true,
            [(normalize_decoration_type(decoration_type), renderer)],
        );
    }
}

impl MapDecorationRendererRegistry {
    /// Apply the current listener's renderer edits only if its registration succeeds.
    // hidden: the engine stages one listener at a time; mods receive only the registrar trait.
    #[doc(hidden)]
    pub fn register_listener(
        &mut self,
        listen: &mut dyn FnMut(&mut dyn MapDecorationRenderers) -> bool,
    ) {
        let mut edits = RendererEdits::default();
        let publish = listen(&mut edits);
        self.renderers
            .finish(REGISTRATION, publish, edits.0.ordered());
    }

    /// Each type's winning renderer and its owning mod ID, or `None` outside a mod call.
    pub fn into_renderers(
        self,
    ) -> BTreeMap<String, (Option<&'static str>, Arc<dyn MapDecorationRenderer>)> {
        self.renderers.into_owned_values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Marked(bool);
    impl MapDecorationRenderer for Marked {
        fn render(
            &self,
            _decoration: &MapDecorationRenderState<'_>,
            _draw: &mut dyn BlockEntityDrawContext,
        ) -> Result<bool, String> {
            Ok(self.0)
        }
    }

    #[test]
    fn panicking_renderer_registration_keeps_the_seeded_winner_and_next_listener() {
        use crate::{Hooks, ModEntry, RegisterMapDecorationRenderersEvent, RegistrationContext};
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct Failing(Arc<AtomicUsize>);
        #[crate::__subscriptions]
        impl Hooks for Failing {
            fn register_map_decoration_renderers(
                &self,
                _: &RegistrationContext,
                event: &mut RegisterMapDecorationRenderersEvent<'_>,
            ) {
                self.0.fetch_add(1, Ordering::Relaxed);
                event
                    .renderers
                    .register("minecraft:player".into(), Arc::new(Marked(false)));
                event
                    .renderers
                    .register("test:leaked".into(), Arc::new(Marked(true)));
                panic!("map decoration renderer registration failed");
            }
        }

        struct Healthy {
            renderer: Arc<dyn MapDecorationRenderer>,
            calls: Arc<AtomicUsize>,
        }
        #[crate::__subscriptions]
        impl Hooks for Healthy {
            fn register_map_decoration_renderers(
                &self,
                _: &RegistrationContext,
                event: &mut RegisterMapDecorationRenderersEvent<'_>,
            ) {
                self.calls.fetch_add(1, Ordering::Relaxed);
                event
                    .renderers
                    .register("test:beacon".into(), Arc::new(Marked(false)));
                event
                    .renderers
                    .register("test:beacon".into(), self.renderer.clone());
            }
        }

        let seed: Arc<dyn MapDecorationRenderer> = Arc::new(Marked(true));
        let healthy: Arc<dyn MapDecorationRenderer> = Arc::new(Marked(true));
        let failed_calls = Arc::new(AtomicUsize::new(0));
        let healthy_calls = Arc::new(AtomicUsize::new(0));
        crate::testing::with_dispatch(
            vec![
                ModEntry::new("failed_renderer", Box::new(Failing(failed_calls.clone()))),
                ModEntry::new(
                    "healthy_renderer",
                    Box::new(Healthy {
                        renderer: healthy.clone(),
                        calls: healthy_calls.clone(),
                    }),
                ),
            ]
            .into(),
            || {
                let mut registry = MapDecorationRendererRegistry::default();
                registry.register("minecraft:player".into(), seed.clone());
                let context = RegistrationContext::new();
                crate::dispatch_register_map_decoration_renderers(&context, |listen| {
                    registry.register_listener(listen)
                });
                assert_eq!(
                    crate::__private::take_hook_panics(),
                    [crate::__private::HookPanicReport {
                        mod_id: "failed_renderer",
                        hook: "register_map_decoration_renderers",
                    }]
                );
                crate::dispatch_register_map_decoration_renderers(&context, |listen| {
                    registry.register_listener(listen)
                });
                assert_eq!(failed_calls.load(Ordering::Relaxed), 1);
                assert_eq!(healthy_calls.load(Ordering::Relaxed), 2);
                assert!(crate::__private::take_hook_panics().is_empty());
                let renderers = registry.into_renderers();
                assert_eq!(renderers.len(), 2);
                let (seed_owner, seeded) = &renderers["minecraft:player"];
                assert_eq!(*seed_owner, None);
                assert!(Arc::ptr_eq(seeded, &seed));
                let (healthy_owner, winner) = &renderers["test:beacon"];
                assert_eq!(*healthy_owner, Some("healthy_renderer"));
                assert!(Arc::ptr_eq(winner, &healthy));
            },
        );
    }

    #[test]
    fn a_later_registration_for_a_type_replaces_the_earlier_one() {
        let mut registry = MapDecorationRendererRegistry::default();
        let first: Arc<dyn MapDecorationRenderer> = Arc::new(Marked(false));
        let second: Arc<dyn MapDecorationRenderer> = Arc::new(Marked(true));
        let third: Arc<dyn MapDecorationRenderer> = Arc::new(Marked(false));
        let fourth: Arc<dyn MapDecorationRenderer> = Arc::new(Marked(true));
        registry.register("minecraft:mansion".into(), first);
        registry.register("mansion".into(), second.clone());
        registry.register("player".into(), third);
        registry.register("minecraft:player".into(), fourth.clone());
        let renderers = registry.into_renderers();
        assert_eq!(renderers.len(), 2);
        assert!(Arc::ptr_eq(&renderers["minecraft:mansion"].1, &second));
        assert!(Arc::ptr_eq(&renderers["minecraft:player"].1, &fourth));
    }
}
