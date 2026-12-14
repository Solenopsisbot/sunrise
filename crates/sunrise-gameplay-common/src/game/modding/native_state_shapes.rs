//! Shape queries for a supplied state without replacing the block in the world.

pub use mod_api::BlockShapeKind;
use std::ops::ControlFlow;
use sunrise_core::{geometry::VoxelShape, position::BlockPos};
use sunrise_items::blocks::VisualShape;
use sunrise_level::{collisions::SceneCollisions, world::World};
use sunrise_level::{fast_hash::FxHashMap, shulker_box::Shulker};
use sunrise_world::{
    block_collision::BlockCollisionRegistry,
    collision::ShapeChannel,
    collision_context::{CollisionContext, EntityContextKind},
    registry::BlockStateId,
};

/// Common empty-context `BlockStateBase.getCollisionShape` query, including contextual
/// and block-entity-published shapes. The returned grid shares its backing storage.
pub fn collision_shape(
    collision: &BlockCollisionRegistry<'_>,
    world: &World,
    state: BlockStateId,
    pos: [i32; 3],
) -> VoxelShape {
    try_collision_shape(collision, world, state, pos).unwrap_or_else(VoxelShape::empty)
}

/// [`collision_shape`], or `None` when the shape cannot be evaluated.
pub fn try_collision_shape(
    collision: &BlockCollisionRegistry<'_>,
    world: &World,
    state: BlockStateId,
    pos: [i32; 3],
) -> Option<VoxelShape> {
    let mut scene = SceneCollisions {
        world,
        binding: collision,
        subject: None,
    };
    collision
        .collision_shape_with_context(
            &mut scene,
            state,
            BlockPos::new(pos[0], pos[1], pos[2]),
            &CollisionContext::empty(false),
        )
        .ok()
}

/// The geometry chosen by selection, before its column offset is applied.
#[derive(Clone)]
pub enum Outline<'a> {
    Part(VoxelShape),
    Published(&'a VoxelShape),
    Declared(&'a VoxelShape, EntityContextKind),
    Dynamic([f64; 6]),
    Default(&'a sunrise_items::blocks::StateFacts),
}

pub fn outline_offset(
    facts: &sunrise_items::blocks::BlockFacts,
    state: BlockStateId,
    x: i32,
    z: i32,
    follows_offset: bool,
) -> [f64; 3] {
    if follows_offset {
        facts
            .states
            .get(state.0 as usize)
            .map_or([0.0; 3], |sf| sf.offset_at(x, z))
    } else {
        [0.0; 3]
    }
}

pub trait NativeStateShapesGameExt1<'__sg>: crate::game::SideGame<'__sg> {
    fn selected_outline<'a>(
        &'a self,
        world: &'a World,
        state: BlockStateId,
        shulkers: &FxHashMap<[i32; 3], Shulker>,
        pos: [i32; 3],
        player_context: bool,
    ) -> (Outline<'a>, [f64; 3])
    where
        '__sg: 'a,
    {
        self.selected_outline_with_query(world, state, shulkers, pos, player_context, None)
    }

    fn selected_outline_with_query<'a>(
        &'a self,
        world: &'a World,
        state: BlockStateId,
        shulkers: &FxHashMap<[i32; 3], Shulker>,
        pos: [i32; 3],
        player_context: bool,
        query_override: Option<&mod_api::CollisionQuery>,
    ) -> (Outline<'a>, [f64; 3])
    where
        '__sg: 'a,
    {
        self.resolve_outline(
            world,
            None,
            self.dim.id(),
            state,
            shulkers,
            pos,
            player_context,
            query_override,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_outline<'a>(
        &'a self,
        world: &'a World,
        level: Option<mod_api::LevelRef>,
        dimension: &str,
        state: BlockStateId,
        shulkers: &FxHashMap<[i32; 3], Shulker>,
        pos: [i32; 3],
        player_context: bool,
        query_override: Option<&mod_api::CollisionQuery>,
        allow_part: bool,
    ) -> (Outline<'a>, [f64; 3])
    where
        '__sg: 'a,
    {
        let facts = self.res.facts().get(state);
        let default_offset = || {
            outline_offset(
                self.res.facts(),
                state,
                pos[0],
                pos[2],
                facts.outline_offset,
            )
        };
        let nested = allow_part && crate::game::native_hooks::outline_shape::outline_shape_busy();
        if allow_part
            && !nested
            && crate::game::api_values::block_state::block_listens(
                mod_api::HookId::OutlineShape,
                state,
            )
        {
            let owned_query;
            let query = match query_override {
                Some(query) => query,
                None => {
                    owned_query = if player_context {
                        crate::game::side_ops::presentation::PresentationSideGameExt::side_outline_query(
                            self, dimension,
                        )
                    } else {
                        crate::game::native_hooks::outline_shape::empty_outline_query(dimension)
                    };
                    &owned_query
                }
            };
            let resolved_level = level
                .or_else(|| self.level(dimension))
                .or_else(|| self.native_current_level());
            let outline_level = crate::game::native_hooks::outline_shape::OutlineReadLevel::new(
                self,
                resolved_level,
                world,
                dimension,
            );
            let mut answer = None;
            crate::game::native_hooks::LevelView::new(&outline_level, world).native_outline_shape(
                BlockPos::new(pos[0], pos[1], pos[2]),
                state,
                query,
                &mut answer,
            );
            if let Some(shape) = answer {
                return (Outline::Part(shape), default_offset());
            }
        }
        let player_context = player_context && !nested;
        if let Some(shape) =
            sunrise_level::collisions::published_outline(world, self.collision, state, pos)
        {
            // Published outlines already followed the template's outline offset.
            return (Outline::Published(shape), default_offset());
        }
        let cached = self.collision.cached_shapes();
        let kind = if nested {
            EntityContextKind::None
        } else if player_context {
            self.outline_context_kind()
        } else {
            EntityContextKind::Other
        };
        if let Some(shape) = cached.context_outline_shape(state, kind) {
            return (
                Outline::Declared(shape, kind),
                cached.shape_offset(state, ShapeChannel::ContextOutline, pos),
            );
        }
        if let Some(bounds) = self.context_outline(pos, state, player_context, shulkers) {
            return (Outline::Dynamic(bounds), [0.0; 3]);
        }
        (Outline::Default(facts), default_offset())
    }

    /// The same outline traversal without allocating a box list.
    fn outline_boxes_iter<'a>(
        &'a self,
        world: &'a World,
        state: BlockStateId,
        shulkers: &FxHashMap<[i32; 3], Shulker>,
        pos: [i32; 3],
        player_context: bool,
    ) -> impl Iterator<Item = [f64; 6]> + 'a
    where
        '__sg: 'a,
    {
        self.outline_boxes_iter_with_query(world, state, shulkers, pos, player_context, None)
    }

    fn outline_boxes_iter_with_query<'a>(
        &'a self,
        world: &'a World,
        state: BlockStateId,
        shulkers: &FxHashMap<[i32; 3], Shulker>,
        pos: [i32; 3],
        player_context: bool,
        query_override: Option<&mod_api::CollisionQuery>,
    ) -> impl Iterator<Item = [f64; 6]> + 'a
    where
        '__sg: 'a,
    {
        let (outline, offset) = self.selected_outline_with_query(
            world,
            state,
            shulkers,
            pos,
            player_context,
            query_override,
        );
        let base = std::array::from_fn(|i| f64::from(pos[i]) + offset[i]);
        outline_boxes(outline, base)
    }

    fn visit_state_shape(
        &self,
        world: &World,
        shulkers: &FxHashMap<[i32; 3], Shulker>,
        state: BlockStateId,
        pos: [i32; 3],
        kind: BlockShapeKind,
        visit: &mut dyn FnMut([f64; 6]) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        self.visit_state_shape_in_level(
            world,
            None,
            self.dim.id(),
            shulkers,
            state,
            pos,
            kind,
            visit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_state_shape_in_level(
        &self,
        world: &World,
        level: Option<mod_api::LevelRef>,
        dimension: &str,
        shulkers: &FxHashMap<[i32; 3], Shulker>,
        state: BlockStateId,
        pos: [i32; 3],
        kind: BlockShapeKind,
        visit: &mut dyn FnMut([f64; 6]) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        match kind {
            BlockShapeKind::Outline => {
                let (outline, offset) = self.resolve_outline(
                    world, level, dimension, state, shulkers, pos, false, None, true,
                );
                // Stay block-local; translating to world space and back loses precision.
                outline_boxes(outline, offset).try_for_each(visit)
            }
            BlockShapeKind::Collision => mod_api::__private::voxel_shape_from_core(
                collision_shape(self.collision, world, state, pos),
            )
            .boxes()
            .try_for_each(visit),
            // `BlockStateBase.getVisualShape`, from the same table `ClipBlock::Visual` reads.
            BlockShapeKind::Visual => match self.res.facts().get(state).visual_shape() {
                VisualShape::Collision => self.visit_state_shape_in_level(
                    world,
                    level,
                    dimension,
                    shulkers,
                    state,
                    pos,
                    BlockShapeKind::Collision,
                    visit,
                ),
                VisualShape::Outline => {
                    let (outline, offset) = self.resolve_outline(
                        world, level, dimension, state, shulkers, pos, false, None, false,
                    );
                    outline_boxes(outline, offset).try_for_each(visit)
                }
                VisualShape::Empty => ControlFlow::Continue(()),
                VisualShape::Block => visit([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
            },
            _ => unreachable!("BlockShapeKind: unhandled variant"),
        }
    }
}
impl<'__sg, G: crate::game::SideGame<'__sg>> NativeStateShapesGameExt1<'__sg> for G {}

pub(in crate::game) fn outline_boxes(
    outline: Outline<'_>,
    base: [f64; 3],
) -> impl Iterator<Item = [f64; 6]> + '_ {
    let (owned_voxel, voxel, dynamic, defaults) = match outline {
        Outline::Part(shape) => (Some(shape), &[][..], None, &[][..]),
        Outline::Published(shape) | Outline::Declared(shape, _) => {
            (None, shape.boxes(), None, &[][..])
        }
        Outline::Dynamic(bounds) => (None, &[][..], Some(bounds), &[][..]),
        Outline::Default(facts) => (None, &[][..], None, &facts.outline[..]),
    };
    let to_array = |b: sunrise_core::geometry::Aabb| {
        let min = b.min_position();
        let max = b.max_position();
        [min.x, min.y, min.z, max.x, max.y, max.z]
    };
    let mut index = 0;
    std::iter::from_fn(move || {
        let b = *owned_voxel.as_ref()?.boxes().get(index)?;
        index += 1;
        Some(b)
    })
    .chain(voxel.iter().copied())
    .map(to_array)
    .chain(dynamic)
    .chain(defaults.iter().copied())
    .map(move |b| std::array::from_fn(|i| base[i % 3] + b[i]))
}

use crate::game::GameGameExt1 as _;
use crate::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
