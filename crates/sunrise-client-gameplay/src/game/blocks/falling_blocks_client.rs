use super::*;
use std::collections::HashMap;
use sunrise_client::hud::Rect;
use sunrise_client::models::catalog::StateModels;
use sunrise_core::geometry::Vec3;
use sunrise_core::position::BlockPos;
use sunrise_game_data::Result;
use sunrise_gameplay_common::game::FallingBlock;
use sunrise_level::collisions;
use sunrise_level::fast_hash::FxHashMap;
use sunrise_world::{
    collision_context::{CollisionContext, CollisionEntity},
    entity_move::MoverType,
    entity_obstruction::EntityIdentity,
    registry::BlockStateId,
};

/// Upper bound on cached `(BlockStateId, model-selection)` templates and face tints so
/// dynamic/modded states never grow unboundedly across a session.
pub(in crate::game::client_side) const MAX_FALLING_MODEL_CACHE_ENTRIES: usize = 4096;

/// Pre-normalizes a local quad vertex position to match the linear part of
/// `glam::Mat4::from_translation(origin).transform_point3(p)`, so adding `origin`
/// directly is bit-exact for every `f32` including signed zero (`-0.0`).
#[inline]
pub(in crate::game::client_side) fn normalize_translation_local(p: [f32; 3]) -> [f32; 3] {
    let mut res = glam::Vec4::X * p[0];
    res += glam::Vec4::Y * p[1];
    res += glam::Vec4::Z * p[2];
    [res.x, res.y, res.z]
}

/// Emits translated, lit, and face-tinted vertices from a cached local-space template in one pass.
#[inline]
pub(in crate::game::client_side) fn emit_translated_falling_vertices(
    template: &[Vertex],
    origin: glam::Vec3,
    light: u32,
    tint_abgr: u32,
    out: &mut Vec<Vertex>,
) {
    out.reserve(template.len());
    if tint_abgr == u32::MAX {
        out.extend(template.iter().map(|v| Vertex {
            pos: [
                origin.x + v.pos[0],
                origin.y + v.pos[1],
                origin.z + v.pos[2],
            ],
            light,
            ..*v
        }));
    } else {
        out.extend(template.iter().map(|v| Vertex {
            pos: [
                origin.x + v.pos[0],
                origin.y + v.pos[1],
                origin.z + v.pos[2],
            ],
            color: sunrise_client::hud_layout::multiply(v.color, tint_abgr),
            light,
            ..*v
        }));
    }
}

/// Local-space falling-block vertex and face-tint cache keyed by `(BlockStateId, baked-model slot)`.
///
/// Cleared whenever resource packs or atlases reload, and bounded at
/// [`MAX_FALLING_MODEL_CACHE_ENTRIES`] so it never leaks across packs or state spaces.
#[derive(Default)]
pub(in crate::game::client_side) struct FallingModelCache {
    /// Single-slot model variants (the common case, including weighted blocks such as sand).
    single: FxHashMap<(BlockStateId, u32), Box<[Vertex]>>,
    /// Multipart / multi-slot selections, preserving exact slot order and duplicates.
    multi: FxHashMap<BlockStateId, Vec<(Box<[u32]>, Box<[Vertex]>)>>,
    /// Total cached vertex templates across `single` and `multi`.
    model_entries: usize,
    /// Cached `falling_block_face_sprite` presence and ABGR tint by state.
    face_tints: FxHashMap<BlockStateId, Option<u32>>,
    /// Reusable scratch buffer for `StateModels::slots_seeded` (zero heap alloc per block).
    slots_scratch: Vec<u32>,
}

impl FallingModelCache {
    pub(in crate::game::client_side) fn clear(&mut self) {
        self.single.clear();
        self.multi.clear();
        self.model_entries = 0;
        self.face_tints.clear();
        self.slots_scratch.clear();
    }

    #[cfg(test)]
    pub(in crate::game::client_side) fn model_entry_count(&self) -> usize {
        self.model_entries
    }

    #[inline]
    pub(in crate::game::client_side) fn face_tint(
        &mut self,
        state: BlockStateId,
        compute: impl FnOnce(&mut Vec<u32>) -> Option<u32>,
    ) -> Option<u32> {
        if let Some(&cached) = self.face_tints.get(&state) {
            return cached;
        }
        if self.face_tints.len() >= MAX_FALLING_MODEL_CACHE_ENTRIES {
            self.face_tints.clear();
        }
        let tint = compute(&mut self.slots_scratch);
        self.face_tints.insert(state, tint);
        tint
    }

    /// Emits falling-block vertices for `(state, start_pos)` translated by `origin`,
    /// lit with `light`, and multiplied by `tint_abgr` (`u32::MAX` for untinted).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::game::client_side) fn emit_seeded<F: Fn(i32) -> Option<u32>>(
        &mut self,
        catalog: &StateModels,
        layer_names: &HashMap<u32, String>,
        atlas_sprites: &HashMap<String, Rect>,
        state: BlockStateId,
        start_pos: BlockPos,
        origin: glam::Vec3,
        light: u32,
        tint_abgr: u32,
        default_tint: impl FnOnce() -> F,
        out: &mut Vec<Vertex>,
    ) {
        if let Some(slot) = catalog.single_model(state) {
            self.emit_single_slot(
                catalog,
                layer_names,
                atlas_sprites,
                state,
                slot,
                origin,
                light,
                tint_abgr,
                default_tint,
                out,
            );
            return;
        }
        let seed = sunrise_core::random::position_seed(start_pos);
        if catalog
            .slots_seeded(state, seed, &mut self.slots_scratch)
            .is_err()
        {
            return;
        }
        if self.slots_scratch.len() == 1 {
            let slot = self.slots_scratch[0];
            self.emit_single_slot(
                catalog,
                layer_names,
                atlas_sprites,
                state,
                slot,
                origin,
                light,
                tint_abgr,
                default_tint,
                out,
            );
            return;
        }
        if let Some(entries) = self.multi.get(&state)
            && let Some((_, template)) = entries
                .iter()
                .find(|(slots, _)| slots.as_ref() == self.slots_scratch.as_slice())
        {
            emit_translated_falling_vertices(template, origin, light, tint_abgr, out);
            return;
        }
        if self.model_entries >= MAX_FALLING_MODEL_CACHE_ENTRIES {
            self.single.clear();
            self.multi.clear();
            self.model_entries = 0;
        }
        let built = build_local_template(
            catalog,
            layer_names,
            atlas_sprites,
            &self.slots_scratch,
            default_tint(),
        );
        emit_translated_falling_vertices(&built, origin, light, tint_abgr, out);
        let key = self.slots_scratch.as_slice().into();
        self.multi.entry(state).or_default().push((key, built));
        self.model_entries += 1;
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_single_slot<F: Fn(i32) -> Option<u32>>(
        &mut self,
        catalog: &StateModels,
        layer_names: &HashMap<u32, String>,
        atlas_sprites: &HashMap<String, Rect>,
        state: BlockStateId,
        slot: u32,
        origin: glam::Vec3,
        light: u32,
        tint_abgr: u32,
        default_tint: impl FnOnce() -> F,
        out: &mut Vec<Vertex>,
    ) {
        let key = (state, slot);
        if let Some(template) = self.single.get(&key) {
            emit_translated_falling_vertices(template, origin, light, tint_abgr, out);
            return;
        }
        if self.model_entries >= MAX_FALLING_MODEL_CACHE_ENTRIES {
            self.single.clear();
            self.multi.clear();
            self.model_entries = 0;
        }
        let built =
            build_local_template(catalog, layer_names, atlas_sprites, &[slot], default_tint());
        emit_translated_falling_vertices(&built, origin, light, tint_abgr, out);
        self.single.insert(key, built);
        self.model_entries += 1;
    }
}

fn build_local_template(
    catalog: &StateModels,
    layer_names: &HashMap<u32, String>,
    atlas_sprites: &HashMap<String, Rect>,
    slots: &[u32],
    default_tint: impl Fn(i32) -> Option<u32>,
) -> Box<[Vertex]> {
    let mut vertices = Vec::new();
    let faces = slots.iter().flat_map(|&slot| {
        catalog.baked_model(slot).faces.iter().filter_map(|face| {
            let sprite = layer_names
                .get(&face.layer)
                .and_then(|name| atlas_sprites.get(name))?;
            Some((
                crate::game::client_side::minecarts_client::PreparedModelFace::new(
                    &face.quad, *sprite,
                ),
                0,
            ))
        })
    });
    crate::game::client_side::minecarts_client::emit_model_faces(
        faces,
        glam::Mat4::IDENTITY,
        false,
        default_tint,
        &mut vertices,
    );
    // Preserve exact pre-translation coordinates (including signed zero) so adding
    // `origin` matches `Mat4::from_translation(origin).transform_point3(pos)` bit-for-bit.
    let positions = slots.iter().flat_map(|&slot| {
        catalog
            .baked_model(slot)
            .faces
            .iter()
            .filter(|face| {
                layer_names
                    .get(&face.layer)
                    .is_some_and(|name| atlas_sprites.contains_key(name))
            })
            .flat_map(|face| face.quad.positions)
    });
    for (vertex, pos) in vertices.iter_mut().zip(positions) {
        vertex.pos = normalize_translation_local(pos);
    }
    vertices.into_boxed_slice()
}

impl crate::game::ClientGame<'_> {
    /// Client-side `FallingBlockEntity.tick` motion prediction (no landing, dropping,
    /// impact, portal transfer, lava-hurt, or server-broadcast particles).
    pub(in crate::game) fn client_fall_step(&mut self, f: &mut FallingBlock) -> Result<()> {
        if self.common.res.facts().is_air(f.state) {
            return Ok(());
        }
        f.previous = f.core.position;
        f.age = f.age.wrapping_add(1);
        f.core.velocity.y -= sunrise_sim::entity_rules::EntityRules::get_gravity(f);
        let wanted = f.core.velocity;
        let mut gate = sunrise_sim::move_gate::armed(
            &self.common.loop_context,
            f.core.id,
            "minecraft:falling_block",
            MoverType::SelfMovement,
            wanted,
        );
        let mut wanted = gate.delta();
        if f.stuck.length_squared() > 1.0e-7 {
            wanted = wanted.multiply(f.stuck);
            f.stuck = Vec3::ZERO;
            f.core.velocity = Vec3::ZERO;
        }
        let scene = collisions::SceneCollisions {
            world: &self.common.world,
            binding: self.common.collision,
            subject: Some(collisions::PowderSnowSubject {
                fall_distance: f.fall_distance,
                falling_block: true,
                ..Default::default()
            }),
        };
        let context = CollisionContext::for_entity(
            CollisionEntity {
                identity: EntityIdentity(u64::from(f.core.id)),
                kind: sunrise_world::collision_context::EntityContextKind::Other,
                y: f.core.position.y,
                descending: false,
                main_hand: None,
            },
            false,
        );
        let mut collisions = collisions::EntityCollisions {
            blocks: scene,
            entities: &[],
            border: Some((
                self.common.border.geometry(),
                [f.core.position.x, f.core.position.z],
            )),
        };
        let movement = sunrise_sim::move_gate::entities_resolve_with_context(
            &mut gate,
            &mut collisions,
            f.bounds(),
            wanted,
            0.0,
            false,
            context,
        )?;
        let next = Vec3::new(
            f.core.position.x + movement.x,
            f.core.position.y + movement.y,
            f.core.position.z + movement.z,
        );
        if movement.y < 0.0 {
            f.fall_distance -= f64::from(movement.y as f32);
        }
        let from = f.core.position;
        f.core.position = next;
        let body = sunrise_sim::motion::BodyMotion {
            world: &self.common.world,
            collision: self.common.collision,
            facts: self.common.res.facts(),
            blocks: Some(&self.common.res.motion().blocks),
            context: &self.common.loop_context,
            side: None,
        };
        if !gate.skipped() {
            body.record_move(
                sunrise_sim::motion::BodyCollision {
                    footprint: (f.core.position, f.bounds()),
                    movement: (wanted, movement),
                    authoritative: false,
                    context,
                    subject: Some(collisions::PowderSnowSubject {
                        fall_distance: f.fall_distance,
                        falling_block: true,
                        ..Default::default()
                    }),
                },
                &mut f.ground,
            );
        }
        let effect = body.legacy_contact(f.core.position, &f.ground);
        let entity = (f.core.id, "minecraft:falling_block");
        let side_server = self.game_side_client();
        let response = self
            .common
            .body_motion(&client_game_side!(self, side_server))
            .restitute(
                entity,
                sunrise_sim::motion::BodyMove {
                    wanted,
                    moved: movement,
                    effect,
                },
                sunrise_sim::entity_rules::EntityRules::get_gravity(f),
                0.98_f32,
                f.core.velocity,
                f.fall_distance,
            );
        f.core.velocity = response.velocity;
        let side = client_game_side!(self, side_server);
        let body = self.common.body_motion(&side);
        body.apply_block_speed(f.core.position, &mut f.core.velocity);
        let _ = self.body_step_on(
            entity,
            (f.core.position, f.bounds()),
            &f.ground,
            &mut f.core.velocity,
        );
        let moved = movement.length_squared();
        let recorded = moved > 1.0e-7 || wanted.length_squared() - moved < 1.0e-7;
        let world = &self.common.world;
        let facts = self.common.res.facts();
        let (registry, collision) = (self.common.pack.assets.registry, self.common.collision);
        let mut tops = Vec::new();
        let stuck = sunrise_sim::falling_block::apply_effects_from_blocks(
            from,
            f.core.position,
            recorded.then_some(wanted),
            &mut f.core.velocity,
            &mut f.fall_distance,
            &mut tops,
            |p| {
                use sunrise_sim::falling_block::Inside;
                if &*facts.get(world.block(p.x, p.y, p.z)).name == "minecraft:cobweb" {
                    Inside::Cobweb
                } else if let Some(column) =
                    sunrise_sim::motion::bubble_column_at(world, registry, facts, collision, p)
                {
                    Inside::BubbleColumn(column)
                } else {
                    Inside::Nothing
                }
            },
        );
        if let Some(multiplier) = stuck {
            f.stuck = multiplier;
        }
        let fluids = &self.common.res.motion().fluids;
        let touches = |family| {
            sunrise_sim::entities::fluid_contacts(
                from,
                f.core.position,
                recorded.then_some(wanted),
                sunrise_sim::falling_block::bounds,
                |p| sunrise_sim::entities::fluid_height(world, fluids, p, family),
            ) > 0
        };
        let previous_fire = f.fire_ticks;
        let mut fire = previous_fire;
        if touches(sunrise_world::fluid::FluidKind::Lava) {
            fire = fire.max(300);
        }
        if fire > 0 && touches(sunrise_world::fluid::FluidKind::Water) {
            fire = 0;
        }
        if fire <= 0 && fire <= previous_fire {
            fire = 0;
        }
        f.fire_ticks = fire;
        f.core.velocity = sunrise_sim::entity_rules::scale_air_drag(f.core.velocity);
        Ok(())
    }

    /// O(1) indexed lookup for `common.entities.falling` (first occurrence).
    pub(in crate::game::client_side) fn find_falling(&self, id: u32) -> Option<usize> {
        if self.common.entities.falling.is_empty() {
            return None;
        }
        self.client.falling_index.borrow_mut().find(
            &self.common.entities.falling,
            |f| f.core.id,
            id,
        )
    }

    /// O(1) indexed lookup for `common.entities.falling` (last occurrence).
    pub(in crate::game::client_side) fn rfind_falling(&self, id: u32) -> Option<usize> {
        if self.common.entities.falling.is_empty() {
            return None;
        }
        self.client.falling_index.borrow_mut().rfind(
            &self.common.entities.falling,
            |f| f.core.id,
            id,
        )
    }

    /// Cached presence check and ABGR tint equivalent to `falling_block_face_sprite(state).map(|(_, rgb)| abgr(rgb))`.
    pub(in crate::game) fn falling_block_face_tint(&self, state: BlockStateId) -> Option<u32> {
        let mut cache = self.client.falling_vertices.borrow_mut();
        cache.face_tint(state, |slots| {
            let pack = &self.client.client_pack;
            let catalog = &pack.render.model_catalog;
            let seed = sunrise_core::random::position_seed(BlockPos::new(0, 0, 0));
            catalog.slots_seeded(state, seed, slots).ok()?;
            let face = slots
                .iter()
                .flat_map(|&slot| catalog.baked_model(slot).faces.iter())
                .find(|f| f.quad.facing == sunrise_assets::model::Direction::Up)
                .or_else(|| {
                    slots
                        .iter()
                        .flat_map(|&slot| catalog.baked_model(slot).faces.iter())
                        .next()
                })?;
            pack.layer_names.get(&face.layer)?;
            let rgb = if face.quad.tint_index >= 0 {
                let n = &self.common.res.facts().get(state).name;
                if n.contains("leaves") || n.contains("vine") {
                    0x48B518
                } else {
                    0x91BD59
                }
            } else {
                0xFFFFFF
            };
            Some(sunrise_client::mobs::render::abgr(rgb))
        })
    }

    /// Cache only model-dependent work, never an entity's seed, light or pose.
    pub fn falling_model_vertices(
        &self,
        state: BlockStateId,
        start_pos: BlockPos,
        origin: glam::Vec3,
        light: u32,
        out: &mut Vec<Vertex>,
    ) {
        self.falling_model_vertices_tinted(state, start_pos, origin, light, u32::MAX, out);
    }

    /// Cached falling-block vertex assembly applying the block's ABGR face tint in the same pass.
    pub(in crate::game) fn falling_model_vertices_tinted(
        &self,
        state: BlockStateId,
        start_pos: BlockPos,
        origin: glam::Vec3,
        light: u32,
        tint_abgr: u32,
        out: &mut Vec<Vertex>,
    ) {
        let pack = &self.client.client_pack;
        self.client.falling_vertices.borrow_mut().emit_seeded(
            &pack.render.model_catalog,
            &pack.layer_names,
            &self.client.gui.atlas.sprites,
            state,
            start_pos,
            origin,
            light,
            tint_abgr,
            || self.default_block_tint(state),
            out,
        );
    }
}

use sunrise_gameplay_common::game::entity_common::EntityCommonGameExt1 as _;

#[cfg(all(test, feature = "client"))]
mod falling_model_cache_tests {
    use super::*;
    use crate::game::client_side::minecarts_client::{PreparedModelFace, emit_model_faces};
    use std::collections::HashMap;
    use sunrise_client::hud::Rect;
    use sunrise_client::models::catalog::StateModels;
    use sunrise_client::sprites::Sprites;
    use sunrise_client_render::resource_source::{ResourceRoot, ResourceSource};
    use sunrise_core::nbt::Tag;
    use sunrise_core::position::BlockPos;
    use sunrise_core::random::position_seed;
    use sunrise_world::DATA_VERSION;
    use sunrise_world::chunk::BlockState;
    use sunrise_world::registry::{BlockRegistry, BlockStateId};

    struct SyntheticModels {
        _dir: tempfile::TempDir,
        catalog: StateModels,
        layer_names: HashMap<u32, String>,
        atlas_sprites: HashMap<String, Rect>,
        sand: BlockStateId,
        gravel: BlockStateId,
        leaves: BlockStateId,
        multipart: BlockStateId,
    }

    fn build_synthetic_models(uv_offset: f32) -> SyntheticModels {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        let prepared = root_path.join("prepared");
        let assets = root_path.join("pack");
        std::fs::create_dir_all(&prepared).unwrap();
        std::fs::create_dir_all(assets.join("assets/minecraft/blockstates")).unwrap();
        std::fs::create_dir_all(assets.join("assets/minecraft/models/block")).unwrap();
        std::fs::create_dir_all(assets.join("assets/minecraft/textures/block")).unwrap();

        std::fs::write(
            prepared.join("model-states.json"),
            br#"{"minecraft:sand":{"schema":{},"states":[{}]},"minecraft:gravel":{"schema":{},"states":[{}]},"minecraft:oak_leaves":{"schema":{},"states":[{}]},"minecraft:wall_combo":{"schema":{},"states":[{}]}}"#,
        )
        .unwrap();

        // 4 weighted rotations (sand), single fixed model (gravel & leaves), and multipart (wall_combo).
        std::fs::write(
            assets.join("assets/minecraft/blockstates/sand.json"),
            br#"{"variants":{"":[{"model":"minecraft:block/sand"},{"model":"minecraft:block/sand","y":90},{"model":"minecraft:block/sand","y":180},{"model":"minecraft:block/sand","y":270}]}}"#,
        )
        .unwrap();
        std::fs::write(
            assets.join("assets/minecraft/blockstates/gravel.json"),
            br#"{"variants":{"":{"model":"minecraft:block/gravel"}}}"#,
        )
        .unwrap();
        std::fs::write(
            assets.join("assets/minecraft/blockstates/oak_leaves.json"),
            br#"{"variants":{"":{"model":"minecraft:block/oak_leaves"}}}"#,
        )
        .unwrap();
        std::fs::write(
            assets.join("assets/minecraft/blockstates/wall_combo.json"),
            br#"{"multipart":[{"apply":{"model":"minecraft:block/sand"}},{"apply":{"model":"minecraft:block/gravel","y":90}}]}"#,
        )
        .unwrap();

        let cube_model = |tex: &str, tinted: bool| {
            let tint = if tinted { r#","tintindex":0"# } else { "" };
            format!(
                r##"{{"textures":{{"all":"minecraft:block/{tex}","particle":"#all"}},"elements":[{{"from":[0,0,0],"to":[16,16,16],"faces":{{"down":{{"texture":"#all"{tint}}},"up":{{"texture":"#all"{tint}}},"north":{{"texture":"#all"{tint}}},"south":{{"texture":"#all"{tint}}},"west":{{"texture":"#all"{tint}}},"east":{{"texture":"#all"{tint}}}}}}}]}}"##
            )
        };
        std::fs::write(
            assets.join("assets/minecraft/models/block/sand.json"),
            cube_model("sand", false),
        )
        .unwrap();
        std::fs::write(
            assets.join("assets/minecraft/models/block/gravel.json"),
            cube_model("gravel", false),
        )
        .unwrap();
        std::fs::write(
            assets.join("assets/minecraft/models/block/oak_leaves.json"),
            cube_model("oak_leaves", true),
        )
        .unwrap();

        for tex in ["sand", "gravel", "oak_leaves"] {
            let mut png_bytes = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut png_bytes, 16, 16);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()
                    .unwrap()
                    .write_image_data(&[219, 207, 163, 255].repeat(256))
                    .unwrap();
            }
            std::fs::write(
                assets.join(format!("assets/minecraft/textures/block/{tex}.png")),
                png_bytes,
            )
            .unwrap();
        }

        let state_nbt = |name: &str| {
            BlockState {
                name: name.into(),
                properties: Default::default(),
            }
            .to_nbt()
        };
        let registry = BlockRegistry::from_nbt(&Tag::compound([
            ("DataVersion", Tag::Int(DATA_VERSION)),
            (
                "states",
                Tag::List(vec![
                    state_nbt("minecraft:sand"),
                    state_nbt("minecraft:gravel"),
                    state_nbt("minecraft:oak_leaves"),
                    state_nbt("minecraft:wall_combo"),
                ]),
            ),
            (
                "defaults",
                Tag::compound([
                    ("minecraft:sand", Tag::Int(0)),
                    ("minecraft:gravel", Tag::Int(1)),
                    ("minecraft:oak_leaves", Tag::Int(2)),
                    ("minecraft:wall_combo", Tag::Int(3)),
                ]),
            ),
        ]))
        .unwrap();

        let res_root = ResourceRoot::new(
            prepared,
            root_path.join("cache"),
            ResourceSource::directory(assets),
        );
        let mut sprites_loader = Sprites::with_disk_cache(&res_root);
        let catalog = StateModels::load(
            &res_root,
            &registry,
            &[
                "minecraft:sand",
                "minecraft:gravel",
                "minecraft:oak_leaves",
                "minecraft:wall_combo",
            ],
            &mut sprites_loader,
        )
        .unwrap();
        let mut layer_names = HashMap::new();
        let mut atlas_sprites = HashMap::new();
        for (name, layer) in &sprites_loader.layers {
            let short = name.strip_prefix("minecraft:").unwrap_or(name).to_owned();
            layer_names.insert(*layer, short.clone());
            atlas_sprites.insert(
                short,
                Rect {
                    u0: uv_offset,
                    v0: uv_offset,
                    u1: uv_offset + 0.0625,
                    v1: uv_offset + 0.0625,
                    w: 16,
                    h: 16,
                },
            );
        }
        SyntheticModels {
            _dir: dir,
            catalog,
            layer_names,
            atlas_sprites,
            sand: BlockStateId(0),
            gravel: BlockStateId(1),
            leaves: BlockStateId(2),
            multipart: BlockStateId(3),
        }
    }

    fn uncached_reference_vertices(
        models: &SyntheticModels,
        state: BlockStateId,
        start_pos: BlockPos,
        origin: glam::Vec3,
        light: u32,
        tint_abgr: u32,
        default_tint: impl Fn(i32) -> Option<u32>,
    ) -> Vec<Vertex> {
        let mut out = Vec::new();
        let seed = position_seed(start_pos);
        let selected = models.catalog.collect_seeded(state, seed).unwrap();
        let faces = selected.into_iter().flat_map(|(_, model)| {
            model.faces.iter().filter_map(|face| {
                let sprite = models
                    .layer_names
                    .get(&face.layer)
                    .and_then(|name| models.atlas_sprites.get(name))?;
                Some((PreparedModelFace::new(&face.quad, *sprite), light))
            })
        });
        emit_model_faces(
            faces,
            glam::Mat4::from_translation(origin),
            false,
            default_tint,
            &mut out,
        );
        if tint_abgr != u32::MAX {
            for v in &mut out {
                v.color = sunrise_client::hud_layout::multiply(v.color, tint_abgr);
            }
        }
        out
    }

    fn assert_vertices_bit_exact(actual: &[Vertex], expected: &[Vertex], label: &str) {
        assert!(!expected.is_empty(), "{label}: expected non-empty vertices");
        assert_eq!(actual.len(), expected.len(), "{label}: vertex count");
        for (idx, (a, b)) in actual.iter().zip(expected).enumerate() {
            assert_eq!(
                a.pos.map(f32::to_bits),
                b.pos.map(f32::to_bits),
                "{label}: vertex {idx} pos bits"
            );
            assert_eq!(
                a.uv.map(f32::to_bits),
                b.uv.map(f32::to_bits),
                "{label}: vertex {idx} uv bits"
            );
            assert_eq!(
                a.glint_uv.map(f32::to_bits),
                b.glint_uv.map(f32::to_bits),
                "{label}: vertex {idx} glint_uv bits"
            );
            assert_eq!(
                (a.color, a.light, a.normal, a.layer),
                (b.color, b.light, b.normal, b.layer),
                "{label}: vertex {idx} attributes"
            );
        }
    }

    #[test]
    fn cached_falling_model_vertices_match_uncached_bit_for_bit() {
        let models = build_synthetic_models(0.0);
        assert!(models.catalog.single_model(models.gravel).is_some());
        assert!(models.catalog.single_model(models.leaves).is_some());
        assert!(models.catalog.single_model(models.sand).is_none());
        assert!(models.catalog.single_model(models.multipart).is_none());

        let mut cache = FallingModelCache::default();
        let default_tint = |idx: i32| (idx >= 0).then_some(0x48B518);
        let origins = [
            glam::Vec3::new(-3.25, 12.5, 0.0),
            glam::Vec3::new(8.125, -0.0, -9.5),
            glam::Vec3::new(-0.0, -17.75, 2.5),
            glam::Vec3::new(-0.0, -0.0, -0.0),
            glam::Vec3::new(0.0, 0.0, 0.0),
        ];
        let tints = [
            u32::MAX,
            sunrise_client::mobs::render::abgr(0xFFFFFF),
            sunrise_client::mobs::render::abgr(0x48B518),
            sunrise_client::mobs::render::abgr(0x91BD59),
        ];

        for frame in 0..2 {
            for state in [models.sand, models.gravel, models.leaves, models.multipart] {
                for (i, &origin) in origins.iter().enumerate() {
                    let start_pos = BlockPos::new(i as i32 * 3 - 5, 80 + i as i32, i as i32 * 7);
                    let light = 0x0070_0010 + (i as u32 * 0x1010);
                    let tint = tints[(i + frame) % tints.len()];
                    let expected = uncached_reference_vertices(
                        &models,
                        state,
                        start_pos,
                        origin,
                        light,
                        tint,
                        default_tint,
                    );
                    let mut actual = Vec::new();
                    cache.emit_seeded(
                        &models.catalog,
                        &models.layer_names,
                        &models.atlas_sprites,
                        state,
                        start_pos,
                        origin,
                        light,
                        tint,
                        || default_tint,
                        &mut actual,
                    );
                    assert_vertices_bit_exact(
                        &actual,
                        &expected,
                        &format!("frame={frame} state={} i={i}", state.0),
                    );
                }
            }
        }
        assert!(cache.model_entry_count() >= 4);

        // Signed-zero local positions match `Mat4::from_translation(origin).transform_point3` bit-for-bit.
        let coords = [-0.0_f32, 0.0, 0.5, -1.25];
        for &px in &coords {
            for &py in &coords {
                for &pz in &coords {
                    let local = normalize_translation_local([px, py, pz]);
                    for &origin in &origins {
                        let actual = [
                            origin.x + local[0],
                            origin.y + local[1],
                            origin.z + local[2],
                        ];
                        let expected = glam::Mat4::from_translation(origin)
                            .transform_point3(glam::Vec3::new(px, py, pz))
                            .to_array();
                        assert_eq!(actual.map(f32::to_bits), expected.map(f32::to_bits));
                    }
                }
            }
        }

        // Cache hit does not re-evaluate default_tint.
        let mut tint_builds = 0usize;
        let mut hit_out = Vec::new();
        cache.emit_seeded(
            &models.catalog,
            &models.layer_names,
            &models.atlas_sprites,
            models.leaves,
            BlockPos::new(0, 80, 0),
            origins[0],
            0x00F0_00F0,
            u32::MAX,
            || {
                tint_builds += 1;
                default_tint
            },
            &mut hit_out,
        );
        assert_eq!(tint_builds, 0);

        // Cached face_tint computes once per state and returns the exact ABGR tint.
        let mut calls = 0usize;
        let first = cache.face_tint(models.leaves, |_| {
            calls += 1;
            Some(sunrise_client::mobs::render::abgr(0x48B518))
        });
        let second = cache.face_tint(models.leaves, |_| {
            calls += 1;
            None
        });
        assert_eq!(first, Some(sunrise_client::mobs::render::abgr(0x48B518)));
        assert_eq!(second, first);
        assert_eq!(calls, 1);
    }

    #[test]
    fn falling_model_cache_invalidates_on_reload_and_stays_bounded() {
        let pack_a = build_synthetic_models(0.0);
        let pack_b = build_synthetic_models(0.5);
        let mut cache = FallingModelCache::default();
        let start_pos = BlockPos::new(4, 80, -3);
        let origin = glam::Vec3::new(1.5, -2.25, 3.75);
        let light = 0x00F0_00F0;

        let mut out_a = Vec::new();
        cache.emit_seeded(
            &pack_a.catalog,
            &pack_a.layer_names,
            &pack_a.atlas_sprites,
            pack_a.sand,
            start_pos,
            origin,
            light,
            u32::MAX,
            || |_| None,
            &mut out_a,
        );
        let expected_a = uncached_reference_vertices(
            &pack_a,
            pack_a.sand,
            start_pos,
            origin,
            light,
            u32::MAX,
            |_| None,
        );
        assert_vertices_bit_exact(&out_a, &expected_a, "pack A");
        assert!(cache.model_entry_count() > 0);

        // Simulate pack/atlas reload invalidation.
        cache.clear();
        assert_eq!(cache.model_entry_count(), 0);

        let mut out_b = Vec::new();
        cache.emit_seeded(
            &pack_b.catalog,
            &pack_b.layer_names,
            &pack_b.atlas_sprites,
            pack_b.sand,
            start_pos,
            origin,
            light,
            u32::MAX,
            || |_| None,
            &mut out_b,
        );
        let expected_b = uncached_reference_vertices(
            &pack_b,
            pack_b.sand,
            start_pos,
            origin,
            light,
            u32::MAX,
            |_| None,
        );
        assert_vertices_bit_exact(&out_b, &expected_b, "pack B after clear");
        assert_ne!(
            out_a[0].uv.map(f32::to_bits),
            out_b[0].uv.map(f32::to_bits),
            "reload must serve new pack UVs"
        );

        // Cache never exceeds MAX_FALLING_MODEL_CACHE_ENTRIES even across many distinct states.
        for raw in 0..(MAX_FALLING_MODEL_CACHE_ENTRIES as u32 + 16) {
            cache.face_tint(BlockStateId(raw), |_| Some(u32::MAX));
            assert!(cache.face_tints.len() <= MAX_FALLING_MODEL_CACHE_ENTRIES);
        }
        let slot = pack_b.catalog.single_model(pack_b.gravel).unwrap();
        for raw in 0..(MAX_FALLING_MODEL_CACHE_ENTRIES as u32 + 8) {
            let mut sink = Vec::new();
            cache.emit_single_slot(
                &pack_b.catalog,
                &pack_b.layer_names,
                &pack_b.atlas_sprites,
                BlockStateId(raw),
                slot,
                origin,
                light,
                u32::MAX,
                || |_| None,
                &mut sink,
            );
            assert!(cache.model_entry_count() <= MAX_FALLING_MODEL_CACHE_ENTRIES);
        }
    }
}
