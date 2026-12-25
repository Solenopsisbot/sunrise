use crate::game::ray_shapes::{ray_interaction_shape, ray_shape_from_boxes};
use std::io;
use sunrise_core::{
    geometry::{Vec3, VoxelShape},
    position::BlockPos,
};
use sunrise_items::blocks::VisualShape;
use sunrise_level::collisions::SceneCollisions;
use sunrise_world::{
    collision_context::CollisionContext,
    registry::BlockStateId,
    world_ray::{RayBlockMode, RayWorld},
};

/// Outline, visual and interaction shape tables for [`ColliderRays`] when clipping with
/// `RayBlockMode::Outline`, `RayBlockMode::Visual` or `BlockGetter.clipWithInteractionOverride`.
pub struct ClipData<'a, 'r> {
    pub facts: &'a sunrise_items::blocks::BlockFacts,
    pub behaviours: &'a sunrise_world::level::Behaviours,
    pub tables: &'a crate::game::native_block_tables::BlockTables<'r>,
    pub registry: &'r sunrise_world::registry::BlockRegistry,
    /// Scoped read host and dimension id for `BlockPart::outline_shape` (`None` for visual rays).
    pub outline_parts: Option<(&'a dyn crate::game::mod_api_host::SidedLevel, &'a str)>,
}

/// A ray read a cell inside a column that is not loaded while [`ColliderRays::report_unloaded`]
/// is set. `clip` turns it into `ClipOutcome::Unloaded`.
#[derive(Debug)]
pub struct UnloadedColumn(pub BlockPos);

impl std::fmt::Display for UnloadedColumn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "column of {:?} is not loaded", self.0)
    }
}

impl std::error::Error for UnloadedColumn {}

/// `BlockGetter.clip` over a resident [`World`](sunrise_level::world::World): out-of-height
/// cells read as `world.air` (`BlockGetter.getBlockState`) and loads nothing. A missing column
/// reads as `world.air` too (`ClientChunkCache.getChunk(..., true)` on clients and viewed worlds,
/// and `PathNavigationRegion.getBlockState`/`getChunk` on immutable server views), unless
/// `report_unloaded` asks for the ray to stop there with [`UnloadedColumn`].
pub struct ColliderRays<'a, 'r> {
    pub scene: SceneCollisions<'a, 'r>,
    pub context: CollisionContext<'a>,
    pub clip_data: Option<ClipData<'a, 'r>>,
    pub report_unloaded: bool,
}
#[allow(clippy::too_many_arguments)]
fn resolve_outline_shape(
    scene: &SceneCollisions<'_, '_>,
    context: &CollisionContext<'_>,
    facts: &sunrise_items::blocks::BlockFacts,
    dynamic_shape: bool,
    outline_parts: Option<(&dyn crate::game::mod_api_host::SidedLevel, &str)>,
    state: BlockStateId,
    p: BlockPos,
    allow_part: bool,
) -> io::Result<VoxelShape> {
    let at = [p.x, p.y, p.z];
    let state_facts = facts.get(state);
    let offset = crate::game::native_state_shapes::outline_offset(
        facts,
        state,
        p.x,
        p.z,
        state_facts.outline_offset,
    );
    let offset = Vec3::new(offset[0], offset[1], offset[2]);
    let nested = allow_part && crate::game::native_hooks::outline_shape::outline_shape_busy();
    if allow_part
        && !nested
        && let Some((level, dimension)) = outline_parts
        && let Some(shape) =
            crate::game::native_hooks::outline_shape::ask_outline_shape_with_context(
                level,
                scene.world,
                dimension,
                p,
                state,
                context,
                scene.subject,
            )
    {
        return Ok(if offset == Vec3::ZERO {
            shape
        } else {
            shape.moved(offset)
        });
    }
    // Published block-entity shapes take precedence over declared outlines (#1666).
    if let Some(shape) =
        sunrise_level::collisions::published_outline(scene.world, scene.binding, state, at)
    {
        return Ok(if offset == Vec3::ZERO {
            shape.clone()
        } else {
            shape.moved(offset)
        });
    }
    let cached = scene.binding.cached_shapes();
    let kind = if nested {
        sunrise_world::collision_context::EntityContextKind::None
    } else {
        context.entity_kind()
    };
    if let Some(shape) = cached.context_outline_shape(state, kind) {
        return Ok(cached.positioned_shape(
            state,
            sunrise_world::collision::ShapeChannel::ContextOutline,
            at,
            shape,
        ));
    }
    if dynamic_shape {
        return Err(io::Error::other("dynamic outline shape unsupported"));
    }
    let shape = ray_shape_from_boxes(&state_facts.outline)?;
    Ok(if offset == Vec3::ZERO {
        shape
    } else {
        shape.moved(offset)
    })
}

#[allow(clippy::too_many_arguments)]
fn resolve_ray_block_shape(
    scene: &mut SceneCollisions<'_, '_>,
    context: &CollisionContext<'_>,
    facts: Option<&sunrise_items::blocks::BlockFacts>,
    dynamic_shape: bool,
    outline_parts: Option<(&dyn crate::game::mod_api_host::SidedLevel, &str)>,
    state: BlockStateId,
    p: BlockPos,
    mode: RayBlockMode,
) -> io::Result<VoxelShape> {
    if mode == RayBlockMode::Visual {
        // Visual rays use `getVisualShape` and never invoke `BlockPart::outline_shape`.
        let Some(facts) = facts else {
            return Err(io::Error::other("visual ray shape unavailable"));
        };
        match facts.get(state).visual_shape() {
            VisualShape::Empty => return Ok(VoxelShape::empty()),
            VisualShape::Block => return Ok(VoxelShape::block()),
            VisualShape::Outline => {
                return resolve_outline_shape(
                    scene,
                    context,
                    facts,
                    dynamic_shape,
                    outline_parts,
                    state,
                    p,
                    false,
                );
            }
            VisualShape::Collision => {}
        }
    }
    if mode == RayBlockMode::Outline {
        let Some(facts) = facts else {
            return Err(io::Error::other("outline ray shape unavailable"));
        };
        return resolve_outline_shape(
            scene,
            context,
            facts,
            dynamic_shape,
            outline_parts,
            state,
            p,
            true,
        );
    }
    let binding = scene.binding;
    binding
        .collision_shape_with_context(scene, state, p, context)
        .map_err(|e| io::Error::other(format!("{e:?}")))
}

impl ColliderRays<'_, '_> {
    fn block_shape_impl(
        &mut self,
        state: BlockStateId,
        p: BlockPos,
        mode: RayBlockMode,
    ) -> io::Result<VoxelShape> {
        let (facts, dynamic_shape, outline_parts) = match &self.clip_data {
            Some(data) => (
                Some(data.facts),
                data.behaviours.data(state).dynamic_shape,
                data.outline_parts,
            ),
            None => (None, false, None),
        };
        resolve_ray_block_shape(
            &mut self.scene,
            &self.context,
            facts,
            dynamic_shape,
            outline_parts,
            state,
            p,
            mode,
        )
    }
}

impl RayWorld for ColliderRays<'_, '_> {
    type Error = io::Error;
    type Block = BlockStateId;
    type Fluid = ();
    fn block_state(&mut self, p: BlockPos) -> io::Result<BlockStateId> {
        let world = self.scene.world;
        if !world.shape.contains_y(p.y) {
            return Ok(world.air);
        }
        match world.chunks.get(&(p.x >> 4, p.z >> 4)) {
            Some(chunk) => Ok(if chunk.section_index(p.y).is_some() {
                chunk.block(p.x & 15, p.y, p.z & 15)
            } else {
                world.air
            }),
            None if self.report_unloaded => Err(io::Error::other(UnloadedColumn(p))),
            None => Ok(world.air),
        }
    }
    fn fluid_state(&mut self, _: BlockPos) -> io::Result<()> {
        Ok(())
    }
    fn block_shape(
        &mut self,
        state: BlockStateId,
        p: BlockPos,
        mode: RayBlockMode,
    ) -> io::Result<VoxelShape> {
        self.block_shape_impl(state, p, mode)
    }
    fn interaction_shape(&mut self, state: BlockStateId, p: BlockPos) -> io::Result<VoxelShape> {
        let cached = self.scene.binding.cached_shapes();
        if let Some(shape) = cached.interaction_shape(state) {
            return Ok(cached.positioned_shape(
                state,
                sunrise_world::collision::ShapeChannel::Interaction,
                [p.x, p.y, p.z],
                shape,
            ));
        }
        match &self.clip_data {
            Some(data) => ray_interaction_shape(data.registry, state),
            None => Ok(VoxelShape::empty()),
        }
    }
    fn fluid_is_source(&mut self, _: ()) -> io::Result<bool> {
        Ok(false)
    }
    fn fluid_is_empty(&mut self, _: ()) -> io::Result<bool> {
        Ok(true)
    }
    fn fluid_is_water(&mut self, _: ()) -> io::Result<bool> {
        Ok(false)
    }
    fn fluid_shape(&mut self, _: (), _: BlockPos) -> io::Result<VoxelShape> {
        Ok(VoxelShape::empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use sunrise_core::nbt::Tag;
    use sunrise_items::blocks::{BlockFacts, Fluid, RenderShape, StateFacts};
    use sunrise_level::world::World;
    use sunrise_world::{
        DATA_VERSION,
        block_collision::BlockCollisionRegistry,
        collision::CachedCollisionRegistry,
        collision_context::{CollisionEntity, EntityContextKind},
        entity_obstruction::EntityIdentity,
        registry::BlockRegistry,
    };

    #[test]
    fn reentry_uses_empty_context_for_selection_and_leaves_visual_outline_unchanged() {
        let states = vec![
            Tag::String("minecraft:air".into()),
            Tag::String("minecraft:oak_fence".into()),
        ];
        let registry_tag = Tag::compound([
            ("DataVersion", Tag::Int(DATA_VERSION)),
            ("states", Tag::List(states.clone())),
            (
                "defaults",
                Tag::compound([
                    ("minecraft:air", Tag::Int(0)),
                    ("minecraft:oak_fence", Tag::Int(1)),
                ]),
            ),
        ]);
        let empty = Tag::compound([
            ("x", Tag::LongArray(vec![0])),
            ("y", Tag::LongArray(vec![0])),
            ("z", Tag::LongArray(vec![0])),
            ("occupied", Tag::ByteArray(vec![])),
            ("cube", Tag::Byte(0)),
            ("cube_axes", Tag::Byte(0)),
            ("discrete_min", Tag::IntArray(vec![0; 3])),
            ("discrete_max", Tag::IntArray(vec![0; 3])),
        ]);
        let coords = Tag::LongArray(vec![0, 1.0f64.to_bits() as i64]);
        let block = Tag::compound([
            ("x", coords.clone()),
            ("y", coords.clone()),
            ("z", coords),
            ("occupied", Tag::ByteArray(vec![1])),
            ("cube", Tag::Byte(1)),
            ("cube_axes", Tag::Byte(7)),
            ("discrete_min", Tag::IntArray(vec![0; 3])),
            ("discrete_max", Tag::IntArray(vec![1; 3])),
        ]);
        let collision_tag = Tag::compound([
            ("DataVersion", Tag::Int(DATA_VERSION)),
            ("states", Tag::List(states)),
            ("shapes", Tag::List(vec![empty, block])),
            ("cached_shapes", Tag::IntArray(vec![0, 1])),
            (
                "context_shapes",
                Tag::List(vec![Tag::compound([
                    ("state", Tag::Int(1)),
                    ("outline_player", Tag::Int(1)),
                    ("outline_other", Tag::Int(0)),
                ])]),
            ),
        ]);
        let registry = BlockRegistry::from_nbt(&registry_tag).unwrap();
        let cached =
            Arc::new(CachedCollisionRegistry::from_nbt(&collision_tag, &registry).unwrap());
        let binding = BlockCollisionRegistry::new(cached).unwrap();
        let sound = mod_api::SoundEventKey::parse("").unwrap();
        let make_fact = |name: &str, classes: &[&str], outline: &[[f64; 6]]| {
            let classes: Arc<[Arc<str>]> = classes.iter().map(|c| Arc::from(*c)).collect();
            StateFacts {
                name: Arc::from(name),
                emission: 0,
                dynamic_light: false,
                dampening: 0,
                skylight_down: true,
                shape_occlusion: false,
                can_occlude: false,
                solid_render: false,
                hardness: 1.0,
                requires_tool: false,
                replaceable: false,
                random_ticks: false,
                block_entity: false,
                render_shape: RenderShape::Model,
                spawn_terrain_particles: true,
                destroy_overlay: true,
                full_collision: false,
                friction: 0.6,
                explosion_resistance: 1.0,
                item: Arc::from(name),
                pick_item: Arc::from(name),
                sounds: mod_api::BlockSoundType {
                    identity: mod_api::BlockSoundTypeIdentity::Other,
                    volume: 1.0,
                    pitch: 1.0,
                    break_sound: sound.clone(),
                    step: sound.clone(),
                    place: sound.clone(),
                    hit: sound.clone(),
                    fall: sound.clone(),
                },
                fluid: Fluid::None,
                fluid_level: 0,
                fluid_falling: false,
                waterlogged: false,
                random_offset: false,
                offset_limits: None,
                outline_offset: false,
                legacy_solid: false,
                sturdy_full: 0,
                class_bits: sunrise_items::blocks::BlockClass::of(&classes),
                classes,
                outline: Arc::from(outline),
                outline_edges: Arc::from([]),
                map_color: 0,
            }
        };
        let half = [0.0, 0.0, 0.0, 1.0, 0.5, 1.0];
        let facts = BlockFacts {
            states: vec![
                make_fact("minecraft:air", &[], &[]),
                make_fact("minecraft:oak_fence", &["FenceBlock"], &[half]),
            ],
            air: BlockStateId(0),
            woods: Default::default(),
            sign_texts: Default::default(),
        };
        let world = World::new(BlockStateId(0), 0);
        let mut scene = SceneCollisions {
            world: &world,
            binding: &binding,
            subject: None,
        };
        let context = CollisionContext::for_entity(
            CollisionEntity {
                identity: EntityIdentity(7),
                kind: EntityContextKind::Player,
                y: 64.0,
                descending: false,
                main_hand: None,
            },
            false,
        );
        let fence = BlockStateId(1);
        let pos = BlockPos::new(1, 64, 1);
        let box_of = |shape: VoxelShape| {
            assert_eq!(shape.boxes().len(), 1);
            let b = shape.boxes()[0];
            [
                b.min_position().x,
                b.min_position().y,
                b.min_position().z,
                b.max_position().x,
                b.max_position().y,
                b.max_position().z,
            ]
        };

        // Outside re-entry, both selection and VisualShape::Outline use the player context override.
        let outside_outline = resolve_ray_block_shape(
            &mut scene,
            &context,
            Some(&facts),
            false,
            None,
            fence,
            pos,
            RayBlockMode::Outline,
        )
        .unwrap();
        assert_eq!(box_of(outside_outline), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let outside_visual = resolve_ray_block_shape(
            &mut scene,
            &context,
            Some(&facts),
            false,
            None,
            fence,
            pos,
            RayBlockMode::Visual,
        )
        .unwrap();
        assert_eq!(box_of(outside_visual), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);

        // Re-entry gives selection the ordinary outline (half) and leaves visual outline unchanged (full).
        crate::game::native_hooks::outline_shape::with_outline_busy_for_test(|| {
            let reentry_outline = resolve_ray_block_shape(
                &mut scene,
                &context,
                Some(&facts),
                false,
                None,
                fence,
                pos,
                RayBlockMode::Outline,
            )
            .unwrap();
            assert_eq!(box_of(reentry_outline), half);

            let reentry_visual = resolve_ray_block_shape(
                &mut scene,
                &context,
                Some(&facts),
                false,
                None,
                fence,
                pos,
                RayBlockMode::Visual,
            )
            .unwrap();
            assert_eq!(box_of(reentry_visual), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        });
    }
}
