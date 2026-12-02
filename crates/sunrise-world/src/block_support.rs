//! Native support tests over an already-selected block support shape. Selecting
//! that shape from block/world/entity behavior is the caller's responsibility.
use std::sync::OnceLock;
use sunrise_core::geometry::{Aabb, Direction, ShapeError, ShapeOp, Vec3, VoxelShape};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupportType {
    Full,
    Center,
    Rigid,
}
impl SupportType {
    #[inline]
    const fn index(self) -> usize {
        match self {
            Self::Full => 0,
            Self::Center => 1,
            Self::Rigid => 2,
        }
    }
    pub fn is_supporting(
        self,
        shape: &VoxelShape,
        direction: Direction,
    ) -> Result<bool, ShapeError> {
        self.supported_by(&shape.face_shape(direction)?)
    }
    /// [`Self::is_supporting`] given the shape's face in that direction.
    fn supported_by(self, face: &VoxelShape) -> Result<bool, ShapeError> {
        match self {
            Self::Full => {
                static FULL: OnceLock<VoxelShape> = OnceLock::new();
                let required = FULL.get_or_init(VoxelShape::block);
                Ok(!face.join_is_not_empty(required, ShapeOp::XOR)?)
            }
            Self::Center => {
                static CENTER: OnceLock<VoxelShape> = OnceLock::new();
                let required = CENTER.get_or_init(|| {
                    VoxelShape::from_box(Aabb::new(
                        Vec3::new(0.4375, 0.0, 0.4375),
                        Vec3::new(0.5625, 0.625, 0.5625),
                    ))
                    .expect("valid support shape")
                });
                Ok(!face.join_is_not_empty(required, ShapeOp::ONLY_SECOND)?)
            }
            Self::Rigid => {
                static RIGID: OnceLock<VoxelShape> = OnceLock::new();
                let required = RIGID.get_or_init(|| {
                    VoxelShape::block()
                        .join(
                            &VoxelShape::from_box(Aabb::new(
                                Vec3::new(0.125, 0.0, 0.125),
                                Vec3::new(0.875, 1.0, 0.875),
                            ))
                            .expect("valid support inset"),
                            ShapeOp::ONLY_FIRST,
                        )
                        .expect("valid support ring")
                });
                Ok(!face.join_is_not_empty(required, ShapeOp::ONLY_SECOND)?)
            }
        }
    }
}

/// Precomputed face and wall-cover facts over one collision shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeInfo {
    /// `Block.isFaceFull(shape, direction)` per direction bit.
    pub full_faces: u8,
    /// `!shape.getFaceShape(direction).isEmpty()` per direction bit.
    pub nonempty_faces: u8,
    /// WallBlock `isCovered(shape.getFaceShape(DOWN), test)` for the post (bit 0)
    /// and the north/east/south/west wall tests (bits 1..=4).
    pub wall_cover: u8,
}

impl ShapeInfo {
    /// `Block.isFaceFull(shape, direction)`.
    #[inline]
    pub const fn is_face_full(self, direction: Direction) -> bool {
        self.full_faces & (1 << direction as u8) != 0
    }
    /// `!shape.getFaceShape(direction).isEmpty()`.
    #[inline]
    pub const fn is_face_nonempty(self, direction: Direction) -> bool {
        self.nonempty_faces & (1 << direction as u8) != 0
    }
}

fn wall_cover_tests() -> &'static [VoxelShape; 5] {
    static TESTS: OnceLock<[VoxelShape; 5]> = OnceLock::new();
    TESTS.get_or_init(|| {
        let px = |v: f64| v / 16.0;
        [
            (7.0, 7.0, 9.0, 9.0),
            (7.0, 0.0, 9.0, 9.0),
            (7.0, 7.0, 16.0, 9.0),
            (7.0, 7.0, 9.0, 16.0),
            (0.0, 7.0, 9.0, 9.0),
        ]
        .map(|(x0, z0, x1, z1)| {
            VoxelShape::from_box(Aabb::new(
                Vec3::new(px(x0), 0.0, px(z0)),
                Vec3::new(px(x1), 1.0, px(z1)),
            ))
            .expect("valid wall cover test shape")
        })
    })
}

fn wall_cover_bits(down_face: &VoxelShape) -> Result<u8, ShapeError> {
    let mut wall_cover = 0u8;
    for (bit, test) in wall_cover_tests().iter().enumerate() {
        if !test.join_is_not_empty(down_face, ShapeOp::ONLY_FIRST)? {
            wall_cover |= 1 << bit;
        }
    }
    Ok(wall_cover)
}

/// Compute face-full, non-empty face, and wall-cover facts for `shape` without retaining
/// transient face shapes on it.
pub fn analyse_shape(shape: &VoxelShape) -> Result<ShapeInfo, ShapeError> {
    if shape.is_empty() {
        return Ok(ShapeInfo::default());
    }
    let mut info = ShapeInfo::default();
    let block = VoxelShape::block();
    // The faces are not kept on the shape: only these facts are.
    for direction in Direction::ALL {
        let bit = 1u8 << direction as u8;
        let face = shape.face_shape_transient(direction)?;
        if !block.join_is_not_empty(&face, ShapeOp::XOR)? {
            info.full_faces |= bit;
        }
        if !face.is_empty() {
            info.nonempty_faces |= bit;
        }
        if direction == Direction::Down {
            info.wall_cover = wall_cover_bits(&face)?;
        }
    }
    Ok(info)
}

/// Precomputed face and support facts of a published collision shape.
///
/// Computed once when the shape is published so support, face-full, multiface,
/// wall-cover, and weather queries read stored bitmasks with zero per-query allocation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PublishedShapeFacts {
    /// Face-full, non-empty face, and wall-cover masks (`analyse_shape`).
    pub shape_info: ShapeInfo,
    /// `SupportType::is_supporting` masks per direction: `[Full, Center, Rigid]`.
    pub sturdy: [u8; 3],
}

impl PublishedShapeFacts {
    /// Compute all face, wall-cover, and support facts of `shape` in a single pass
    /// over its six faces. Faces are computed transiently and not retained on `shape`.
    pub fn from_shape(shape: &VoxelShape) -> Result<Self, ShapeError> {
        if shape.is_empty() {
            return Ok(Self::default());
        }
        let mut shape_info = ShapeInfo::default();
        let mut sturdy = [0u8; 3];
        let block = VoxelShape::block();
        for direction in Direction::ALL {
            let bit = 1u8 << direction as u8;
            let face = shape.face_shape_transient(direction)?;
            if !block.join_is_not_empty(&face, ShapeOp::XOR)? {
                shape_info.full_faces |= bit;
            }
            if !face.is_empty() {
                shape_info.nonempty_faces |= bit;
            }
            if direction == Direction::Down {
                shape_info.wall_cover = wall_cover_bits(&face)?;
            }
            for (i, support) in [SupportType::Full, SupportType::Center, SupportType::Rigid]
                .into_iter()
                .enumerate()
            {
                if support.supported_by(&face)? {
                    sturdy[i] |= bit;
                }
            }
        }
        Ok(Self { shape_info, sturdy })
    }

    #[inline]
    pub const fn shape_info(self) -> ShapeInfo {
        self.shape_info
    }

    #[inline]
    pub const fn is_face_full(self, direction: Direction) -> bool {
        self.shape_info.is_face_full(direction)
    }

    #[inline]
    pub const fn is_face_sturdy(self, direction: Direction, support: SupportType) -> bool {
        self.sturdy[support.index()] & (1 << direction as u8) != 0
    }

    /// `MultifaceBlock.canAttachTo(level, direction, pos, state)` for a published shape:
    /// full support or full collision face on `direction.opposite()`.
    #[inline]
    pub const fn multiface_can_attach(self, direction: Direction) -> bool {
        let face = direction.opposite();
        self.is_face_sturdy(face, SupportType::Full) || self.is_face_full(face)
    }
}

use std::{collections::HashMap, io};
use {
    crate::{
        collision::CachedCollisionRegistry,
        compression::invalid,
        registry::{BlockRegistry, BlockStateId, BlockTable},
    },
    sunrise_core::nbt::Tag,
};
/// Cached branch of BlockState.isFaceSturdy. Dynamic support-shape selection
/// stays explicit as None, even when a context-free approximation looks obvious.
pub struct CachedBlockSupportRegistry<'r> {
    shapes: CachedCollisionRegistry<'r>,
    states: Vec<Option<[u8; 3]>>,
}
impl<'r> CachedBlockSupportRegistry<'r> {
    pub fn from_nbt(tag: &Tag, registry: &'r BlockRegistry) -> io::Result<Self> {
        Self::from_table(BlockTable::check(tag, registry, "support")?)
    }
    pub fn from_table(table: BlockTable<'_, 'r>) -> io::Result<Self> {
        if table.get("Kind") != Some(&Tag::String("block_support".into())) {
            return Err(invalid("wrong cached support data kind"));
        }
        let registry = table.registry();
        let shapes = CachedCollisionRegistry::from_table(table)?;
        let mut cache = HashMap::new();
        let mut states = Vec::with_capacity(registry.len());
        for id in 0..registry.len() {
            let Some(shape) = shapes.cached_shape(BlockStateId(id as u32))? else {
                states.push(None);
                continue;
            };
            let identity = std::ptr::from_ref(shape);
            let flags = if let Some(flags) = cache.get(&identity) {
                *flags
            } else {
                let mut flags = [0; 3];
                for direction in Direction::ALL {
                    // Not kept on the shape: only these flags are.
                    let face = shape
                        .face_shape_transient(direction)
                        .map_err(|e| invalid(e.to_string()))?;
                    for (i, support) in [SupportType::Full, SupportType::Center, SupportType::Rigid]
                        .into_iter()
                        .enumerate()
                    {
                        if support
                            .supported_by(&face)
                            .map_err(|e| invalid(e.to_string()))?
                        {
                            flags[i] |= 1 << direction as u8;
                        }
                    }
                }
                cache.insert(identity, flags);
                flags
            };
            states.push(Some(flags));
        }
        Ok(Self { shapes, states })
    }
    pub fn registry(&self) -> &'r BlockRegistry {
        self.shapes.registry()
    }
    pub fn cached_state_count(&self) -> usize {
        self.shapes.cached_state_count()
    }
    pub fn cached_shape(&self, state: BlockStateId) -> io::Result<Option<&VoxelShape>> {
        self.shapes.cached_shape(state)
    }
    /// Whether the state's block entity publishes the block's shapes.
    pub fn publishes_shapes(&self, state: BlockStateId) -> bool {
        self.shapes.publishes_shapes(state)
    }
    pub fn is_face_sturdy(
        &self,
        state: BlockStateId,
        direction: Direction,
        support: SupportType,
    ) -> io::Result<Option<bool>> {
        let flags = self
            .states
            .get(state.0 as usize)
            .ok_or_else(|| invalid("support state outside registry"))?;
        Ok(flags.map(|flags| flags[support.index()] & (1 << direction as u8) != 0))
    }
}

use crate::dynamic_support::{DynamicSupport, DynamicSupportError, DynamicSupportWorld};
/// Unified cached/dynamic support dispatch. Block-entity queries remain owned by
/// the world, including the moving-piston entity's collision calculation.
pub struct BlockSupportRegistry<'r> {
    cached: CachedBlockSupportRegistry<'r>,
    dynamic: HashMap<BlockStateId, DynamicSupport>,
}
#[derive(Debug)]
pub enum SupportQueryError<E> {
    Data(io::Error),
    Dynamic(DynamicSupportError<E>),
    Unsupported(BlockStateId),
}
impl<E: std::fmt::Display> std::fmt::Display for SupportQueryError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Data(e) => e.fmt(f),
            Self::Dynamic(e) => e.fmt(f),
            Self::Unsupported(state) => write!(f, "unsupported block support state {}", state.0),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for SupportQueryError<E> {}
impl<'r> BlockSupportRegistry<'r> {
    pub fn from_nbt(tag: &Tag, registry: &'r BlockRegistry) -> io::Result<Self> {
        Self::from_table(BlockTable::check(tag, registry, "support")?)
    }
    pub fn from_table(table: BlockTable<'_, 'r>) -> io::Result<Self> {
        let registry = table.registry();
        let cached = CachedBlockSupportRegistry::from_table(table)?;
        let mut dynamic = HashMap::new();
        for id in 0..registry.len() {
            let id = BlockStateId(id as u32);
            if cached.cached_shape(id)?.is_none()
                && let Some(behavior) = DynamicSupport::from_state(registry.state(id).unwrap())?
            {
                dynamic.insert(id, behavior);
            }
        }
        Ok(Self { cached, dynamic })
    }
    pub fn registry(&self) -> &'r BlockRegistry {
        self.cached.registry()
    }
    pub fn is_face_sturdy<W: DynamicSupportWorld>(
        &self,
        world: &mut W,
        state: BlockStateId,
        position: [i32; 3],
        direction: Direction,
        support: SupportType,
    ) -> Result<bool, SupportQueryError<W::Error>> {
        // Only a state that may publish asks the block entity, for the facts it holds.
        if self.cached.publishes_shapes(state) {
            if let Some(facts) = world
                .published_shape_facts(position, state)
                .map_err(|e| SupportQueryError::Dynamic(DynamicSupportError::World(e)))?
            {
                return Ok(facts.is_face_sturdy(direction, support));
            }
            if let Some(shape) = world
                .published_collision_shape(position, state)
                .map_err(|e| SupportQueryError::Dynamic(DynamicSupportError::World(e)))?
            {
                return support
                    .is_supporting(&shape, direction)
                    .map_err(|e| SupportQueryError::Dynamic(DynamicSupportError::Shape(e)));
            }
        }
        if let Some(result) = self
            .cached
            .is_face_sturdy(state, direction, support)
            .map_err(SupportQueryError::Data)?
        {
            return Ok(result);
        }
        self.dynamic
            .get(&state)
            .ok_or(SupportQueryError::Unsupported(state))?
            .is_face_sturdy(world, position, direction, support)
            .map_err(SupportQueryError::Dynamic)
    }
}
