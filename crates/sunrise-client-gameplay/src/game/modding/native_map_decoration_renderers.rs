//! Mod-registered map decoration renderers (`RegisterMapDecorationRenderersEvent`),
//! resolved by canonical decoration type ID (`minecraft:player`, `mymod:beacon`).
use crate::game::{
    ClientGame,
    client_side::native_block_entity_draw::{
        BlockEntityDraw, count_tagged_quads, forget_nested_draws_from, release_additive,
    },
    host::draw::GameBlockEntityDrawContext,
};
use glam::{DVec3, Mat4};
use mod_api::{
    __private::game::{CallbackOwner, contain_unwind},
    MapDecorationRenderState, MapDecorationRenderer, MapInfo,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};
use sunrise_client::{block_entity_render::diffuse_lights, mesher::Vertex};
use sunrise_core::identifier::Identifier;
use sunrise_gameplay_common::game::maps::{decoration_sprite, is_known_decoration_type};

/// A registered map decoration renderer paired with its owning mod's panic guard.
#[derive(Clone)]
pub struct RegisteredMapDecorationRenderer {
    renderer: Arc<dyn MapDecorationRenderer>,
    owner: Option<CallbackOwner>,
}

impl RegisteredMapDecorationRenderer {
    pub fn new(renderer: Arc<dyn MapDecorationRenderer>, owner: Option<CallbackOwner>) -> Self {
        Self { renderer, owner }
    }

    pub fn is_enabled(&self) -> bool {
        self.owner.as_ref().is_none_or(CallbackOwner::is_enabled)
    }
}

#[derive(Default)]
struct RendererTable {
    by_type: BTreeMap<String, RegisteredMapDecorationRenderer>, // LOOKUP
    by_sprite: BTreeMap<&'static str, (String, RegisteredMapDecorationRenderer)>, // LOOKUP
}

impl RendererTable {
    fn is_empty(&self) -> bool {
        self.by_type.is_empty()
    }
}

static REGISTERED: OnceLock<RendererTable> = OnceLock::new();

#[cfg(test)]
std::thread_local! {
    static TEST_RENDERERS: std::cell::RefCell<Option<RendererTable>> =
        const { std::cell::RefCell::new(None) };
}

fn build_table(
    renderers: BTreeMap<String, (Option<&'static str>, Arc<dyn MapDecorationRenderer>)>, // LOOKUP
) -> RendererTable {
    let mut table = RendererTable::default();
    // ORDER-FREE: sorted keys, collected into the lookup tables
    for (raw_id, (owner, renderer)) in renderers {
        let Ok(canonical) = Identifier::parse(&raw_id) else {
            log::warn!(
                "Sunrise: register_map_decoration_renderers: ignoring invalid decoration type id '{raw_id}'"
            );
            continue;
        };
        let canonical = canonical.to_string();
        if !is_known_decoration_type(&canonical) {
            log::warn!(
                "Sunrise: register_map_decoration_renderers: ignoring unknown decoration type '{canonical}'"
            );
            continue;
        }
        let Some(sprite) = decoration_sprite(&canonical) else {
            continue;
        };
        let entry =
            RegisteredMapDecorationRenderer::new(renderer, owner.map(CallbackOwner::for_mod));
        table.by_type.insert(canonical.clone(), entry.clone());
        table.by_sprite.insert(sprite, (canonical, entry));
    }
    table
}

/// Freeze the mods' map decoration renderer registrations once at startup.
pub(in crate::game) fn register(
    renderers: BTreeMap<String, (Option<&'static str>, Arc<dyn MapDecorationRenderer>)>, // LOOKUP
) -> bool {
    REGISTERED.set(build_table(renderers)).is_ok()
}

/// Whether any map decoration renderer is registered on this side.
pub(in crate::game::client_side) fn has_any() -> bool {
    #[cfg(test)]
    if let Some(any) = TEST_RENDERERS.with_borrow(|slot| slot.as_ref().map(|t| !t.is_empty())) {
        return any;
    }
    REGISTERED.get().is_some_and(|table| !table.is_empty())
}

/// Look up the active renderer for canonical decoration type ID `canonical_type`.
#[cfg(test)]
pub(in crate::game::client_side) fn renderer_for(
    canonical_type: &str,
) -> Option<RegisteredMapDecorationRenderer> {
    if let Some(found) = TEST_RENDERERS.with_borrow(|slot| {
        slot.as_ref().map(|table| {
            table
                .by_type
                .get(canonical_type)
                .filter(|entry| entry.is_enabled())
                .cloned()
        })
    }) {
        return found;
    }
    REGISTERED
        .get()?
        .by_type
        .get(canonical_type)
        .filter(|entry| entry.is_enabled())
        .cloned()
}

fn renderer_for_sprite(sprite: &str) -> Option<(String, RegisteredMapDecorationRenderer)> {
    #[cfg(test)]
    if let Some(found) = TEST_RENDERERS.with_borrow(|slot| {
        slot.as_ref().map(|table| {
            table
                .by_sprite
                .get(sprite)
                .filter(|(_, entry)| entry.is_enabled())
                .cloned()
        })
    }) {
        return found;
    }
    REGISTERED
        .get()?
        .by_sprite
        .get(sprite)
        .filter(|(_, entry)| entry.is_enabled())
        .cloned()
}

/// Run `f` with a thread-local map decoration renderer table installed for testing.
#[cfg(test)]
pub(crate) fn with_test_renderers<R>(
    renderers: BTreeMap<String, (Option<&'static str>, Arc<dyn MapDecorationRenderer>)>, // LOOKUP
    f: impl FnOnce() -> R,
) -> R {
    let table = build_table(renderers);
    let previous = TEST_RENDERERS.with_borrow_mut(|slot| slot.replace(table));
    struct Reset(Option<RendererTable>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_RENDERERS.with_borrow_mut(|slot| *slot = self.0.take());
        }
    }
    let _reset = Reset(previous);
    f()
}

/// The surface a decoration's renderer draws on. A map's pose is scaled by 1/128, so it is not a
/// rigid pose to track normals from (`track_normal_pose`): model parts would lose their shading.
fn decoration_surface(
    view: mod_api::WorldRenderView<'_>,
    light: u32,
    block: [i32; 3],
    map_pose: Mat4,
    lights: (glam::Vec3, glam::Vec3),
    vertices: Vec<Vertex>,
) -> BlockEntityDraw<'_> {
    BlockEntityDraw::posed_with_view(view, light, block, map_pose, lights, vertices)
}

/// Ends a renderer's draw that began at vertex `start`: its answer with its geometry in `out`, or
/// none with everything it drew taken back (its vertices, the additive quads it reserved and the
/// draws it nested) when it failed or panicked.
fn settle_draw(
    surface: BlockEntityDraw<'_>,
    result: Result<Result<bool, String>, String>,
    start: usize,
    owner: Option<&CallbackOwner>,
    decoration_type: &str,
    out: &mut Vec<Vertex>,
) -> Option<bool> {
    *out = surface.into_vertices();
    match (result, owner) {
        (Ok(Ok(handled)), _) => return Some(handled),
        (Ok(Err(error)), Some(owner)) => log::warn!(
            "Sunrise: mod {}'s map_decoration_renderer for {decoration_type} failed ({error}); falling back to vanilla",
            owner.id()
        ),
        (Ok(Err(error)), None) => log::warn!(
            "Sunrise: map_decoration_renderer for {decoration_type} failed ({error}); falling back to vanilla"
        ),
        // The owner logged its panic.
        (Err(_), Some(_)) => {}
        (Err(error), None) => log::error!(
            "Sunrise: map_decoration_renderer for {decoration_type} panicked ({error}); falling back to vanilla"
        ),
    }
    release_additive(count_tagged_quads(&out[start..]));
    out.truncate(start);
    // What the renderer nested went with its geometry.
    forget_nested_draws_from(start);
    None
}

impl ClientGame<'_> {
    /// Invoke a registered [`MapDecorationRenderer`] for `sprite` if one exists.
    ///
    /// Returns `Some(true)` if the renderer handled the decoration and vanilla should be skipped,
    /// `Some(false)` if custom submissions were kept and vanilla should also draw, or `None` if no
    /// renderer is registered or the renderer failed/panicked (rolled back to vanilla).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::game::client_side) fn render_map_decoration(
        &self,
        lp: &crate::game::ClientTurn,
        map: &MapInfo<'_>,
        sprite: &str,
        x: i8,
        y: i8,
        rot: u8,
        name: Option<&str>,
        shown_on_frame: bool,
        index: usize,
        map_pose: Mat4,
        light: u32,
        out: &mut Vec<Vertex>,
    ) -> Option<bool> {
        if !has_any() {
            return None;
        }
        let (canonical, resolved) = renderer_for_sprite(sprite)?;
        let start = out.len();
        let eye = self.common.eye_position(&lp.common).unwrap_or_default();
        let camera = self
            .client
            .native_camera_frame
            .as_ref()
            .map_or_else(|| DVec3::from_array(eye), |c| DVec3::from(c.position));
        let partial = self
            .client
            .native_camera_frame
            .as_ref()
            .map_or(0.0, |c| c.partial_tick);
        let state = MapDecorationRenderState::new(
            &canonical,
            sprite,
            x,
            y,
            rot,
            name,
            shown_on_frame,
            index,
            light,
            *map,
        );
        let owner = resolved.owner.as_ref();
        self.with_world_view(lp, camera, partial, None, |view| {
            let mut surface = decoration_surface(
                view,
                light,
                eye.map(|c| c.floor() as i32),
                map_pose,
                diffuse_lights(self.nether_lighting(lp)),
                std::mem::take(out),
            )
            .with_quad_budget(
                self.entity_quad_capacity(),
                self.entity_batch_reserved_quads(),
            );
            if !map.in_frame {
                surface = surface.in_first_person();
            }
            let run = || {
                resolved.renderer.render(
                    &state,
                    &mut GameBlockEntityDrawContext::new(lp, self, &mut surface),
                )
            };
            let result = match owner {
                Some(owner) => owner.call("map_decoration_renderer", "render", run),
                None => contain_unwind(run),
            };
            settle_draw(surface, result, start, owner, &canonical, out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{BlockEntityDrawContext, CubeFace};
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    use sunrise_gameplay_common::game::maps::canonical_decoration_type;

    struct Recording {
        suppress: bool,
        fail: bool,
        panic: bool,
        calls: Arc<AtomicUsize>,
        seen: Arc<Mutex<Vec<(String, usize, u32, bool)>>>,
    }

    impl MapDecorationRenderer for Recording {
        fn render(
            &self,
            decoration: &MapDecorationRenderState<'_>,
            draw: &mut dyn BlockEntityDrawContext,
        ) -> Result<bool, String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.seen.lock().unwrap().push((
                decoration.decoration_type.to_owned(),
                decoration.index,
                decoration.light,
                decoration.map.in_frame,
            ));
            draw.push();
            draw.translate([
                f32::from(decoration.x) / 2.0 + 64.0,
                f32::from(decoration.y) / 2.0 + 64.0,
                -0.05,
            ]);
            let face = Some(CubeFace::new("block/stone"));
            draw.cube([-1.0, -1.0, 0.0], [1.0, 1.0, 1.0], [face; 6], 0xFFFF_FFFF);
            draw.pop();
            if self.panic {
                panic!("intentional render panic");
            }
            if self.fail {
                return Err("intentional failure".into());
            }
            Ok(self.suppress)
        }
    }

    #[test]
    fn table_canonicalizes_vanilla_types_and_rejects_sprites_or_unknown_ids() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mk = |suppress| -> Arc<dyn MapDecorationRenderer> {
            Arc::new(Recording {
                suppress,
                fail: false,
                panic: false,
                calls: Arc::new(AtomicUsize::new(0)),
                seen: Arc::clone(&seen),
            })
        };
        let mut raw: BTreeMap<String, (Option<&'static str>, Arc<dyn MapDecorationRenderer>)> =
            BTreeMap::new();
        raw.insert("minecraft:player".into(), (Some("mod_a"), mk(true)));
        raw.insert("mansion".into(), (Some("mod_b"), mk(false)));
        raw.insert("map/decorations/player".into(), (Some("mod_c"), mk(true)));
        raw.insert("unknown:missing".into(), (Some("mod_d"), mk(true)));
        raw.insert("bad id!!".into(), (Some("mod_e"), mk(true)));

        with_test_renderers(BTreeMap::new(), || {
            assert!(!has_any());
            assert!(renderer_for("minecraft:player").is_none());
        });

        with_test_renderers(raw, || {
            assert!(has_any());
            assert!(renderer_for("minecraft:player").is_some());
            assert!(renderer_for("minecraft:mansion").is_some());
            assert!(renderer_for("map/decorations/player").is_none());
            assert!(renderer_for("unknown:missing").is_none());
            assert_eq!(
                canonical_decoration_type("map/decorations/player").as_deref(),
                Some("minecraft:player")
            );
            assert_eq!(
                canonical_decoration_type("map/decorations/woodland_mansion").as_deref(),
                Some("minecraft:mansion")
            );
        });
    }

    /// A model part on a map's scaled pose is shaded as on the same pose without the scale.
    #[test]
    fn a_scaled_map_pose_keeps_a_model_parts_shading() {
        use crate::game::client_side::native_block_entity_draw::{
            draw_model_part,
            tests::{draw, sprite},
        };
        use mod_api::{CubeListBuilder, LayerDefinition, MeshDefinition, PartPose};
        let mut mesh = MeshDefinition::new();
        let root = mesh.root();
        mesh.add_or_replace_child(
            root,
            "marker",
            CubeListBuilder::create().add_box([0.0; 3], [16.0; 3]),
            PartPose::ZERO,
        );
        let model = LayerDefinition::create(mesh, 64, 64).bake_root();
        let base = draw();
        let colors = |pose: Mat4| {
            let mut surface = decoration_surface(
                *base.view(),
                0x00F0_00F0,
                [0; 3],
                pose,
                diffuse_lights(false),
                Vec::new(),
            );
            draw_model_part(&mut surface, &model, sprite(), 0xFFFF_FFFF);
            let colors: Vec<u32> = surface.into_vertices().iter().map(|v| v.color).collect();
            assert_eq!(colors.len(), 24);
            colors
        };
        let scaled = colors(Mat4::from_scale(glam::Vec3::splat(0.007_812_5)));
        assert_eq!(scaled, colors(Mat4::IDENTITY));
        assert!(
            scaled.contains(&0xFFFF_FFFF),
            "the up face is fully lit: {scaled:x?}"
        );
        assert!(
            scaled.contains(&0xFF66_6666),
            "the down face is darkest: {scaled:x?}"
        );
    }

    /// A failed or panicked renderer gives back its additive quads and nested draws, and leaves
    /// those of the draws before it.
    #[test]
    fn a_failed_renderer_takes_back_its_additive_quads_and_nested_draws() {
        use crate::game::client_side::native_block_entity_draw::{
            AdditivePassRouted, additive_quads_during, nested_draws_mark, record_nested_draw,
            route_additive_pass, tests::draw, tests::tagged_quad, with_nested_draws_since,
        };
        use sunrise_client::gfx::ADDITIVE_PASS;
        for (result, kept) in [
            (Ok(Ok(true)), true),
            (Ok(Err("refused".to_owned())), false),
            (Err("panicked".to_owned()), false),
        ] {
            let _pass = AdditivePassRouted::enter();
            // An earlier draw's additive quad, recorded as nested.
            let base = draw();
            let mut out = tagged_quad(ADDITIVE_PASS, 0.0).to_vec();
            draw().begin_additive_pass(1);
            record_nested_draw(nested_draws_mark(), 0, 4);
            let start = out.len();

            let (answer, held) = additive_quads_during(|| {
                let mut surface = decoration_surface(
                    *base.view(),
                    0x00F0_00F0,
                    [0; 3],
                    Mat4::IDENTITY,
                    diffuse_lights(false),
                    std::mem::take(&mut out),
                );
                surface.begin_additive_pass(1);
                surface
                    .vertices_mut()
                    .extend(tagged_quad(ADDITIVE_PASS, 1.0));
                record_nested_draw(nested_draws_mark(), start, start + 4);
                settle_draw(surface, result, start, None, "minecraft:red_x", &mut out)
            });
            assert_eq!(answer, kept.then_some(true));
            assert_eq!(held, usize::from(kept), "additive quads still reserved");
            assert_eq!(out.len(), if kept { 8 } else { 4 });
            let nested = with_nested_draws_since(0, <[(usize, usize)]>::to_vec);
            assert_eq!(
                nested,
                if kept {
                    vec![(0, 4), (4, 8)]
                } else {
                    vec![(0, 4)]
                }
            );
            // The earlier draw's quad is still reserved, so the frame still moves it.
            let mut additive = Vec::new();
            route_additive_pass(&mut out, &mut additive);
            assert_eq!(additive.len(), if kept { 8 } else { 4 });
        }
    }

    #[test]
    #[ignore = "daily"]
    fn map_vertices_renders_registered_types_and_respects_suppress_and_fallback() {
        use sunrise_gameplay_common::game::maps::{Decoration, Key, MapData};

        crate::game::native_entity_refs::tests::with_client_game(|game| {
            game.with_here(|game, lp| {
                let mut map = MapData::fresh(0.0, 0.0, 0, "minecraft:overworld");
                map.decorations.push(Decoration {
                    sprite: "map/decorations/woodland_mansion",
                    x: 10,
                    y: -20,
                    rot: 4,
                    name: Some("Keep".into()),
                    key: Key::Remote,
                });
                map.decorations.push(Decoration {
                    sprite: "map/decorations/red_x",
                    x: -12,
                    y: 8,
                    rot: 0,
                    name: None,
                    key: Key::Remote,
                });
                game.common.maps.data.insert(42, map);

                let mut vanilla_out = Vec::new();
                game.map_vertices(lp, 42, false, Mat4::IDENTITY, 0x00F0_00F0, &mut vanilla_out);
                assert!(vanilla_out.len() > 4, "vanilla draws canvas + decorations");

                let seen = Arc::new(Mutex::new(Vec::new()));
                let mut suppress_map = BTreeMap::new();
                suppress_map.insert(
                    "minecraft:mansion".into(),
                    (
                        None,
                        Arc::new(Recording {
                            suppress: true,
                            fail: false,
                            panic: false,
                            calls: Arc::new(AtomicUsize::new(0)),
                            seen: Arc::clone(&seen),
                        }) as Arc<dyn MapDecorationRenderer>,
                    ),
                );
                with_test_renderers(suppress_map, || {
                    let mut held_out = Vec::new();
                    game.map_vertices(lp, 42, false, Mat4::IDENTITY, 0x00F0_00F0, &mut held_out);
                    let mut frame_out = Vec::new();
                    game.map_vertices(lp, 42, true, Mat4::IDENTITY, 0x00D0_00F0, &mut frame_out);
                    let calls = seen.lock().unwrap();
                    assert_eq!(
                        calls.as_slice(),
                        [
                            ("minecraft:mansion".to_owned(), 0, 0x00F0_00F0, false),
                            ("minecraft:mansion".to_owned(), 0, 0x00D0_00F0, true),
                        ]
                    );
                    assert!(!held_out.is_empty());
                    assert!(!frame_out.is_empty());
                });

                // Ok(false) keeps custom submissions AND vanilla drawing, advancing index across entries.
                let additive_seen = Arc::new(Mutex::new(Vec::new()));
                let mut additive_map = BTreeMap::new();
                for ty in ["minecraft:mansion", "minecraft:red_x"] {
                    additive_map.insert(
                        ty.into(),
                        (
                            None,
                            Arc::new(Recording {
                                suppress: false,
                                fail: false,
                                panic: false,
                                calls: Arc::new(AtomicUsize::new(0)),
                                seen: Arc::clone(&additive_seen),
                            }) as Arc<dyn MapDecorationRenderer>,
                        ),
                    );
                }
                with_test_renderers(additive_map, || {
                    let mut additive_out = Vec::new();
                    game.map_vertices(
                        lp,
                        42,
                        false,
                        Mat4::IDENTITY,
                        0x00F0_00F0,
                        &mut additive_out,
                    );
                    assert!(
                        additive_out.len() > vanilla_out.len(),
                        "Ok(false) keeps both custom geometry and vanilla decoration"
                    );
                    let calls = additive_seen.lock().unwrap();
                    assert_eq!(
                        calls.as_slice(),
                        [
                            ("minecraft:mansion".to_owned(), 0, 0x00F0_00F0, false),
                            ("minecraft:red_x".to_owned(), 1, 0x00F0_00F0, false),
                        ]
                    );
                });

                // Returning Err rolls back custom geometry and falls back to vanilla identically.
                let mut failing_map = BTreeMap::new();
                failing_map.insert(
                    "minecraft:mansion".into(),
                    (
                        None,
                        Arc::new(Recording {
                            suppress: true,
                            fail: true,
                            panic: false,
                            calls: Arc::new(AtomicUsize::new(0)),
                            seen: Arc::new(Mutex::new(Vec::new())),
                        }) as Arc<dyn MapDecorationRenderer>,
                    ),
                );
                with_test_renderers(failing_map, || {
                    let mut fallback_out = Vec::new();
                    game.map_vertices(
                        lp,
                        42,
                        false,
                        Mat4::IDENTITY,
                        0x00F0_00F0,
                        &mut fallback_out,
                    );
                    assert_eq!(fallback_out.len(), vanilla_out.len());
                });

                // Panicking rolls back custom geometry, falls back to vanilla, and disables that owner.
                let panic_calls = Arc::new(AtomicUsize::new(0));
                let mut panicking_map = BTreeMap::new();
                panicking_map.insert(
                    "minecraft:mansion".into(),
                    (
                        Some("panicking_mod"),
                        Arc::new(Recording {
                            suppress: true,
                            fail: false,
                            panic: true,
                            calls: Arc::clone(&panic_calls),
                            seen: Arc::new(Mutex::new(Vec::new())),
                        }) as Arc<dyn MapDecorationRenderer>,
                    ),
                );
                with_test_renderers(panicking_map, || {
                    let mut first_out = Vec::new();
                    game.map_vertices(lp, 42, false, Mat4::IDENTITY, 0x00F0_00F0, &mut first_out);
                    assert_eq!(first_out.len(), vanilla_out.len());
                    let mut second_out = Vec::new();
                    game.map_vertices(lp, 42, false, Mat4::IDENTITY, 0x00F0_00F0, &mut second_out);
                    assert_eq!(second_out.len(), vanilla_out.len());
                    assert_eq!(panic_calls.load(Ordering::Relaxed), 1);
                });
            });
        });
    }
}
