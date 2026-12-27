//! Sky and block light for one chunk, flood-filled over its 3x3 neighbourhood
//! with vanilla's `LightEngine` rules:
//! - light entering a block loses `max(1, getLightDampening)` (`getOpacity`);
//! - it cannot cross a face where the two blocks' occlusion faces together
//!   cover the whole square (`shapeOccludes`, using `getFaceOcclusionShape`
//!   only for states with `canOcclude && useShapeForLightOcclusion`), which is
//!   what makes slabs, stairs, snow layers etc. block light directionally;
//! - sky sources run down each column to the first occluded edge
//!   (`ChunkSkyLightSources.isEdgeOccluded`: dampening != 0 or the faces
//!   between the two blocks occlude).
//!
//! The final values of vanilla's queue-based engine are the maximum over all
//! paths, so a flood fill to the fixed point reproduces them. Light travels at
//! most 15 blocks, so the 48-wide region determines the centre exactly.
//! `relight_block` applies vanilla's incremental decrease/increase passes
//! directly to resident chunks after a block change.
use crate::fast_hash::FxHashMap;
use crate::{
    blocks::BlockFacts,
    chunk::{Chunk, ColumnLayout, LevelShape, Light, Section, StoredLight, index},
    section_mask::SectionMask,
};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::Path,
    sync::Arc,
};
use sunrise_core::geometry::{Direction, ShapeOp, VoxelShape};
use sunrise_world::registry::{BlockRegistry, BlockStateId};

#[cfg(any(test, feature = "test-support"))]
const W: usize = 48;
/// Power-of-two horizontal stride for `light_chunk`'s padded 44×44 active region
/// (`gx, gz ∈ 2..=45`, with sentinel walls at `1` and `46`).
const SX: usize = 64;
const SY: usize = SX * SX; // 4096
/// Active horizontal bounds inside the 48×48 3×3 neighborhood: cells at distance ≥ 15
/// from the center chunk (`16..=31`) cannot contribute light ≥ 1.
const ACTIVE_MIN: usize = 2;
const ACTIVE_MAX: usize = 46; // exclusive (2..=45)
/// `LightTables::fast_meta` flags:
/// - unshaped states: `step_damp = dampening.max(1)` (`1..=15`, both high bits clear);
/// - all-blocked opaque states (`dampening == 15` and every face occludes every shape):
///   `META_ALL_BLOCKED | 15`;
/// - partial-shaped states (slabs, stairs, snow layers, etc.): `META_SHAPED | step_damp`.
const META_ALL_BLOCKED: u8 = 0x40;
const META_SHAPED: u8 = 0x80;
/// Bit 7 in `LightScratch::light`: marks `damp == 15` opaque cells and border sentinels (`>= 128`).
/// No BFS neighbor can ever propagate light into a `damp == 15` cell, so `light[q] < min_threshold`
/// rejects solid walls in one byte load without reading `cells[q]`, while `light[p] & 0x0F` still
/// yields the exact nibble (`0` for unlit stone, `e` for opaque emitters like glowstone/magma).
const OPAQUE_LIGHT: u8 = 0x80;
/// Face ID 0: empty occlusion face; 1: the full square.
const EMPTY: u16 = 0;
const FULL: u16 = 1;
/// `LightTables::info`'s bit for a state whose block declares `dynamic_light`, above the emission
/// so its cells take the emitting path: they emit their chunk's stored answer
/// (`Chunk::dynamic_emission`), or the state's own light without one.
const DYNAMIC: u32 = 1 << 20;

#[derive(Clone, Copy)]
struct Cell {
    dampening: u8,
    emission: u8,
    /// The block declares `dynamic_light` (`hasDynamicLightEmission`).
    dynamic: bool,
    /// Any face is non-empty (`!isEmptyShape`), so edges need the face table.
    shaped: bool,
    faces: [u16; 6],
}
pub struct LightTables {
    cells: Vec<Cell>,
    /// `faceShapeOccludes(a, b)` for every pair of distinct face shapes.
    occludes: Vec<bool>,
    faces: usize,
    /// Number of distinct `(shaped, faces)` configurations.
    types: usize,
    /// `BlockState.isAir`, for published section status, not the occlusion rule.
    air_states: Vec<bool>,
    /// Per state: `emission << 16 | type << 4 | dampening`, and [`DYNAMIC`]. The low 16 bits are
    /// what `light_chunk` stores per cell, so a cell costs 2 bytes and the
    /// flood fill never reads the (large) `cells` table.
    info: Vec<u32>,
    /// `info`'s low 16 bits.
    packed: Vec<u16>,
    /// Compact 1-byte cell metadata for `light_chunk`'s inner flood fill:
    /// unshaped states store `dampening.max(1)` directly (`1..=15`), all-blocked
    /// opaque states store `META_ALL_BLOCKED | 15`, and partial-shaped states store
    /// `META_SHAPED | dampening.max(1)`.
    fast_meta: Vec<u8>,
    /// Shape configuration index (`0..types`) per block state, for lazy shaped lookups.
    state_type: Vec<u16>,
    /// `blocked(type_a, type_b, direction)` as a bit per direction.
    block_masks: Vec<u8>,
    /// Any state is [`Cell::dynamic`]: without one, no chunk waits to be asked.
    dynamic: bool,
}
#[derive(Clone, Copy, Default)]
pub struct SectionStatus {
    pub occupied: SectionMask,
    pub fully_lit_from: Option<usize>,
}

impl LightTables {
    /// Dampening and emission only: every occlusion face is empty.
    pub fn new(facts: &BlockFacts) -> Self {
        let mut tables = Self {
            cells: facts
                .states
                .iter()
                .map(|s| Cell {
                    dampening: s.dampening.min(15),
                    emission: s.emission.min(15),
                    dynamic: s.dynamic_light,
                    shaped: false,
                    faces: [EMPTY; 6],
                })
                .collect(),
            air_states: (0..facts.states.len())
                .map(|id| facts.is_air(BlockStateId(id as u32)))
                .collect(),
            occludes: vec![false, true, true, true],
            faces: 2,
            types: 1,
            info: Vec::new(),
            packed: Vec::new(),
            fast_meta: Vec::new(),
            state_type: Vec::new(),
            block_masks: Vec::new(),
            dynamic: false,
        };
        tables.rebuild_cache();
        tables
    }
    /// Publish the storage supported by non-air sections and gather the inputs
    /// for initializing omitted layers in a light-correct saved chunk.
    pub fn publish_section_status(&self, chunk: &mut Chunk, shape: LevelShape) -> SectionStatus {
        let first = chunk.min_y() >> 4;
        let mut status = SectionStatus::default();
        chunk.light_support = SectionMask::EMPTY;
        chunk.light_sky = shape.sky_light;
        // ORDER-FREE: chunk.sections is a Vec
        for s in 0..chunk.sections.len() {
            if shape.has_section(first + s as i32)
                && chunk.sections[s]
                    .blocks
                    .has(|id| !self.air_states.get(id as usize).copied().unwrap_or(true))
            {
                chunk.add_light_support(s);
                status.occupied.insert(s);
            }
        }
        if shape.sky_light
            && chunk.light_layers.is_some_and(|m| m.saved_arrays.is_some())
            && let Some(upper) = status.occupied.iter().last()
        {
            // `ChunkSkyLightSources.getHighestLowestSourceY` bounds the sections
            // filled by `setLightEnabled`. With no occlusion the Java sentinel
            // wraps on subtraction, so no already allocated layer is filled.
            let mut above = [0; 256];
            let lower = (shape.min_section() - first) as usize;
            'sections: for s in (lower..=upper).rev() {
                if !status.occupied.contains(s) {
                    above.fill(0);
                    continue;
                }
                let section = &chunk.sections[s];
                for y in (0..16).rev() {
                    for (xz, top) in above.iter_mut().enumerate() {
                        let bottom = section.get(y * 256 + xz) as usize;
                        if self.edge_occluded(*top, bottom) {
                            status.fully_lit_from = Some(s + 2);
                            break 'sections;
                        }
                        *top = bottom;
                    }
                }
            }
        }
        status
    }

    /// Build the packed per-cell info and the per-configuration blocking masks
    /// used by `light_chunk`'s flood fill.
    fn rebuild_cache(&mut self) {
        let empty: (bool, [u16; 6]) = (false, [EMPTY; 6]);
        let mut by_config: FxHashMap<(bool, [u16; 6]), u16> = FxHashMap::default(); // LOOKUP
        by_config.insert(empty, 0);
        let mut configs: Vec<(bool, [u16; 6])> = vec![empty];
        let mut info = vec![0u32; self.cells.len()];
        for (id, cell) in self.cells.iter().enumerate() {
            let ty = *by_config
                .entry((cell.shaped, cell.faces))
                .or_insert_with(|| {
                    configs.push((cell.shaped, cell.faces));
                    (configs.len() - 1) as u16
                });
            let packed = u32::from(ty) << 4 | u32::from(cell.dampening.min(15));
            let dynamic = if cell.dynamic { DYNAMIC } else { 0 };
            info[id] = dynamic | u32::from(cell.emission.min(15)) << 16 | packed;
        }
        let types = configs.len();
        debug_assert!(
            types <= 4096,
            "light tables: {types} cell configurations exceed the 12-bit type field"
        );
        // The region `light_chunk` floods over is filled with 0, and every air
        // cell of a section writes `info` of state 0 over it (`states_of`).
        debug_assert_eq!(info[0], 0, "state 0 (air) must hold no light info");
        let mut block_masks = vec![0u8; types * types];
        for a in 0..types {
            for b in 0..types {
                let (shaped_a, faces_a) = configs[a];
                let (shaped_b, faces_b) = configs[b];
                // `blocked`: an unshaped pair covers no face; otherwise the two
                // face shapes are compared through the `occludes` table.
                if !shaped_a && !shaped_b {
                    continue;
                }
                let mut mask = 0u8;
                for d in 0..6 {
                    if self.occludes[faces_a[d] as usize * self.faces + faces_b[d ^ 1] as usize] {
                        mask |= 1 << d;
                    }
                }
                block_masks[a * types + b] = mask;
            }
        }
        self.types = types;
        self.dynamic = self.cells.iter().any(|c| c.dynamic);
        self.packed = info.iter().map(|&i| i as u16).collect();
        let all_blocked_out: Vec<bool> = (0..types)
            .map(|a| (0..types).all(|b| block_masks[a * types + b] == 0x3F))
            .collect();
        self.state_type = self.packed.iter().map(|&p| p >> 4).collect();
        self.fast_meta = self
            .cells
            .iter()
            .zip(&self.state_type)
            .map(|(cell, &ty)| {
                let step_damp = cell.dampening.clamp(1, 15);
                if ty == 0 {
                    step_damp
                } else if cell.dampening >= 15 && all_blocked_out[ty as usize] {
                    META_ALL_BLOCKED | 15
                } else {
                    META_SHAPED | step_damp
                }
            })
            .collect();
        debug_assert_eq!(
            self.fast_meta[0], 1,
            "state 0 (air) must encode unshaped step dampening 1"
        );
        self.info = info;
        self.block_masks = block_masks;
    }
    /// Full tables with the vanilla occlusion shapes from `occlusion.nbt`.
    pub fn load(root: &Path, registry: &BlockRegistry, facts: &BlockFacts) -> crate::Result<Self> {
        use sunrise_world::{collision::CachedCollisionRegistry, registry::BlockTableFile};
        let file = BlockTableFile::open(&root.join("occlusion.nbt"), registry)?;
        let occlusion = CachedCollisionRegistry::from_table(file.table("occlusion")?)?;
        let mut tables = Self::new(facts);
        let block = VoxelShape::block();
        let mut shapes: Vec<VoxelShape> = vec![VoxelShape::empty(), block.clone()];
        let mut by_geometry: FxHashMap<Vec<u64>, u16> = FxHashMap::default(); // LOOKUP
        let mut by_shape: FxHashMap<*const VoxelShape, [u16; 6]> = FxHashMap::default(); // LOOKUP
        for (id, cell) in tables.cells.iter_mut().enumerate() {
            let state = &facts.states[id];
            // LightEngine.isEmptyShape: !canOcclude || !useShapeForLightOcclusion.
            if !state.can_occlude || !state.shape_occlusion {
                continue;
            }
            let Some(shape) = occlusion.cached_shape(BlockStateId(id as u32))? else {
                continue;
            };
            if shape.is_empty() {
                continue;
            }
            let faces = if let Some(faces) = by_shape.get(&std::ptr::from_ref(shape)) {
                *faces
            } else {
                let mut faces = [FULL; 6];
                // BlockState.initCache: solidRender shapes use the full faces.
                if shape.join_is_not_empty(&block, ShapeOp::XOR)? {
                    for direction in Direction::ALL {
                        let face = shape.face_shape(direction)?;
                        faces[direction as usize] = if face.is_empty() {
                            EMPTY
                        } else if face.same_identity(&block) {
                            FULL
                        } else {
                            let key: Vec<u64> = face
                                .boxes()
                                .iter()
                                .flat_map(|b| {
                                    b.min_position()
                                        .components()
                                        .into_iter()
                                        .chain(b.max_position().components())
                                })
                                .map(f64::to_bits)
                                .collect();
                            *by_geometry.entry(key).or_insert_with(|| {
                                shapes.push(face.clone());
                                (shapes.len() - 1) as u16
                            })
                        };
                    }
                }
                by_shape.insert(std::ptr::from_ref(shape), faces);
                faces
            };
            cell.faces = faces;
            cell.shaped = faces.iter().any(|f| *f != EMPTY);
        }
        let n = shapes.len();
        let mut occludes = vec![false; n * n];
        for a in 0..n {
            for b in 0..n {
                occludes[a * n + b] = if a == FULL as usize || b == FULL as usize {
                    true
                } else if a == EMPTY as usize && b == EMPTY as usize {
                    false
                } else {
                    // Shapes.faceShapeOccludes: the union covers the whole face.
                    let union = shapes[a].join_unoptimized(&shapes[b], ShapeOp::OR)?;
                    !block.join_is_not_empty(&union, ShapeOp::ONLY_FIRST)?
                };
            }
        }
        tables.occludes = occludes;
        tables.faces = n;
        tables.rebuild_cache();
        Ok(tables)
    }
    /// Assembled tables (tests and benchmarks): derives the packed light cache.
    #[cfg(any(test, feature = "test-support"))]
    fn from_parts(cells: Vec<Cell>, occludes: Vec<bool>, faces: usize) -> Self {
        let mut tables = Self {
            air_states: (0..cells.len()).map(|id| id == 0).collect(),
            cells,
            occludes,
            faces,
            types: 0,
            info: Vec::new(),
            packed: Vec::new(),
            fast_meta: Vec::new(),
            state_type: Vec::new(),
            block_masks: Vec::new(),
            dynamic: false,
        };
        tables.rebuild_cache();
        tables
    }
    /// `LightEngine.shapeOccludes(from, to, direction)`.
    #[inline]
    fn blocked(&self, from: usize, to: usize, direction: usize) -> bool {
        let (a, b) = (&self.cells[from], &self.cells[to]);
        if !a.shaped && !b.shaped {
            return false;
        }
        let fa = a.faces[direction] as usize;
        let fb = b.faces[direction ^ 1] as usize;
        self.occludes[fa * self.faces + fb]
    }
    /// `blocked` for two packed cells (`type << 4 | dampening`).
    #[inline]
    fn packed_blocked(&self, a: u16, b: u16, direction: usize) -> bool {
        self.block_masks[(a >> 4) as usize * self.types + (b >> 4) as usize] & (1 << direction) != 0
    }
    /// `ChunkSkyLightSources.isEdgeOccluded(top, bottom)`.
    #[inline]
    fn edge_occluded(&self, top: usize, bottom: usize) -> bool {
        self.cells[bottom].dampening != 0 || self.blocked(top, bottom, Direction::Down as usize)
    }
    /// `edge_occluded` for two packed cells.
    #[inline]
    fn packed_edge_occluded(&self, top: u16, bottom: u16) -> bool {
        bottom & 0xF != 0
            || ((top | bottom) != 0 && self.packed_blocked(top, bottom, Direction::Down as usize))
    }
    pub fn emission(&self, state: u32) -> u8 {
        self.cells[state as usize].emission
    }
    pub fn dampening(&self, state: u32) -> u8 {
        self.cells[state as usize].dampening
    }
    /// Whether a state change can change light (`hasDifferentLightProperties`). A
    /// `dynamic_light` state always can, even set to itself: its cell's answer may have changed.
    pub fn differs(&self, old: u32, new: u32) -> bool {
        let (a, b) = (&self.cells[old as usize], &self.cells[new as usize]);
        a.dynamic
            || b.dynamic
            || (old != new
                && (a.dampening != b.dampening || a.emission != b.emission || a.shaped || b.shaped))
    }
    /// Whether any block declares `dynamic_light`: without one, nothing is ever asked.
    pub fn any_dynamic(&self) -> bool {
        self.dynamic
    }
    /// Whether the block of `state` declares `dynamic_light` (`hasDynamicLightEmission`).
    pub fn is_dynamic(&self, state: u32) -> bool {
        self.cells.get(state as usize).is_some_and(|c| c.dynamic)
    }
    /// Whether the section may hold a `dynamic_light` state: one look at its palette (one of the
    /// global palette may hold any).
    fn section_holds_dynamic(&self, section: &Section) -> bool {
        self.dynamic
            && (section.blocks.is_global() || section.blocks.maybe_has(|v| self.is_dynamic(v)))
    }
    /// Whether the chunk may hold a `dynamic_light` state, whose cells the game asks before the
    /// light engine reads the chunk (`Chunk::dynamic_pending`).
    pub fn holds_dynamic(&self, chunk: &Chunk) -> bool {
        self.dynamic && chunk.sections.iter().any(|s| self.section_holds_dynamic(s)) // ORDER-FREE: chunk.sections is a Vec
    }
    /// The cells of `chunk`'s sections that `wanted` takes (by section index) holding a
    /// `dynamic_light` state, with their [`Chunk::dynamic_emission`] key and world position:
    /// those the game asks.
    pub fn dynamic_cells(
        &self,
        chunk: &Chunk,
        wanted: impl Fn(usize) -> bool,
    ) -> Vec<(u32, [i32; 3], u32)> {
        let mut cells = Vec::new();
        // ORDER-FREE: chunk.sections is a Vec
        for (s, section) in chunk.sections.iter().enumerate() {
            if !wanted(s) || !self.section_holds_dynamic(section) {
                continue;
            }
            for i in 0..4096 {
                let state = section.get(i);
                if self.is_dynamic(state) {
                    let cell = (s as u32) << 12 | i as u32;
                    let pos = [
                        chunk.x * 16 + (i & 15) as i32,
                        chunk.min_y() + (cell >> 8) as i32,
                        chunk.z * 16 + (i >> 4 & 15) as i32,
                    ];
                    cells.push((cell, pos, state));
                }
            }
        }
        cells
    }
}
// Direction index order matches `Direction` (down, up, north, south, west, east);
// `d ^ 1` is the opposite direction.
const OFFSETS: [(i32, i32, i32); 6] = [
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
    (-1, 0, 0),
    (1, 0, 0),
];

#[derive(Clone, Copy)]
struct Emitter {
    gx: u8,
    gz: u8,
    y: u16,
    emission: u8,
}

struct LightScratch {
    /// Compact 1-byte cell metadata (`LightTables::fast_meta`) for the active vertical band.
    cells: Vec<u8>,
    /// Single reusable 1-byte light buffer (`(band_h + 2) * SY`), used sequentially for sky then block.
    light: Vec<u8>,
    /// Extracted center chunk (`16 × 16 × sky_h`) sky light when both sky and block are active.
    center_sky: Vec<u8>,
    /// 16-bucket descending radix BFS queues (`buckets[2..=15]` used; level 1 never propagates).
    buckets: [Vec<u32>; 16],
    /// L1-resident 64×64 column sky-source floor (`0` for border sentinels, missing chunks, and open void).
    lowest: Box<[u16; SY]>,
    /// Discovered block-light emitters in the active 44×44 region.
    emitters: Vec<Emitter>,
    /// Per `(chunk_idx, section_offset)` index into `shaped_pool` (`u16::MAX` = no partial-shaped blocks).
    shaped_slots: Vec<u16>,
    /// Lazy pool of 4,096-entry shape-type tables for sections containing slabs/stairs/snow layers.
    shaped_pool: Vec<Box<[u16; 4096]>>,
    /// Reusable staging buffers for unpacking one section at a time.
    section: SectionScratch,
}

impl LightScratch {
    fn new() -> Self {
        Self {
            cells: Vec::new(),
            light: Vec::new(),
            center_sky: Vec::new(),
            buckets: std::array::from_fn(|_| Vec::new()),
            lowest: Box::new([0u16; SY]),
            emitters: Vec::new(),
            shaped_slots: Vec::new(),
            shaped_pool: Vec::new(),
            section: SectionScratch::new(),
        }
    }

    /// Clear queues and shrink scratch buffers if capacity exceeds retention caps.
    fn clear_queues(&mut self) {
        const MAX_BUCKET_CAPACITY: usize = 8_192;
        // Retain space for the band from bedrock lava to the surface plus
        // both propagation margins. A smaller cap can force each worker
        // to shrink and regrow both buffers on every generated column.
        const MAX_GRID_CAPACITY: usize = (12 * 16 + 2) * SY;
        const MAX_CENTER_SKY_CAPACITY: usize = 256 * 128;
        const MAX_EMITTERS_CAPACITY: usize = 4_096;
        const MAX_SHAPED_POOL: usize = 32;

        for bucket in &mut self.buckets {
            bucket.clear();
            if bucket.capacity() > MAX_BUCKET_CAPACITY {
                bucket.shrink_to(MAX_BUCKET_CAPACITY);
            }
        }
        self.emitters.clear();
        if self.emitters.capacity() > MAX_EMITTERS_CAPACITY {
            self.emitters.shrink_to(MAX_EMITTERS_CAPACITY);
        }
        if self.cells.capacity() > MAX_GRID_CAPACITY {
            self.cells.clear();
            self.cells.shrink_to(MAX_GRID_CAPACITY);
        }
        if self.light.capacity() > MAX_GRID_CAPACITY {
            self.light.clear();
            self.light.shrink_to(MAX_GRID_CAPACITY);
        }
        if self.center_sky.capacity() > MAX_CENTER_SKY_CAPACITY {
            self.center_sky.clear();
            self.center_sky.shrink_to(MAX_CENTER_SKY_CAPACITY);
        }
        if self.shaped_pool.len() > MAX_SHAPED_POOL {
            self.shaped_pool.truncate(MAX_SHAPED_POOL);
            self.shaped_pool.shrink_to(MAX_SHAPED_POOL);
        }
    }

    #[cfg(test)]
    fn heap_bytes(&self) -> usize {
        let bucket_bytes: usize = self
            .buckets
            .iter()
            .map(|b| b.capacity() * size_of::<u32>())
            .sum();
        self.cells.capacity()
            + self.light.capacity()
            + self.center_sky.capacity()
            + bucket_bytes
            + size_of::<[u16; SY]>()
            + self.emitters.capacity() * size_of::<Emitter>()
            + self.shaped_slots.capacity() * size_of::<u16>()
            + self.shaped_pool.capacity() * size_of::<Box<[u16; 4096]>>()
            + self.shaped_pool.len() * size_of::<[u16; 4096]>()
            + self.section.heap_bytes()
    }
}

/// Reusable staging buffers for unpacking one section at a time.
struct SectionScratch {
    stage8: Box<[u8; 4096]>,
    palette_meta: Vec<u8>,
    palette_type: Vec<u16>,
    bits: [u64; 64],
}
impl SectionScratch {
    fn new() -> Self {
        Self {
            stage8: Box::new([0u8; 4096]),
            palette_meta: Vec::new(),
            palette_type: Vec::new(),
            bits: [0u64; 64],
        }
    }

    #[cfg(test)]
    fn heap_bytes(&self) -> usize {
        size_of::<[u8; 4096]>()
            + self.palette_meta.capacity()
            + self.palette_type.capacity() * size_of::<u16>()
    }
}

/// Lighting scratch (L2-resident active-band buffers) shared by every thread that lights: a job
/// takes one (or makes one) and gives it back, and at most [`kept_scratch`] stay allocated between
/// jobs.
static SCRATCH_POOL: std::sync::Mutex<Vec<LightScratch>> = std::sync::Mutex::new(Vec::new());

/// How many scratches the pool keeps: one per worker thread (at least 4), so a chunk-load burst
/// that lights on every streaming worker at once reuses them instead of building and freeing a
/// scratch per job. `worker_count` is read once and cached.
fn kept_scratch() -> usize {
    sunrise_threads::worker_count().max(4)
}

/// A scratch from the pool, or a new one.
fn take_scratch() -> LightScratch {
    let taken = SCRATCH_POOL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .pop();
    taken.unwrap_or_else(LightScratch::new)
}

/// Gives a scratch back to the pool, unless it already keeps [`kept_scratch`].
fn give_scratch(scratch: LightScratch) {
    let mut pool = SCRATCH_POOL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if pool.len() < kept_scratch() {
        pool.push(scratch);
    }
}

/// Frees the pooled scratch, once the streaming workers have had nothing to
/// do for a while (`jobs::Source::all_idle`): a full pool is some 50 MB on
/// twelve threads, and a loaded view lights nothing new until the player
/// moves on. The next job builds one again.
pub fn release_scratch() {
    let pool = std::mem::take(
        &mut *SCRATCH_POOL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    drop(pool);
}

thread_local! {
    static RELIGHT_SCRATCH: RefCell<RelightScratch> = RefCell::new(RelightScratch::new());
}

struct RelightScratch {
    decrease: VecDeque<(Pos, u8)>,
    cleared: Vec<Pos>,
    increase: VecDeque<Pos>,
    sources: FxHashMap<(i32, i32), i32>, // LOOKUP
}

impl RelightScratch {
    fn new() -> Self {
        Self {
            decrease: VecDeque::new(),
            cleared: Vec::new(),
            increase: VecDeque::new(),
            sources: FxHashMap::default(),
        }
    }

    fn clear(&mut self) {
        const MAX_CAPACITY: usize = 16_384;
        self.decrease.clear();
        if self.decrease.capacity() > MAX_CAPACITY {
            self.decrease.shrink_to(MAX_CAPACITY);
        }
        self.cleared.clear();
        if self.cleared.capacity() > MAX_CAPACITY {
            self.cleared.shrink_to(MAX_CAPACITY);
        }
        self.increase.clear();
        if self.increase.capacity() > MAX_CAPACITY {
            self.increase.shrink_to(MAX_CAPACITY);
        }
        self.sources.clear();
        if self.sources.capacity() > MAX_CAPACITY {
            self.sources.shrink_to(MAX_CAPACITY);
        }
    }
}

/// Active `(lx_lo, lx_hi, lz_lo, lz_hi)` bounds within chunk `(dx, dz)` that lie inside
/// the 44×44 region (`gx, gz ∈ 2..=45`) able to influence the center chunk (`16..=31`).
#[inline]
const fn chunk_active_bounds(dx: usize, dz: usize) -> (usize, usize, usize, usize) {
    let lx_lo = if dx == 0 { ACTIVE_MIN } else { 0 };
    let lx_hi = if dx == 2 { ACTIVE_MAX - 32 } else { 16 };
    let lz_lo = if dz == 0 { ACTIVE_MIN } else { 0 };
    let lz_hi = if dz == 2 { ACTIVE_MAX - 32 } else { 16 };
    (lx_lo, lx_hi, lz_lo, lz_hi)
}

/// 256-bit column mask (`(lz << 4) | lx`) of chunk `(dx, dz)`'s active columns.
#[inline]
const fn chunk_active_mask(dx: usize, dz: usize) -> [u64; 4] {
    let x_mask: u64 = match dx {
        0 => 0xFFFC,
        1 => 0xFFFF,
        _ => 0x3FFF,
    };
    let row4 = x_mask | (x_mask << 16) | (x_mask << 32) | (x_mask << 48);
    match dz {
        0 => [row4 & 0xFFFF_FFFF_0000_0000, row4, row4, row4],
        1 => [row4; 4],
        _ => [row4, row4, row4, row4 & 0x0000_0000_FFFF_FFFF],
    }
}

/// What the section's cell `i` (`y << 8 | z << 4 | x`) of packed `info` emits: its state's
/// light, or a `dynamic_light` state's stored answer (`Chunk::dynamic_emission`).
#[inline]
fn cell_emission(dynamic: &FxHashMap<u32, u8>, si: usize, info: u32, i: usize) -> u8 {
    let own = ((info >> 16) & 15) as u8;
    if info & DYNAMIC == 0 {
        return own;
    }
    let cell = (si as u32) << 12 | i as u32;
    dynamic.get(&cell).copied().unwrap_or(own).min(15)
}

/// 64-column SWAR + section-skipping vertical sky-ray for one chunk.
/// Populates `lowest[(gz << 6) | gx]` for all active columns of `(dx, dz)` and updates
/// `(l_min, l_max)`. Caller has zeroed `lowest`.
fn compute_chunk_sky_lowest(
    chunk: &Chunk,
    dx: usize,
    dz: usize,
    chunk_top: usize,
    sections: usize,
    tables: &LightTables,
    lowest: &mut [u16; SY],
    l_min: &mut usize,
    l_max: &mut usize,
    scratch: &mut SectionScratch,
) {
    let mut active = chunk_active_mask(dx, dz);
    if chunk_top == 0 {
        // Every column in this chunk is open air down to y = 0 (`lowest` is already 0).
        *l_min = 0;
        return;
    }
    let x_base = dx * 16;
    let z_base = dz * 16;
    let mut above_packed = [0u16; 256];
    let mut above_shaped = [0u64; 4];

    macro_rules! stop_all_active {
        ($y_stop:expr) => {{
            let y_stop: usize = $y_stop;
            let y16 = y_stop as u16;
            *l_min = (*l_min).min(y_stop);
            *l_max = (*l_max).max(y_stop);
            for (w, word) in active.iter_mut().enumerate() {
                let mut m = *word;
                *word = 0;
                while m != 0 {
                    let bit = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let col = (w << 6) | bit;
                    let gx = x_base + (col & 15);
                    let gz = z_base + (col >> 4);
                    lowest[(gz << 6) | gx] = y16;
                }
            }
        }};
    }

    for si in (0..chunk_top).rev() {
        if (active[0] | active[1] | active[2] | active[3]) == 0 {
            break;
        }
        let is_world_top = si + 1 == sections;
        let section = &chunk.sections[si];

        if section.blocks.bits() == 0 {
            let p = tables.packed[section.blocks.get(0) as usize];
            if p == 0 {
                // Uniform unshaped zero-dampening (air): O(1) skip unless a shaped block sits above.
                if !is_world_top
                    && (above_shaped[0] | above_shaped[1] | above_shaped[2] | above_shaped[3]) != 0
                {
                    let y_stop = (si + 1) * 16;
                    for w in 0..4 {
                        let mut m = active[w] & above_shaped[w];
                        while m != 0 {
                            let bit = m.trailing_zeros() as usize;
                            m &= m - 1;
                            let col = (w << 6) | bit;
                            if tables.packed_edge_occluded(above_packed[col], 0) {
                                let gx = x_base + (col & 15);
                                let gz = z_base + (col >> 4);
                                lowest[(gz << 6) | gx] = y_stop as u16;
                                *l_min = (*l_min).min(y_stop);
                                *l_max = (*l_max).max(y_stop);
                                active[w] &= !(1u64 << bit);
                            }
                            above_packed[col] = 0;
                            above_shaped[w] &= !(1u64 << bit);
                        }
                    }
                }
                continue;
            }
            if p & 0xF != 0 {
                // Uniform dampening (stone, deepslate, water, leaves): stops every active column!
                let y_stop = if is_world_top {
                    si * 16 + 15
                } else {
                    (si + 1) * 16
                };
                stop_all_active!(y_stop);
                break;
            }
            // Uniform shaped zero-dampening (e.g. 4,096 identical slabs).
            if !is_world_top {
                let y_stop = (si + 1) * 16;
                if (above_shaped[0] | above_shaped[1] | above_shaped[2] | above_shaped[3]) == 0 {
                    if tables.packed_edge_occluded(0, p) {
                        stop_all_active!(y_stop);
                        break;
                    }
                } else {
                    for w in 0..4 {
                        let mut m = active[w];
                        while m != 0 {
                            let bit = m.trailing_zeros() as usize;
                            m &= m - 1;
                            let col = (w << 6) | bit;
                            if tables.packed_edge_occluded(above_packed[col], p) {
                                let gx = x_base + (col & 15);
                                let gz = z_base + (col >> 4);
                                lowest[(gz << 6) | gx] = y_stop as u16;
                                *l_min = (*l_min).min(y_stop);
                                *l_max = (*l_max).max(y_stop);
                                active[w] &= !(1u64 << bit);
                                above_shaped[w] &= !(1u64 << bit);
                            }
                        }
                    }
                    if (active[0] | active[1] | active[2] | active[3]) == 0 {
                        break;
                    }
                }
            }
            if tables.packed_edge_occluded(p, p) {
                stop_all_active!(si * 16 + 15);
                break;
            }
            for w in 0..4 {
                let mut m = active[w];
                above_shaped[w] |= m;
                while m != 0 {
                    let bit = m.trailing_zeros() as usize;
                    m &= m - 1;
                    above_packed[(w << 6) | bit] = p;
                }
            }
            continue;
        }

        // Non-uniform section: inspect its palette in O(palette_len) first.
        let (all_air_like, all_damp, any_shaped) = match section.blocks.palette() {
            Some(list) => {
                let mut all_air_like = true;
                let mut all_damp = true;
                let mut any_shaped = false;
                for &id in list {
                    let p = tables.packed[id as usize];
                    all_air_like &= p == 0;
                    all_damp &= (p & 0xF) != 0;
                    // Below the world's top layer, a block with `damp != 0` always stops the
                    // sky ray on entry (`bottom & 0xF != 0`) and never acts as `top`, so only
                    // zero-dampening shaped blocks (slabs, stairs, snow) require shape checks.
                    any_shaped |= p >= 16 && (is_world_top || (p & 0xF) == 0);
                }
                (all_air_like, all_damp, any_shaped)
            }
            None => (false, false, true),
        };

        if all_air_like {
            if !is_world_top
                && (above_shaped[0] | above_shaped[1] | above_shaped[2] | above_shaped[3]) != 0
            {
                let y_stop = (si + 1) * 16;
                for w in 0..4 {
                    let mut m = active[w] & above_shaped[w];
                    while m != 0 {
                        let bit = m.trailing_zeros() as usize;
                        m &= m - 1;
                        let col = (w << 6) | bit;
                        if tables.packed_edge_occluded(above_packed[col], 0) {
                            let gx = x_base + (col & 15);
                            let gz = z_base + (col >> 4);
                            lowest[(gz << 6) | gx] = y_stop as u16;
                            *l_min = (*l_min).min(y_stop);
                            *l_max = (*l_max).max(y_stop);
                            active[w] &= !(1u64 << bit);
                        }
                        above_packed[col] = 0;
                        above_shaped[w] &= !(1u64 << bit);
                    }
                }
            }
            continue;
        }

        if all_damp {
            let y_stop = if is_world_top {
                si * 16 + 15
            } else {
                (si + 1) * 16
            };
            stop_all_active!(y_stop);
            break;
        }

        // Catch uncompacted 2-entry uniform sections (e.g. `[AIR, STONE]` where every block is stone).
        if let Some(list) = section.blocks.palette()
            && list.len() == 2
            && let Some(state) = section.blocks.uniform()
        {
            let p = tables.packed[state as usize];
            if p == 0 {
                if !is_world_top
                    && (above_shaped[0] | above_shaped[1] | above_shaped[2] | above_shaped[3]) != 0
                {
                    let y_stop = (si + 1) * 16;
                    for w in 0..4 {
                        let mut m = active[w] & above_shaped[w];
                        while m != 0 {
                            let bit = m.trailing_zeros() as usize;
                            m &= m - 1;
                            let col = (w << 6) | bit;
                            if tables.packed_edge_occluded(above_packed[col], 0) {
                                let gx = x_base + (col & 15);
                                let gz = z_base + (col >> 4);
                                lowest[(gz << 6) | gx] = y_stop as u16;
                                *l_min = (*l_min).min(y_stop);
                                *l_max = (*l_max).max(y_stop);
                                active[w] &= !(1u64 << bit);
                            }
                            above_packed[col] = 0;
                            above_shaped[w] &= !(1u64 << bit);
                        }
                    }
                }
                continue;
            }
            if p & 0xF != 0 {
                let y_stop = if is_world_top {
                    si * 16 + 15
                } else {
                    (si + 1) * 16
                };
                stop_all_active!(y_stop);
                break;
            }
        }

        if !any_shaped {
            // 64-column SWAR scan: no shaped blocks in this section, so sky stops iff damp != 0.
            if !is_world_top
                && (above_shaped[0] | above_shaped[1] | above_shaped[2] | above_shaped[3]) != 0
            {
                let y_stop = (si + 1) * 16;
                for w in 0..4 {
                    let mut m = active[w] & above_shaped[w];
                    while m != 0 {
                        let bit = m.trailing_zeros() as usize;
                        m &= m - 1;
                        let col = (w << 6) | bit;
                        let bottom = tables.packed[section.blocks.get((15 << 8) | col) as usize];
                        if tables.packed_edge_occluded(above_packed[col], bottom) {
                            let gx = x_base + (col & 15);
                            let gz = z_base + (col >> 4);
                            lowest[(gz << 6) | gx] = y_stop as u16;
                            *l_min = (*l_min).min(y_stop);
                            *l_max = (*l_max).max(y_stop);
                            active[w] &= !(1u64 << bit);
                        }
                        above_packed[col] = 0;
                        above_shaped[w] &= !(1u64 << bit);
                    }
                }
                if (active[0] | active[1] | active[2] | active[3]) == 0 {
                    break;
                }
            }

            section.blocks.candidate_bits(&mut scratch.bits, |id| {
                (tables.packed[id as usize] & 0xF) != 0
            });
            let top_ly = if is_world_top { 14 } else { 15 };
            for ly in (0..=top_ly).rev() {
                let base = ly * 4;
                let y_stop = si * 16 + ly + 1;
                let y16 = y_stop as u16;
                let mut any_hit = false;
                for w in 0..4 {
                    let hit = active[w] & scratch.bits[base + w];
                    if hit != 0 {
                        any_hit = true;
                        active[w] &= !hit;
                        let mut m = hit;
                        while m != 0 {
                            let bit = m.trailing_zeros() as usize;
                            m &= m - 1;
                            let col = (w << 6) | bit;
                            let gx = x_base + (col & 15);
                            let gz = z_base + (col >> 4);
                            lowest[(gz << 6) | gx] = y16;
                        }
                    }
                }
                if any_hit {
                    *l_min = (*l_min).min(y_stop);
                    *l_max = (*l_max).max(y_stop);
                    if (active[0] | active[1] | active[2] | active[3]) == 0 {
                        break;
                    }
                }
            }
            continue;
        }

        // General shaped path: SWAR-filter to cells with `packed != 0` or `above_shaped` set so
        // empty air layers skip in O(1) without unpacking the full 4,096-entry section.
        section
            .blocks
            .candidate_bits(&mut scratch.bits, |id| tables.packed[id as usize] != 0);
        let top_ly = if is_world_top {
            for w in 0..4 {
                let mut m = active[w] & scratch.bits[15 * 4 + w];
                while m != 0 {
                    let bit = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let col = (w << 6) | bit;
                    let top = tables.packed[section.blocks.get((15 << 8) | col) as usize];
                    above_packed[col] = top;
                    if top != 0 {
                        above_shaped[w] |= 1u64 << bit;
                    }
                }
            }
            14usize
        } else {
            15usize
        };
        for ly in (0..=top_ly).rev() {
            let base = ly * 4;
            let y_stop = si * 16 + ly + 1;
            let y16 = y_stop as u16;
            let mut any_hit = false;
            for w in 0..4 {
                let row_bits = scratch.bits[base + w];
                let mut work = active[w] & (above_shaped[w] | row_bits);
                while work != 0 {
                    let bit = work.trailing_zeros() as usize;
                    work &= work - 1;
                    let col = (w << 6) | bit;
                    let mask = 1u64 << bit;
                    let bottom = if (row_bits & mask) != 0 {
                        tables.packed[section.blocks.get((ly << 8) | col) as usize]
                    } else {
                        0
                    };
                    if tables.packed_edge_occluded(above_packed[col], bottom) {
                        let gx = x_base + (col & 15);
                        let gz = z_base + (col >> 4);
                        lowest[(gz << 6) | gx] = y16;
                        active[w] &= !mask;
                        above_shaped[w] &= !mask;
                        above_packed[col] = 0;
                        any_hit = true;
                    } else {
                        above_packed[col] = bottom;
                        if bottom != 0 {
                            above_shaped[w] |= mask;
                        } else {
                            above_shaped[w] &= !mask;
                        }
                    }
                }
            }
            if any_hit {
                *l_min = (*l_min).min(y_stop);
                *l_max = (*l_max).max(y_stop);
                if (active[0] | active[1] | active[2] | active[3]) == 0 {
                    break;
                }
            }
        }
    }

    if (active[0] | active[1] | active[2] | active[3]) != 0 {
        *l_min = 0;
    }
}

/// Project each source's reachable cells onto the vertical axis of the
/// centre chunk. Every face crossing costs at least one, so an emitter
/// needs to pay its horizontal Manhattan distance before it can light
/// even one centre cell. A detour outside this band cannot reach it either.
fn reachable_emitters(emitters: &mut Vec<Emitter>, world_h: usize) -> (usize, usize) {
    let (mut start, mut end) = (world_h, 0);
    emitters.retain(|e| {
        let distance = |v: u8| v.abs_diff(v.clamp(16, 31));
        let horizontal = distance(e.gx) + distance(e.gz);
        if horizontal >= e.emission {
            return false;
        }
        let radius = usize::from(e.emission - horizontal - 1);
        let y = usize::from(e.y);
        start = start.min(y.saturating_sub(radius));
        end = end.max(y + radius + 1);
        true
    });
    if emitters.is_empty() {
        (0, 0)
    } else {
        (start, end.min(world_h))
    }
}

/// Discover block-light emitters in chunk `(dx, dz)` within its active horizontal bounds.
/// Non-emitting sections (the vast majority) are skipped in O(palette_len).
fn discover_chunk_emitters(
    chunk: &Chunk,
    dx: usize,
    dz: usize,
    chunk_top: usize,
    tables: &LightTables,
    emitters: &mut Vec<Emitter>,
    scratch: &mut SectionScratch,
) {
    let (lx_lo, lx_hi, lz_lo, lz_hi) = chunk_active_bounds(dx, dz);
    let x_base = dx * 16;
    let z_base = dz * 16;
    let dynamic = &chunk.dynamic_emission;

    // ORDER-FREE: sections are a Vec
    for (si, section) in chunk.sections.iter().enumerate().take(chunk_top) {
        if section.blocks.bits() == 0 {
            let info = tables.info[section.blocks.get(0) as usize];
            if info <= 0xFFFF {
                continue;
            }
            let own = ((info >> 16) & 15) as u8;
            if info & DYNAMIC == 0 || dynamic.is_empty() {
                if own == 0 {
                    continue;
                }
                let sec_y = si * 16;
                for ly in 0..16 {
                    let y = (sec_y + ly) as u16;
                    for lz in lz_lo..lz_hi {
                        let gz = (z_base + lz) as u8;
                        for lx in lx_lo..lx_hi {
                            emitters.push(Emitter {
                                gx: (x_base + lx) as u8,
                                gz,
                                y,
                                emission: own,
                            });
                        }
                    }
                }
            } else {
                let sec_y = si * 16;
                for ly in 0..16 {
                    let y = sec_y + ly;
                    for lz in lz_lo..lz_hi {
                        let gz = (z_base + lz) as u8;
                        for lx in lx_lo..lx_hi {
                            let i = (ly << 8) | (lz << 4) | lx;
                            let e = cell_emission(dynamic, si, info, i);
                            if e > 0 {
                                emitters.push(Emitter {
                                    gx: (x_base + lx) as u8,
                                    gz,
                                    y: y as u16,
                                    emission: e,
                                });
                            }
                        }
                    }
                }
            }
            continue;
        }

        if let Some(list) = section.blocks.palette()
            && !list.iter().any(|&id| tables.info[id as usize] > 0xFFFF)
        {
            continue;
        }

        section
            .blocks
            .candidate_bits(&mut scratch.bits, |id| tables.info[id as usize] > 0xFFFF);
        let sec_y = si * 16;
        for (wi, &word) in scratch.bits.iter().enumerate() {
            if word == 0 {
                continue;
            }
            let mut m = word;
            let base = wi << 6;
            while m != 0 {
                let bit = m.trailing_zeros() as usize;
                m &= m - 1;
                let i = base | bit;
                let lx = i & 15;
                let lz = (i >> 4) & 15;
                if lx < lx_lo || lx >= lx_hi || lz < lz_lo || lz >= lz_hi {
                    continue;
                }
                let info = tables.info[section.blocks.get(i) as usize];
                let e = cell_emission(dynamic, si, info, i);
                if e > 0 {
                    let y = sec_y + (i >> 8);
                    emitters.push(Emitter {
                        gx: (x_base + lx) as u8,
                        gz: (z_base + lz) as u8,
                        y: y as u16,
                        emission: e,
                    });
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct BandInfo {
    any_shaped: bool,
    any_mid_damp: bool,
    sec_min: usize,
    sec_count: usize,
}

/// Unpack compact 1-byte `cells` metadata (and lazy per-section `shaped_pool` slots for
/// partial-shaped blocks) over `[band_y_min .. band_y_max)`.
fn unpack_band_cells(
    region: &[[Option<&Chunk>; 3]; 3],
    chunk_tops: &[usize; 9],
    tables: &LightTables,
    band_y_min: usize,
    band_y_max: usize,
    scratch: &mut LightScratch,
) -> BandInfo {
    let band_h = band_y_max - band_y_min;
    let total = (band_h + 2) * SY;
    scratch.cells.clear();
    scratch.cells.resize(total, 1);

    let sec_min = band_y_min >> 4;
    let sec_max = ((band_y_max - 1) >> 4) + 1;
    let sec_count = sec_max - sec_min;
    scratch.shaped_slots.resize(9 * sec_count, u16::MAX);
    scratch.shaped_slots[..9 * sec_count].fill(u16::MAX);

    let mut shaped_used = 0usize;
    let mut any_shaped = false;
    let mut any_mid_damp = false;
    let cells = &mut scratch.cells[..total];
    let sec_scratch = &mut scratch.section;

    for (dz, row) in region.iter().enumerate() {
        for (dx, chunk) in row.iter().enumerate() {
            let Some(chunk) = chunk else { continue };
            let chunk_idx = dz * 3 + dx;
            let c_top = chunk_tops[chunk_idx];
            if c_top <= sec_min {
                continue;
            }
            let (lx_lo, lx_hi, lz_lo, lz_hi) = chunk_active_bounds(dx, dz);
            let x_base = dx * 16;
            let z_base = dz * 16;

            for si in sec_min..sec_max.min(c_top) {
                let section = &chunk.sections[si];
                let sec_y = si * 16;
                let ly_start = band_y_min.saturating_sub(sec_y);
                let ly_end = (band_y_max - sec_y).min(16);

                if section.blocks.bits() == 0 {
                    let state = section.blocks.get(0) as usize;
                    let meta = tables.fast_meta[state];
                    if meta == 1 {
                        continue;
                    }
                    any_mid_damp |= meta > 1 && meta < 15;
                    for ly in ly_start..ly_end {
                        let gy = sec_y + ly - band_y_min + 1;
                        let y_off = gy << 12;
                        for lz in lz_lo..lz_hi {
                            let dst = y_off | ((z_base + lz) << 6) | (x_base + lx_lo);
                            cells[dst..dst + (lx_hi - lx_lo)].fill(meta);
                        }
                    }
                    if meta >= META_SHAPED {
                        any_shaped = true;
                        scratch.shaped_slots[chunk_idx * sec_count + (si - sec_min)] =
                            0x8000 | tables.state_type[state];
                    }
                    continue;
                }

                if let Some(list) = section.blocks.palette() {
                    sec_scratch.palette_meta.clear();
                    sec_scratch
                        .palette_meta
                        .extend(list.iter().map(|&id| tables.fast_meta[id as usize]));
                    let first = sec_scratch.palette_meta[0];
                    let all_same = sec_scratch.palette_meta.iter().all(|&m| m == first);
                    if all_same && first < META_SHAPED {
                        any_mid_damp |= first > 1 && first < 15;
                        if first != 1 {
                            for ly in ly_start..ly_end {
                                let gy = sec_y + ly - band_y_min + 1;
                                let y_off = gy << 12;
                                for lz in lz_lo..lz_hi {
                                    let dst = y_off | ((z_base + lz) << 6) | (x_base + lx_lo);
                                    cells[dst..dst + (lx_hi - lx_lo)].fill(first);
                                }
                            }
                        }
                        continue;
                    }
                    if list.len() == 2
                        && let Some(state) = section.blocks.uniform()
                    {
                        let state = state as usize;
                        let meta = tables.fast_meta[state];
                        if meta < META_SHAPED {
                            any_mid_damp |= meta > 1 && meta < 15;
                            if meta != 1 {
                                for ly in ly_start..ly_end {
                                    let gy = sec_y + ly - band_y_min + 1;
                                    let y_off = gy << 12;
                                    for lz in lz_lo..lz_hi {
                                        let dst = y_off | ((z_base + lz) << 6) | (x_base + lx_lo);
                                        cells[dst..dst + (lx_hi - lx_lo)].fill(meta);
                                    }
                                }
                            }
                            continue;
                        }
                    }
                    any_mid_damp |= sec_scratch.palette_meta.iter().any(|&m| m > 1 && m < 15);

                    let row_len = lx_hi - lx_lo;
                    if section.blocks.bits() == 4 {
                        let mut lut = [1u8; 16];
                        for (dst, &m) in lut.iter_mut().zip(&sec_scratch.palette_meta) {
                            *dst = m;
                        }
                        let words = section.blocks.words();
                        for ly in ly_start..ly_end {
                            let gy = sec_y + ly - band_y_min + 1;
                            let y_off = gy << 12;
                            let w_base = ly << 4;
                            for lz in lz_lo..lz_hi {
                                let w = words[w_base | lz];
                                if ((w ^ (w >> 4)) & 0x0FFF_FFFF_FFFF_FFFF) == 0 {
                                    let m = lut[(w & 0xF) as usize];
                                    if m != 1 {
                                        let dst = y_off | ((z_base + lz) << 6) | (x_base + lx_lo);
                                        cells[dst..dst + row_len].fill(m);
                                    }
                                    continue;
                                }
                                let dst = y_off | ((z_base + lz) << 6) | (x_base + lx_lo);
                                let mut xw = w >> (lx_lo * 4);
                                for cell in &mut cells[dst..dst + row_len] {
                                    *cell = lut[(xw & 0xF) as usize];
                                    xw >>= 4;
                                }
                            }
                        }
                    } else {
                        section.blocks.unpack_ids_mapped(
                            &mut sec_scratch.stage8[..],
                            &sec_scratch.palette_meta,
                        );
                        for ly in ly_start..ly_end {
                            let gy = sec_y + ly - band_y_min + 1;
                            let y_off = gy << 12;
                            let src_y = ly << 8;
                            for lz in lz_lo..lz_hi {
                                let src = src_y | (lz << 4) | lx_lo;
                                let dst = y_off | ((z_base + lz) << 6) | (x_base + lx_lo);
                                cells[dst..dst + row_len]
                                    .copy_from_slice(&sec_scratch.stage8[src..src + row_len]);
                            }
                        }
                    }

                    // Check how many distinct partial-shaped types exist in this section's palette.
                    // When all partial-shaped entries share a single shape type (e.g. only bottom slabs
                    // or one snow depth), encode it inline (`0x8000 | ty`) with zero pool unpack!
                    let mut unique_ty: Option<u16> = None;
                    let mut multi_shaped = false;
                    for (&id, &m) in list.iter().zip(&sec_scratch.palette_meta) {
                        if m >= META_SHAPED {
                            let ty = tables.state_type[id as usize];
                            match unique_ty {
                                None => unique_ty = Some(ty),
                                Some(prev) if prev != ty => {
                                    multi_shaped = true;
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                    if let Some(ty) = unique_ty {
                        any_shaped = true;
                        if !multi_shaped {
                            scratch.shaped_slots[chunk_idx * sec_count + (si - sec_min)] =
                                0x8000 | ty;
                        } else {
                            sec_scratch.palette_type.clear();
                            sec_scratch
                                .palette_type
                                .extend(list.iter().map(|&id| tables.state_type[id as usize]));
                            let slot = shaped_used;
                            shaped_used += 1;
                            if slot == scratch.shaped_pool.len() {
                                scratch.shaped_pool.push(Box::new([0u16; 4096]));
                            }
                            section.blocks.unpack_ids_mapped(
                                &mut scratch.shaped_pool[slot][..],
                                &sec_scratch.palette_type,
                            );
                            scratch.shaped_slots[chunk_idx * sec_count + (si - sec_min)] =
                                slot as u16;
                        }
                    }
                    continue;
                }

                // Global palette (>256 distinct states in one section).
                section
                    .blocks
                    .unpack_ids_mapped(&mut sec_scratch.stage8[..], &tables.fast_meta);
                let row_len = lx_hi - lx_lo;
                let mut found_shaped = false;
                for ly in ly_start..ly_end {
                    let gy = sec_y + ly - band_y_min + 1;
                    let y_off = gy << 12;
                    let src_y = ly << 8;
                    for lz in lz_lo..lz_hi {
                        let src = src_y | (lz << 4) | lx_lo;
                        let dst = y_off | ((z_base + lz) << 6) | (x_base + lx_lo);
                        let slice = &sec_scratch.stage8[src..src + row_len];
                        cells[dst..dst + row_len].copy_from_slice(slice);
                        found_shaped |= slice.iter().any(|&m| m >= META_SHAPED);
                        any_mid_damp |= slice.iter().any(|&m| m > 1 && m < 15);
                    }
                }
                if found_shaped {
                    any_shaped = true;
                    let slot = shaped_used;
                    shaped_used += 1;
                    if slot == scratch.shaped_pool.len() {
                        scratch.shaped_pool.push(Box::new([0u16; 4096]));
                    }
                    section
                        .blocks
                        .unpack_ids_mapped(&mut scratch.shaped_pool[slot][..], &tables.state_type);
                    scratch.shaped_slots[chunk_idx * sec_count + (si - sec_min)] = slot as u16;
                }
            }
        }
    }

    BandInfo {
        any_shaped,
        any_mid_damp,
        sec_min,
        sec_count,
    }
}

/// Both passes overwrite all active cells and walls. Keep the initialized
/// length so switching from a short sky band to a tall block band doesn't
/// zero the same storage again.
fn light_grid(grid: &mut Vec<u8>, total: usize) -> &mut [u8] {
    if grid.len() < total {
        grid.resize(total, 0);
    }
    &mut grid[..total]
}

/// Stamp sentinel walls (`OPAQUE_LIGHT`) on all 6 outer boundaries of
/// `[1..=band_h] × [2..=45] × [2..=45]` and optionally inside missing neighbor chunks.
fn stamp_light_sentinels(
    light: &mut [u8],
    band_h: usize,
    region: &[[Option<&Chunk>; 3]; 3],
    stamp_missing: bool,
) {
    light[..SY].fill(OPAQUE_LIGHT);
    light[(band_h + 1) * SY..(band_h + 2) * SY].fill(OPAQUE_LIGHT);

    for gy in 1..=band_h {
        let y_off = gy << 12;
        light[y_off + SX + 1..y_off + SX + ACTIVE_MAX + 1].fill(OPAQUE_LIGHT);
        light[y_off + ACTIVE_MAX * SX + 1..y_off + ACTIVE_MAX * SX + ACTIVE_MAX + 1]
            .fill(OPAQUE_LIGHT);
        for gz in ACTIVE_MIN..ACTIVE_MAX {
            let row = y_off | (gz << 6);
            light[row + 1] = OPAQUE_LIGHT;
            light[row + ACTIVE_MAX] = OPAQUE_LIGHT;
        }
    }

    if stamp_missing {
        for (dz, row) in region.iter().enumerate() {
            for (dx, chunk) in row.iter().enumerate() {
                if chunk.is_some() {
                    continue;
                }
                let (lx_lo, lx_hi, lz_lo, lz_hi) = chunk_active_bounds(dx, dz);
                let gx_lo = dx * 16 + lx_lo;
                let gx_hi = dx * 16 + lx_hi;
                let gz_lo = dz * 16 + lz_lo;
                let gz_hi = dz * 16 + lz_hi;
                for gy in 1..=band_h {
                    let y_off = gy << 12;
                    for gz in gz_lo..gz_hi {
                        let base = y_off | (gz << 6);
                        light[base + gx_lo..base + gx_hi].fill(OPAQUE_LIGHT);
                    }
                }
            }
        }
    }
}

struct ShapedLookup<'a> {
    any_shaped: bool,
    band_y_min: usize,
    sec_min: usize,
    sec_count: usize,
    slots: &'a [u16],
    pool: &'a [Box<[u16; 4096]>],
}

impl ShapedLookup<'_> {
    #[inline(always)]
    fn get(&self, p: usize) -> usize {
        let y = (p >> 12) - 1 + self.band_y_min;
        let si = y >> 4;
        let dx = (p >> 4) & 3;
        let dz = (p >> 10) & 3;
        let slot = self.slots[(dz * 3 + dx) * self.sec_count + (si - self.sec_min)];
        if (slot & 0x8000) != 0 {
            return (slot & 0x7FFF) as usize;
        }
        let ly = y & 15;
        let lx = p & 15;
        let lz = (p >> 6) & 15;
        let local = (ly << 8) | (lz << 4) | lx;
        self.pool[slot as usize][local] as usize
    }
}

/// 16-bucket descending radix BFS (Dial's algorithm) over sentinel-padded power-of-two grid.
/// Pops strictly from level 15 down to level 2: zero cell re-expansions, zero div/mod,
/// zero boundary checks, `OPAQUE_LIGHT` solid-block rejection in a single byte load,
/// unit-damp fast path reading only `light[]`, specialized level-2 pass, and skips
/// enqueueing the level-1 outer shell.
fn spread_radix(
    light: &mut [u8],
    cells: &[u8],
    buckets: &mut [Vec<u32>; 16],
    shaped: &ShapedLookup<'_>,
    any_mid_damp: bool,
    block_masks: &[u8],
    types: usize,
) {
    let len = light.len();
    assert_eq!(cells.len(), len);
    let empty_row = &block_masks[..types];

    if !shaped.any_shaped && !any_mid_damp {
        // Ultra-fast unit-step path (99%+ of chunks): every non-opaque cell is unshaped with
        // `damp == 1`, and every `damp == 15` cell / wall sentinel already has `light[q] >= 128`.
        // Zero reads of `cells[]` in the entire BFS!
        for level in (3..=15u8).rev() {
            let min_threshold = level - 1;
            let (lower, upper) = buckets.split_at_mut(level as usize);
            let queue = &mut upper[0];
            if queue.is_empty() {
                continue;
            }
            let next_bucket = &mut lower[min_threshold as usize];
            for &p_u32 in queue.iter() {
                let p = p_u32 as usize;
                if p < SY || p + SY >= len || (light[p] & 0x7F) != level {
                    continue;
                }
                macro_rules! step_unit {
                    ($q:expr) => {
                        let q = $q;
                        if light[q] < min_threshold {
                            light[q] = min_threshold;
                            next_bucket.push(q as u32);
                        }
                    };
                }
                step_unit!(p - SY);
                step_unit!(p + SY);
                step_unit!(p - SX);
                step_unit!(p + SX);
                step_unit!(p - 1);
                step_unit!(p + 1);
            }
            queue.clear();
        }
        // Level 2: writes level 1 into dark transparent cells (`light[q] == 0`); zero pushes!
        let queue = &mut buckets[2];
        if !queue.is_empty() {
            for &p_u32 in queue.iter() {
                let p = p_u32 as usize;
                if p < SY || p + SY >= len || (light[p] & 0x7F) != 2 {
                    continue;
                }
                macro_rules! step2_unit {
                    ($q:expr) => {
                        let q = $q;
                        if light[q] == 0 {
                            light[q] = 1;
                        }
                    };
                }
                step2_unit!(p - SY);
                step2_unit!(p + SY);
                step2_unit!(p - SX);
                step2_unit!(p + SX);
                step2_unit!(p - 1);
                step2_unit!(p + 1);
            }
            queue.clear();
        }
        return;
    }

    if !shaped.any_shaped {
        // Unshaped multi-damp path (`2 <= damp <= 14` present); `damp == 15` still rejected via `OPAQUE_LIGHT`.
        for level in (3..=15u8).rev() {
            let min_threshold = level - 1;
            let (lower, upper) = buckets.split_at_mut(level as usize);
            let queue = &mut upper[0];
            if queue.is_empty() {
                continue;
            }
            let (lower_rest, next_slice) = lower.split_at_mut(min_threshold as usize);
            let next_bucket = &mut next_slice[0];
            for &p_u32 in queue.iter() {
                let p = p_u32 as usize;
                if p < SY || p + SY >= len || (light[p] & 0x7F) != level {
                    continue;
                }
                macro_rules! step_unshaped {
                    ($q:expr) => {
                        let q = $q;
                        let ql = light[q];
                        if ql < min_threshold {
                            let damp = cells[q];
                            if damp == 1 {
                                light[q] = min_threshold;
                                next_bucket.push(q as u32);
                            } else if ql + damp < level {
                                let next = level - damp;
                                light[q] = next;
                                if next > 1 {
                                    lower_rest[next as usize].push(q as u32);
                                }
                            }
                        }
                    };
                }
                step_unshaped!(p - SY);
                step_unshaped!(p + SY);
                step_unshaped!(p - SX);
                step_unshaped!(p + SX);
                step_unshaped!(p - 1);
                step_unshaped!(p + 1);
            }
            queue.clear();
        }
        let queue = &mut buckets[2];
        if !queue.is_empty() {
            for &p_u32 in queue.iter() {
                let p = p_u32 as usize;
                if p < SY || p + SY >= len || (light[p] & 0x7F) != 2 {
                    continue;
                }
                macro_rules! step2 {
                    ($q:expr) => {
                        let q = $q;
                        if light[q] == 0 && cells[q] == 1 {
                            light[q] = 1;
                        }
                    };
                }
                step2!(p - SY);
                step2!(p + SY);
                step2!(p - SX);
                step2!(p + SX);
                step2!(p - 1);
                step2!(p + 1);
            }
            queue.clear();
        }
        return;
    }

    // General shaped path: unshaped transitions bypass `block_masks`, opaque blocks bypass `cells[]`.
    for level in (3..=15u8).rev() {
        let min_threshold = level - 1;
        let (lower, upper) = buckets.split_at_mut(level as usize);
        let queue = &mut upper[0];
        if queue.is_empty() {
            continue;
        }
        let (lower_rest, next_slice) = lower.split_at_mut(min_threshold as usize);
        let next_bucket = &mut next_slice[0];
        for &p_u32 in queue.iter() {
            let p = p_u32 as usize;
            if p < SY || p + SY >= len || (light[p] & 0x7F) != level {
                continue;
            }
            let from_meta = cells[p];

            if from_meta < META_ALL_BLOCKED {
                macro_rules! step_from_unshaped {
                    ($d:expr, $q:expr) => {
                        let q = $q;
                        let ql = light[q];
                        if ql < min_threshold {
                            let to_meta = cells[q];
                            if to_meta == 1 {
                                light[q] = min_threshold;
                                next_bucket.push(q as u32);
                            } else if ql + to_meta < level {
                                let next = level - to_meta;
                                light[q] = next;
                                if next > 1 {
                                    lower_rest[next as usize].push(q as u32);
                                }
                            } else if to_meta >= META_SHAPED {
                                let damp = to_meta & 0x0F;
                                if ql + damp < level {
                                    let to_type = shaped.get(q);
                                    if empty_row[to_type] & (1 << $d) == 0 {
                                        let next = level - damp;
                                        light[q] = next;
                                        if next == min_threshold {
                                            next_bucket.push(q as u32);
                                        } else if next > 1 {
                                            lower_rest[next as usize].push(q as u32);
                                        }
                                    }
                                }
                            }
                        }
                    };
                }
                step_from_unshaped!(0, p - SY);
                step_from_unshaped!(1, p + SY);
                step_from_unshaped!(2, p - SX);
                step_from_unshaped!(3, p + SX);
                step_from_unshaped!(4, p - 1);
                step_from_unshaped!(5, p + 1);
            } else if from_meta >= META_SHAPED {
                let from_type = shaped.get(p);
                let from_row = &block_masks[from_type * types..from_type * types + types];
                macro_rules! step_from_shaped {
                    ($d:expr, $q:expr) => {
                        let q = $q;
                        let ql = light[q];
                        if ql < min_threshold {
                            let to_meta = cells[q];
                            let damp = to_meta & 0x0F;
                            if ql + damp < level {
                                let to_type = if to_meta >= META_SHAPED {
                                    shaped.get(q)
                                } else {
                                    0
                                };
                                if from_row[to_type] & (1 << $d) == 0 {
                                    let next = level - damp;
                                    light[q] = next;
                                    if next == min_threshold {
                                        next_bucket.push(q as u32);
                                    } else if next > 1 {
                                        lower_rest[next as usize].push(q as u32);
                                    }
                                }
                            }
                        }
                    };
                }
                step_from_shaped!(0, p - SY);
                step_from_shaped!(1, p + SY);
                step_from_shaped!(2, p - SX);
                step_from_shaped!(3, p + SX);
                step_from_shaped!(4, p - 1);
                step_from_shaped!(5, p + 1);
            }
        }
        queue.clear();
    }

    // Level 2 (general path): can only write level 1 into dark `damp == 1` cells; zero pushes!
    let queue = &mut buckets[2];
    if !queue.is_empty() {
        for &p_u32 in queue.iter() {
            let p = p_u32 as usize;
            if p < SY || p + SY >= len || (light[p] & 0x7F) != 2 {
                continue;
            }
            let from_meta = cells[p];
            if from_meta < META_ALL_BLOCKED {
                macro_rules! step2_unshaped {
                    ($d:expr, $q:expr) => {
                        let q = $q;
                        if light[q] == 0 {
                            let to_meta = cells[q];
                            if to_meta == 1 {
                                light[q] = 1;
                            } else if to_meta == (META_SHAPED | 1) {
                                let to_type = shaped.get(q);
                                if empty_row[to_type] & (1 << $d) == 0 {
                                    light[q] = 1;
                                }
                            }
                        }
                    };
                }
                step2_unshaped!(0, p - SY);
                step2_unshaped!(1, p + SY);
                step2_unshaped!(2, p - SX);
                step2_unshaped!(3, p + SX);
                step2_unshaped!(4, p - 1);
                step2_unshaped!(5, p + 1);
            } else if from_meta >= META_SHAPED {
                let from_type = shaped.get(p);
                let from_row = &block_masks[from_type * types..from_type * types + types];
                macro_rules! step2_shaped {
                    ($d:expr, $q:expr) => {
                        let q = $q;
                        if light[q] == 0 {
                            let to_meta = cells[q];
                            if (to_meta & 0x0F) == 1 {
                                let to_type = if to_meta >= META_SHAPED {
                                    shaped.get(q)
                                } else {
                                    0
                                };
                                if from_row[to_type] & (1 << $d) == 0 {
                                    light[q] = 1;
                                }
                            }
                        }
                    };
                }
                step2_shaped!(0, p - SY);
                step2_shaped!(1, p + SY);
                step2_shaped!(2, p - SX);
                step2_shaped!(3, p + SX);
                step2_shaped!(4, p - 1);
                step2_shaped!(5, p + 1);
            }
        }
        queue.clear();
    }
}

/// Seed and run sky light over `[sky_y_min .. sky_y_max)` into `scratch.light`.
/// Returns `true` if any sky cell propagated (so `scratch.light` holds the sky grid), or
/// `false` if no sky cell had a darker reachable neighbor (so every cell's sky is simply
/// `15` iff `y >= scratch.lowest[col]`, avoiding allocating/zeroing/filling `scratch.light`).
fn run_sky_pass(
    region: &[[Option<&Chunk>; 3]; 3],
    has_missing: bool,
    sky_y_min: usize,
    sky_y_max: usize,
    l_min: usize,
    world_h: usize,
    cells_y_base: usize,
    band: BandInfo,
    tables: &LightTables,
    scratch: &mut LightScratch,
) -> bool {
    let sky_h = sky_y_max - sky_y_min;
    let total = (sky_h + 2) * SY;
    let cells_shift = (sky_y_min - cells_y_base) * SY;
    let sky_cells = &scratch.cells[cells_shift..cells_shift + total];
    let lowest = &scratch.lowest;

    // Fast exit (branchless SIMD-friendly sequential Y-outer scan): if every cell strictly below
    // `lowest[col]` in the active band has `damp == 15` (completely opaque solid ground, as on
    // rolling terrain with no caves/overhangs/water/leaves), no sky photon can ever enter any
    // dark cell!
    let mut any_activity = false;
    'check: for gy in (1..sky_h).rev() {
        let y_usize = sky_y_min + gy - 1;
        let y = y_usize as u16;
        let y_off = gy << 12;
        if !has_missing && y_usize < l_min {
            for gz in ACTIVE_MIN..ACTIVE_MAX {
                let row = y_off | (gz << 6);
                let cell_row = &sky_cells[row + ACTIVE_MIN..row + ACTIVE_MAX];
                let min_damp = cell_row.iter().fold(15u8, |acc, &m| acc.min(m & 0x0F));
                if min_damp < 15 {
                    any_activity = true;
                    break 'check;
                }
            }
        } else {
            for gz in ACTIVE_MIN..ACTIVE_MAX {
                let col_row = gz << 6;
                let cell_row =
                    &sky_cells[y_off + col_row + ACTIVE_MIN..y_off + col_row + ACTIVE_MAX];
                let low_row = &lowest[col_row + ACTIVE_MIN..col_row + ACTIVE_MAX];
                let mut found = false;
                for (&meta, &lo) in cell_row.iter().zip(low_row) {
                    found |= (y < lo) & ((meta & 0x0F) < 15);
                }
                if found {
                    any_activity = true;
                    break 'check;
                }
            }
        }
    }

    if !any_activity {
        return false;
    }

    let light = light_grid(&mut scratch.light, total);
    // Border sentinels (`OPAQUE_LIGHT`); the top-down sequential Y-sweep below overwrites every
    // interior cell unconditionally (`15` for sky sources, `OPAQUE_LIGHT` for `damp == 15`,
    // `a_lit.saturating_sub(c)` for transparent cells).
    stamp_light_sentinels(light, sky_h, region, false);

    let shaped = ShapedLookup {
        any_shaped: band.any_shaped,
        band_y_min: sky_y_min,
        sec_min: band.sec_min,
        sec_count: band.sec_count,
        slots: &scratch.shaped_slots,
        pool: &scratch.shaped_pool,
    };
    let block_masks = &tables.block_masks;
    let types = tables.types;

    // Top layer (`gy == sky_h`, `y == sky_y_max - 1`): every present column and missing chunk has `15`.
    {
        let top_off = sky_h << 12;
        for gz in ACTIVE_MIN..ACTIVE_MAX {
            let row = top_off | (gz << 6);
            light[row + ACTIVE_MIN..row + ACTIVE_MAX].fill(15);
        }
    }

    // Sequential Y-outer top-down sweep (`gy = sky_h - 1` down to `1`):
    // 1. Stamps `OPAQUE_LIGHT` (`0x80`) on `damp == 15` cells and computes branchless straight-
    //    downward attenuation over unit-stride slices (auto-vectorizes to SIMD).
    // 2. Seeds horizontal borders directly from `cur_plane` (since opaque walls and sentinels
    //    hold `>= 15`, `min4(cur_plane) + 1 < lvl` filters hillsides/trunks with zero extra memory!).
    let mut any_queued = false;
    let mut above_has_light = true;
    let top_layer_is_world_top = sky_y_max == world_h;
    for gy in (1..sky_h).rev() {
        let y_usize = sky_y_min + gy - 1;
        let y = y_usize as u16;
        let y_off = gy << 12;
        let above_off = (gy + 1) << 12;

        let (below_and_cur, above_part) = light.split_at_mut(above_off);
        let cur_plane = &mut below_and_cur[y_off..y_off + SY];
        let above_plane = &above_part[..SY];
        let cur_cells_plane = &sky_cells[y_off..y_off + SY];

        let mut layer_lit_ge2 = 0u8;
        if !band.any_shaped {
            let check_above_blocked = top_layer_is_world_top && gy + 1 == sky_h;
            if !has_missing && y_usize < l_min && !check_above_blocked {
                if !above_has_light {
                    for gz in ACTIVE_MIN..ACTIVE_MAX {
                        let row = gz << 6;
                        let dst = &mut cur_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                        let damp = &cur_cells_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                        for (d, &c) in dst.iter_mut().zip(damp) {
                            *d = u8::from(c >= 15) << 7;
                        }
                    }
                    continue;
                }
                for gz in ACTIVE_MIN..ACTIVE_MAX {
                    let row = gz << 6;
                    let dst = &mut cur_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let ab = &above_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let damp = &cur_cells_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let mut row_lit = 0u8;
                    for ((d, &a), &c) in dst.iter_mut().zip(ab).zip(damp) {
                        let v = (a & 0x7F).saturating_sub(c) | (u8::from(c >= 15) << 7);
                        *d = v;
                        row_lit |= v;
                    }
                    layer_lit_ge2 |= row_lit & 0x0E;
                }
            } else if !check_above_blocked {
                for gz in ACTIVE_MIN..ACTIVE_MAX {
                    let row = gz << 6;
                    let dst = &mut cur_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let ab = &above_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let damp = &cur_cells_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let lo = &lowest[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let mut row_lit = 0u8;
                    for (((d, &a), &c), &l) in dst.iter_mut().zip(ab).zip(damp).zip(lo) {
                        let atten = (a & 0x7F).saturating_sub(c) | (u8::from(c >= 15) << 7);
                        let v = if y >= l { 15 } else { atten };
                        *d = v;
                        row_lit |= v;
                    }
                    layer_lit_ge2 |= row_lit & 0x0E;
                }
            } else {
                let above_cells_plane = &sky_cells[above_off..above_off + SY];
                for gz in ACTIVE_MIN..ACTIVE_MAX {
                    let row = gz << 6;
                    let dst = &mut cur_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let ab = &above_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let damp = &cur_cells_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let up_c = &above_cells_plane[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let lo = &lowest[row + ACTIVE_MIN..row + ACTIVE_MAX];
                    let mut row_lit = 0u8;
                    for ((((d, &a), &c), &uc), &l) in
                        dst.iter_mut().zip(ab).zip(damp).zip(up_c).zip(lo)
                    {
                        let atten = if uc < META_ALL_BLOCKED {
                            a.saturating_sub(c)
                        } else {
                            0
                        } | (u8::from(c >= 15) << 7);
                        let v = if y >= l { 15 } else { atten };
                        *d = v;
                        row_lit |= v;
                    }
                    layer_lit_ge2 |= row_lit & 0x0E;
                }
            }
        } else {
            let above_cells_plane = &sky_cells[above_off..above_off + SY];
            for gz in ACTIVE_MIN..ACTIVE_MAX {
                let row = gz << 6;
                for gx in ACTIVE_MIN..ACTIVE_MAX {
                    let col = row | gx;
                    let to_meta = cur_cells_plane[col];
                    let damp = to_meta & 0x0F;
                    let v = if y >= lowest[col] {
                        15
                    } else if damp >= 15 {
                        OPAQUE_LIGHT
                    } else {
                        let above = above_plane[col] & 0x7F;
                        let mut val = 0u8;
                        if above > 1 {
                            let from_meta = above_cells_plane[col];
                            if damp < above && (from_meta & META_ALL_BLOCKED) == 0 {
                                let blocked = if (from_meta | to_meta) >= META_SHAPED {
                                    let from_t = if from_meta >= META_SHAPED {
                                        shaped.get(above_off | col)
                                    } else {
                                        0
                                    };
                                    let to_t = if to_meta >= META_SHAPED {
                                        shaped.get(y_off | col)
                                    } else {
                                        0
                                    };
                                    block_masks[from_t * types + to_t] & 1 != 0
                                } else {
                                    false
                                };
                                if !blocked {
                                    val = above - damp;
                                }
                            }
                        }
                        val
                    };
                    cur_plane[col] = v;
                    layer_lit_ge2 |= v & 0x0E;
                }
            }
        }

        above_has_light = layer_lit_ge2 != 0;
        if !above_has_light {
            continue;
        }

        // L1-hot SIMD horizontal-border seeding directly from `cur_plane`:
        // opaque walls (`0x80`) and sentinels (`0x80`/`15`) never trigger `min4 + 1 < lvl`.
        macro_rules! seed_rect {
            ($gz_lo:expr, $gz_hi:expr, $gx_lo:expr, $gx_hi:expr) => {
                for gz in $gz_lo..$gz_hi {
                    let row = gz << 6;
                    let cur = &cur_plane[row + $gx_lo..row + $gx_hi];
                    let left = &cur_plane[row + $gx_lo - 1..row + $gx_hi - 1];
                    let right = &cur_plane[row + $gx_lo + 1..row + $gx_hi + 1];
                    let north = &cur_plane[row - SX + $gx_lo..row - SX + $gx_hi];
                    let south = &cur_plane[row + SX + $gx_lo..row + SX + $gx_hi];
                    let mut any_diff = 0u8;
                    for i in 0..cur.len() {
                        let lvl = cur[i] & 0x7F;
                        let min4 = left[i].min(right[i]).min(north[i]).min(south[i]);
                        any_diff |= lvl.saturating_sub(min4.saturating_add(1));
                    }
                    if any_diff != 0 {
                        for i in 0..cur.len() {
                            let lvl = cur[i] & 0x7F;
                            let min4 = left[i].min(right[i]).min(north[i]).min(south[i]);
                            if lvl > min4.saturating_add(1) {
                                let col = row + $gx_lo + i;
                                if (cur_cells_plane[col] & META_ALL_BLOCKED) == 0 {
                                    scratch.buckets[lvl as usize].push((y_off | col) as u32);
                                    any_queued = true;
                                }
                            }
                        }
                    }
                }
            };
        }

        if !has_missing {
            seed_rect!(ACTIVE_MIN, ACTIVE_MAX, ACTIVE_MIN, ACTIVE_MAX);
        } else {
            for (dz, row) in region.iter().enumerate() {
                for (dx, chunk) in row.iter().enumerate() {
                    if chunk.is_none() {
                        continue;
                    }
                    let (lx_lo, lx_hi, lz_lo, lz_hi) = chunk_active_bounds(dx, dz);
                    seed_rect!(
                        dz * 16 + lz_lo,
                        dz * 16 + lz_hi,
                        dx * 16 + lx_lo,
                        dx * 16 + lx_hi
                    );
                }
            }
        }
    }

    if any_queued {
        spread_radix(
            light,
            sky_cells,
            &mut scratch.buckets,
            &shaped,
            band.any_mid_damp,
            block_masks,
            types,
        );
    }
    true
}

/// Seed and run block light over `[block_y_min .. block_y_max)` into `scratch.light`.
fn run_block_pass(
    region: &[[Option<&Chunk>; 3]; 3],
    has_missing: bool,
    block_y_min: usize,
    block_y_max: usize,
    cells_y_base: usize,
    band: BandInfo,
    tables: &LightTables,
    scratch: &mut LightScratch,
) {
    let block_h = block_y_max - block_y_min;
    let total = (block_h + 2) * SY;
    let light = light_grid(&mut scratch.light, total);
    let cells_shift = (block_y_min - cells_y_base) * SY;
    let block_cells = &scratch.cells[cells_shift..cells_shift + total];

    // Pre-stamp `OPAQUE_LIGHT` (`0x80`) on every `damp == 15` cell in one linear SIMD pass so
    // `spread_radix` skips solid walls on `light[q] < min_threshold` without reading `cells[q]`.
    if !band.any_shaped {
        for (l, &c) in light.iter_mut().zip(block_cells) {
            *l = u8::from(c >= 15) << 7;
        }
    } else {
        for (l, &c) in light.iter_mut().zip(block_cells) {
            *l = u8::from((c & 0x0F) >= 15) << 7;
        }
    }
    stamp_light_sentinels(light, block_h, region, has_missing);

    let mut any_queued = false;
    for &em in &scratch.emitters {
        let gy = em.y as usize - block_y_min + 1;
        let p = (gy << 12) | ((em.gz as usize) << 6) | em.gx as usize;
        let cell = block_cells[p];
        let opaque_bit = if (cell & 0x0F) >= 15 { OPAQUE_LIGHT } else { 0 };
        if em.emission > (light[p] & 0x0F) {
            light[p] = opaque_bit | em.emission;
            if em.emission > 1 && (cell & META_ALL_BLOCKED) == 0 {
                scratch.buckets[em.emission as usize].push(p as u32);
                any_queued = true;
            }
        }
    }

    if any_queued {
        let shaped = ShapedLookup {
            any_shaped: band.any_shaped,
            band_y_min: block_y_min,
            sec_min: band.sec_min,
            sec_count: band.sec_count,
            slots: &scratch.shaped_slots,
            pool: &scratch.shaped_pool,
        };
        spread_radix(
            light,
            block_cells,
            &mut scratch.buckets,
            &shaped,
            band.any_mid_damp,
            &tables.block_masks,
            tables.types,
        );
    }
}

/// Pack a single varying light layer (`sky` or `block`) for one section when the other layer is
/// uniform, avoiding an intermediate 4,096-byte array and allocating on the heap only if the
/// section actually varies.
fn pack_single_layer_section(
    si: usize,
    band_y_min: usize,
    band_y_max: usize,
    below: u8,
    above: u8,
    is_sky: bool,
    other_uniform: u8,
    grid: &[u8],
) -> Light {
    let mut layer = [0u8; 2048];
    let mut first = 0u8;
    let mut first_set = false;
    let mut varies = false;
    let mut out_idx = 0usize;

    for ly in 0..16 {
        let y = si * 16 + ly;
        if y < band_y_min || y >= band_y_max {
            let v = if y < band_y_min { below } else { above };
            if !first_set {
                first = v;
                first_set = true;
            } else if v != first {
                varies = true;
            }
            let packed_pair = v | (v << 4);
            layer[out_idx..out_idx + 128].fill(packed_pair);
            out_idx += 128;
            continue;
        }
        let gy = y - band_y_min + 1;
        let y_off = gy << 12;
        for lz in 0..16 {
            let p_row = y_off | ((16 + lz) << 6) | 16;
            let row = &grid[p_row..p_row + 16];
            if !first_set {
                first = row[0] & 0x0F;
                first_set = true;
            }
            for pair in row.as_chunks::<2>().0 {
                let (a, b) = (pair[0] & 0x0F, pair[1] & 0x0F);
                if a != first || b != first {
                    varies = true;
                }
                layer[out_idx] = a | (b << 4);
                out_idx += 1;
            }
        }
    }

    if !varies {
        let u = if is_sky {
            (first << 4) | other_uniform
        } else {
            (other_uniform << 4) | first
        };
        Light::Uniform(u)
    } else if is_sky {
        Light::Sky(Box::new(layer), other_uniform)
    } else {
        Light::Block(Box::new(layer), other_uniform)
    }
}

/// Pack a section where sky came from compact `center_sky` (`256 * sky_h`) and block is uniformly `0`.
fn pack_center_sky_only_section(
    si: usize,
    sky_y_min: usize,
    sky_y_max: usize,
    center_sky: &[u8],
) -> Light {
    let mut layer = [0u8; 2048];
    let mut first = 0u8;
    let mut first_set = false;
    let mut varies = false;
    let mut out_idx = 0usize;

    for ly in 0..16 {
        let y = si * 16 + ly;
        if y < sky_y_min || y >= sky_y_max {
            let v = if y < sky_y_min { 0 } else { 15 };
            if !first_set {
                first = v;
                first_set = true;
            } else if v != first {
                varies = true;
            }
            layer[out_idx..out_idx + 128].fill(v | (v << 4));
            out_idx += 128;
            continue;
        }
        let src = (y - sky_y_min) << 8;
        let plane = &center_sky[src..src + 256];
        if !first_set {
            first = plane[0];
            first_set = true;
        }
        for pair in plane.as_chunks::<2>().0 {
            let (a, b) = (pair[0], pair[1]);
            if a != first || b != first {
                varies = true;
            }
            layer[out_idx] = a | (b << 4);
            out_idx += 1;
        }
    }

    if !varies {
        Light::Uniform(first << 4)
    } else {
        Light::Sky(Box::new(layer), 0)
    }
}

/// `region[dz][dx]` holds the chunks around the centre (index 1,1).
/// `sky` is false in dimensions without skylight (the Nether).
pub fn light_chunk(
    region: &[[Option<&Chunk>; 3]; 3],
    tables: &LightTables,
    sky_light: bool,
) -> Vec<Light> {
    let mut scratch = take_scratch();
    let lit = light_chunk_with_scratch(region, tables, sky_light, &mut scratch);
    give_scratch(scratch);
    lit
}

fn light_chunk_with_scratch(
    region: &[[Option<&Chunk>; 3]; 3],
    tables: &LightTables,
    sky_light: bool,
    scratch: &mut LightScratch,
) -> Vec<Light> {
    let sections = region[1][1].expect("centre chunk").sections.len();
    let open = if sky_light { 0xF0 } else { 0x00 };

    // 1. Per-chunk top occupied section + missing-neighbor check.
    let mut chunk_tops = [0usize; 9];
    let mut any_occupied = false;
    let mut has_missing = false;
    for (dz, row) in region.iter().enumerate() {
        for (dx, chunk) in row.iter().enumerate() {
            let Some(chunk) = chunk else {
                has_missing = true;
                continue;
            };
            let mut top = 0;
            // ORDER-FREE: sections are a Vec
            for (i, s) in chunk.sections.iter().enumerate().rev() {
                if !s.is_uniform(0) {
                    top = i + 1;
                    break;
                }
            }
            chunk_tops[dz * 3 + dx] = top;
            any_occupied |= top > 0;
        }
    }

    if !any_occupied {
        return vec![Light::Uniform(open); sections];
    }

    // 2. Fast SWAR sky-ray + O(palette) block-emitter discovery across all 9 chunks.
    scratch.emitters.clear();

    let mut l_min = usize::MAX;
    let mut l_max = 0usize;
    if sky_light {
        scratch.lowest.fill(0);
    }

    for (dz, row) in region.iter().enumerate() {
        for (dx, chunk) in row.iter().enumerate() {
            let Some(chunk) = chunk else { continue };
            let c_top = chunk_tops[dz * 3 + dx];
            if sky_light {
                compute_chunk_sky_lowest(
                    chunk,
                    dx,
                    dz,
                    c_top,
                    sections,
                    tables,
                    &mut scratch.lowest,
                    &mut l_min,
                    &mut l_max,
                    &mut scratch.section,
                );
            }
            if c_top > 0 {
                discover_chunk_emitters(
                    chunk,
                    dx,
                    dz,
                    c_top,
                    tables,
                    &mut scratch.emitters,
                    &mut scratch.section,
                );
            }
        }
    }

    let sky_needed = sky_light && l_max > 0;
    let world_h = sections * 16;
    let (block_y_min, block_y_max) = reachable_emitters(&mut scratch.emitters, world_h);
    let block_needed = block_y_min < block_y_max;
    if !sky_needed && !block_needed {
        return vec![Light::Uniform(open); sections];
    }

    let (sky_y_min, sky_y_max) = if sky_needed {
        (l_min.saturating_sub(14), (l_max + 1).min(world_h))
    } else {
        (0, 0)
    };
    let result = match (sky_needed, block_needed) {
        (true, false) => {
            let band =
                unpack_band_cells(region, &chunk_tops, tables, sky_y_min, sky_y_max, scratch);
            let sky_spread = run_sky_pass(
                region,
                has_missing,
                sky_y_min,
                sky_y_max,
                l_min,
                world_h,
                sky_y_min,
                band,
                tables,
                scratch,
            );
            if !sky_spread {
                let lowest = &scratch.lowest;
                (0..sections)
                    .map(|si| {
                        let y0 = si * 16;
                        let y1 = y0 + 16;
                        if y0 >= l_max {
                            Light::Uniform(0xF0)
                        } else if y1 <= l_min {
                            Light::Uniform(0x00)
                        } else {
                            let mut layer = [0u8; 2048];
                            let mut first = 0u8;
                            let mut first_set = false;
                            let mut varies = false;
                            let mut out_idx = 0usize;
                            for ly in 0..16 {
                                let y = (y0 + ly) as u16;
                                for lz in 0..16 {
                                    let row = ((16 + lz) << 6) | 16;
                                    for pair in (0..16).step_by(2) {
                                        let a = if y >= lowest[row + pair] { 15 } else { 0 };
                                        let b = if y >= lowest[row + pair + 1] { 15 } else { 0 };
                                        if !first_set {
                                            first = a;
                                            first_set = true;
                                        }
                                        if a != first || b != first {
                                            varies = true;
                                        }
                                        layer[out_idx] = a | (b << 4);
                                        out_idx += 1;
                                    }
                                }
                            }
                            if !varies {
                                Light::Uniform(first << 4)
                            } else {
                                Light::Sky(Box::new(layer), 0)
                            }
                        }
                    })
                    .collect()
            } else {
                let light = &scratch.light;
                (0..sections)
                    .map(|si| {
                        let y0 = si * 16;
                        let y1 = y0 + 16;
                        if y0 >= sky_y_max {
                            Light::Uniform(0xF0)
                        } else if y1 <= sky_y_min {
                            Light::Uniform(0x00)
                        } else {
                            pack_single_layer_section(
                                si, sky_y_min, sky_y_max, 0, 15, true, 0, light,
                            )
                        }
                    })
                    .collect()
            }
        }
        (false, true) => {
            let band = unpack_band_cells(
                region,
                &chunk_tops,
                tables,
                block_y_min,
                block_y_max,
                scratch,
            );
            run_block_pass(
                region,
                has_missing,
                block_y_min,
                block_y_max,
                block_y_min,
                band,
                tables,
                scratch,
            );
            let sky_u = if sky_light { 15 } else { 0 };
            let light = &scratch.light;
            (0..sections)
                .map(|si| {
                    let y0 = si * 16;
                    let y1 = y0 + 16;
                    if y0 >= block_y_max || y1 <= block_y_min {
                        Light::Uniform(open)
                    } else {
                        pack_single_layer_section(
                            si,
                            block_y_min,
                            block_y_max,
                            0,
                            0,
                            false,
                            sky_u,
                            light,
                        )
                    }
                })
                .collect()
        }
        (true, true) => {
            let sky_h = sky_y_max - sky_y_min;
            let block_h = block_y_max - block_y_min;
            let union_min = sky_y_min.min(block_y_min);
            let union_max = sky_y_max.max(block_y_max);
            let union_h = union_max - union_min;

            // Unpack once if the two bands overlap or are close; otherwise unpack each band
            // independently so we never allocate or scan the dead gap in between.
            let sky_spread = if union_h <= sky_h + block_h + 16 {
                let band =
                    unpack_band_cells(region, &chunk_tops, tables, union_min, union_max, scratch);
                let ran = run_sky_pass(
                    region,
                    has_missing,
                    sky_y_min,
                    sky_y_max,
                    l_min,
                    world_h,
                    union_min,
                    band,
                    tables,
                    scratch,
                );
                if ran {
                    // Extract just the center chunk's 16×16×sky_h sky nibbles before reusing `light`.
                    scratch.center_sky.resize(256 * sky_h, 0);
                    for gy in 1..=sky_h {
                        let y_off = gy << 12;
                        let dst_y = (gy - 1) << 8;
                        for lz in 0..16 {
                            let p_row = y_off | ((16 + lz) << 6) | 16;
                            let dst = dst_y | (lz << 4);
                            for (d, &s) in scratch.center_sky[dst..dst + 16]
                                .iter_mut()
                                .zip(&scratch.light[p_row..p_row + 16])
                            {
                                *d = s & 0x0F;
                            }
                        }
                    }
                }
                run_block_pass(
                    region,
                    has_missing,
                    block_y_min,
                    block_y_max,
                    union_min,
                    band,
                    tables,
                    scratch,
                );
                ran
            } else {
                let sky_band =
                    unpack_band_cells(region, &chunk_tops, tables, sky_y_min, sky_y_max, scratch);
                let ran = run_sky_pass(
                    region,
                    has_missing,
                    sky_y_min,
                    sky_y_max,
                    l_min,
                    world_h,
                    sky_y_min,
                    sky_band,
                    tables,
                    scratch,
                );
                if ran {
                    scratch.center_sky.resize(256 * sky_h, 0);
                    for gy in 1..=sky_h {
                        let y_off = gy << 12;
                        let dst_y = (gy - 1) << 8;
                        for lz in 0..16 {
                            let p_row = y_off | ((16 + lz) << 6) | 16;
                            let dst = dst_y | (lz << 4);
                            for (d, &s) in scratch.center_sky[dst..dst + 16]
                                .iter_mut()
                                .zip(&scratch.light[p_row..p_row + 16])
                            {
                                *d = s & 0x0F;
                            }
                        }
                    }
                }
                let blk_band = unpack_band_cells(
                    region,
                    &chunk_tops,
                    tables,
                    block_y_min,
                    block_y_max,
                    scratch,
                );
                run_block_pass(
                    region,
                    has_missing,
                    block_y_min,
                    block_y_max,
                    block_y_min,
                    blk_band,
                    tables,
                    scratch,
                );
                ran
            };

            let eff_sky_min = if sky_spread { sky_y_min } else { l_min };
            let eff_sky_max = if sky_spread { sky_y_max } else { l_max };
            let center_sky = &scratch.center_sky;
            let lowest = &scratch.lowest;
            let block_grid = &scratch.light;
            let mut data = [0u8; 4096];
            (0..sections)
                .map(|si| {
                    let y0 = si * 16;
                    let y1 = y0 + 16;
                    let has_sky = y0 < eff_sky_max && y1 > eff_sky_min;
                    let has_block = y0 < block_y_max && y1 > block_y_min;
                    match (has_sky, has_block) {
                        (false, false) => {
                            Light::Uniform(if y0 >= eff_sky_max { 0xF0 } else { 0x00 })
                        }
                        (true, false) => {
                            if sky_spread {
                                pack_center_sky_only_section(
                                    si,
                                    sky_y_min,
                                    sky_y_max,
                                    &center_sky[..256 * sky_h],
                                )
                            } else {
                                let mut layer = [0u8; 2048];
                                let mut first = 0u8;
                                let mut first_set = false;
                                let mut varies = false;
                                let mut out_idx = 0usize;
                                for ly in 0..16 {
                                    let y = (y0 + ly) as u16;
                                    for lz in 0..16 {
                                        let row = ((16 + lz) << 6) | 16;
                                        for pair in (0..16).step_by(2) {
                                            let a = if y >= lowest[row + pair] { 15 } else { 0 };
                                            let b =
                                                if y >= lowest[row + pair + 1] { 15 } else { 0 };
                                            if !first_set {
                                                first = a;
                                                first_set = true;
                                            }
                                            if a != first || b != first {
                                                varies = true;
                                            }
                                            layer[out_idx] = a | (b << 4);
                                            out_idx += 1;
                                        }
                                    }
                                }
                                if !varies {
                                    Light::Uniform(first << 4)
                                } else {
                                    Light::Sky(Box::new(layer), 0)
                                }
                            }
                        }
                        (false, true) => {
                            let sky_u = if y0 >= eff_sky_max { 15 } else { 0 };
                            pack_single_layer_section(
                                si,
                                block_y_min,
                                block_y_max,
                                0,
                                0,
                                false,
                                sky_u,
                                block_grid,
                            )
                        }
                        (true, true) => {
                            for ly in 0..16 {
                                let y = y0 + ly;
                                let out_y = ly << 8;
                                let blk_in = y >= block_y_min && y < block_y_max;
                                let blk_y_off = if blk_in {
                                    (y - block_y_min + 1) << 12
                                } else {
                                    0
                                };
                                if sky_spread {
                                    let sky_in = y >= sky_y_min && y < sky_y_max;
                                    let sky_const = if y < sky_y_min { 0u8 } else { 0xF0u8 };
                                    let sky_base = if sky_in { (y - sky_y_min) << 8 } else { 0 };
                                    for lz in 0..16 {
                                        let out_row = out_y | (lz << 4);
                                        let blk_row = blk_y_off | ((16 + lz) << 6) | 16;
                                        let sky_row = sky_base | (lz << 4);
                                        for lx in 0..16 {
                                            let s = if sky_in {
                                                center_sky[sky_row + lx] << 4
                                            } else {
                                                sky_const
                                            };
                                            let b = if blk_in {
                                                block_grid[blk_row + lx] & 0x0F
                                            } else {
                                                0
                                            };
                                            data[out_row + lx] = s | b;
                                        }
                                    }
                                } else {
                                    let y16 = y as u16;
                                    for lz in 0..16 {
                                        let out_row = out_y | (lz << 4);
                                        let blk_row = blk_y_off | ((16 + lz) << 6) | 16;
                                        let col_row = ((16 + lz) << 6) | 16;
                                        for lx in 0..16 {
                                            let s =
                                                if y16 >= lowest[col_row + lx] { 0xF0 } else { 0 };
                                            let b = if blk_in {
                                                block_grid[blk_row + lx] & 0x0F
                                            } else {
                                                0
                                            };
                                            data[out_row + lx] = s | b;
                                        }
                                    }
                                }
                            }
                            Light::from_slice(&data)
                        }
                    }
                })
                .collect()
        }
        (false, false) => unreachable!(),
    };

    scratch.clear_queues();
    result
}

/// Extract just the centre column's light (`sections` of it) from a 48×48 grid.
/// Retained for the reference `old_light_chunk` and `benchmark_worker_light_results` tests.
#[cfg(any(test, feature = "test-support"))]
fn pack_lighting(
    sections: usize,
    h: usize,
    sky: &[u8],
    block: &[u8],
    sky_light: bool,
) -> Vec<Light> {
    let open = if sky_light { 0xF0 } else { 0x00 };
    let mut data = [open; 4096];
    (0..sections)
        .map(|si| {
            if si * 16 >= h {
                return Light::Uniform(open);
            }
            for ly in 0..16 {
                let y = si * 16 + ly;
                if y >= h {
                    let out_row = ly << 8;
                    data[out_row..out_row + 256].fill(open);
                    continue;
                }
                let y_offset = y * (W * W);
                for lz in 0..16 {
                    let p_row = y_offset + (16 + lz) * W + 16;
                    let out_row = (ly << 8) | (lz << 4);
                    for lx in 0..16 {
                        let p = p_row + lx;
                        data[out_row + lx] = sky[p] << 4 | block[p];
                    }
                }
            }
            Light::from_slice(&data)
        })
        .collect()
}

/// Move a worker's light into current sections, preserving later block/biome
/// edits and immutable snapshots retained by other workers.
pub fn apply_lighting(chunk: &mut Chunk, lights: Vec<Light>) {
    // ORDER-FREE: chunk.sections is a Vec
    for (s, light) in lights.into_iter().take(chunk.sections.len()).enumerate() {
        // A shared section already lit so stays as it is.
        if let (Light::Uniform(a), Light::Uniform(b)) = (&chunk.sections[s].light, &light)
            && a == b
        {
            continue;
        }
        write_computed_light(chunk, s, light, None);
    }
    crate::chunk::share_uniform(&mut chunk.sections);
}

/// `apply_lighting` for a chunk lit before: writes only the sections whose
/// light changed and adds the cells that changed to `changed`.
pub fn apply_relighting(chunk: &mut Chunk, lights: Vec<Light>, changed: &mut LightChanges) {
    changed.keyed(chunk.layout());
    // ORDER-FREE: chunk.sections is a Vec
    for (sy, light) in lights.into_iter().take(chunk.sections.len()).enumerate() {
        let classes = light_diff_classes(&chunk.sections[sy].light, &light);
        if classes != 0 {
            changed.add((chunk.x, sy as i32, chunk.z), classes);
            write_computed_light(chunk, sy, light, Some(changed));
        }
    }
}

/// Bitmask of `LightChanges` cell classes where `old` and `new` differ.
fn light_diff_classes(old: &Light, new: &Light) -> u32 {
    const ALL_CLASSES: u32 = (1 << 27) - 1;
    match (old, new) {
        (Light::Uniform(a), Light::Uniform(b)) => {
            if a == b {
                0
            } else {
                ALL_CLASSES
            }
        }
        (Light::Sky(a, ba), Light::Sky(b, bb)) => {
            if ba != bb {
                ALL_CLASSES
            } else if a == b {
                0
            } else {
                LightChanges::classes_differing_nibbles(a, b)
            }
        }
        (Light::Block(a, sa), Light::Block(b, sb)) => {
            if sa != sb {
                ALL_CLASSES
            } else if a == b {
                0
            } else {
                LightChanges::classes_differing_nibbles(a, b)
            }
        }
        (Light::Full(a), Light::Full(b)) => {
            if a == b {
                0
            } else {
                LightChanges::classes_differing(a, b)
            }
        }
        (Light::Uniform(u), Light::Full(arr)) | (Light::Full(arr), Light::Uniform(u)) => {
            LightChanges::classes_differing_uniform(arr, *u)
        }
        (Light::Uniform(u), Light::Sky(arr, b)) | (Light::Sky(arr, b), Light::Uniform(u)) => {
            if (u & 0x0F) != *b {
                ALL_CLASSES
            } else {
                let s = u >> 4;
                LightChanges::classes_differing_nibbles_uniform(arr, s | (s << 4))
            }
        }
        (Light::Uniform(u), Light::Block(arr, s)) | (Light::Block(arr, s), Light::Uniform(u)) => {
            if (u >> 4) != *s {
                ALL_CLASSES
            } else {
                let b = u & 0x0F;
                LightChanges::classes_differing_nibbles_uniform(arr, b | (b << 4))
            }
        }
        _ => {
            let mut classes = 0;
            for i in 0..4096 {
                if old.get(i) != new.get(i) {
                    let (x, y, z) = (i as i32 & 15, (i >> 8) as i32, (i >> 4) as i32 & 15);
                    classes |= 1 << LightChanges::class(x, y, z);
                }
            }
            classes
        }
    }
}

/// Whether any cell in `old` and `new` differs in the nibble selected by `bits` (`0xF0` or `0x0F`).
fn light_differs_in_bits(old: &Light, new: &Light, bits: u8) -> bool {
    match (old, new) {
        (Light::Uniform(a), Light::Uniform(b)) => (a ^ b) & bits != 0,
        (Light::Sky(a, ba), Light::Sky(b, bb)) => {
            if bits == 0x0F {
                ba != bb
            } else {
                a != b
            }
        }
        (Light::Block(a, sa), Light::Block(b, sb)) => {
            if bits == 0xF0 {
                sa != sb
            } else {
                a != b
            }
        }
        (Light::Full(a), Light::Full(b)) => {
            let mask64 = u64::from_ne_bytes([bits; 8]);
            a.as_chunks::<8>()
                .0
                .iter()
                .zip(b.as_chunks::<8>().0)
                .any(|(x, y)| (u64::from_ne_bytes(*x) ^ u64::from_ne_bytes(*y)) & mask64 != 0)
        }
        _ => (0..4096).any(|i| (old.get(i) ^ new.get(i)) & bits != 0),
    }
}

/// Publish computed sections bottom-up. Updating an inheriting section below `s` can then
/// never affect the comparison between a later computed section and its pre-relight cache.
fn write_computed_light(
    chunk: &mut Chunk,
    s: usize,
    light: Light,
    changed: Option<&mut LightChanges>,
) {
    let section = &mut chunk.sections[s];
    let mut refresh = None;
    if let Some(StoredLight {
        masks: [sky, block],
        ..
    }) = &mut chunk.light_layers
    {
        // A relight can overwrite an inherited sky or absent block layer. Once computed,
        // the changed layer is data to save and send in its own right.
        let old = &section.light;
        for (mask, bits, enabled) in [(&mut *sky, 0xF0, chunk.light_sky), (block, 0x0F, true)] {
            if enabled && !mask.contains(s + 1) && light_differs_in_bits(old, &light, bits) {
                mask.insert(s + 1);
            }
        }
        if sky.contains(s + 1)
            && !sky.contains(s)
            && (s != 0 || chunk.pad_below.is_some())
            && (0..256).any(|i| (old.get(i) ^ light.get(i)) & 0xF0 != 0)
        {
            refresh = Some((*sky, std::array::from_fn(|i| light.get(i) & 0xF0)));
        }
    }
    Arc::make_mut(section).light = light;
    if let Some((sky, row)) = refresh {
        refresh_inherited_sky(chunk, s, sky, &row, changed);
    }
}

/// Refresh the render cache down to the next stored sky layer without storing a new one.
fn refresh_inherited_sky(
    chunk: &mut Chunk,
    s: usize,
    sky: SectionMask,
    row: &[u8; 256],
    mut changed: Option<&mut LightChanges>,
) {
    for b in (0..=s).rev().take_while(|&b| !sky.contains(b)) {
        let section = if b == 0 {
            let Some(pad) = &mut chunk.pad_below else {
                break;
            };
            pad
        } else {
            &mut chunk.sections[b - 1]
        };
        let old = &section.light;
        let mut classes = 0;
        for (i, &sky) in row.iter().enumerate() {
            if old.get(i) & 0xF0 != sky {
                // The same x/z cell changes on all 16 rows: low, middle and high Y.
                classes |= 0b001_001_001 << LightChanges::class(i as i32 & 15, 0, (i >> 4) as i32);
            }
        }
        if classes != 0 {
            let data = Box::new(std::array::from_fn(|i| row[i & 255] | (old.get(i) & 15)));
            Arc::make_mut(section).light = Light::packed(data);
            if let Some(changed) = changed.as_deref_mut() {
                changed.add((chunk.x, b as i32 - 1, chunk.z), classes);
            }
        }
    }
}

/// `DataLayer.get`: the nibble at index `i` (`y << 8 | z << 4 | x`), low first.
#[inline]
fn nibble(layer: &[u8], i: usize) -> u8 {
    (layer[i >> 1] >> ((i & 1) * 4)) & 15
}

/// The packed render cache of two independently stored DataLayers. Missing sky repeats `above`.
fn layers_light(sky: Option<&[u8]>, block: Option<&[u8]>, above: &[u8; 256]) -> Light {
    // A DataLayer is already the resident `Light::Sky`/`Light::Block`
    // layer: byte `i` holds block `2i` in its low nibble and `2i + 1` in its
    // high one. Both nibbles of each byte must match for a layer to be
    // uniform; only then is the whole section one value.
    let uniform_layer = |layer: &[u8]| {
        let first = layer[0];
        (first & 15 == first >> 4 && layer.iter().all(|&v| v == first)).then_some(first & 15)
    };
    let copy_layer = |layer: &[u8]| {
        let mut out = Box::new([0u8; 2048]);
        out.copy_from_slice(layer);
        out
    };
    let sky_uniform = sky.and_then(uniform_layer);
    let sky_varies = match sky {
        Some(_) => sky_uniform.is_none(),
        None => above.iter().any(|&v| v != above[0]),
    };
    let block_uniform = block.and_then(uniform_layer);
    let block_varies = block.is_some() && block_uniform.is_none();
    let sky_first = sky.map_or(above[0], |layer| layer[0] & 15);
    let block_first = block.map_or(0, |layer| layer[0] & 15);
    // The stored layer decides the resident variant directly: expand
    // only when both nibbles vary (which keeps `Light::Full`).
    match (sky_varies, block_varies) {
        (false, false) => Light::Uniform(sky_first << 4 | block_first),
        (false, true) => Light::Block(copy_layer(block.expect("block layer")), sky_first),
        (true, false) => {
            let layer = match sky {
                Some(layer) => copy_layer(layer),
                // No stored sky: the same 256-byte bottom row over and
                // over, packed two nibbles per byte.
                None => {
                    let mut layer = Box::new([0u8; 2048]);
                    for row in layer.as_chunks_mut::<128>().0 {
                        for (out, v) in row.iter_mut().zip(above.as_chunks::<2>().0.iter().cycle())
                        {
                            *out = v[0] | v[1] << 4;
                        }
                    }
                    layer
                }
            };
            Light::Sky(layer, block_first)
        }
        (true, true) => {
            let mut data = Box::new([0u8; 4096]);
            match (sky, block) {
                (Some(sky), Some(block)) => {
                    for ((pair, &s), &b) in
                        data.as_chunks_mut::<2>().0.iter_mut().zip(sky).zip(block)
                    {
                        pair[0] = s << 4 | (b & 15);
                        pair[1] = (s & 0xf0) | (b >> 4);
                    }
                }
                (None, Some(block)) => {
                    for (i, (pair, &b)) in data
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .zip(block)
                        .enumerate()
                    {
                        pair[0] = above[(i * 2) & 255] << 4 | (b & 15);
                        pair[1] = above[(i * 2 + 1) & 255] << 4 | (b >> 4);
                    }
                }
                _ => unreachable!("both light kinds vary"),
            }
            Light::Full(data)
        }
    }
}

/// Unpack the bottom sky row used to fill sections with no named sky layer.
fn bottom_sky(layer: &[u8], row: &mut [u8; 256]) {
    for (pair, &s) in row.as_chunks_mut::<2>().0.iter_mut().zip(layer) {
        *pair = [s & 15, s >> 4];
    }
}

/// A column's two independently stored DataLayers (sky, block). `layers[b]` is the column's
/// section `b - 1`, including the two pads (`LevelLightEngine.getMinLightSection`). `None`
/// means absent; an explicitly empty layer is still stored. The dense render cache repeats
/// the bottom sky row of the nearest stored layer above, or open sky above all stored layers
/// (`SkyLightSectionStorage.getLightValue`). Missing block light is dark.
pub fn light_from_layers<L: AsRef<[u8]>>(
    chunk: &mut Chunk,
    layers: &[(Option<L>, Option<L>)],
    sky_light: bool,
) {
    hydrate_light(chunk, layers, sky_light, false);
}

/// Hydrate saved byte arrays. Unlike a packet, NBT does not list empty layers.
pub fn light_from_saved_layers<L: AsRef<[u8]>>(
    chunk: &mut Chunk,
    layers: &[(Option<L>, Option<L>)],
    sky_light: bool,
) {
    hydrate_light(chunk, layers, sky_light, true);
}

fn hydrate_light<L: AsRef<[u8]>>(
    chunk: &mut Chunk,
    layers: &[(Option<L>, Option<L>)],
    sky_light: bool,
    from_save: bool,
) {
    let sections = chunk.sections.len();
    let mut above = [15 * u8::from(sky_light); 256];
    let mut stored = [SectionMask::EMPTY; 2];
    // ORDER-FREE: a count, not a map
    for b in (0..sections + 2).rev() {
        let (sky, block) = layers.get(b).map_or((None, None), |(sky, block)| {
            (
                sky.as_ref().filter(|_| sky_light).map(AsRef::as_ref),
                block.as_ref().map(AsRef::as_ref),
            )
        });
        if let Some(sky) = sky {
            stored[0].insert(b);
            bottom_sky(sky, &mut above);
        }
        if block.is_some() {
            stored[1].insert(b);
        }
        if b == 0 || b == sections + 1 {
            let slot = if b == 0 {
                &mut chunk.pad_below
            } else {
                &mut chunk.pad_above
            };
            *slot = (sky.is_some() || block.is_some()).then(|| {
                Arc::new(Section {
                    light: layers_light(sky, block, &above),
                    ..Section::default()
                })
            });
        } else {
            let section = Arc::make_mut(&mut chunk.sections[b - 1]);
            section.light = layers_light(sky, block, &above);
            section.compact();
        }
    }
    chunk.light_layers = Some(StoredLight {
        masks: stored,
        saved_arrays: from_save.then_some(stored),
    });
    chunk.light_sky = sky_light;
    crate::chunk::share_uniform(&mut chunk.sections);
    chunk.lit = true;
    chunk.light_loaded = true;
}

/// The packet decoder has already hydrated the supplied layers. Overlay the sections omitted
/// by the packet from the queued layers, or from storage on a same-position resend.
pub fn inherit_packet_light(
    chunk: &mut Chunk,
    previous: Option<&Chunk>,
    queued: Option<Vec<sunrise_protocol::chunk::SectionLight>>,
    sky_light: bool,
) {
    let Some(mut layers) = queued.or_else(|| {
        previous.and_then(Chunk::stored_light)?;
        Some(vec![(None, None); chunk.sections.len() + 2])
    }) else {
        return;
    };
    for (b, (sky, block)) in layers.iter_mut().enumerate() {
        let supplied = chunk.stored_light_layers(b).unwrap_or_default();
        let stored = previous
            .and_then(|old| old.stored_light_layers(b))
            .unwrap_or_default();
        for (layer, shift, present, old_present) in [
            (sky, 4, supplied[0], stored[0]),
            (block, 0, supplied[1], stored[1]),
        ] {
            if present {
                *layer = None;
            } else if layer.is_none()
                && old_present
                && let Some(old) = previous.and_then(|old| old.light_section(b))
            {
                *layer = Some(
                    (0..2048)
                        .map(|i| {
                            ((old.light.get(2 * i) >> shift) & 15)
                                | (((old.light.get(2 * i + 1) >> shift) & 15) << 4)
                        })
                        .collect(),
                );
            }
        }
    }
    if layers
        .iter()
        .any(|(sky, block)| sky.is_some() || block.is_some())
    {
        update_light_layers(chunk, &layers, sky_light);
    }
}

/// `LevelLightEngine.queueSectionData`: replace only the named layers. Rebuild the render cache
/// below a changed sky layer until the next stored sky layer supplies its own bottom row.
/// Returns the column sections whose light changed (the first or last for a changed pad).
pub fn update_light_layers<L: AsRef<[u8]>>(
    chunk: &mut Chunk,
    layers: &[(Option<L>, Option<L>)],
    sky_light: bool,
) -> Vec<usize> {
    edit_light_layers(chunk, layers, SectionMask::EMPTY, sky_light)
}

/// `markNewInconsistencies`: drop layers whose last section-status support went away.
pub fn remove_light_layers(chunk: &mut Chunk, removed: SectionMask) -> Vec<usize> {
    edit_light_layers::<&[u8]>(chunk, &[], removed, chunk.light_sky)
}

fn edit_light_layers<L: AsRef<[u8]>>(
    chunk: &mut Chunk,
    layers: &[(Option<L>, Option<L>)],
    removed: SectionMask,
    sky_light: bool,
) -> Vec<usize> {
    let sections = chunk.sections.len();
    let mut above = [15 * u8::from(sky_light); 256];
    let mut stored = chunk
        .light_layers
        .map(|light| light.masks)
        .unwrap_or_else(|| {
            let dense = SectionMask::below(sections + 1).from(1);
            [if sky_light { dense } else { SectionMask::EMPTY }, dense]
        });
    let mut changed = SectionMask::EMPTY;
    let mut unchanged_source = None;
    let mut refresh = false;
    // ORDER-FREE: a count, not a map
    for b in (0..sections + 2).rev() {
        let drop = removed.contains(b);
        if drop {
            refresh |= stored[0].contains(b);
            stored[0].remove(b);
            stored[1].remove(b);
            if b == 0 || b == sections + 1 {
                let (pad, adjacent) = if b == 0 {
                    (&mut chunk.pad_below, 0)
                } else {
                    (&mut chunk.pad_above, sections - 1)
                };
                *pad = None;
                changed.insert(adjacent);
                continue;
            }
        }
        let (sky, block) = layers.get(b).map_or((None, None), |(sky, block)| {
            (
                sky.as_ref().filter(|_| sky_light).map(AsRef::as_ref),
                block.as_ref().map(AsRef::as_ref),
            )
        });
        let old = chunk.light_section(b).map(|s| &s.light);
        let has_sky = stored[0].contains(b);
        if let Some(sky) = sky {
            stored[0].insert(b);
            bottom_sky(sky, &mut above);
            unchanged_source = None;
            refresh = old.is_none_or(|light| {
                above
                    .iter()
                    .enumerate()
                    .any(|(i, &a)| light.get(i) >> 4 != a)
            });
        } else if has_sky {
            unchanged_source = Some(b);
            refresh = false;
        }
        if block.is_some() {
            stored[1].insert(b);
        }
        let inherited = !has_sky && (refresh || old.is_none());
        if !drop && sky.is_none() && block.is_none() && (!inherited || old.is_none()) {
            continue;
        }
        // An unchanged stored source need not be sampled for every section: gaps already
        // cache its row, except for a pad we're materializing for the first time.
        if inherited && let Some(from) = unchanged_source {
            let source = &chunk
                .light_section(from)
                .expect("stored sky has a section")
                .light;
            for (i, a) in above.iter_mut().enumerate() {
                *a = source.get(i) >> 4;
            }
        }
        let mut data = Box::new([0; 4096]);
        for (i, packed) in data.iter_mut().enumerate() {
            let previous = old.map_or(0, |light| light.get(i));
            let sky = match sky {
                Some(layer) => nibble(layer, i),
                None if !sky_light => 0,
                None if inherited => above[i & 255],
                None => previous >> 4,
            };
            let block = block.map_or(if drop { 0 } else { previous & 15 }, |layer| {
                nibble(layer, i)
            });
            *packed = sky << 4 | block;
        }
        let light = Light::packed(data);
        if old.is_some_and(|old| old.same_as(&light)) {
            continue;
        }
        match b {
            _ if b == 0 || b == sections + 1 => {
                let slot = if b == 0 {
                    &mut chunk.pad_below
                } else {
                    &mut chunk.pad_above
                };
                *slot = Some(Arc::new(Section {
                    light,
                    ..Section::default()
                }));
                changed.insert(if b == 0 { 0 } else { sections - 1 });
            }
            _ => {
                Arc::make_mut(&mut chunk.sections[b - 1]).light = light;
                changed.insert(b - 1);
            }
        }
    }
    chunk.light_layers = Some(StoredLight {
        masks: stored,
        saved_arrays: chunk
            .light_layers
            .and_then(|light| light.saved_arrays)
            .map(|arrays| arrays.map(|mask| mask & !removed)),
    });
    chunk.light_sky = sky_light;
    changed.iter().collect()
}

/// Resident chunks the incremental relighter reads and writes.
pub trait LightWorld {
    /// Section `s` of chunk (cx, cz), None unless the chunk is loaded and lit.
    fn section(&self, cx: i32, s: usize, cz: i32) -> Option<&Arc<Section>>;
    /// Replace the computed light of a section `section` returned, reporting inherited
    /// sky changes below it. Writes within a column must go bottom-up.
    fn set_section_light(
        &mut self,
        cx: i32,
        s: usize,
        cz: i32,
        light: Light,
        changed: &mut LightChanges,
    );
    /// The column the world's chunks hold (its level's).
    fn layout(&self) -> ColumnLayout;
    /// What a part answered for the `dynamic_light` cell at (x, y, z), if its chunk holds an
    /// answer (`Chunk::dynamic_emission`).
    fn dynamic_emission(&self, x: i32, y: i32, z: i32) -> Option<u8>;
}
impl<S: std::hash::BuildHasher> LightWorld for HashMap<(i32, i32), Arc<Chunk>, S> {
    fn layout(&self) -> ColumnLayout {
        self.values()
            .next()
            .map_or(ColumnLayout::VANILLA, |c| c.layout())
    }
    fn dynamic_emission(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        let chunk = self.get(&(x >> 4, z >> 4))?;
        chunk
            .dynamic_emission
            .get(&chunk.dynamic_cell(x, y, z)?)
            .copied()
    }
    fn section(&self, cx: i32, s: usize, cz: i32) -> Option<&Arc<Section>> {
        self.get(&(cx, cz))
            .filter(|c| c.lit)
            .map(|c| &c.sections[s])
    }
    fn set_section_light(
        &mut self,
        cx: i32,
        s: usize,
        cz: i32,
        light: Light,
        changed: &mut LightChanges,
    ) {
        if let Some(chunk) = self.get_mut(&(cx, cz)) {
            write_computed_light(Arc::make_mut(chunk), s, light, Some(changed));
        }
    }
}
/// The sections one relight touches, held for the whole flood fill so each
/// cell access is an array index instead of a chunk lookup. Light a section
/// gets written is copied out on the first write and stored back by `finish`.
struct Region<'w> {
    world: &'w mut dyn LightWorld,
    layout: ColumnLayout,
    slots: Vec<Slot>,
    /// Section key (cx, s, cz) to slot, `NONE` where the chunk isn't lit.
    index: FxHashMap<Pos, u32>, // LOOKUP
    last: (Pos, u32),
    prev: (Pos, u32),
}
struct Slot {
    key: Pos,
    /// The world's section; its light is the value before this relight.
    section: Arc<Section>,
    light: Option<Box<[u8; 4096]>>,
    /// Accumulated `LightChanges` class mask for cells written in this slot,
    /// flushed once per section in `Region::finish`.
    changed_classes: u32,
}
impl Slot {
    #[inline(always)]
    fn light_at(&self, i: usize) -> u8 {
        match &self.light {
            Some(light) => light[i],
            None => self.section.light(i),
        }
    }
    #[inline(always)]
    fn set_level_at(&mut self, i: usize, sky: bool, value: u8) {
        let light = self
            .light
            .get_or_insert_with(|| self.section.light.to_array());
        let old = light[i];
        light[i] = if sky {
            (old & 0x0F) | (value << 4)
        } else {
            (old & 0xF0) | value
        };
        self.changed_classes |= 1 << LightChanges::class_index(i);
    }
}
const NONE: u32 = u32::MAX;
impl<'w> Region<'w> {
    fn new(world: &'w mut dyn LightWorld) -> Self {
        Self {
            layout: world.layout(),
            world,
            slots: Vec::with_capacity(16),
            index: FxHashMap::default(),
            last: ((i32::MIN, 0, 0), NONE),
            prev: ((i32::MIN, 0, 0), NONE),
        }
    }
    #[inline(always)]
    fn slot(&mut self, x: i32, y: i32, z: i32) -> Option<usize> {
        let s = self.layout.section_index(y)?;
        let key = (x >> 4, s as i32, z >> 4);
        let slot = if self.last.0 == key {
            self.last.1
        } else if self.prev.0 == key {
            std::mem::swap(&mut self.last, &mut self.prev);
            self.last.1
        } else {
            let loaded = self.load(key);
            self.prev = self.last;
            self.last = (key, loaded);
            loaded
        };
        (slot != NONE).then_some(slot as usize)
    }
    fn load(&mut self, key: Pos) -> u32 {
        if let Some(&slot) = self.index.get(&key) {
            return slot;
        }
        let slot = match self.world.section(key.0, key.1 as usize, key.2) {
            Some(section) => {
                self.slots.push(Slot {
                    key,
                    section: section.clone(),
                    light: None,
                    changed_classes: 0,
                });
                (self.slots.len() - 1) as u32
            }
            None => NONE,
        };
        self.index.insert(key, slot);
        slot
    }
    fn state(&mut self, x: i32, y: i32, z: i32) -> Option<u32> {
        let slot = self.slot(x, y, z)?;
        Some(self.slots[slot].section.get(index(x, y, z)))
    }
    /// What the cell emits in an already-resolved slot: its state's light, or
    /// a `dynamic_light` state's stored answer.
    #[inline]
    fn emission_in_slot(&self, slot_idx: usize, pi: usize, p: Pos, tables: &LightTables) -> u8 {
        let state = self.slots[slot_idx].section.get(pi);
        let cell = &tables.cells[state as usize];
        if !cell.dynamic {
            return cell.emission;
        }
        self.world
            .dynamic_emission(p.0, p.1, p.2)
            .unwrap_or(cell.emission)
    }
    /// The one state of the section holding `y`, when it has a single one.
    fn uniform_state(&mut self, x: i32, y: i32, z: i32) -> Option<u32> {
        let slot = self.slot(x, y, z)?;
        let section = &self.slots[slot].section;
        (section.blocks.bits() == 0).then(|| section.get(0))
    }
    /// Packed light (sky << 4 | block), None outside loaded, lit chunks.
    fn light(&mut self, x: i32, y: i32, z: i32) -> Option<u8> {
        let slot = self.slot(x, y, z)?;
        Some(self.slots[slot].light_at(index(x, y, z)))
    }
    /// Rewrite a cell's packed light; nothing outside loaded, lit chunks.
    #[cfg(test)]
    fn update_light(&mut self, x: i32, y: i32, z: i32, f: impl FnOnce(u8) -> u8) {
        let Some(slot) = self.slot(x, y, z) else {
            return;
        };
        let slot = &mut self.slots[slot];
        let light = slot
            .light
            .get_or_insert_with(|| slot.section.light.to_array());
        let i = index(x, y, z);
        light[i] = f(light[i]);
    }
    /// Store back the light of every section whose values changed.
    fn finish(self, changed: &mut LightChanges) {
        // Drop the snapshot section references before writing, so publishing doesn't copy them.
        let mut writes: Vec<_> = self
            .slots
            .into_iter()
            .filter_map(|slot| {
                if slot.changed_classes != 0 {
                    changed.add(slot.key, slot.changed_classes);
                }
                let light = slot.light?;
                let differs = match &slot.section.light {
                    Light::Uniform(v) => light.iter().any(|&x| x != *v),
                    Light::Full(existing) => **existing != *light,
                    Light::Sky(layer, block) => layer.iter().enumerate().any(|(j, &b)| {
                        light[j * 2] != ((b & 15) << 4 | block)
                            || light[j * 2 + 1] != ((b >> 4) << 4 | block)
                    }),
                    Light::Block(layer, sky) => layer.iter().enumerate().any(|(j, &b)| {
                        light[j * 2] != (sky << 4 | (b & 15))
                            || light[j * 2 + 1] != (sky << 4 | (b >> 4))
                    }),
                };
                differs.then_some((slot.key, light))
            })
            .collect();
        writes.sort_unstable_by_key(|(key, _)| key.1);
        for ((cx, s, cz), light) in writes {
            self.world
                .set_section_light(cx, s as usize, cz, Light::packed(light), changed);
        }
    }
}
type Pos = (i32, i32, i32);
/// Changed light by section, as vanilla's light engine reports it to
/// `LevelRenderer` (`setSectionDirty`) instead of cell by cell: for each
/// section (x, section index, z), a bit per class of position the changed
/// cells take in it, `3 * 3 * 3` classes for the low face, the inside and the
/// high face of each axis. Meshes sample light one block across a face, so the
/// class says which neighbouring sections a change dirties too.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightChanges {
    sections: FxHashMap<Pos, u32>, // LOOKUP
    /// The column the section indexes count in.
    layout: ColumnLayout,
}
impl LightChanges {
    /// Changes in chunks of `layout`: what the relighter or a light job adds
    /// after this (they all come from one level).
    pub fn keyed(&mut self, layout: ColumnLayout) {
        debug_assert!(self.sections.is_empty() || self.layout == layout);
        self.layout = layout;
    }
    /// A cell whose stored light changed.
    #[inline]
    pub fn push(&mut self, (x, y, z): Pos) {
        let key = (x >> 4, (y - self.layout.min_y()) >> 4, z >> 4);
        *self.sections.entry(key).or_default() |= 1 << Self::class(x, y, z);
    }
    /// Cells of section `key` (x, section index, z) in the given classes.
    pub fn add(&mut self, key: Pos, classes: u32) {
        *self.sections.entry(key).or_default() |= classes;
    }
    /// The class of a cell in its section: per axis 0 on the low face, 1
    /// inside, 2 on the high face.
    #[inline]
    fn axis(v: i32) -> u32 {
        match v & 15 {
            0 => 0,
            15 => 2,
            _ => 1,
        }
    }
    fn class(x: i32, y: i32, z: i32) -> u32 {
        Self::class_index(index(x, y, z))
    }
    #[inline(always)]
    fn class_index(i: usize) -> u32 {
        Self::axis((i & 15) as i32)
            + 3 * Self::axis((i >> 8) as i32)
            + 9 * Self::axis(((i >> 4) & 15) as i32)
    }
    /// The classes (bit `class`) of the cells, in a section's index order (`y << 8 | z << 4 | x`), where `a` and
    /// `b` differ.
    pub fn classes_differing<T: PartialEq>(a: &[T; 4096], b: &[T; 4096]) -> u32 {
        let mut classes = 0;
        // (a row of 16 along x at a time: the rows alike, most of them, cost one comparison)
        let (rows_a, rows_b) = (a.as_chunks::<16>().0, b.as_chunks::<16>().0);
        for (row, (ra, rb)) in rows_a.iter().zip(rows_b).enumerate() {
            if ra == rb {
                continue;
            }
            let yz = 3 * Self::axis((row >> 4) as i32) + 9 * Self::axis((row & 15) as i32);
            if ra[0] != rb[0] {
                classes |= 1 << yz;
            }
            if ra[1..15] != rb[1..15] {
                classes |= 1 << (1 + yz);
            }
            if ra[15] != rb[15] {
                classes |= 1 << (2 + yz);
            }
        }
        classes
    }
    fn classes_differing_uniform(a: &[u8; 4096], uniform: u8) -> u32 {
        let mut classes = 0;
        let fill = [uniform; 16];
        for (row, ra) in a.as_chunks::<16>().0.iter().enumerate() {
            if ra == &fill {
                continue;
            }
            let yz = 3 * Self::axis((row >> 4) as i32) + 9 * Self::axis((row & 15) as i32);
            if ra[0] != uniform {
                classes |= 1 << yz;
            }
            if ra[1..15] != fill[1..15] {
                classes |= 1 << (1 + yz);
            }
            if ra[15] != uniform {
                classes |= 1 << (2 + yz);
            }
        }
        classes
    }
    fn classes_differing_nibbles(a: &[u8; 2048], b: &[u8; 2048]) -> u32 {
        let mut classes = 0;
        let (rows_a, rows_b) = (a.as_chunks::<8>().0, b.as_chunks::<8>().0);
        for (row, (ra, rb)) in rows_a.iter().zip(rows_b).enumerate() {
            let diff = u64::from_le_bytes(*ra) ^ u64::from_le_bytes(*rb);
            if diff == 0 {
                continue;
            }
            let yz = 3 * Self::axis((row >> 4) as i32) + 9 * Self::axis((row & 15) as i32);
            if diff & 0x0000_0000_0000_000F != 0 {
                classes |= 1 << yz;
            }
            if diff & 0x0FFF_FFFF_FFFF_FFF0 != 0 {
                classes |= 1 << (1 + yz);
            }
            if diff & 0xF000_0000_0000_0000 != 0 {
                classes |= 1 << (2 + yz);
            }
        }
        classes
    }
    fn classes_differing_nibbles_uniform(a: &[u8; 2048], packed: u8) -> u32 {
        let mut classes = 0;
        let fill = u64::from_le_bytes([packed; 8]);
        for (row, ra) in a.as_chunks::<8>().0.iter().enumerate() {
            let diff = u64::from_le_bytes(*ra) ^ fill;
            if diff == 0 {
                continue;
            }
            let yz = 3 * Self::axis((row >> 4) as i32) + 9 * Self::axis((row & 15) as i32);
            if diff & 0x0000_0000_0000_000F != 0 {
                classes |= 1 << yz;
            }
            if diff & 0x0FFF_FFFF_FFFF_FFF0 != 0 {
                classes |= 1 << (1 + yz);
            }
            if diff & 0xF000_0000_0000_0000 != 0 {
                classes |= 1 << (2 + yz);
            }
        }
        classes
    }
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }
    /// The in-column sections (x, section index, z) holding changed cells.
    /// Padding changes only affect mesh invalidation, not stored light updates.
    pub fn sections(&self) -> impl Iterator<Item = Pos> + '_ {
        let range = 0..self.layout.sections() as i32;
        self.sections
            .keys()
            .copied()
            .filter(move |&(_, s, _)| range.contains(&s))
    }
    /// Every section (x, section index, z) whose cells lie within one block
    /// of a changed cell, section indexes outside the column left out (a
    /// section next to several changed ones comes once for each).
    pub fn dirty_sections(&self, mut out: impl FnMut(Pos)) {
        // Per class, the bit set of neighbour offsets (dx, dy, dz in -1..=1,
        // bit (dx + 1) + 3 (dy + 1) + 9 (dz + 1)) its cells reach.
        const REACH: [u32; 27] = {
            let mut reach = [0; 27];
            let mut class = 0;
            while class < 27 {
                let axis = [class % 3, class / 3 % 3, class / 9];
                let mut offset = 0;
                while offset < 27 {
                    let d = [offset % 3, offset / 3 % 3, offset / 9];
                    // Every class reaches its own section (d = 1, offset 0);
                    // the low face also -1 (d = 0), the high face +1 (d = 2).
                    if (d[0] == 1 || d[0] == axis[0])
                        && (d[1] == 1 || d[1] == axis[1])
                        && (d[2] == 1 || d[2] == axis[2])
                    {
                        reach[class] |= 1 << offset;
                    }
                    offset += 1;
                }
                class += 1;
            }
            reach
        };
        let sections = self.layout.sections() as i32;
        // ORDER-FREE: production callers insert into sets
        for (&(x, sy, z), &classes) in &self.sections {
            let mut offsets = 0;
            let mut rest = classes;
            while rest != 0 {
                offsets |= REACH[rest.trailing_zeros() as usize];
                rest &= rest - 1;
            }
            while offsets != 0 {
                let o = offsets.trailing_zeros() as i32;
                offsets &= offsets - 1;
                let s = sy + o / 3 % 3 - 1;
                if (0..sections).contains(&s) {
                    out((x + o % 3 - 1, s, z + o / 9 - 1));
                }
            }
        }
    }
}
fn level(world: &mut Region, sky: bool, p: Pos) -> Option<u8> {
    world
        .light(p.0, p.1, p.2)
        .map(|v| if sky { v >> 4 } else { v & 15 })
}
/// `ChunkSkyLightSources`: the Y of the upper block of the highest occluded
/// edge in the column (every block at or above it is a sky source).
fn lowest_sky_source(world: &mut Region, tables: &LightTables, x: i32, z: i32) -> i32 {
    let (min_y, max_y) = (world.layout.min_y(), world.layout.max_y());
    let mut y = max_y - 1;
    let Some(mut top) = world.state(x, y, z) else {
        return min_y;
    };
    while y > min_y {
        // A section of one state that lets light through itself (the air of
        // a tall column) holds no source edge: go to its bottom block.
        if let Some(state) = world.uniform_state(x, y - 1, z)
            && state == top
            && !tables.edge_occluded(top as usize, top as usize)
        {
            y = ((y - 1 - min_y) & !15) + min_y;
            continue;
        }
        let Some(bottom) = world.state(x, y - 1, z) else {
            break;
        };
        if tables.edge_occluded(top as usize, bottom as usize) {
            return y;
        }
        top = bottom;
        y -= 1;
    }
    min_y
}
/// Vanilla's `checkBlock` + `runLightUpdates` for changed positions on
/// resident, lit chunks: clear the light that may have come through or from
/// the old states (decrease pass), then re-seed sources and propagate back in
/// from the brighter boundary (increase pass). Adds every position whose
/// stored light changed to `changed`, for remeshing. `force` clears around each position
/// as if it had been fully lit, for light computed from outdated blocks.
pub fn relight(
    world: &mut impl LightWorld,
    tables: &LightTables,
    sky_light: bool,
    positions: &[Pos],
    force: bool,
    changed: &mut LightChanges,
) {
    changed.keyed(world.layout());
    if positions.is_empty() {
        return;
    }
    RELIGHT_SCRATCH.with_borrow_mut(|scratch| {
        scratch.clear();
        let mut region = Region::new(world);
        relight_region(&mut region, tables, sky_light, positions, force, scratch);
        region.finish(changed);
        scratch.clear();
    });
}
/// The columns `changed` touched that border a loaded column not lit yet
/// (`unlit`). `relight` reads and writes only lit columns, so an edit's
/// darkening can take away light such a neighbour sends in and never put it
/// back, and nothing relights the column when that neighbour's own light
/// lands: an air block at 0 beside one at 6 (#2786). Vanilla's light engine
/// keeps one light storage for every chunk, so its edits and its chunk
/// lighting see each other. These columns need a full light job, which
/// lights them from the blocks of their whole 3x3, that neighbour's included.
pub fn beside_unlit(changed: &LightChanges, unlit: impl Fn(i32, i32) -> bool) -> Vec<(i32, i32)> {
    let mut columns: Vec<(i32, i32)> = changed.sections().map(|(x, _, z)| (x, z)).collect();
    columns.sort_unstable();
    columns.dedup();
    // ORDER-FREE: Vec, sorted and deduped above
    columns.retain(|&(x, z)| {
        (-1..=1).any(|dz| (-1..=1).any(|dx| (dx, dz) != (0, 0) && unlit(x + dx, z + dz)))
    });
    columns
}
fn relight_region(
    world: &mut Region,
    tables: &LightTables,
    sky_light: bool,
    positions: &[Pos],
    force: bool,
    scratch: &mut RelightScratch,
) {
    crate::spans::time("lt_block", || {
        relight_layer(world, tables, false, positions, force, scratch)
    });
    if sky_light {
        let (min_y, max_y) = (world.layout.min_y(), world.layout.max_y());
        let mut seeds = positions.to_vec();
        let mut columns: FxHashMap<(i32, i32), i32> = FxHashMap::default(); // LOOKUP
        crate::spans::time("lt_columns", || {
            for &(x, _, z) in positions {
                if columns.contains_key(&(x, z)) {
                    continue;
                }
                let source = lowest_sky_source(world, tables, x, z);
                columns.insert((x, z), source);
                // Cells whose source status changed: non-15 at or above the new
                // lowest source, and old 15s (sources) below it.
                for y in source..max_y {
                    if level(world, true, (x, y, z)).is_some_and(|l| l != 15) {
                        seeds.push((x, y, z));
                    }
                }
                let mut y = source - 1;
                while y >= min_y && level(world, true, (x, y, z)) == Some(15) {
                    seeds.push((x, y, z));
                    y -= 1;
                }
            }
        });
        crate::spans::time("lt_sky", || {
            relight_layer(world, tables, true, &seeds, force, scratch)
        });
    }
}
fn relight_layer(
    world: &mut Region,
    tables: &LightTables,
    sky: bool,
    seeds: &[Pos],
    force: bool,
    scratch: &mut RelightScratch,
) {
    /// Index deltas in `y << 8 | z << 4 | x` matching `OFFSETS`.
    const DELTAS: [isize; 6] = [-256, 256, -16, 16, -1, 1];

    scratch.decrease.clear();
    scratch.cleared.clear();
    scratch.increase.clear();
    scratch.sources.clear();

    if seeds.len() > scratch.decrease.capacity() {
        scratch.decrease.reserve(seeds.len());
    }
    if seeds.len() > scratch.cleared.capacity() {
        scratch.cleared.reserve(seeds.len());
    }
    if seeds.len() > scratch.increase.capacity() {
        scratch.increase.reserve(seeds.len());
    }

    let decrease = &mut scratch.decrease;
    let cleared = &mut scratch.cleared;
    let increase = &mut scratch.increase;
    for &p in seeds {
        let Some(slot_idx) = world.slot(p.0, p.1, p.2) else {
            continue;
        };
        let pi = index(p.0, p.1, p.2);
        let packed = world.slots[slot_idx].light_at(pi);
        let old = if sky { packed >> 4 } else { packed & 15 };
        // `BlockLightEngine.checkNode`: a block emitting at least the light
        // already there keeps it and pulls its neighbours' light in. Clearing
        // it would darken and relight everything it lit (flowing lava next to
        // lava: thousands of cells per block).
        if !sky && !force && old > 0 {
            let emission = world.emission_in_slot(slot_idx, pi, p, tables);
            if emission >= old {
                if emission > old {
                    world.slots[slot_idx].set_level_at(pi, sky, emission);
                }
                decrease.push_back((p, 0));
                increase.push_back(p);
                continue;
            }
        }
        if old > 0 {
            world.slots[slot_idx].set_level_at(pi, sky, 0);
        }
        cleared.push(p);
        decrease.push_back((p, if force { 15 } else { old }));
    }
    while let Some((p, from)) = decrease.pop_front() {
        let (lx, ly, lz) = (p.0 & 15, p.1 & 15, p.2 & 15);
        if (1..=14).contains(&lx) && (1..=14).contains(&ly) && (1..=14).contains(&lz) {
            if let Some(slot_idx) = world.slot(p.0, p.1, p.2) {
                let pi = (ly as usize) << 8 | (lz as usize) << 4 | (lx as usize);
                let slot = &mut world.slots[slot_idx];
                for (d, &(ox, oy, oz)) in OFFSETS.iter().enumerate() {
                    let qi = (pi as isize + DELTAS[d]) as usize;
                    let packed = slot.light_at(qi);
                    let l = if sky { packed >> 4 } else { packed & 15 };
                    if l == 0 {
                        continue;
                    }
                    let q = (p.0 + ox, p.1 + oy, p.2 + oz);
                    if l < from || (sky && oy == -1 && l == 15 && from == 15) {
                        slot.set_level_at(qi, sky, 0);
                        cleared.push(q);
                        decrease.push_back((q, l));
                    } else {
                        increase.push_back(q);
                    }
                }
            }
            continue;
        }
        for (ox, oy, oz) in OFFSETS {
            let q = (p.0 + ox, p.1 + oy, p.2 + oz);
            let Some(slot_idx) = world.slot(q.0, q.1, q.2) else {
                continue;
            };
            let qi = index(q.0, q.1, q.2);
            let slot = &mut world.slots[slot_idx];
            let packed = slot.light_at(qi);
            let l = if sky { packed >> 4 } else { packed & 15 };
            if l == 0 {
                continue;
            }
            // Sky light runs straight down without loss, so a 15 below a
            // cleared 15 may have come from it too.
            if l < from || (sky && oy == -1 && l == 15 && from == 15) {
                slot.set_level_at(qi, sky, 0);
                cleared.push(q);
                decrease.push_back((q, l));
            } else {
                increase.push_back(q);
            }
        }
    }
    // Sources inside the cleared area light up again.
    let sources = &mut scratch.sources;
    let mut last_xz = (i32::MIN, i32::MIN);
    let mut last_lowest = 0;
    crate::spans::time("lt_sources", || {
        for &p in cleared.iter() {
            let Some(slot_idx) = world.slot(p.0, p.1, p.2) else {
                continue;
            };
            let pi = index(p.0, p.1, p.2);
            let seed = if sky {
                let lowest = if (p.0, p.2) == last_xz {
                    last_lowest
                } else {
                    let lowest = *sources
                        .entry((p.0, p.2))
                        .or_insert_with(|| lowest_sky_source(world, tables, p.0, p.2));
                    last_xz = (p.0, p.2);
                    last_lowest = lowest;
                    lowest
                };
                if p.1 >= lowest { 15 } else { 0 }
            } else {
                world.emission_in_slot(slot_idx, pi, p, tables)
            };
            let packed = world.slots[slot_idx].light_at(pi);
            let cur = if sky { packed >> 4 } else { packed & 15 };
            if seed > cur {
                world.slots[slot_idx].set_level_at(pi, sky, seed);
                increase.push_back(p);
            }
        }
    });
    while let Some(p) = increase.pop_front() {
        let Some(p_slot_idx) = world.slot(p.0, p.1, p.2) else {
            continue;
        };
        let pi = index(p.0, p.1, p.2);
        let packed = world.slots[p_slot_idx].light_at(pi);
        let l = if sky { packed >> 4 } else { packed & 15 };
        if l <= 1 {
            continue;
        }
        let from = world.slots[p_slot_idx].section.get(pi);
        let (lx, ly, lz) = (p.0 & 15, p.1 & 15, p.2 & 15);
        if (1..=14).contains(&lx) && (1..=14).contains(&ly) && (1..=14).contains(&lz) {
            let slot = &mut world.slots[p_slot_idx];
            for (d, &(ox, oy, oz)) in OFFSETS.iter().enumerate() {
                let qi = (pi as isize + DELTAS[d]) as usize;
                let q_packed = slot.light_at(qi);
                let ql = if sky { q_packed >> 4 } else { q_packed & 15 };
                // `dampening.max(1) >= 1`, so `next <= l - 1`: a neighbour already
                // at `l - 1` or higher can never improve without reading its block.
                if ql + 1 >= l {
                    continue;
                }
                let to = slot.section.get(qi);
                let next = l.saturating_sub(tables.cells[to as usize].dampening.max(1));
                if next > ql && !tables.blocked(from as usize, to as usize, d) {
                    slot.set_level_at(qi, sky, next);
                    increase.push_back((p.0 + ox, p.1 + oy, p.2 + oz));
                }
            }
            continue;
        }
        for (d, &(ox, oy, oz)) in OFFSETS.iter().enumerate() {
            let q = (p.0 + ox, p.1 + oy, p.2 + oz);
            let Some(q_slot_idx) = world.slot(q.0, q.1, q.2) else {
                continue;
            };
            let qi = index(q.0, q.1, q.2);
            let slot = &mut world.slots[q_slot_idx];
            let q_packed = slot.light_at(qi);
            let ql = if sky { q_packed >> 4 } else { q_packed & 15 };
            if ql + 1 >= l {
                continue;
            }
            let to = slot.section.get(qi);
            let next = l.saturating_sub(tables.cells[to as usize].dampening.max(1));
            if next > ql && !tables.blocked(from as usize, to as usize, d) {
                slot.set_level_at(qi, sky, next);
                increase.push_back(q);
            }
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
#[cfg_attr(not(test), allow(dead_code, unused_imports))]
pub mod tests {
    use super::*;
    use crate::chunk::{HEIGHT, MIN_Y, SECTIONS};

    #[cfg(test)]
    #[test]
    fn changed_cells_dirty_only_the_sections_within_a_block() {
        let dirty = |cells: &[(usize, usize, usize)]| {
            let a = [0u8; 4096];
            let mut b = a;
            for &(x, y, z) in cells {
                b[y << 8 | z << 4 | x] = 1;
            }
            let mut changes = LightChanges::default();
            changes.add((0, 5, 0), LightChanges::classes_differing(&a, &b));
            let mut out = Vec::new();
            changes.dirty_sections(|p| out.push(p));
            out.sort_unstable();
            out
        };
        assert_eq!(dirty(&[]), Vec::<Pos>::new());
        assert_eq!(dirty(&[(5, 5, 5), (9, 1, 14)]), vec![(0, 5, 0)]);
        assert_eq!(dirty(&[(0, 5, 5)]), vec![(-1, 5, 0), (0, 5, 0)]);
        assert_eq!(
            dirty(&[(15, 15, 5)]),
            vec![(0, 5, 0), (0, 6, 0), (1, 5, 0), (1, 6, 0)]
        );
        assert_eq!(dirty(&[(0, 0, 0)]).len(), 8);
    }

    pub const AIR: u32 = 0;
    const STONE: u32 = 1;
    pub const TORCH: u32 = 2;
    const SLAB: u32 = 3;
    /// Air, stone, torch and a bottom slab (full bottom face, half sides,
    /// empty top), with a third face shape for the half sides.
    pub fn tables() -> LightTables {
        let cell = |dampening, emission, faces: [u16; 6]| Cell {
            dampening,
            emission,
            dynamic: false,
            shaped: faces.iter().any(|f| *f != EMPTY),
            faces,
        };
        LightTables::from_parts(
            vec![
                cell(0, 0, [EMPTY; 6]),
                cell(15, 0, [FULL; 6]),
                cell(0, 14, [EMPTY; 6]),
                cell(0, 0, [FULL, EMPTY, 2, 2, 2, 2]),
            ],
            // empty, full, half: only pairs with a full face cover the square.
            vec![false, true, false, true, true, true, false, true, false],
            3,
        )
    }
    pub fn world(edit: impl Fn(&mut Chunk)) -> FxHashMap<(i32, i32), Arc<Chunk>> {
        world_of(crate::chunk::ColumnLayout::VANILLA, edit)
    }
    /// Lit chunks around (0, 0) of `layout`, stone up to y 0.
    fn world_of(
        layout: crate::chunk::ColumnLayout,
        edit: impl Fn(&mut Chunk),
    ) -> FxHashMap<(i32, i32), Arc<Chunk>> {
        lit_world(layout, &tables(), edit)
    }
    /// `world_of`, lit with `tables`.
    fn lit_world(
        layout: crate::chunk::ColumnLayout,
        tables: &LightTables,
        edit: impl Fn(&mut Chunk),
    ) -> FxHashMap<(i32, i32), Arc<Chunk>> {
        let mut chunks = FxHashMap::default(); // LOOKUP
        for z in -1..=1 {
            for x in -1..=1 {
                let mut c = Chunk::with_layout(x, z, layout);
                for y in layout.min_y()..0 {
                    for i in 0..256 {
                        c.set(i & 15, y, i >> 4, STONE);
                    }
                }
                if (x, z) == (0, 0) {
                    edit(&mut c);
                }
                chunks.insert((x, z), c);
            }
        }
        let lit: Vec<_> = chunks
            .keys()
            .map(|&(x, z)| {
                let region: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
                    std::array::from_fn(|dx| chunks.get(&(x + dx as i32 - 1, z + dz as i32 - 1)))
                });
                let mut c = chunks[&(x, z)].clone();
                apply_lighting(&mut c, light_chunk(&region, tables, true));
                c.lit = true;
                ((x, z), Arc::new(c))
            })
            .collect();
        lit.into_iter().collect()
    }
    fn sky(world: &FxHashMap<(i32, i32), Arc<Chunk>>, x: i32, y: i32, z: i32) -> u8 {
        world[&(x >> 4, z >> 4)].light(x & 15, y, z & 15) >> 4
    }
    fn block(world: &FxHashMap<(i32, i32), Arc<Chunk>>, x: i32, y: i32, z: i32) -> u8 {
        world[&(x >> 4, z >> 4)].light(x & 15, y, z & 15) & 15
    }

    const LAMP: u32 = 4;
    /// `tables()` and a lamp that emits 4 and lets light through, as a content block
    /// declaring `light: 4`, `occludes: false` and `dynamic_light: true`.
    fn lamp_tables() -> LightTables {
        let mut cells = tables().cells;
        cells.push(Cell {
            dampening: 0,
            emission: 4,
            dynamic: true,
            shaped: false,
            faces: [EMPTY; 6],
        });
        let occludes = vec![false, true, false, true, true, true, false, true, false];
        LightTables::from_parts(cells, occludes, 3)
    }
    /// A lamp at (8, 0, 8) lit by its chunk's light job, with a part's answer stored for it.
    fn lamp_world(tables: &LightTables, answer: Option<u8>) -> FxHashMap<(i32, i32), Arc<Chunk>> {
        lit_world(crate::chunk::ColumnLayout::VANILLA, tables, |c| {
            c.set(8, 0, 8, LAMP);
            if let Some(answer) = answer {
                let cell = c.dynamic_cell(8, 0, 8).unwrap();
                c.dynamic_emission.insert(cell, answer);
            }
        })
    }
    /// Sets a block of the centre chunk and relights it, as an edit is.
    fn edit(w: &mut FxHashMap<(i32, i32), Arc<Chunk>>, tables: &LightTables, p: Pos, state: u32) {
        Arc::make_mut(w.get_mut(&(0, 0)).unwrap()).set(p.0, p.1, p.2, state);
        let mut changed = LightChanges::default();
        relight(w, tables, true, &[p], false, &mut changed);
    }

    /// A `dynamic_light` cell emits its chunk's stored answer when its chunk is lit, and its
    /// state's own light without one.
    #[cfg(test)]
    #[test]
    fn a_light_job_seeds_dynamic_cells_from_their_answers() {
        let tables = lamp_tables();
        let w = lamp_world(&tables, Some(12));
        assert_eq!(block(&w, 8, 0, 8), 12);
        assert_eq!(block(&w, 9, 0, 8), 11);
        assert_eq!(block(&w, 11, 0, 8), 9);
        let w = lamp_world(&tables, None);
        assert_eq!(block(&w, 8, 0, 8), 4);
        assert_eq!(block(&w, 11, 0, 8), 1);
    }

    /// The relight of an edit takes a `dynamic_light` cell's stored answer, as the cell is
    /// placed and as its source again once brighter light around it goes, and ends where the
    /// full light of the same blocks does.
    #[cfg(test)]
    #[test]
    fn relights_seed_dynamic_cells_from_their_answers() {
        let tables = lamp_tables();
        assert!(
            tables.differs(LAMP, LAMP),
            "a dynamic state set again relights"
        );
        assert!(!tables.differs(STONE, STONE));
        let mut w = lit_world(crate::chunk::ColumnLayout::VANILLA, &tables, |_| {});
        // The lamp placed and its part's answer stored, as the game stores it before the relight.
        let centre = Arc::make_mut(w.get_mut(&(0, 0)).unwrap());
        centre.set(8, 0, 8, LAMP);
        let lamp = centre.dynamic_cell(8, 0, 8).unwrap();
        centre.dynamic_emission.insert(lamp, 12);
        let mut changed = LightChanges::default();
        relight(&mut w, &tables, true, &[(8, 0, 8)], false, &mut changed);
        assert_eq!((block(&w, 8, 0, 8), block(&w, 11, 0, 8)), (12, 9));
        // A torch (14) above it outshines it; broken, the lamp's cell is cleared and lit again
        // from its answer, not from the state's 4.
        edit(&mut w, &tables, (8, 1, 8), TORCH);
        assert_eq!((block(&w, 8, 0, 8), block(&w, 11, 0, 8)), (13, 10));
        edit(&mut w, &tables, (8, 1, 8), AIR);
        assert_eq!((block(&w, 8, 0, 8), block(&w, 11, 0, 8)), (12, 9));
        let region: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
            std::array::from_fn(|dx| w.get(&(dx as i32 - 1, dz as i32 - 1)).map(|c| &**c))
        });
        for (si, s) in light_chunk(&region, &tables, true).iter().enumerate() {
            for i in 0..4096 {
                assert_eq!(
                    s.get(i),
                    w[&(0, 0)].sections[si].light(i),
                    "section {si} index {i}"
                );
            }
        }
        // Another state in the cell drops the answer, which was the lamp's.
        edit(&mut w, &tables, (8, 0, 8), AIR);
        edit(&mut w, &tables, (8, 0, 8), LAMP);
        assert!(w[&(0, 0)].dynamic_emission.is_empty());
        assert_eq!((block(&w, 8, 0, 8), block(&w, 11, 0, 8)), (4, 1));
    }

    /// The cells the game asks: those holding a `dynamic_light` state, with their answer's key
    /// and their world position, in a chunk away from the origin and below y 0.
    #[cfg(test)]
    #[test]
    fn dynamic_cells_name_the_lamps_of_a_chunk() {
        let tables = lamp_tables();
        let mut chunk = Chunk::empty(1, -1);
        assert!(!tables.holds_dynamic(&chunk));
        chunk.set(3, -60, 7, LAMP);
        chunk.set(4, -60, 7, STONE);
        assert!(tables.holds_dynamic(&chunk));
        assert!(!self::tables().holds_dynamic(&chunk), "no state is dynamic");
        let cell = chunk.dynamic_cell(3, -60, 7).unwrap();
        assert_eq!(cell, 4 << 8 | 7 << 4 | 3, "section 0, its y 4");
        assert_eq!(
            tables.dynamic_cells(&chunk, |_| true),
            [(cell, [19, -60, -9], LAMP)]
        );
        assert!(tables.dynamic_cells(&chunk, |s| s != 0).is_empty());
    }

    #[cfg(test)]
    #[test]
    fn torch_light_falls_off_by_one_per_block() {
        let w = world(|c| {
            c.set(8, 0, 8, TORCH);
        });
        assert_eq!(block(&w, 8, 0, 8), 14);
        assert_eq!(block(&w, 9, 0, 8), 13);
        assert_eq!(block(&w, 8, 3, 8), 11);
        assert_eq!(block(&w, 8, -1, 8), 0);
    }
    #[cfg(test)]
    #[test]
    fn bottom_slab_takes_sky_from_above_but_not_through_its_bottom() {
        // A slab roof over a closed stone room at y 0..2.
        let w = world(|c| {
            for x in 4..13 {
                for z in 4..13 {
                    c.set(x, 3, z, SLAB);
                    for y in 0..3 {
                        let wall = x == 4 || x == 12 || z == 4 || z == 12;
                        c.set(x, y, z, if wall { STONE } else { AIR });
                    }
                }
            }
        });
        assert_eq!(
            sky(&w, 8, 3, 8),
            15,
            "slab cell is lit through its open top"
        );
        // Without the shape test the room would be lit (slabs have no dampening).
        assert_eq!(sky(&w, 8, 2, 8), 0, "the full bottom face stops sky light");
    }
    /// #2786: (1, 0) is loaded but its own light job hasn't landed; (0, 0)
    /// was lit from the 3x3's blocks, its torch's light and the far torch's
    /// in (1, 0) both. Taking its torch away darkens everything the torch
    /// lit, the far torch's light at the border too, and `relight` cannot
    /// bring that back from a column it doesn't read. Columns like that are
    /// lit again whole; without it the border stays at 0 for good once
    /// (1, 0)'s light lands beside it.
    #[cfg(test)]
    #[test]
    fn an_edit_beside_a_column_not_lit_yet_lights_the_column_again() {
        let tables = tables();
        let mut w: FxHashMap<(i32, i32), Arc<Chunk>> = FxHashMap::default();
        for z in -1..=1 {
            for x in -1..=1 {
                let mut c = Chunk::empty(x, z);
                for y in MIN_Y..0 {
                    for i in 0..256 {
                        c.set(i & 15, y, i >> 4, STONE);
                    }
                }
                if (x, z) == (0, 0) {
                    c.set(14, 0, 8, TORCH);
                } else if (x, z) == (1, 0) {
                    c.set(6, 0, 8, TORCH);
                }
                w.insert((x, z), Arc::new(c));
            }
        }
        let light = |w: &FxHashMap<(i32, i32), Arc<Chunk>>, (x, z): (i32, i32)| {
            let region: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
                std::array::from_fn(|dx| {
                    w.get(&(x + dx as i32 - 1, z + dz as i32 - 1)).map(|c| &**c)
                })
            });
            light_chunk(&region, &tables, true)
        };
        let keys: Vec<_> = w.keys().copied().collect();
        for key in &keys {
            let lights = light(&w, *key);
            let c = Arc::make_mut(w.get_mut(key).unwrap());
            apply_lighting(c, lights);
            c.lit = *key != (1, 0);
        }
        // The far torch at x 22 gives 7 at x 15; (0, 0)'s own torch gives 13.
        assert_eq!(block(&w, 15, 0, 8), 13);

        Arc::make_mut(w.get_mut(&(0, 0)).unwrap()).set(14, 0, 8, AIR);
        let mut changed = LightChanges::default();
        relight(&mut w, &tables, true, &[(14, 0, 8)], false, &mut changed);
        let again = beside_unlit(&changed, |x, z| w.get(&(x, z)).is_some_and(|c| !c.lit));
        for &key in &again {
            let lights = light(&w, key);
            let c = Arc::make_mut(w.get_mut(&key).unwrap());
            apply_relighting(c, lights, &mut LightChanges::default());
        }
        // (1, 0)'s own job lands.
        let lights = light(&w, (1, 0));
        let c = Arc::make_mut(w.get_mut(&(1, 0)).unwrap());
        apply_lighting(c, lights);
        c.lit = true;
        assert_eq!(block(&w, 16, 0, 8), 8);
        assert_eq!(block(&w, 15, 0, 8), 7, "air beside 8 across the border");
        assert_eq!(block(&w, 14, 0, 8), 6);
        assert!(again.contains(&(0, 0)), "{again:?}");
    }
    #[cfg(test)]
    #[test]
    fn relight_keeps_unchanged_and_unlit_sections() {
        let mut w = world(|_| {});
        Arc::make_mut(w.get_mut(&(1, 0)).unwrap()).lit = false;
        let before = w.clone();
        let same = |w: &FxHashMap<(i32, i32), Arc<Chunk>>, key| {
            w[&key]
                .sections
                .iter()
                .zip(&before[&key].sections)
                .all(|(a, b)| Arc::ptr_eq(a, b))
        };
        // Cleared and lit back to the same values: nothing is stored.
        relight(
            &mut w,
            &tables(),
            true,
            &[(8, 5, 8)],
            false,
            &mut LightChanges::default(),
        );
        assert!(w.keys().all(|&key| same(&w, key)));
        // Light reaching an unlit chunk isn't written into it.
        Arc::make_mut(w.get_mut(&(0, 0)).unwrap()).set(15, 0, 8, TORCH);
        relight(
            &mut w,
            &tables(),
            true,
            &[(15, 0, 8)],
            false,
            &mut LightChanges::default(),
        );
        assert!(same(&w, (1, 0)));
        assert_eq!(block(&w, 14, 0, 8), 13);
    }
    /// Emitters placed in light at most as bright as theirs (flowing lava
    /// next to lava) only brighten: nothing they lit is darkened and lit
    /// again, and the result is the full relight's.
    #[cfg(test)]
    #[test]
    fn emitters_placed_in_their_own_light_only_brighten() {
        let mut w = world(|c| {
            c.set(8, 0, 8, TORCH);
        });
        let block = |w: &FxHashMap<(i32, i32), Arc<Chunk>>, p: Pos| {
            w[&(p.0 >> 4, p.2 >> 4)].light(p.0 & 15, p.1, p.2 & 15) & 15
        };
        for (x, y, z) in [(9, 0, 8), (10, 0, 8), (10, 1, 8), (11, 1, 9), (8, 0, 9)] {
            let around: Vec<Pos> = (-15..=15)
                .flat_map(|dx| {
                    (-3..=3).flat_map(move |dy| (-15..=15).map(move |dz| (x + dx, y + dy, z + dz)))
                })
                .collect();
            let before: Vec<u8> = around.iter().map(|&p| block(&w, p)).collect();
            Arc::make_mut(w.get_mut(&(0, 0)).unwrap()).set(x, y, z, TORCH);
            let mut changed = LightChanges::default();
            relight(&mut w, &tables(), true, &[(x, y, z)], false, &mut changed);
            for (&p, &was) in around.iter().zip(&before) {
                assert!(block(&w, p) >= was, "{p:?} darkened from {was}");
            }
        }
        // An emitter checked again with its block light unchanged changes
        // nothing, so no section is remeshed.
        let mut changed = LightChanges::default();
        relight(&mut w, &tables(), false, &[(8, 0, 8)], false, &mut changed);
        assert!(changed.is_empty());
        let region: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
            std::array::from_fn(|dx| w.get(&(dx as i32 - 1, dz as i32 - 1)).map(|c| &**c))
        });
        for (si, s) in light_chunk(&region, &tables(), true).iter().enumerate() {
            for i in 0..4096 {
                assert_eq!(
                    s.get(i),
                    w[&(0, 0)].sections[si].light(i),
                    "section {si} index {i}"
                );
            }
        }
    }
    #[cfg(test)]
    #[test]
    fn random_border_relights_match_full_relight() {
        // Edits around every border of chunk (0, 0), at the top and bottom of
        // the world, in batches; a held clone of the chunk must not change.
        let mut w = world(|_| {});
        let held = w[&(0, 0)].clone();
        let tables = tables();
        let mut rng = 0x9e37_79b9_u32;
        let mut next = |n: usize| {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            rng as usize % n
        };
        let xz = [-2, -1, 0, 1, 7, 14, 15, 16, 17];
        let ys = [
            MIN_Y,
            MIN_Y + 1,
            -2,
            -1,
            0,
            1,
            15,
            16,
            MIN_Y + HEIGHT - 2,
            MIN_Y + HEIGHT - 1,
        ];
        for _ in 0..60 {
            let positions: Vec<Pos> = (0..1 + next(6))
                .map(|_| (xz[next(xz.len())], ys[next(ys.len())], xz[next(xz.len())]))
                .collect();
            for &(x, y, z) in &positions {
                let state = [TORCH, SLAB, AIR, STONE][next(4)];
                Arc::make_mut(w.get_mut(&(x >> 4, z >> 4)).unwrap()).set(x & 15, y, z & 15, state);
            }
            relight(
                &mut w,
                &tables,
                true,
                &positions,
                false,
                &mut LightChanges::default(),
            );
        }
        // Every chunk, the outer ring lit as `world` lit it (no neighbours
        // past the 3x3).
        for (&(cx, cz), chunk) in &w {
            let region: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
                std::array::from_fn(|dx| {
                    w.get(&(cx + dx as i32 - 1, cz + dz as i32 - 1))
                        .map(|c| &**c)
                })
            });
            for (si, s) in light_chunk(&region, &tables, true).iter().enumerate() {
                for i in 0..4096 {
                    assert_eq!(
                        s.get(i),
                        chunk.sections[si].light(i),
                        "chunk {cx},{cz} section {si} index {i}"
                    );
                }
            }
        }
        let fresh = world(|_| {});
        // ORDER-FREE: sections are a Vec
        for (a, b) in held.sections.iter().zip(&fresh[&(0, 0)].sections) {
            assert!((0..4096).all(|i| a.light(i) == b.light(i)));
        }
    }
    #[cfg(test)]
    #[test]
    fn a_tall_column_is_lit_to_its_top() {
        let layout = crate::chunk::ColumnLayout::new(-64, 2096).unwrap();
        let mut chunk = Chunk::with_layout(0, 0, layout);
        for i in 0..256 {
            chunk.set(i & 15, 1600, i >> 4, STONE);
        }
        chunk.set(8, 1500, 8, TORCH);
        let region = [[None; 3], [None, Some(&chunk), None], [None; 3]];
        let lights = light_chunk(&region, &tables(), true);
        assert_eq!(lights.len(), 131);
        apply_lighting(&mut chunk, lights);
        assert_eq!(chunk.light(8, 1500, 8) & 15, 14);
        assert_eq!(chunk.light(8, 1501, 8) & 15, 13);
        assert_eq!(chunk.light(8, 1601, 8) >> 4, 15);
        assert_eq!(chunk.light(8, 1599, 8) >> 4, 0, "under the roof");
        assert_eq!(chunk.light(8, 2031, 8), 0xF0);
        // The empty sections above are one shared allocation.
        let top = chunk.sections.len() - 1;
        assert!(Arc::ptr_eq(&chunk.sections[top], &chunk.sections[top - 10]));
        let other = Chunk::with_layout(1, 0, layout);
        apply_lighting(&mut other.clone(), vec![Light::Uniform(0xF0); 131]);
        let mut lit = other.clone();
        apply_lighting(&mut lit, vec![Light::Uniform(0xF0); 131]);
        assert!(Arc::ptr_eq(&chunk.sections[top], &lit.sections[top]));
    }
    #[cfg(test)]
    #[test]
    #[ignore = "daily"]
    fn a_tall_column_relights_as_its_full_light_and_keys_its_sections() {
        let layout = crate::chunk::ColumnLayout::new(-64, 2096).unwrap();
        let mut w = world_of(layout, |c| {
            for i in 0..256 {
                c.set(i & 15, 1900, i >> 4, STONE);
            }
        });
        let edits = [
            ((8, 1800, 8), TORCH),
            ((8, 1900, 8), AIR),
            ((3, 2020, 3), TORCH),
        ];
        let mut changed = LightChanges::default();
        for ((x, y, z), state) in edits {
            Arc::make_mut(w.get_mut(&(0, 0)).unwrap()).set(x, y, z, state);
            relight(&mut w, &tables(), true, &[(x, y, z)], false, &mut changed);
        }
        let region: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
            std::array::from_fn(|dx| w.get(&(dx as i32 - 1, dz as i32 - 1)).map(|c| &**c))
        });
        let full = light_chunk(&region, &tables(), true);
        assert_eq!(full.len(), 131);
        for (si, s) in full.iter().enumerate() {
            for i in 0..4096 {
                assert_eq!(
                    s.get(i),
                    w[&(0, 0)].sections[si].light(i),
                    "section {si} index {i}"
                );
            }
        }
        // y 2020 is section 130 of the tall column, the top one.
        assert!(
            changed
                .sections()
                .any(|(x, sy, z)| (x, sy, z) == (0, 130, 0))
        );
        let mut dirty = Vec::new();
        changed.dirty_sections(|s| dirty.push(s.1));
        assert!(dirty.iter().all(|&sy| (0..131).contains(&sy)), "{dirty:?}");
    }
    #[cfg(test)]
    #[test]
    fn incremental_relight_matches_full_relight() {
        let mut w = world(|c| {
            c.set(8, 0, 8, TORCH);
        });
        let edits = [
            ((8, 0, 8), AIR),
            ((9, 1, 8), STONE),
            ((3, 2, 3), TORCH),
            ((8, 5, 8), SLAB),
            ((8, -1, 8), AIR),
        ];
        for ((x, y, z), state) in edits {
            Arc::make_mut(w.get_mut(&(0, 0)).unwrap()).set(x, y, z, state);
            relight(
                &mut w,
                &tables(),
                true,
                &[(x, y, z)],
                false,
                &mut LightChanges::default(),
            );
        }
        let region: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
            std::array::from_fn(|dx| w.get(&(dx as i32 - 1, dz as i32 - 1)).map(|c| &**c))
        });
        let full = light_chunk(&region, &tables(), true);
        for (si, s) in full.iter().enumerate() {
            for i in 0..4096 {
                assert_eq!(
                    s.get(i),
                    w[&(0, 0)].sections[si].light(i),
                    "section {si} index {i}"
                );
            }
        }
    }
    #[cfg(test)]
    #[test]
    fn lighting_result_preserves_current_edits_and_snapshots() {
        let mut current = Chunk::empty(0, 0);
        current.set(8, MIN_Y, 8, TORCH);
        let region = [[None; 3], [None, Some(&current), None], [None; 3]];
        let lights = light_chunk(&region, &tables(), true);
        let storage = |light: &Light| match light {
            Light::Full(data) => data.as_ptr(),
            Light::Sky(layer, _) | Light::Block(layer, _) => layer.as_ptr(),
            Light::Uniform(_) => panic!("torch light varies"),
        };
        let result_storage = storage(&lights[0]);
        let snapshot = current.clone();
        current.set(8, MIN_Y, 8, STONE);
        Arc::make_mut(&mut current.sections[0]).biomes.set(0, 3);
        let edited_snapshot = current.clone();
        apply_lighting(&mut current, lights);
        assert_eq!(
            result_storage,
            storage(&current.sections[0].light),
            "returned light storage moves without cloning"
        );
        current.lit = true;
        assert_eq!(current.get(8, MIN_Y, 8), STONE);
        assert_eq!(current.sections[0].biomes.get(0), 3);
        assert_eq!(snapshot.get(8, MIN_Y, 8), TORCH);
        assert_eq!(edited_snapshot.sections[0].light(index(8, MIN_Y, 8)), 0xF0);
        let mut world = FxHashMap::default(); // LOOKUP
        world.insert((0, 0), Arc::new(current));
        // Streaming replays edits made after the job snapshot with force=true.
        let mut changed = LightChanges::default();
        relight(
            &mut world,
            &tables(),
            true,
            &[(8, MIN_Y, 8)],
            true,
            &mut changed,
        );
        assert!(!changed.is_empty());
        let region = [[None; 3], [None, Some(&*world[&(0, 0)]), None], [None; 3]];
        let fresh = light_chunk(&region, &tables(), true);
        // ORDER-FREE: sections are a Vec
        for (section, light) in world[&(0, 0)].sections.iter().zip(fresh) {
            for i in 0..4096 {
                assert_eq!(section.light(i), light.get(i));
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn relighting_reports_exactly_the_changed_positions() {
        let mut chunk = Chunk::empty(1, -1);
        chunk.set(3, MIN_Y + 20, 5, TORCH);
        let lit = |c: &Chunk| {
            let region = [[None; 3], [None, Some(c), None], [None; 3]];
            light_chunk(&region, &tables(), true)
        };
        let light = lit(&chunk);
        apply_lighting(&mut chunk, light);
        let sections: Vec<_> = chunk.sections.iter().map(Arc::as_ptr).collect();
        // The same light again: nothing changes and no section is copied.
        let light = lit(&chunk);
        let mut changed = LightChanges::default();
        apply_relighting(&mut chunk, light, &mut changed);
        assert!(changed.is_empty());
        assert_eq!(
            sections,
            chunk.sections.iter().map(Arc::as_ptr).collect::<Vec<_>>()
        );
        let before = chunk.clone();
        chunk.set(3, MIN_Y + 20, 5, STONE);
        let light = lit(&chunk);
        apply_relighting(&mut chunk, light, &mut changed);
        let mut expected = LightChanges::default();
        // ORDER-FREE: sections are a Vec
        for (sy, (old, new)) in before.sections.iter().zip(&chunk.sections).enumerate() {
            for i in 0..4096 {
                if old.light(i) != new.light(i) {
                    let (x, y, z) = (i as i32 & 15, (i >> 8) as i32, (i >> 4) as i32 & 15);
                    expected.push((16 + x, MIN_Y + sy as i32 * 16 + y, -16 + z));
                }
            }
        }
        assert!(!expected.is_empty());
        assert_eq!(changed, expected);
        // Only the torch's section and the two it lights into are copied.
        let copied = sections
            .iter()
            .zip(&chunk.sections)
            .filter(|(old, new)| **old != Arc::as_ptr(new))
            .count();
        assert!(copied <= 3, "{copied} sections copied");
    }

    #[cfg(test)]
    #[test]
    fn changes_dirty_the_sections_within_a_block_of_each_cell() {
        // Cells inside sections, on each face and corner, at the bottom and
        // top of the world, on negative coordinates.
        let mut cells = Vec::new();
        for x in [-17, -16, -1, 0, 7, 15, 16, 31] {
            for y in [
                MIN_Y,
                MIN_Y + 15,
                MIN_Y + 16,
                70,
                79,
                80,
                MIN_Y + HEIGHT - 1,
            ] {
                for z in [-33, -32, 5, 15] {
                    cells.push((x, y, z));
                }
            }
        }
        for n in [1, 2, cells.len()] {
            for start in 0..cells.len().min(8) {
                let some: Vec<Pos> = cells.iter().copied().cycle().skip(start).take(n).collect();
                let mut changes = LightChanges::default();
                some.iter().for_each(|&c| changes.push(c));
                let mut dirty = std::collections::BTreeSet::new();
                changes.dirty_sections(|s| {
                    dirty.insert(s);
                });
                let mut expected = std::collections::BTreeSet::new();
                for &(x, y, z) in &some {
                    for (dx, dy, dz) in (-1..=1)
                        .flat_map(|a| (-1..=1).flat_map(move |b| (-1..=1).map(move |c| (a, b, c))))
                    {
                        let s = (y + dy - MIN_Y) >> 4;
                        if (0..SECTIONS as i32).contains(&s) {
                            expected.insert(((x + dx) >> 4, s, (z + dz) >> 4));
                        }
                    }
                }
                assert_eq!(dirty, expected, "{some:?}");
                let sections: std::collections::BTreeSet<_> = changes.sections().collect();
                let own: std::collections::BTreeSet<_> = some
                    .iter()
                    .map(|&(x, y, z)| (x >> 4, (y - MIN_Y) >> 4, z >> 4))
                    .collect();
                assert_eq!(sections, own);
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn stored_layers_fill_the_column_as_vanilla_reads_them() {
        // Section 10's sky layer is 7 on its bottom row and 3 above; no
        // layers anywhere else; a block layer of 5 in section 2.
        let mut sky = vec![0x33u8; 2048];
        sky[..128].fill(0x77);
        let mut layers: Vec<(Option<Vec<u8>>, Option<Vec<u8>>)> = vec![(None, None); SECTIONS + 2];
        layers[11].0 = Some(sky);
        layers[3].1 = Some(vec![0x55; 2048]);
        let mut chunk = Chunk::empty(0, 0);
        light_from_layers(&mut chunk, &layers, true);
        let at = |c: &Chunk, si: usize, i: usize| c.sections[si].light(i);
        assert!(chunk.lit && chunk.light_loaded);
        assert!(
            matches!(chunk.sections[11].light, Light::Uniform(0xF0)),
            "above: open sky"
        );
        assert_eq!((at(&chunk, 10, 0), at(&chunk, 10, 4095)), (0x70, 0x30));
        // Below, each section repeats the bottom row of the stored one above.
        assert!(matches!(chunk.sections[9].light, Light::Uniform(0x70)));
        assert_eq!(at(&chunk, 2, 100), 0x75, "block light only where stored");
        assert!(matches!(chunk.sections[0].light, Light::Uniform(0x70)));

        // A light update replaces one kind of light in the sections it names.
        let mut update: Vec<(Option<Vec<u8>>, Option<Vec<u8>>)> = vec![(None, None); SECTIONS + 2];
        update[3].1 = Some(vec![0; 2048]);
        update[4].0 = Some(vec![0x77; 2048]);
        let changed = update_light_layers(&mut chunk, &update, true);
        assert_eq!(changed, vec![2]);
        assert!(matches!(chunk.sections[2].light, Light::Uniform(0x70)));

        // The padding sections one past the column keep the layers they were sent, and a light
        // update names them too (it reports the column section they touch when they change).
        let mut layers: Vec<(Option<Vec<u8>>, Option<Vec<u8>>)> = vec![(None, None); SECTIONS + 2];
        layers[SECTIONS + 1].0 = Some(vec![0x44; 2048]);
        layers[0].1 = Some(vec![0x22; 2048]);
        let mut chunk = Chunk::empty(0, 0);
        light_from_layers(&mut chunk, &layers, true);
        assert_eq!(chunk.light(0, MIN_Y + SECTIONS as i32 * 16, 0), 0x40);
        assert_eq!(chunk.light(0, MIN_Y - 1, 0), 0x42);
        layers[0].1 = Some(vec![0x66; 2048]);
        assert_eq!(update_light_layers(&mut chunk, &layers, true), vec![0]);
        assert_eq!(chunk.light(0, MIN_Y - 1, 0), 0x46);
    }

    #[cfg(test)]
    #[test]
    fn changing_a_bottom_sky_row_refreshes_the_layers_that_inherit_it() {
        let mut chunk = Chunk::empty(0, 0);
        let mut layers = vec![(None, None); SECTIONS + 2];
        layers[2].0 = Some(vec![0x22; 2048]);
        layers[4].1 = Some(vec![0x99; 2048]);
        layers[6].0 = Some(vec![0x33; 2048]);
        light_from_layers(&mut chunk, &layers, true);
        assert_eq!(chunk.light(0, MIN_Y + 3 * 16, 0), 0x39);

        let mut sky = vec![0x33; 2048];
        sky[..128].fill(0x74);
        let mut update = vec![(None, None); SECTIONS + 2];
        update[6].0 = Some(sky);
        assert_eq!(update_light_layers(&mut chunk, &update, true), [2, 3, 4, 5]);
        assert_eq!(chunk.light(0, MIN_Y + 3 * 16 + 15, 0), 0x49);
        assert_eq!(chunk.light(1, MIN_Y + 3 * 16 + 15, 0), 0x79);
        assert_eq!(chunk.light(0, MIN_Y, 0), 0x20);
        assert_eq!(chunk.stored_light_layers(4), Some([false, true]));
    }

    #[cfg(test)]
    #[test]
    fn block_only_upper_pad_has_no_sky_in_a_no_sky_level() {
        let mut chunk = Chunk::empty(0, 0);
        let mut layers = vec![(None, None); SECTIONS + 2];
        light_from_layers::<Vec<u8>>(&mut chunk, &layers, false);
        layers[SECTIONS + 1].1 = Some(vec![0x66; 2048]);
        assert_eq!(
            update_light_layers(&mut chunk, &layers, false),
            [SECTIONS - 1]
        );
        assert_eq!(chunk.light(0, chunk.max_y(), 0), 6);
        assert_eq!(chunk.light(0, chunk.max_y() + 16, 0), 0);
        assert_eq!(chunk.stored_light_layers(SECTIONS + 1), Some([false, true]));
    }

    #[cfg(test)]
    #[test]
    fn a_computed_block_layer_replaces_an_omitted_one_without_storing_inherited_sky() {
        let mut chunk = Chunk::empty(0, 0);
        light_from_layers::<&[u8]>(&mut chunk, &[], true);
        let mut lights = vec![Light::Uniform(0xF0); SECTIONS];
        lights[0] = Light::Uniform(0xF4);
        apply_relighting(&mut chunk, lights, &mut LightChanges::default());
        assert_eq!(chunk.stored_light_layers(1), Some([false, true]));
        assert_eq!(chunk.light(0, MIN_Y, 0), 0xF4);
    }

    #[cfg(test)]
    #[test]
    fn computed_sky_refreshes_inherited_light_without_storing_it() {
        for incremental in [false, true] {
            let mut chunk = Chunk::empty(0, 0);
            let mut layers = vec![(None, None); SECTIONS + 2];
            layers[3].0 = Some(vec![0x33; 2048]);
            layers[0].1 = Some(vec![0x55; 2048]);
            light_from_layers(&mut chunk, &layers, true);
            assert_eq!(chunk.light(15, MIN_Y - 1, 0), 0x35);

            let mut changed = LightChanges::default();
            changed.keyed(chunk.layout());
            if incremental {
                let mut columns = crate::chunk_map::ChunkMap::default();
                columns.insert((0, 0), Arc::new(chunk));
                let mut region = Region::new(&mut columns);
                region.update_light(15, MIN_Y + 32, 0, |_| 0x70);
                // Visit the lower section later, with a block-only change based on the
                // pre-relight sky. Publishing it must not turn that old sky into storage.
                region.update_light(4, MIN_Y, 4, |_| 0x36);
                region.finish(&mut changed);
                chunk = Arc::unwrap_or_clone(columns.remove(&(0, 0)).unwrap());
            } else {
                let mut lights: Vec<_> = chunk.sections.iter().map(|s| s.light.clone()).collect();
                let mut upper = lights[2].to_array();
                upper[index(15, MIN_Y + 32, 0)] = 0x70;
                lights[2] = Light::packed(upper);
                let mut lower = lights[0].to_array();
                lower[index(4, MIN_Y, 4)] = 0x36;
                lights[0] = Light::packed(lower);
                apply_relighting(&mut chunk, lights, &mut changed);
            }

            assert_eq!(chunk.light(15, MIN_Y - 1, 0), 0x75);
            assert_eq!(chunk.light(14, MIN_Y - 1, 0), 0x35);
            assert_eq!(chunk.light(15, MIN_Y - 17, 0), 0x70);
            assert_eq!(chunk.light(15, MIN_Y, 0), 0x70);
            assert_eq!(chunk.light(4, MIN_Y, 4), 0x36);
            assert_eq!(chunk.stored_light_layers(0), Some([false, true]));
            assert_eq!(chunk.stored_light_layers(1), Some([false, true]));
            let mut dirtied_boundary_neighbour = false;
            changed.dirty_sections(|section| dirtied_boundary_neighbour |= section == (1, 0, 0));
            assert!(dirtied_boundary_neighbour);
        }
    }

    #[cfg(test)]
    #[test]
    fn a_mixed_air_section_does_not_create_a_dark_border() {
        use crate::world::World;
        let mut tables = tables();
        tables.air_states = vec![true, true, true, false];
        let mut chunk = Chunk::empty(0, 0);
        chunk.set(0, 0, 0, 1); // cave air
        chunk.set(1, 0, 0, 2); // void air, alongside ordinary air
        let mut world = World::new(BlockStateId(0), 0);
        tables.publish_section_status(&mut chunk, world.shape);
        world.install_light_column(chunk);
        assert_eq!(world.light(16, 0, 0), 0xF0);

        Arc::make_mut(world.chunks.get_mut(&(0, 0)).unwrap()).set(0, 0, 0, 3);
        assert_eq!(
            world.light(16, 0, 0),
            0xF0,
            "unpublished blocks do not change light"
        );
        let mut chunk = (*world.chunks[&(0, 0)]).clone();
        tables.publish_section_status(&mut chunk, world.shape);
        world.install_light_column(chunk);
        assert_eq!(world.light(16, 0, 0), 0);
    }

    #[cfg(test)]
    #[test]
    fn empty_chunk_missing_neighbours_and_no_sky() {
        let mut chunk = Chunk::empty(0, 0);
        for sky in [false, true] {
            let region = [[None; 3], [None, Some(&chunk), None], [None; 3]];
            let lights = light_chunk(&region, &tables(), sky);
            assert_eq!(lights.len(), SECTIONS);
            assert!(
                lights
                    .iter()
                    .all(|v| matches!(v, Light::Uniform(n) if *n == if sky { 0xF0 } else { 0 }))
            );
            apply_lighting(&mut chunk, lights);
            // Uniform sections are one shared allocation (`share_uniform`).
            let first = &chunk.sections[0];
            assert!(chunk.sections.iter().all(|s| Arc::ptr_eq(s, first)));
        }
    }

    // Original main's worker packaging and streaming application. Kept here
    // so the benchmark compares the real former copy/compaction work.
    fn baseline_pack(
        center: &Chunk,
        h: usize,
        sky: &[u8],
        block: &[u8],
    ) -> Vec<Arc<crate::chunk::Section>> {
        let at = |x: usize, y: usize, z: usize| (y * W + z) * W + x;
        let mut sections = Vec::with_capacity(SECTIONS);
        // ORDER-FREE: chunk.sections is a Vec
        for (si, section) in center.sections.iter().enumerate() {
            let mut out = (**section).clone();
            if si * 16 >= h {
                out.light = Light::Uniform(0xF0);
            } else {
                let mut data = Box::new([0u8; 4096]);
                for ly in 0..16 {
                    let y = si * 16 + ly;
                    if y >= h {
                        for i in 0..256 {
                            data[ly << 8 | i] = 0xF0;
                        }
                        continue;
                    }
                    for lz in 0..16 {
                        for lx in 0..16 {
                            let p = at(16 + lx, y, 16 + lz);
                            data[index(lx as i32, ly as i32, lz as i32)] = sky[p] << 4 | block[p];
                        }
                    }
                }
                out.light = Light::Full(data);
            }
            out.compact();
            sections.push(Arc::new(out));
        }
        sections
    }
    fn baseline_apply(chunk: &mut Chunk, sections: Vec<Arc<crate::chunk::Section>>) {
        // ORDER-FREE: chunk.sections is a Vec
        for (target, lit) in chunk.sections.iter_mut().zip(sections) {
            let mut section = (**target).clone();
            section.light = lit.light.clone();
            *target = Arc::new(section);
        }
    }

    #[cfg(test)]
    #[test]
    #[ignore = "microbenchmark; run with --ignored --nocapture"]
    fn benchmark_worker_light_results() {
        use std::{hint::black_box, time::Instant};
        let mut fixture = Chunk::empty(0, 0);
        // ORDER-FREE: sections are a Vec
        for (si, s) in fixture.sections.iter_mut().enumerate() {
            let section = Arc::make_mut(s);
            for i in 0..4096 {
                section.set(i, ((i + si) % 16) as u32);
            }
            for i in 0..64 {
                section.biomes.set(i, (i % 4) as u32);
            }
            section.light = Light::Full(Box::new([0x87; 4096]));
        }
        let h = HEIGHT as usize;
        let sky: Vec<_> = (0..W * W * h).map(|i| (i % 16) as u8).collect();
        let block: Vec<_> = (0..W * W * h).map(|i| ((i / 16) % 16) as u8).collect();
        let mut old = fixture.clone();
        let mut new = fixture.clone();
        baseline_apply(&mut old, baseline_pack(&fixture, h, &sky, &block));
        apply_lighting(&mut new, pack_lighting(SECTIONS, h, &sky, &block, true));
        // ORDER-FREE: sections are a Vec
        for (a, b) in old.sections.iter().zip(&new.sections) {
            for i in 0..4096 {
                assert_eq!(a.light(i), b.light(i));
                assert_eq!(a.get(i), b.get(i));
            }
            for i in 0..64 {
                assert_eq!(a.biomes.get(i), b.biomes.get(i));
            }
        }
        for shared in [false, true] {
            let mut times = [Vec::new(), Vec::new()];
            for round in 0..11 {
                for optimized in [round % 2 == 0, round % 2 != 0] {
                    let mut current = fixture.clone();
                    let held = shared.then(|| current.clone());
                    // Warm up and detach for the uniquely-owned scenario.
                    apply_lighting(&mut current, pack_lighting(SECTIONS, h, &sky, &block, true));
                    let started = Instant::now();
                    for _ in 0..500 {
                        let retained = shared.then(|| current.clone());
                        if optimized {
                            apply_lighting(
                                black_box(&mut current),
                                pack_lighting(
                                    SECTIONS,
                                    h,
                                    black_box(&sky),
                                    black_box(&block),
                                    true,
                                ),
                            );
                        } else {
                            baseline_apply(
                                black_box(&mut current),
                                baseline_pack(
                                    black_box(&fixture),
                                    h,
                                    black_box(&sky),
                                    black_box(&block),
                                ),
                            );
                        }
                        black_box(retained);
                        black_box(&current);
                    }
                    if round > 0 {
                        times[usize::from(optimized)]
                            .push(started.elapsed().as_secs_f64() * 1e6 / 500.0);
                    }
                    black_box(held);
                }
            }
            for values in &mut times {
                values.sort_by(f64::total_cmp);
            }
            println!(
                "pack+apply shared={shared}: baseline {:.3} us optimized {:.3} us speedup {:.2}x",
                times[0][5],
                times[1][5],
                times[0][5] / times[1][5]
            );
        }
        let payload: usize = fixture.sections.iter().map(|s| s.heap_bytes()).sum();
        println!(
            "fixture heap payload {payload} bytes; old worker clones it plus 24 section Arcs; old application clones current payload and 98304 returned light bytes. New worker clones zero section payload; new application clones current payload only when shared."
        );
    }
    /// Relight cost for torches placed and removed near chunk borders with
    /// slabs flickering around them (fluids next to lava, in the game).
    /// `cargo test --profile fast -p sunrise-client relight_bench -- --ignored --nocapture`
    #[cfg(test)]
    #[test]
    #[ignore]
    fn relight_bench() {
        let mut w = world(|_| {});
        let t = tables();
        let mut rng = 0x2545_f491_u32;
        let mut next = |n: i32| {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            (rng % n as u32) as i32
        };
        let start = std::time::Instant::now();
        let mut changed = LightChanges::default();
        for round in 0..400 {
            let state = [TORCH, SLAB, AIR][round % 3];
            let positions: Vec<Pos> = (0..32)
                .map(|_| (next(32) - 8, next(12), next(32) - 8))
                .collect();
            for &(x, y, z) in &positions {
                Arc::make_mut(w.get_mut(&(x >> 4, z >> 4)).unwrap()).set(x & 15, y, z & 15, state);
            }
            relight(&mut w, &t, true, &positions, false, &mut changed);
        }
        println!(
            "relight_bench (large batch: 400 rounds x 32 blocks): {:?}",
            start.elapsed()
        );
    }

    #[cfg(test)]
    #[test]
    #[ignore]
    fn relight_single_block_bench() {
        let mut w = world(|_| {});
        let t = tables();
        let mut rng = 0x2545_f491_u32;
        let mut next = |n: i32| {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            (rng % n as u32) as i32
        };
        let start = std::time::Instant::now();
        let mut changed = LightChanges::default();
        for round in 0..2000 {
            let state = [TORCH, SLAB, AIR][round % 3];
            let pos = (next(32) - 8, next(12), next(32) - 8);
            Arc::make_mut(w.get_mut(&(pos.0 >> 4, pos.2 >> 4)).unwrap()).set(
                pos.0 & 15,
                pos.1,
                pos.2 & 15,
                state,
            );
            relight(&mut w, &t, true, &[pos], false, &mut changed);
        }
        println!(
            "relight_single_block_bench (single block: 2000 rounds): {:?}",
            start.elapsed()
        );
    }

    /// Exact pre-PHOTON-SWAR (`4198d23ea51`) `light_chunk_with_scratch` retained under `#[cfg(test)]`
    /// for interleaved same-machine BEFORE vs AFTER benchmarking and parity validation.
    #[cfg(test)]
    struct BaselineScratch {
        states: Vec<u16>,
        sky: Vec<u8>,
        block: Vec<u8>,
        queue: Vec<u32>,
        sky_queue: Vec<u32>,
        present: Vec<bool>,
        lowest: Vec<i32>,
        stage: Box<[u16; 4096]>,
        stage32: Box<[u32; 4096]>,
        info: Vec<u32>,
        packed: Vec<u16>,
    }

    #[cfg(test)]
    impl BaselineScratch {
        fn new() -> Self {
            Self {
                states: Vec::new(),
                sky: Vec::new(),
                block: Vec::new(),
                queue: Vec::new(),
                sky_queue: Vec::new(),
                present: vec![false; W * W],
                lowest: vec![0; W * W],
                stage: Box::new([0u16; 4096]),
                stage32: Box::new([0u32; 4096]),
                info: Vec::new(),
                packed: Vec::new(),
            }
        }
        fn heap_bytes(&self) -> usize {
            self.states.capacity() * size_of::<u16>()
                + self.sky.capacity()
                + self.block.capacity()
                + self.queue.capacity() * size_of::<u32>()
                + self.sky_queue.capacity() * size_of::<u32>()
                + self.present.capacity()
                + self.lowest.capacity() * size_of::<i32>()
                + size_of::<[u16; 4096]>()
                + size_of::<[u32; 4096]>()
                + self.info.capacity() * size_of::<u32>()
                + self.packed.capacity() * size_of::<u16>()
        }
    }

    #[cfg(test)]
    fn baseline_light_chunk_with_scratch(
        region: &[[Option<&Chunk>; 3]; 3],
        tables: &LightTables,
        sky_light: bool,
        scratch: &mut BaselineScratch,
    ) -> Vec<Light> {
        let sections = region[1][1].expect("centre chunk").sections.len();
        let mut top_section = 0;
        for chunk in region.iter().flatten().flatten() {
            // ORDER-FREE: sections are a Vec
            for (i, s) in chunk.sections.iter().enumerate().rev() {
                if !s.is_uniform(0) {
                    top_section = top_section.max(i + 1);
                    break;
                }
            }
        }
        let h = ((top_section + 1) * 16).min(sections * 16);
        let total = W * W * h;
        scratch.states.resize(total, 0);
        scratch.states.fill(0);
        scratch.sky.resize(total, 0);
        scratch.sky.fill(0);
        scratch.block.resize(total, 0);
        scratch.block.fill(0);
        scratch.queue.clear();
        scratch.sky_queue.clear();

        let states = &mut scratch.states[..total];
        let sky = &mut scratch.sky[..total];
        let block = &mut scratch.block[..total];
        let queue = &mut scratch.queue;
        let sky_queue = &mut scratch.sky_queue;

        for (dz, row) in region.iter().enumerate() {
            let z_base = dz * 16;
            for (dx, chunk) in row.iter().enumerate() {
                let Some(chunk) = chunk else { continue };
                let x_base = dx * 16;
                // ORDER-FREE: sections are a Vec
                for (si, section) in chunk.sections.iter().enumerate().take(top_section) {
                    if section.is_uniform(0) {
                        continue;
                    }
                    let y_base = si * 16;
                    if section.blocks.bits() == 0 {
                        let info = tables.info[section.blocks.get(0) as usize];
                        for ly in 0..16 {
                            let mut p = (y_base + ly) * (W * W) + z_base * W + x_base;
                            for lz in 0..16 {
                                states[p..p + 16].fill(info as u16);
                                if info > 0xFFFF {
                                    for x in 0..16 {
                                        let i = (ly << 8) | (lz << 4) | x;
                                        block[p + x] =
                                            cell_emission(&chunk.dynamic_emission, si, info, i);
                                        queue.push((p + x) as u32);
                                    }
                                }
                                p += W;
                            }
                        }
                        continue;
                    }
                    let (info, packed, emits) = match section.blocks.palette() {
                        Some(list) => {
                            scratch.info.clear();
                            scratch
                                .info
                                .extend(list.iter().map(|&id| tables.info[id as usize]));
                            scratch.packed.clear();
                            scratch
                                .packed
                                .extend(scratch.info.iter().map(|&i| i as u16));
                            let emits = scratch.info.iter().any(|&i| i > 0xFFFF);
                            (&scratch.info[..], &scratch.packed[..], emits)
                        }
                        None => (&tables.info[..], &tables.packed[..], true),
                    };
                    if emits {
                        section
                            .blocks
                            .unpack_ids_mapped(&mut scratch.stage32[..], info);
                        for ly in 0..16 {
                            let mut p = (y_base + ly) * (W * W) + z_base * W + x_base;
                            for lz in 0..16 {
                                let i = (ly << 8) | (lz << 4);
                                for x in 0..16 {
                                    let info = scratch.stage32[i + x];
                                    states[p + x] = info as u16;
                                    if info > 0xFFFF {
                                        block[p + x] =
                                            cell_emission(&chunk.dynamic_emission, si, info, i + x);
                                        queue.push((p + x) as u32);
                                    }
                                }
                                p += W;
                            }
                        }
                    } else {
                        section
                            .blocks
                            .unpack_ids_mapped(&mut scratch.stage[..], packed);
                        for ly in 0..16 {
                            let mut p = (y_base + ly) * (W * W) + z_base * W + x_base;
                            let (rows, _) =
                                scratch.stage[(ly << 8)..(ly << 8) + 256].as_chunks::<16>();
                            for row in rows {
                                states[p..p + 16].copy_from_slice(row);
                                p += W;
                            }
                        }
                    }
                }
            }
        }

        scratch.present.resize(W * W, false);
        for z in 0..W {
            for x in 0..W {
                scratch.present[z * W + x] = region[z / 16][x / 16].is_some();
            }
        }
        let present = &scratch.present[..W * W];
        scratch.lowest.resize(W * W, h as i32);
        let lowest = &mut scratch.lowest[..W * W];

        for z in 0..W {
            for x in 0..W {
                let col = z * W + x;
                if !present[col] || !sky_light {
                    lowest[col] = h as i32;
                    continue;
                }
                let mut y = h as i32 - 1;
                let mut p = (h - 1) * (W * W) + col;
                sky[p] = 15;
                while y > 0 {
                    let next_p = p - (W * W);
                    if tables.packed_edge_occluded(states[p], states[next_p]) {
                        break;
                    }
                    y -= 1;
                    p = next_p;
                    sky[p] = 15;
                }
                lowest[col] = y;
            }
        }

        if sky_light {
            for z in 0..W {
                for x in 0..W {
                    let col = z * W + x;
                    if !present[col] {
                        continue;
                    }
                    let own = lowest[col];
                    let mut deepest = own;
                    for (nx, nz) in [
                        (x.wrapping_sub(1), z),
                        (x + 1, z),
                        (x, z.wrapping_sub(1)),
                        (x, z + 1),
                    ] {
                        if nx < W && nz < W && present[nz * W + nx] {
                            deepest = deepest.max(lowest[nz * W + nx]);
                        }
                    }
                    let from = own.max(0) as usize;
                    let to = (deepest as usize).min(h.saturating_sub(1));
                    if from <= to {
                        let mut p = from * (W * W) + col;
                        for _ in from..=to {
                            if sky[p] == 15 {
                                sky_queue.push(p as u32);
                            }
                            p += W * W;
                        }
                    }
                }
            }
        }

        let block_masks = &tables.block_masks;
        let types = tables.types;
        let spread = |light: &mut [u8], queue: &mut Vec<u32>| {
            let mut head = 0;
            while head < queue.len() {
                let p = queue[head] as usize;
                head += 1;
                let level = light[p];
                if level <= 1 {
                    continue;
                }
                let min_threshold = level - 1;
                let y = p / (W * W);
                let col = p % (W * W);
                let z = col / W;
                let x = col % W;
                let from = states[p];
                let from_row = (from >> 4) as usize * types;
                macro_rules! step_neighbour {
                    ($d:expr, $q:expr) => {{
                        let q = $q;
                        if light[q] < min_threshold {
                            let to = states[q];
                            let damp = (to & 0xF).max(1) as u8;
                            if level > light[q] + damp {
                                if block_masks[from_row + (to >> 4) as usize] & (1 << $d) == 0 {
                                    light[q] = level - damp;
                                    queue.push(q as u32);
                                }
                            }
                        }
                    }};
                }
                if y > 0 {
                    step_neighbour!(0, p - W * W);
                }
                if y + 1 < h {
                    step_neighbour!(1, p + W * W);
                }
                if z > 0 && present[col - W] {
                    step_neighbour!(2, p - W);
                }
                if z + 1 < W && present[col + W] {
                    step_neighbour!(3, p + W);
                }
                if x > 0 && present[col - 1] {
                    step_neighbour!(4, p - 1);
                }
                if x + 1 < W && present[col + 1] {
                    step_neighbour!(5, p + 1);
                }
            }
        };
        spread(sky, sky_queue);
        spread(block, queue);
        pack_lighting(sections, h, sky, block, sky_light)
    }

    /// Default to `server_bench`'s seed. Keep generation and light verification
    /// outside the timed passes. Sliding the window exercises scratch reuse as
    /// the heights, palettes and distributions of emitters change between jobs.
    #[cfg(test)]
    fn benchmark_generated_terrain(root: &Path) {
        use crate::{assets::Assets, chunk::block_strategy};
        use std::{hint::black_box, time::Instant};
        use sunrise_core::{paletted::PalettedContainer, position::ChunkPos};
        use sunrise_world::{
            chunk::SectionColumnParts,
            worldgen::generator::{GeneratorData, OverworldGenerator},
        };
        let registry = Assets::load(root).unwrap().registry;
        let facts = BlockFacts::load(root, registry).unwrap();
        let tables = LightTables::load(root, registry, &facts).unwrap();
        let data = GeneratorData::load(&root.join("worldgen"), registry).unwrap();
        let seed = std::env::var("SUNRISE_LIGHT_BENCH_SEED")
            .map(|s| s.parse::<i64>().expect("invalid SUNRISE_LIGHT_BENCH_SEED"))
            .unwrap_or(12345);
        let generator = OverworldGenerator::new(data, seed).unwrap();
        let origin = generator.origin().unwrap();
        let mut worker = generator.worker();
        const WIDTH: usize = 12;
        let mut protos: Vec<_> = (0..WIDTH * WIDTH)
            .map(|i| {
                let pos = ChunkPos::new(
                    origin.x + (i % WIDTH) as i32 - (WIDTH / 2) as i32,
                    origin.z + (i / WIDTH) as i32 - (WIDTH / 2) as i32,
                );
                Some(worker.generate_proto(pos).unwrap())
            })
            .collect();
        // Decorate a one-column apron around all the measured neighbourhoods.
        let indices = |i: usize| -> [usize; 9] {
            std::array::from_fn(|j| i - WIDTH - 1 + (j / 3) * WIDTH + j % 3)
        };
        for z in 1..WIDTH - 1 {
            for x in 1..WIDTH - 1 {
                let cells = indices(z * WIDTH + x);
                let mut region = cells.map(|i| protos[i].take().unwrap());
                worker.decorate(&mut region).unwrap();
                for (i, proto) in cells.into_iter().zip(region) {
                    protos[i] = Some(proto);
                }
            }
        }
        let chunks: Vec<_> = protos
            .into_iter()
            .flatten()
            .map(|mut proto| {
                let pos = proto.position();
                let mut chunk = Chunk::with_layout(pos.x, pos.z, ColumnLayout::VANILLA);
                let min = chunk.min_y();
                // ORDER-FREE: chunk.sections is a Vec
                for (si, section) in chunk.sections.iter_mut().enumerate() {
                    let y = min + 16 * si as i32;
                    let blocks = match proto.terrain.take_section_column_parts(y).unwrap() {
                        SectionColumnParts::Uniform(0) => continue,
                        SectionColumnParts::Uniform(state) => {
                            PalettedContainer::new(block_strategy(), state)
                        }
                        SectionColumnParts::List {
                            palette,
                            bits,
                            words,
                        } => PalettedContainer::from_list_words(
                            block_strategy(),
                            palette,
                            bits,
                            words,
                        )
                        .unwrap(),
                        SectionColumnParts::Fallback => {
                            let mut values = [0; 4096];
                            assert!(proto.terrain.section_states(y, &mut values));
                            Section::from_blocks(&values)
                        }
                    };
                    Arc::make_mut(section).blocks = blocks;
                }
                chunk
            })
            .collect();
        let mut regions = Vec::new();
        for z in 2..WIDTH - 2 {
            for x in 2..WIDTH - 2 {
                let cells = indices(z * WIDTH + x);
                regions.push(std::array::from_fn(|dz| {
                    std::array::from_fn(|dx| Some(&chunks[cells[dz * 3 + dx]]))
                }));
            }
        }
        let mut old = BaselineScratch::new();
        let mut new = LightScratch::new();
        for region in &regions {
            assert_bit_exact_parity("generated", region, &tables, true, &mut old, &mut new);
        }
        let mut times = [[0.0; 12]; 2];
        for round in 0..times[0].len() {
            for current in [round % 2 == 0, round % 2 != 0] {
                let start = Instant::now();
                for region in &regions {
                    black_box(if current {
                        light_chunk_with_scratch(black_box(region), &tables, true, &mut new)
                    } else {
                        baseline_light_chunk_with_scratch(
                            black_box(region),
                            &tables,
                            true,
                            &mut old,
                        )
                    });
                }
                times[current as usize][round] =
                    start.elapsed().as_secs_f64() * 1e6 / regions.len() as f64;
            }
        }
        let [before, after] = times.map(|mut t| {
            t.sort_by(f64::total_cmp);
            let mid = t.len() / 2;
            (t[mid - 1] + t[mid]) / 2.0
        });
        println!(
            "Generated Overworld (seed {seed}, {} centres): baseline {before:.1} µs, branch {after:.1} µs per chunk",
            regions.len()
        );
    }

    #[cfg(test)]
    #[test]
    #[ignore = "benchmark"]
    fn benchmark_light_chunk() {
        if let Some(root) = std::env::var_os("SUNRISE_TEST_RESOURCES") {
            benchmark_generated_terrain(Path::new(&root));
        }
        use std::{hint::black_box, time::Instant};
        // Rich vanilla-like block palette:
        // 0: air, 1: stone (unshaped opaque), 2: dirt (unshaped opaque), 3: grass (unshaped opaque),
        // 4: water (damp 1), 5: leaves (damp 1), 6: torch (emit 14), 7: lava (emit 15, damp 0),
        // 8: glowstone (emit 15, damp 15), 9: bottom slab, 10: top slab, 11: north stair
        let cell = |dampening, emission, faces: [u16; 6]| Cell {
            dampening,
            emission,
            dynamic: false,
            shaped: faces.iter().any(|f| *f != EMPTY),
            faces,
        };
        let rich = LightTables::from_parts(
            vec![
                cell(0, 0, [EMPTY; 6]),
                cell(15, 0, [EMPTY; 6]),
                cell(15, 0, [EMPTY; 6]),
                cell(15, 0, [EMPTY; 6]),
                cell(1, 0, [EMPTY; 6]),
                cell(1, 0, [EMPTY; 6]),
                cell(0, 14, [EMPTY; 6]),
                cell(0, 15, [EMPTY; 6]),
                cell(15, 15, [EMPTY; 6]),
                cell(0, 0, [FULL, EMPTY, 2, 2, 2, 2]),
                cell(0, 0, [EMPTY, FULL, 3, 3, 3, 3]),
                cell(0, 0, [FULL, 2, FULL, 2, 2, 2]),
            ],
            // 0=empty, 1=full, 2=lower_half, 3=upper_half (2+3 occlude!)
            vec![
                false, true, false, false, // empty
                true, true, true, true, // full
                false, true, false, true, // lower_half
                false, true, true, false, // upper_half
            ],
            4,
        );
        let compact_chunk = |c: &mut Chunk| {
            for s in &mut c.sections {
                Arc::make_mut(s).compact();
            }
        };
        let layout = ColumnLayout::VANILLA;

        // Scenario 1: Original slab_roof_torches (using `tables()`).
        let t_orig = tables();
        let slab_chunks: Vec<Chunk> = (-1..=1)
            .flat_map(|cz| {
                (-1..=1).map(move |cx| {
                    let mut c = Chunk::with_layout(cx, cz, layout);
                    for y in layout.min_y()..64 {
                        for i in 0..256 {
                            c.set(i & 15, y, i >> 4, STONE);
                        }
                    }
                    for x in 2..14 {
                        for z in 2..14 {
                            c.set(x, 64, z, SLAB);
                        }
                    }
                    c.set(8, 65, 8, TORCH);
                    c.set(4, 30, 4, TORCH);
                    c
                })
            })
            .collect();

        // Scenario 2: Realistic Overworld surface (rolling hills y=62..78, compacted sections, no torches).
        let surface_chunks: Vec<Chunk> = (-1..=1)
            .flat_map(|cz| {
                (-1..=1).map(move |cx| {
                    let mut c = Chunk::with_layout(cx, cz, layout);
                    for lz in 0..16 {
                        for lx in 0..16 {
                            let wx = cx * 16 + lx;
                            let wz = cz * 16 + lz;
                            let h_y = 66 + ((wx * 3 + wz * 5).rem_euclid(11)) - 4;
                            for y in layout.min_y()..(h_y - 3) {
                                c.set(lx, y, lz, 1);
                            }
                            for y in (h_y - 3)..h_y {
                                c.set(lx, y, lz, 2);
                            }
                            c.set(lx, h_y, lz, 3);
                        }
                    }
                    compact_chunk(&mut c);
                    c
                })
            })
            .collect();

        // Scenario 3: Cave + torches (surface + underground cavern y=10..26 + torches + lava).
        let cave_chunks: Vec<Chunk> = (-1..=1)
            .flat_map(|cz| {
                (-1..=1).map(move |cx| {
                    let mut c = Chunk::with_layout(cx, cz, layout);
                    for lz in 0..16 {
                        for lx in 0..16 {
                            let wx = cx * 16 + lx;
                            let wz = cz * 16 + lz;
                            let h_y = 68 + ((wx * 7 + wz * 3).rem_euclid(7));
                            for y in layout.min_y()..=h_y {
                                // Carve wide interconnected cavern at y=12..24
                                let in_cave =
                                    (12..24).contains(&y) && ((lx - 8).abs() + (lz - 8).abs() < 11);
                                if !in_cave {
                                    c.set(lx, y, lz, 1);
                                }
                            }
                        }
                    }
                    c.set(8, 12, 8, 6);
                    c.set(4, 15, 11, 6);
                    c.set(12, 12, 4, 7);
                    compact_chunk(&mut c);
                    c
                })
            })
            .collect();

        // Scenario 4: Forest (rolling surface + dense trees with leaves damp=1 and overhangs).
        let forest_chunks: Vec<Chunk> = (-1..=1)
            .flat_map(|cz| {
                (-1..=1).map(move |cx| {
                    let mut c = Chunk::with_layout(cx, cz, layout);
                    for lz in 0..16 {
                        for lx in 0..16 {
                            let wx = cx * 16 + lx;
                            let wz = cz * 16 + lz;
                            let h_y = 66 + ((wx + wz * 2).rem_euclid(5));
                            for y in layout.min_y()..=h_y {
                                c.set(lx, y, lz, 1);
                            }
                        }
                    }
                    for &(tx, tz) in &[(4, 4), (11, 5), (6, 12), (12, 11)] {
                        let base = 71;
                        for y in base..base + 5 {
                            c.set(tx, y, tz, 2);
                        }
                        for dy in 3..=6 {
                            let r = if dy <= 4 { 2 } else { 1 };
                            for dz in -r..=r {
                                for dx in -r..=r {
                                    let x = tx + dx;
                                    let z = tz + dz;
                                    if (0..16).contains(&x) && (0..16).contains(&z) {
                                        c.set(x, base + dy, z, 5);
                                    }
                                }
                            }
                        }
                    }
                    compact_chunk(&mut c);
                    c
                })
            })
            .collect();

        // Scenario 5: Ocean (uneven seafloor y=34..46 + deep water damp=1 up to y=62).
        let ocean_chunks: Vec<Chunk> = (-1..=1)
            .flat_map(|cz| {
                (-1..=1).map(move |cx| {
                    let mut c = Chunk::with_layout(cx, cz, layout);
                    for lz in 0..16 {
                        for lx in 0..16 {
                            let wx = cx * 16 + lx;
                            let wz = cz * 16 + lz;
                            let floor_y = 36 + ((wx * 5 + wz * 3).rem_euclid(9));
                            for y in layout.min_y()..=floor_y {
                                c.set(lx, y, lz, 1);
                            }
                            for y in (floor_y + 1)..=62 {
                                c.set(lx, y, lz, 4);
                            }
                        }
                    }
                    compact_chunk(&mut c);
                    c
                })
            })
            .collect();

        let scenarios: [(&str, &[Chunk], &LightTables, bool); 5] = [
            ("slab_roof_torches", &slab_chunks, &t_orig, true),
            ("overworld_surface", &surface_chunks, &rich, true),
            ("cave_torches", &cave_chunks, &rich, true),
            ("forest_canopy", &forest_chunks, &rich, true),
            ("ocean_deep", &ocean_chunks, &rich, true),
        ];

        for (name, chunks, tbl, sky_on) in scenarios {
            let region = [
                [Some(&chunks[0]), Some(&chunks[1]), Some(&chunks[2])],
                [Some(&chunks[3]), Some(&chunks[4]), Some(&chunks[5])],
                [Some(&chunks[6]), Some(&chunks[7]), Some(&chunks[8])],
            ];
            let mut old_s = BaselineScratch::new();
            let mut new_s = LightScratch::new();

            // Verify 100% bit-exact parity before timing.
            let old_out = baseline_light_chunk_with_scratch(&region, tbl, sky_on, &mut old_s);
            let new_out = light_chunk_with_scratch(&region, tbl, sky_on, &mut new_s);
            assert_eq!(old_out.len(), new_out.len());
            for (si, (a, b)) in old_out.iter().zip(&new_out).enumerate() {
                for i in 0..4096 {
                    assert_eq!(a.get(i), b.get(i), "{name}: section {si} cell {i}");
                }
            }

            let rounds = 11;
            let iters = 40;
            let mut old_us = Vec::with_capacity(rounds);
            let mut new_us = Vec::with_capacity(rounds);
            for r in 0..rounds {
                for run_new in [r % 2 == 0, r % 2 != 0] {
                    let t0 = Instant::now();
                    for _ in 0..iters {
                        if run_new {
                            let _ = black_box(light_chunk_with_scratch(
                                black_box(&region),
                                tbl,
                                sky_on,
                                &mut new_s,
                            ));
                        } else {
                            let _ = black_box(baseline_light_chunk_with_scratch(
                                black_box(&region),
                                tbl,
                                sky_on,
                                &mut old_s,
                            ));
                        }
                    }
                    let us = t0.elapsed().as_secs_f64() * 1e6 / iters as f64;
                    if r > 0 {
                        if run_new {
                            new_us.push(us);
                        } else {
                            old_us.push(us);
                        }
                    }
                }
            }
            old_us.sort_by(f64::total_cmp);
            new_us.sort_by(f64::total_cmp);
            let old_med = old_us[old_us.len() / 2];
            let new_med = new_us[new_us.len() / 2];
            println!(
                "{name:18} | BEFORE: {old_med:7.1} µs ({:5.1} KiB) | AFTER: {new_med:7.1} µs ({:5.1} KiB) | speedup: {:5.2}x | RAM: -{:.1}%",
                old_s.heap_bytes() as f64 / 1024.0,
                new_s.heap_bytes() as f64 / 1024.0,
                old_med / new_med,
                (1.0 - new_s.heap_bytes() as f64 / old_s.heap_bytes() as f64) * 100.0
            );
        }
    }

    #[cfg(test)]
    #[test]
    fn scratch_queues_shrink_above_capacity_cap() {
        let mut scratch = LightScratch::new();
        scratch.buckets[15].resize(100_000, 0);
        scratch.buckets[8].resize(100_000, 0);
        scratch.cells.resize(SY * 300, 1);
        scratch.light.resize(SY * 300, 0);
        assert!(scratch.buckets[15].capacity() >= 100_000);
        assert!(scratch.buckets[8].capacity() >= 100_000);
        assert!(scratch.cells.capacity() >= SY * 300);
        assert!(scratch.light.capacity() >= SY * 300);
        scratch.clear_queues();
        assert!(scratch.buckets.iter().all(Vec::is_empty));
        assert!(scratch.buckets[15].capacity() < 100_000);
        assert!(scratch.buckets[8].capacity() < 100_000);
        assert!(scratch.cells.capacity() < SY * 300);
        assert!(scratch.light.capacity() < SY * 300);
    }

    /// The baseline flood-fill lighting algorithm before the scratch and wavefront optimizations.
    fn old_light_chunk(
        region: &[[Option<&Chunk>; 3]; 3],
        tables: &LightTables,
        sky_light: bool,
    ) -> Vec<Light> {
        let sections = region[1][1].expect("centre chunk").sections.len();
        let mut top_section = 0;
        for chunk in region.iter().flatten().flatten() {
            // ORDER-FREE: chunk.sections is a Vec
            for (i, s) in chunk.sections.iter().enumerate().rev() {
                if !s.is_uniform(0) {
                    top_section = top_section.max(i + 1);
                    break;
                }
            }
        }
        let h = ((top_section + 1) * 16).min(sections * 16);
        let at = |x: usize, y: usize, z: usize| (y * W + z) * W + x;
        let mut states = vec![0u16; W * W * h];
        let mut sky = vec![0u8; W * W * h];
        let mut block = vec![0u8; W * W * h];
        let mut queue = VecDeque::new();
        let mut sky_queue = VecDeque::new();
        let mut ids = Box::new([0u32; 4096]);
        for (dz, row) in region.iter().enumerate() {
            for (dx, chunk) in row.iter().enumerate() {
                let Some(chunk) = chunk else { continue };
                // ORDER-FREE: chunk.sections is a Vec
                for (si, section) in chunk.sections.iter().enumerate().take(top_section) {
                    if section.is_uniform(0) {
                        continue;
                    }
                    section.unpack(&mut ids);
                    for (i, &id) in ids.iter().enumerate() {
                        let (lx, lz, ly) = (i & 15, (i >> 4) & 15, i >> 8);
                        let p = at(dx * 16 + lx, si * 16 + ly, dz * 16 + lz);
                        let info = tables.info[id as usize];
                        states[p] = info as u16;
                        let emission = info >> 16;
                        if emission > 0 {
                            block[p] = emission as u8;
                            queue.push_back(p as u32);
                        }
                    }
                }
            }
        }
        let mut present = vec![false; W * W];
        for z in 0..W {
            for x in 0..W {
                present[z * W + x] = region[z / 16][x / 16].is_some();
            }
        }
        let mut lowest = vec![h as i32; W * W];
        let old_packed_edge_occluded = |top: u16, bottom: u16| -> bool {
            bottom & 0xF != 0 || tables.packed_blocked(top, bottom, Direction::Down as usize)
        };
        for z in 0..W {
            for x in 0..W {
                if !present[z * W + x] || !sky_light {
                    continue;
                }
                let mut y = h as i32 - 1;
                sky[at(x, y as usize, z)] = 15;
                while y > 0
                    && !old_packed_edge_occluded(
                        states[at(x, y as usize, z)],
                        states[at(x, y as usize - 1, z)],
                    )
                {
                    y -= 1;
                    sky[at(x, y as usize, z)] = 15;
                }
                lowest[z * W + x] = y;
            }
        }
        for z in 0..W {
            for x in 0..W {
                if !present[z * W + x] || !sky_light {
                    continue;
                }
                let own = lowest[z * W + x];
                let mut deepest = own;
                for (nx, nz) in [
                    (x.wrapping_sub(1), z),
                    (x + 1, z),
                    (x, z.wrapping_sub(1)),
                    (x, z + 1),
                ] {
                    if nx < W && nz < W && present[nz * W + nx] {
                        deepest = deepest.max(lowest[nz * W + nx]);
                    }
                }
                let from = own.max(0) as usize;
                let to = (deepest as usize).min(h.saturating_sub(1));
                for y in from..=to {
                    if sky[at(x, y, z)] == 15 {
                        sky_queue.push_back(at(x, y, z) as u32);
                    }
                }
            }
        }
        let spread = |light: &mut [u8], queue: &mut VecDeque<u32>| {
            while let Some(p) = queue.pop_front() {
                let p = p as usize;
                let level = light[p];
                if level <= 1 {
                    continue;
                }
                let x = p % W;
                let z = (p / W) % W;
                let y = p / (W * W);
                let from = states[p];
                let col = z * W + x;
                macro_rules! neighbour {
                    ($d:expr, $q:expr, $ncol:expr) => {{
                        if present[$ncol] {
                            let q = $q;
                            let to = states[q];
                            let next = level.saturating_sub((to & 0xF).max(1) as u8);
                            if next > light[q] && !tables.packed_blocked(from, to, $d) {
                                light[q] = next;
                                queue.push_back(q as u32);
                            }
                        }
                    }};
                }
                if y > 0 {
                    neighbour!(0, p - W * W, col);
                }
                if y + 1 < h {
                    neighbour!(1, p + W * W, col);
                }
                if z > 0 {
                    neighbour!(2, p - W, col - W);
                }
                if z + 1 < W {
                    neighbour!(3, p + W, col + W);
                }
                if x > 0 {
                    neighbour!(4, p - 1, col - 1);
                }
                if x + 1 < W {
                    neighbour!(5, p + 1, col + 1);
                }
            }
        };
        spread(&mut sky, &mut sky_queue);
        spread(&mut block, &mut queue);
        pack_lighting(sections, h, &sky, &block, sky_light)
    }

    /// 600 states of every dampening, the last 300 of them light sources (a
    /// section's palette must hold emitting values too, which take
    /// `states_of`'s other pass).
    fn info_tables() -> LightTables {
        let cells = (0..600u32)
            .map(|id| Cell {
                dampening: (id % 16) as u8,
                emission: if id >= 300 { 14 } else { 0 },
                dynamic: false,
                shaped: false,
                faces: [EMPTY; 6],
            })
            .collect();
        LightTables::from_parts(cells, vec![false, true, true, true], 2)
    }

    /// `unpack_band_cells` and `discover_chunk_emitters` match walking the section's
    /// `unpack`ed state ids, for every palette the container can hold: one value, a list
    /// of up to 256 (four to eight bits wide) and the global palette beyond it, with and
    /// without light sources in the palette.
    #[cfg(test)]
    #[test]
    fn section_states_match_the_unpacked_ids() {
        let tables = info_tables();
        let mut ids = Box::new([0u32; 4096]);
        // (distinct values, the bits the container stores them in)
        let cases = [
            (1, 0),
            (3, 4),
            (20, 5),
            (40, 6),
            (80, 7),
            (200, 8),
            (300, 16),
        ];
        for (distinct, bits) in cases {
            for emitting in [false, true] {
                let base = if emitting { 300 } else { 0 };
                let values: Vec<u32> = (0..4096)
                    // A pattern that repeats each value the section holds.
                    .map(|i| base + ((i * 7 + i / 16) % distinct) as u32)
                    .collect();
                let section = Section {
                    blocks: Section::from_blocks(values.as_slice().try_into().unwrap()),
                    ..Default::default()
                };
                assert_eq!(
                    section.blocks.bits(),
                    bits,
                    "{distinct} values should be stored in {bits} bits"
                );
                let mut chunk = Chunk::empty(0, 0);
                chunk.sections[0] = Arc::new(section.clone());
                let region = [[None; 3], [None, Some(&chunk), None], [None; 3]];
                let mut chunk_tops = [0usize; 9];
                chunk_tops[4] = 1;
                let mut scratch = LightScratch::new();
                unpack_band_cells(&region, &chunk_tops, &tables, 0, 16, &mut scratch);

                discover_chunk_emitters(
                    &chunk,
                    1,
                    1,
                    1,
                    &tables,
                    &mut scratch.emitters,
                    &mut scratch.section,
                );

                section.unpack(&mut ids);
                let mut want_emitters = Vec::new();
                for (i, &id) in ids.iter().enumerate() {
                    let (lx, lz, ly) = (i & 15, (i >> 4) & 15, i >> 8);
                    let p = ((ly + 1) << 12) | ((16 + lz) << 6) | (16 + lx);
                    assert_eq!(
                        scratch.cells[p], tables.fast_meta[id as usize],
                        "{distinct} values, emitting {emitting}: meta at {i}"
                    );
                    let info = tables.info[id as usize];
                    if info > 0xFFFF {
                        let e = ((info >> 16) & 15) as u8;
                        if e > 0 {
                            want_emitters.push(((16 + lx) as u8, (16 + lz) as u8, ly as u16, e));
                        }
                    }
                }
                let got_emitters: Vec<_> = scratch
                    .emitters
                    .iter()
                    .map(|e| (e.gx, e.gz, e.y, e.emission))
                    .collect();
                assert_eq!(
                    got_emitters, want_emitters,
                    "{distinct} values, emitting {emitting}"
                );
            }
        }
    }

    /// Threads lighting at once each take their own scratch from the pool: every result is what the old
    /// flood fill gives, and the pool keeps no more than its cap afterwards.
    #[cfg(test)]
    #[test]
    fn pooled_scratch_lights_like_the_old_algorithm_across_threads() {
        let t = tables();
        let layout = ColumnLayout::VANILLA;
        let mut chunks = Vec::new();
        for cz in -1..=1 {
            for cx in -1..=1 {
                let mut c = Chunk::with_layout(cx, cz, layout);
                for i in 0..256 {
                    c.set(i & 15, 60, i >> 4, STONE);
                }
                c.set(((cx + 1) * 5) & 15, 61, ((cz + 1) * 3) & 15, TORCH);
                c.set(8, 40, 8, TORCH);
                c.set(2, 70 + cx * 3, 14, SLAB);
                chunks.push(c);
            }
        }
        let region: [[Option<&Chunk>; 3]; 3] =
            std::array::from_fn(|dz| std::array::from_fn(|dx| Some(&chunks[dz * 3 + dx])));
        let want = old_light_chunk(&region, &t, true);
        std::thread::scope(|s| {
            for _ in 0..kept_scratch() + 2 {
                s.spawn(|| {
                    for _ in 0..3 {
                        let got = light_chunk(&region, &t, true);
                        assert_eq!(got.len(), want.len());
                        for (g, w) in got.iter().zip(&want) {
                            assert!((0..4096).all(|i| g.get(i) == w.get(i)));
                        }
                    }
                });
            }
        });
        assert!(SCRATCH_POOL.lock().unwrap().len() <= kept_scratch());
    }

    #[cfg(test)]
    #[test]
    fn light_chunk_matches_old_algorithm() {
        let t = tables();
        let layout = ColumnLayout::VANILLA;

        let mut rng = 0x1234_5678_u64;
        let mut next = |max: usize| -> usize {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((rng >> 32) as usize) % max
        };

        let cases = [
            // (sky_light, missing_pattern)
            // 0 = full 3x3
            // 1 = missing corners
            // 2 = missing edges
            // 3 = random missing neighbours
            // 4 = only centre and single neighbour
            (true, 0),
            (false, 0),
            (true, 1),
            (false, 1),
            (true, 2),
            (false, 2),
            (true, 3),
            (false, 3),
            (true, 4),
            (false, 4),
        ];

        for (round, &(sky_light, pattern)) in cases.iter().enumerate() {
            let mut chunks = Vec::new();
            for cz in -1..=1 {
                for cx in -1..=1 {
                    let mut c = Chunk::with_layout(cx, cz, layout);
                    let base_y = -64 + next(64) as i32;
                    for y in layout.min_y()..base_y {
                        for i in 0..256 {
                            c.set(i & 15, y, i >> 4, STONE);
                        }
                    }
                    let features = 10 + next(20);
                    for _ in 0..features {
                        let fx = next(16) as i32;
                        let fz = next(16) as i32;
                        let fy = base_y + next(32) as i32;
                        let block_type = match next(4) {
                            0 => AIR,
                            1 => STONE,
                            2 => TORCH,
                            _ => SLAB,
                        };
                        c.set(fx, fy, fz, block_type);
                    }
                    let roof_y = base_y + 10 + next(10) as i32;
                    for rx in 4..12 {
                        for rz in 4..12 {
                            if next(3) != 0 {
                                c.set(rx, roof_y, rz, SLAB);
                            }
                        }
                    }
                    c.set(8, roof_y - 1, 8, TORCH);
                    c.set(next(16) as i32, roof_y + 2, next(16) as i32, TORCH);
                    c.set(0, base_y + 1, 0, TORCH);
                    c.set(15, base_y + 1, 15, TORCH);

                    chunks.push(c);
                }
            }

            let mut region: [[Option<&Chunk>; 3]; 3] = [[None; 3]; 3];
            for dz in 0..3 {
                for dx in 0..3 {
                    let is_centre = dz == 1 && dx == 1;
                    let chunk_ref = &chunks[dz * 3 + dx];
                    let include = if is_centre {
                        true
                    } else {
                        match pattern {
                            0 => true,
                            1 => (dz + dx) % 2 == 1,
                            2 => (dz + dx) % 2 == 0,
                            3 => next(10) < 6,
                            4 => dz == 1 && dx == 2,
                            _ => true,
                        }
                    };
                    if include {
                        region[dz][dx] = Some(chunk_ref);
                    }
                }
            }

            let old = old_light_chunk(&region, &t, sky_light);
            let new = light_chunk(&region, &t, sky_light);

            assert_eq!(
                old.len(),
                new.len(),
                "round {round}: section count mismatch"
            );
            for si in 0..old.len() {
                for i in 0..4096 {
                    assert_eq!(
                        new[si].get(i),
                        old[si].get(i),
                        "mismatch at round {round} (sky_light={sky_light}, pattern={pattern}), section {si}, index {i} (lx={}, ly={}, lz={}): new={:#04x}, old={:#04x}",
                        i & 15,
                        i >> 8,
                        (i >> 4) & 15,
                        new[si].get(i),
                        old[si].get(i)
                    );
                }
            }
        }
    }

    #[cfg(test)]
    fn parity_tables() -> LightTables {
        // Rich vanilla-like block palette covering every PHOTON-SWAR code path:
        //  0: air (damp=0, emit=0)
        //  1: stone (damp=15, emit=0, unshaped)
        //  2: full_blocked (damp=15, emit=0, all 6 faces FULL -> META_ALL_BLOCKED | 15)
        //  3: water (damp=1, emit=0)
        //  4: leaves (damp=1, emit=0)
        //  5: damp2 (damp=2, emit=0 -> exercises any_mid_damp)
        //  6: damp7 (damp=7, emit=0 -> exercises large non-opaque dampening)
        //  7: damp14 (damp=14, emit=0 -> only level 15 can enter at level 1)
        //  8: torch (damp=0, emit=14)
        //  9: lava (damp=0, emit=15)
        // 10: glowstone (damp=15, emit=15, unshaped opaque emitter)
        // 11: magma (damp=15, emit=3, unshaped opaque weak emitter)
        // 12: redstone_ore (damp=15, emit=9, unshaped opaque mid emitter)
        // 13: dim_emit (damp=0, emit=1 -> level-1 outer shell emitter)
        // 14: weak_emit (damp=0, emit=5 -> overwritten by brighter adjacent emitter)
        // 15: blocked_emitter (damp=15, emit=15, all 6 faces FULL -> META_ALL_BLOCKED)
        // 16: bottom_slab (damp=0, emit=0, Down=FULL, sides=lower_half)
        // 17: top_slab (damp=0, emit=0, Up=FULL, sides=upper_half)
        // 18: stair_n (damp=0, emit=0, Down=FULL, North=FULL, others=half)
        // 19: stair_e (damp=0, emit=0, Down=FULL, East=FULL, others=half)
        // 20: shaped_damp2 (damp=2, emit=0, Up=FULL, sides=upper_half)
        // 21: shaped_emitter (damp=0, emit=10, Down=FULL, sides=lower_half)
        // 22: dynamic_lamp (damp=0, emit=4, dynamic=true)
        let cell = |dampening, emission, dynamic, faces: [u16; 6]| Cell {
            dampening,
            emission,
            dynamic,
            shaped: faces.iter().any(|f| *f != EMPTY),
            faces,
        };
        LightTables::from_parts(
            vec![
                cell(0, 0, false, [EMPTY; 6]),
                cell(15, 0, false, [EMPTY; 6]),
                cell(15, 0, false, [FULL; 6]),
                cell(1, 0, false, [EMPTY; 6]),
                cell(1, 0, false, [EMPTY; 6]),
                cell(2, 0, false, [EMPTY; 6]),
                cell(7, 0, false, [EMPTY; 6]),
                cell(14, 0, false, [EMPTY; 6]),
                cell(0, 14, false, [EMPTY; 6]),
                cell(0, 15, false, [EMPTY; 6]),
                cell(15, 15, false, [EMPTY; 6]),
                cell(15, 3, false, [EMPTY; 6]),
                cell(15, 9, false, [EMPTY; 6]),
                cell(0, 1, false, [EMPTY; 6]),
                cell(0, 5, false, [EMPTY; 6]),
                cell(15, 15, false, [FULL; 6]),
                cell(0, 0, false, [FULL, EMPTY, 2, 2, 2, 2]),
                cell(0, 0, false, [EMPTY, FULL, 3, 3, 3, 3]),
                cell(0, 0, false, [FULL, 2, FULL, 2, 2, 2]),
                cell(0, 0, false, [FULL, 2, 2, 2, 2, FULL]),
                cell(2, 0, false, [EMPTY, FULL, 3, 3, 3, 3]),
                cell(0, 10, false, [FULL, EMPTY, 2, 2, 2, 2]),
                cell(0, 4, true, [EMPTY; 6]),
            ],
            // 0=empty, 1=full, 2=lower_half, 3=upper_half (2+3 cover full face!)
            vec![
                false, true, false, false, // empty
                true, true, true, true, // full
                false, true, false, true, // lower_half
                false, true, true, false, // upper_half
            ],
            4,
        )
    }

    #[cfg(test)]
    fn uniform_section(state: u32) -> Arc<Section> {
        Arc::new(Section {
            blocks: Section::from_blocks(&[state; 4096]),
            ..Default::default()
        })
    }

    #[cfg(test)]
    fn assert_bit_exact_parity(
        label: &str,
        region: &[[Option<&Chunk>; 3]; 3],
        tables: &LightTables,
        sky_light: bool,
        old_s: &mut BaselineScratch,
        new_s: &mut LightScratch,
    ) {
        let want = baseline_light_chunk_with_scratch(region, tables, sky_light, old_s);
        let got = light_chunk_with_scratch(region, tables, sky_light, new_s);
        assert_eq!(got.len(), want.len(), "{label}: section count mismatch");
        for (si, (g, w)) in got.iter().zip(&want).enumerate() {
            for i in 0..4096 {
                assert_eq!(
                    g.get(i),
                    w.get(i),
                    "{label}: mismatch at section {si}, cell {i} (lx={}, ly={}, lz={}): got={:#04x}, want={:#04x}",
                    i & 15,
                    i >> 8,
                    (i >> 4) & 15,
                    g.get(i),
                    w.get(i)
                );
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn photon_swar_parity_caves_overhangs_and_disjoint_bands() {
        let t = parity_tables();
        let layout = ColumnLayout::VANILLA;
        let mut old_s = BaselineScratch::new();
        let mut new_s = LightScratch::new();

        // Build 3×3 terrain with rolling stone surface (y=62..72), overhanging cliff roof (y=80..84),
        // a 3×3 vertical skylight shaft punching into a cavern at y=40..54, and deep torches at y=-40
        // (exercises both disjoint-band and overlapping-band unpack paths of `(sky=true, block=true)`).
        let build = |deep_only: bool| -> Vec<Chunk> {
            (-1..=1)
                .flat_map(|cz| {
                    (-1..=1).map(move |cx| {
                        let mut c = Chunk::with_layout(cx, cz, layout);
                        for lz in 0..16 {
                            for lx in 0..16 {
                                let wx = cx * 16 + lx;
                                let wz = cz * 16 + lz;
                                let surf = 64 + ((wx * 3 + wz * 5).rem_euclid(9));
                                for y in layout.min_y()..=surf {
                                    // Carve deep cavern y=-44..-32 and mid cavern y=42..54
                                    let in_deep = (-44..-32).contains(&y)
                                        && (lx - 8).abs() + (lz - 8).abs() < 10;
                                    let in_mid = (42..54).contains(&y)
                                        && (lx - 7).abs() + (lz - 9).abs() < 9;
                                    // Vertical shaft in centre chunk down into mid cavern
                                    let in_shaft = cx == 0
                                        && cz == 0
                                        && (6..=8).contains(&lx)
                                        && (7..=9).contains(&lz)
                                        && y >= 42;
                                    if !in_deep && !in_mid && !in_shaft {
                                        c.set(lx, y, lz, 1);
                                    }
                                }
                                // Overhanging cliff roof hovering at y=80..83
                                if (2..13).contains(&lx) && (3..14).contains(&lz) {
                                    for y in 80..=82 {
                                        c.set(lx, y, lz, 1);
                                    }
                                }
                            }
                        }
                        // Deep torches (disjoint from sky band y>=28)
                        c.set(8, -42, 8, 8);
                        c.set(5, -40, 11, 9);
                        if !deep_only {
                            // Mid & surface torches overlapping sky band
                            c.set(10, 44, 6, 8);
                            c.set(4, 75, 4, 10);
                        }
                        for s in &mut c.sections {
                            Arc::make_mut(s).compact();
                        }
                        c
                    })
                })
                .collect()
        };

        for (label, deep_only) in [
            ("caves_disjoint_bands", true),
            ("caves_overlapping_bands", false),
        ] {
            let chunks = build(deep_only);
            let region: [[Option<&Chunk>; 3]; 3] =
                std::array::from_fn(|dz| std::array::from_fn(|dx| Some(&chunks[dz * 3 + dx])));
            assert_bit_exact_parity(label, &region, &t, true, &mut old_s, &mut new_s);
            assert_bit_exact_parity(
                &format!("{label}_nosky"),
                &region,
                &t,
                false,
                &mut old_s,
                &mut new_s,
            );
        }
    }

    #[cfg(test)]
    #[test]
    fn photon_swar_parity_slabs_stairs_and_directional_occlusion() {
        let t = parity_tables();
        let layout = ColumnLayout::VANILLA;
        let mut old_s = BaselineScratch::new();
        let mut new_s = LightScratch::new();

        // Subcase A: single-shape-type section (inline `0x8000 | ty` slot) + bottom slab at `ly == 0`
        // directly above uniform air, uniform stone, and mixed unshaped sections.
        let single_shape_chunks: Vec<Chunk> = (-1..=1)
            .flat_map(|cz| {
                (-1..=1).map(move |cx| {
                    let mut c = Chunk::with_layout(cx, cz, layout);
                    // Section 4 (y=0..16): uniform stone in cx<0, mixed in cx==0, uniform air in cx>0
                    if cx < 0 {
                        for y in 0..16 {
                            for i in 0..256 {
                                c.set(i & 15, y, i >> 4, 1);
                            }
                        }
                    } else if cx == 0 {
                        for i in 0..256 {
                            c.set(i & 15, 14, i >> 4, if (i & 3) == 0 { 0 } else { 1 });
                        }
                    }
                    // Section 5 (y=16..32): bottom slabs at ly=0 (y=16) — single shape type only!
                    for lz in 0..16 {
                        for lx in 0..16 {
                            if (lx + lz) % 3 != 0 {
                                c.set(lx, 16, lz, 16);
                            }
                        }
                    }
                    c.set(8, 17, 8, 8);
                    c.set(8, 15, 8, 8);
                    for s in &mut c.sections {
                        Arc::make_mut(s).compact();
                    }
                    c
                })
            })
            .collect();
        let r_single: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
            std::array::from_fn(|dx| Some(&single_shape_chunks[dz * 3 + dx]))
        });
        assert_bit_exact_parity(
            "single_shape_inline_and_ly0_boundary",
            &r_single,
            &t,
            true,
            &mut old_s,
            &mut new_s,
        );

        // Subcase B: uniform shaped section (`bits() == 0` filled with bottom slabs) + multi-shaped
        // section (`shaped_pool` with bottom/top slabs, north/east stairs, opposing half+half pairs,
        // `shaped_damp2`, `shaped_emitter`, and `full_blocked` / `blocked_emitter`).
        let multi_shape_chunks: Vec<Chunk> = (-1..=1)
            .flat_map(|cz| {
                (-1..=1).map(move |cx| {
                    let mut c = Chunk::with_layout(cx, cz, layout);
                    // Section 5 (y=16..32): uniform bottom slabs in cx==0, cz==0
                    if cx == 0 && cz == 0 {
                        c.sections[5] = uniform_section(16);
                    }
                    // Section 6 (y=32..48): rich multi-shape lattice + opposing lower/upper half faces
                    for y in 32..44 {
                        for lz in 0..16 {
                            for lx in 0..16 {
                                let state = match (lx + lz * 3 + y * 5) % 13 {
                                    0 => 16, // bottom_slab
                                    1 => 17, // top_slab (next to bottom_slab -> lower+upper occlude!)
                                    2 => 18, // stair_n
                                    3 => 19, // stair_e
                                    4 => 20, // shaped_damp2
                                    5 => 2,  // full_blocked (META_ALL_BLOCKED)
                                    _ => 0,
                                };
                                if state != 0 {
                                    c.set(lx, y, lz, state);
                                }
                            }
                        }
                    }
                    c.set(7, 36, 7, 21); // shaped_emitter
                    c.set(10, 38, 10, 15); // blocked_emitter (META_ALL_BLOCKED | 15)
                    c.set(4, 34, 12, 8); // torch inside shaped maze
                    for s in &mut c.sections {
                        Arc::make_mut(s).compact();
                    }
                    c
                })
            })
            .collect();
        let r_multi: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
            std::array::from_fn(|dx| Some(&multi_shape_chunks[dz * 3 + dx]))
        });
        assert_bit_exact_parity(
            "multi_shape_pool_and_uniform_slabs",
            &r_multi,
            &t,
            true,
            &mut old_s,
            &mut new_s,
        );
        assert_bit_exact_parity(
            "multi_shape_pool_nosky",
            &r_multi,
            &t,
            false,
            &mut old_s,
            &mut new_s,
        );
    }

    #[cfg(test)]
    #[test]
    fn photon_swar_parity_water_leaves_and_mid_damp_attenuation() {
        let t = parity_tables();
        let layout = ColumnLayout::VANILLA;
        let mut old_s = BaselineScratch::new();
        let mut new_s = LightScratch::new();

        // Ocean floor + deep water + mid-damp layers (damp 2, 7, 14) + dense forest canopy
        // + underwater torches/lava so both sky and block light exercise Tier-2 `any_mid_damp`.
        let chunks: Vec<Chunk> = (-1..=1)
            .flat_map(|cz| {
                (-1..=1).map(move |cx| {
                    let mut c = Chunk::with_layout(cx, cz, layout);
                    for lz in 0..16 {
                        for lx in 0..16 {
                            let wx = cx * 16 + lx;
                            let wz = cz * 16 + lz;
                            let floor_y = 38 + ((wx * 5 + wz * 3).rem_euclid(7));
                            for y in layout.min_y()..=floor_y {
                                c.set(lx, y, lz, 1);
                            }
                            for y in (floor_y + 1)..=62 {
                                let state = match (y, (lx + lz) % 5) {
                                    (55, 0) => 5, // damp=2
                                    (56, 1) => 6, // damp=7
                                    (57, 2) => 7, // damp=14
                                    _ => 3,       // water damp=1
                                };
                                c.set(lx, y, lz, state);
                            }
                        }
                    }
                    // Canopy of leaves (damp=1) + mid-damp pockets hovering above water
                    for y in 68..=73 {
                        for lz in 3..13 {
                            for lx in 3..13 {
                                let state = if (lx + lz + y) % 7 == 0 { 5 } else { 4 };
                                c.set(lx, y, lz, state);
                            }
                        }
                    }
                    c.set(8, 52, 8, 9); // lava in mid-damp water
                    c.set(5, 58, 11, 8); // torch in water
                    c.set(11, 70, 5, 10); // glowstone inside canopy
                    for s in &mut c.sections {
                        Arc::make_mut(s).compact();
                    }
                    c
                })
            })
            .collect();
        let region: [[Option<&Chunk>; 3]; 3] =
            std::array::from_fn(|dz| std::array::from_fn(|dx| Some(&chunks[dz * 3 + dx])));
        assert_bit_exact_parity(
            "water_leaves_mid_damp_sky",
            &region,
            &t,
            true,
            &mut old_s,
            &mut new_s,
        );
        assert_bit_exact_parity(
            "water_leaves_mid_damp_nosky",
            &region,
            &t,
            false,
            &mut old_s,
            &mut new_s,
        );
    }

    #[cfg(test)]
    #[test]
    fn photon_swar_parity_emitters_opaque_sources_and_dynamic_light() {
        let t = parity_tables();
        let layout = ColumnLayout::VANILLA;
        let mut old_s = BaselineScratch::new();
        let mut new_s = LightScratch::new();

        let chunks: Vec<Chunk> = (-1..=1)
            .flat_map(|cz| {
                (-1..=1).map(move |cx| {
                    let mut c = Chunk::with_layout(cx, cz, layout);
                    // Solid stone floor at y=0..8
                    for y in 0..8 {
                        for i in 0..256 {
                            c.set(i & 15, y, i >> 4, 1);
                        }
                    }
                    // Adjacent strong + weak opaque/transparent emitters testing `OPAQUE_LIGHT | e`:
                    // magma (damp=15, emit=3) and redstone_ore (damp=15, emit=9) directly adjacent
                    // to lava (emit=15) MUST retain their exact 3 / 9 levels while lava floods around them.
                    c.set(6, 9, 8, 9); // lava (15)
                    c.set(7, 9, 8, 11); // magma (damp=15, emit=3) adjacent to lava
                    c.set(8, 9, 8, 12); // redstone_ore (damp=15, emit=9)
                    c.set(9, 9, 8, 10); // glowstone (damp=15, emit=15)
                    c.set(10, 9, 8, 15); // blocked_emitter (META_ALL_BLOCKED | 15, emit=15)
                    c.set(6, 9, 10, 14); // weak transparent emitter (emit=5) near lava
                    c.set(2, 9, 2, 13); // level-1 emitter (emit=1, isolated)
                    c.set(14, 9, 14, 8); // torch (emit=14)

                    // Mixed dynamic_light section at y=20
                    c.set(4, 20, 4, 22); // uses default own emission (4)
                    c.set(8, 20, 8, 22); // overridden higher -> 15
                    c.set(12, 20, 12, 22); // overridden to 0 (dark)
                    let si_mix = ((20 - layout.min_y()) >> 4) as u32;
                    let key = |lx: usize, y: i32, lz: usize| {
                        let ly = ((y - layout.min_y()) & 15) as usize;
                        (si_mix << 12) | ((ly << 8) | (lz << 4) | lx) as u32
                    };
                    c.dynamic_emission.insert(key(8, 20, 8), 15);
                    c.dynamic_emission.insert(key(12, 20, 12), 0);

                    // Uniform dynamic_light section (`bits() == 0`) at section 10 (y=96..112) in center
                    if cx == 0 && cz == 0 {
                        c.sections[10] = uniform_section(22);
                        // Override one cell to 14 and one cell to 0
                        c.dynamic_emission.insert((10u32 << 12) | 0x055, 14);
                        c.dynamic_emission.insert((10u32 << 12) | 0x077, 0);
                    }
                    c
                })
            })
            .collect();
        let region: [[Option<&Chunk>; 3]; 3] =
            std::array::from_fn(|dz| std::array::from_fn(|dx| Some(&chunks[dz * 3 + dx])));
        assert_bit_exact_parity(
            "emitters_opaque_and_dynamic_sky",
            &region,
            &t,
            true,
            &mut old_s,
            &mut new_s,
        );
        assert_bit_exact_parity(
            "emitters_opaque_and_dynamic_nosky",
            &region,
            &t,
            false,
            &mut old_s,
            &mut new_s,
        );
    }

    #[cfg(test)]
    #[test]
    fn diagonal_emitter_reaches_only_the_last_lit_corner() {
        // The NW neighbour's source is seven blocks from each edge.
        // Its last light level reaches the corner at the source height.
        let tables = parity_tables();
        let mut northwest = Chunk::empty(-1, -1);
        let north = Chunk::empty(0, -1);
        let west = Chunk::empty(-1, 0);
        let center = Chunk::empty(0, 0);
        let mut scratch = LightScratch::new();
        let y = 31;
        for (x, expected) in [(9, 1), (8, 0), (10, 2)] {
            northwest.set(x, y, 9, 9);
            let region = [
                [Some(&northwest), Some(&north), None],
                [Some(&west), Some(&center), None],
                [None; 3],
            ];
            let lit = light_chunk_with_scratch(&region, &tables, false, &mut scratch);
            for dy in [-1i32, 0, 1] {
                let section = center.section_index(y + dy).unwrap();
                assert_eq!(
                    lit[section].get(index(0, y + dy, 0)),
                    u8::saturating_sub(expected, dy.unsigned_abs() as u8)
                );
            }
            northwest.set(x, y, 9, 0);
        }
    }

    #[cfg(test)]
    #[test]
    fn photon_swar_parity_borders_cutoff_nether_end_and_world_top() {
        let t = parity_tables();
        let mut old_s = BaselineScratch::new();
        let mut new_s = LightScratch::new();

        // Subcase 1: Exact 44×44 active cutoff test — place level-15 emitters and stone ceilings
        // with single-column sky holes at `gx, gz ∈ {0, 1, 2, 45, 46, 47}`!
        {
            let layout = ColumnLayout::VANILLA;
            let mut chunks: Vec<Chunk> = (-1..=1)
                .flat_map(|cz| (-1..=1).map(move |cx| Chunk::with_layout(cx, cz, layout)))
                .collect();
            // Stone roof at y=40 across all 9 chunks except single skylight holes at boundary coords
            for c in &mut chunks {
                for i in 0..256 {
                    c.set(i & 15, 40, i >> 4, 1);
                }
            }
            let set_global = |chunks: &mut [Chunk], gx: usize, y: i32, gz: usize, state: u32| {
                let (dx, lx) = (gx >> 4, (gx & 15) as i32);
                let (dz, lz) = (gz >> 4, (gz & 15) as i32);
                chunks[dz * 3 + dx].set(lx, y, lz, state);
            };
            for &coord in &[0usize, 1, 2, 45, 46, 47] {
                // Sky holes along X and Z edges
                set_global(&mut chunks, coord, 40, 20, 0);
                set_global(&mut chunks, 24, 40, coord, 0);
                // Level-15 lava emitters along X and Z edges at y=20
                set_global(&mut chunks, coord, 20, 22, 9);
                set_global(&mut chunks, 22, 20, coord, 9);
            }
            let region: [[Option<&Chunk>; 3]; 3] =
                std::array::from_fn(|dz| std::array::from_fn(|dx| Some(&chunks[dz * 3 + dx])));
            assert_bit_exact_parity(
                "boundary_44x44_cutoff",
                &region,
                &t,
                true,
                &mut old_s,
                &mut new_s,
            );
        }

        // Subcase 2: Nether (`min_y=0, height=256, sky_light=false`) + End floating island
        // (`min_y=0, height=256, sky_light=true`, open void underneath with `lowest == 0`).
        {
            let dim_layout = ColumnLayout::new(0, 256).unwrap();
            let nether_chunks: Vec<Chunk> = (-1..=1)
                .flat_map(|cz| {
                    (-1..=1).map(move |cx| {
                        let mut c = Chunk::with_layout(cx, cz, dim_layout);
                        // Bedrock ceiling y=120..128, netherrack floor y=0..32, lava fall, glowstone, slabs
                        for y in 0..32 {
                            for i in 0..256 {
                                c.set(i & 15, y, i >> 4, 1);
                            }
                        }
                        for y in 120..128 {
                            for i in 0..256 {
                                c.set(i & 15, y, i >> 4, 2);
                            }
                        }
                        for y in 32..96 {
                            c.set(6, y, 6, 9); // tall lava column
                        }
                        c.set(10, 119, 10, 10); // ceiling glowstone
                        c.set(10, 118, 10, 17); // top slab under glowstone
                        c.set(11, 32, 11, 11); // floor magma
                        for s in &mut c.sections {
                            Arc::make_mut(s).compact();
                        }
                        c
                    })
                })
                .collect();
            let r_nether: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
                std::array::from_fn(|dx| Some(&nether_chunks[dz * 3 + dx]))
            });
            assert_bit_exact_parity("nether_dim", &r_nether, &t, false, &mut old_s, &mut new_s);

            // End floating island over void (columns around island have `lowest == 0`)
            let end_chunks: Vec<Chunk> = (-1..=1)
                .flat_map(|cz| {
                    (-1..=1).map(move |cx| {
                        let mut c = Chunk::with_layout(cx, cz, dim_layout);
                        if cx == 0 && cz == 0 {
                            for y in 52..62 {
                                for lz in 3..13 {
                                    for lx in 3..13 {
                                        c.set(lx, y, lz, 1);
                                    }
                                }
                            }
                            c.set(8, 62, 8, 8);
                        }
                        c
                    })
                })
                .collect();
            let r_end: [[Option<&Chunk>; 3]; 3] =
                std::array::from_fn(|dz| std::array::from_fn(|dx| Some(&end_chunks[dz * 3 + dx])));
            assert_bit_exact_parity(
                "end_floating_island_void",
                &r_end,
                &t,
                true,
                &mut old_s,
                &mut new_s,
            );
        }

        // Subcase 3: World-top `y == max_y - 1` edge cases (unshaped stone, META_ALL_BLOCKED stone,
        // bottom slab, top slab, leaves, uniform top stone section) + partial missing neighbors.
        {
            let layout = ColumnLayout::new(0, 64).unwrap(); // 4 sections, top y = 63
            let mut chunks: Vec<Chunk> = (-1..=1)
                .flat_map(|cz| {
                    (-1..=1).map(move |cx| {
                        let mut c = Chunk::with_layout(cx, cz, layout);
                        if cx == -1 && cz == -1 {
                            // Uniform stone section right at world top!
                            c.sections[3] = uniform_section(1);
                        } else {
                            for lz in 0..16 {
                                for lx in 0..16 {
                                    let top_block = match (lx + lz) % 6 {
                                        0 => 1,  // unshaped stone at y=63 (leaks 14 downward!)
                                        1 => 2,  // META_ALL_BLOCKED at y=63 (blocks downward!)
                                        2 => 16, // bottom_slab at y=63 (blocks downward!)
                                        3 => 17, // top_slab at y=63 (passes downward!)
                                        4 => 4,  // leaves at y=63
                                        _ => 0,  // air
                                    };
                                    c.set(lx, 63, lz, top_block);
                                }
                            }
                            c.set(8, 62, 8, 16);
                            c.set(4, 62, 4, 4);
                        }
                        c
                    })
                })
                .collect();
            // Also test center chunk uniform META_ALL_BLOCKED at top in a second pass
            let full: [[Option<&Chunk>; 3]; 3] =
                std::array::from_fn(|dz| std::array::from_fn(|dx| Some(&chunks[dz * 3 + dx])));
            assert_bit_exact_parity("world_top_mixed", &full, &t, true, &mut old_s, &mut new_s);

            // Missing neighbor masks on world-top region
            let masks: [(&str, [[bool; 3]; 3]); 3] = [
                (
                    "world_top_center_only",
                    [
                        [false, false, false],
                        [false, true, false],
                        [false, false, false],
                    ],
                ),
                (
                    "world_top_corners_missing",
                    [
                        [false, true, false],
                        [true, true, true],
                        [false, true, false],
                    ],
                ),
                (
                    "world_top_west_missing",
                    [
                        [false, true, true],
                        [false, true, true],
                        [false, true, true],
                    ],
                ),
            ];
            for (name, mask) in masks {
                let region: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
                    std::array::from_fn(|dx| mask[dz][dx].then_some(&chunks[dz * 3 + dx]))
                });
                assert_bit_exact_parity(name, &region, &t, true, &mut old_s, &mut new_s);
            }

            // Replace center top section with uniform META_ALL_BLOCKED
            chunks[4].sections[3] = uniform_section(2);
            let full2: [[Option<&Chunk>; 3]; 3] =
                std::array::from_fn(|dz| std::array::from_fn(|dx| Some(&chunks[dz * 3 + dx])));
            assert_bit_exact_parity(
                "world_top_uniform_blocked",
                &full2,
                &t,
                true,
                &mut old_s,
                &mut new_s,
            );
        }
    }

    #[cfg(test)]
    #[test]
    fn photon_swar_parity_randomized_dense_and_global_palette() {
        let mut old_s = BaselineScratch::new();
        let mut new_s = LightScratch::new();

        // Part A: Randomized dense 3×3 chunks across 12 diverse seeds (compact & uncompacted 2-entry
        // uniform sections, sky/no-sky, missing neighbors, all block categories).
        {
            let t = parity_tables();
            let layout = ColumnLayout::new(0, 96).unwrap(); // 6 sections: fast & dense
            let mut rng = 0x9E37_79B9_7F4A_7C15_u64;
            let mut next = |max: usize| -> usize {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                (rng as usize) % max
            };

            for seed in 0..12 {
                let sky_light = seed % 3 != 2;
                let include_shaped = seed % 2 == 0;
                let include_mid_damp = seed % 3 == 0;
                let mut chunks = Vec::with_capacity(9);
                for cz in -1..=1 {
                    for cx in -1..=1 {
                        let mut c = Chunk::with_layout(cx, cz, layout);
                        // Create an uncompacted 2-entry uniform section on seed%4==1
                        if seed % 4 == 1 && cx == 0 && cz == 0 {
                            c.set(0, 0, 0, 1);
                            c.set(0, 0, 0, 0);
                        }
                        let base_y = 16 + next(28) as i32;
                        for y in 0..base_y {
                            for i in 0..256 {
                                if next(12) != 0 {
                                    c.set(i & 15, y, i >> 4, 1);
                                }
                            }
                        }
                        // Scatter rich dense features across y=base_y-8..95
                        for _ in 0..260 {
                            let lx = next(16) as i32;
                            let lz = next(16) as i32;
                            let lo = (base_y - 8).max(0);
                            let y = lo + next((96 - lo) as usize) as i32;
                            let state = match next(16) {
                                0..=2 => 0,
                                3 => 1,
                                4 => 2,
                                5 => 3,
                                6 => 4,
                                7 if include_mid_damp => [5, 6, 7][next(3)],
                                8 => 8,
                                9 => 9,
                                10 => 10,
                                11 => [11, 12, 13, 14, 15][next(5)],
                                12..=15 if include_shaped => [16, 17, 18, 19, 20, 21][next(6)],
                                _ => 1,
                            };
                            c.set(lx, y, lz, state);
                        }
                        if seed % 2 == 0 {
                            for s in &mut c.sections {
                                Arc::make_mut(s).compact();
                            }
                        }
                        chunks.push(c);
                    }
                }

                let region: [[Option<&Chunk>; 3]; 3] = std::array::from_fn(|dz| {
                    std::array::from_fn(|dx| {
                        let keep = (dz == 1 && dx == 1) || seed < 6 || next(10) < 7;
                        keep.then_some(&chunks[dz * 3 + dx])
                    })
                });
                assert_bit_exact_parity(
                    &format!("random_dense_seed_{seed}"),
                    &region,
                    &t,
                    sky_light,
                    &mut old_s,
                    &mut new_s,
                );
            }
        }

        // Part B: Global palette (>256 distinct block states in one section, `palette() == None`),
        // exercising global-palette unpack, shaped lookup, mid-damp detection, and sky-ray!
        {
            let cell = |dampening, emission, faces: [u16; 6]| Cell {
                dampening,
                emission,
                dynamic: false,
                shaped: faces.iter().any(|f| *f != EMPTY),
                faces,
            };
            let mut cells = Vec::with_capacity(300);
            cells.push(cell(0, 0, [EMPTY; 6])); // 0 = air
            for id in 1..300u32 {
                let c = match id % 9 {
                    0 => cell(0, 0, [EMPTY; 6]),
                    1 => cell(15, 0, [EMPTY; 6]),
                    2 => cell(15, 0, [FULL; 6]),
                    3 => cell(1, 0, [EMPTY; 6]),
                    4 => cell(3, 0, [EMPTY; 6]),
                    5 => cell(0, 14, [EMPTY; 6]),
                    6 => cell(15, 11, [EMPTY; 6]),
                    7 => cell(0, 0, [FULL, EMPTY, 2, 2, 2, 2]),
                    _ => cell(0, 0, [EMPTY, FULL, 3, 3, 3, 3]),
                };
                cells.push(c);
            }
            let global_t = LightTables::from_parts(
                cells,
                vec![
                    false, true, false, false, true, true, true, true, false, true, false, true,
                    false, true, true, false,
                ],
                4,
            );
            let layout = ColumnLayout::new(0, 64).unwrap();
            let mut chunks: Vec<Chunk> = (-1..=1)
                .flat_map(|cz| (-1..=1).map(move |cx| Chunk::with_layout(cx, cz, layout)))
                .collect();
            // Fill section 1 (y=16..32) in centre chunk with 290 distinct states -> forces global palette!
            let mut blocks = [0u32; 4096];
            for (i, slot) in blocks.iter_mut().enumerate() {
                *slot = if i < 290 {
                    i as u32
                } else if i % 11 == 0 {
                    ((i * 13) % 290) as u32
                } else {
                    0
                };
            }
            let global_sec = Section {
                blocks: Section::from_blocks(&blocks),
                ..Default::default()
            };
            assert!(
                global_sec.blocks.is_global(),
                "expected global palette for 290 distinct states"
            );
            chunks[4].sections[1] = Arc::new(global_sec);
            chunks[3].set(15, 24, 8, 5); // neighbor emitter spilling into global-palette section
            let region: [[Option<&Chunk>; 3]; 3] =
                std::array::from_fn(|dz| std::array::from_fn(|dx| Some(&chunks[dz * 3 + dx])));
            assert_bit_exact_parity(
                "global_palette_sky",
                &region,
                &global_t,
                true,
                &mut old_s,
                &mut new_s,
            );
            assert_bit_exact_parity(
                "global_palette_nosky",
                &region,
                &global_t,
                false,
                &mut old_s,
                &mut new_s,
            );
        }
    }

    #[test]
    fn fast_light_diff_matches_cell_scan_for_every_variant_pair() {
        let mut sky_a = [0u8; 2048];
        let mut sky_b = [0u8; 2048];
        sky_a[0] = 0x53; // x=0 -> 3, x=1 -> 5
        sky_b[0] = 0x54; // x=0 -> 4 (low face differs), x=1 -> 5
        sky_b[7] = 0x90; // x=15 -> 9 (high face differs)
        sky_b[100] = 0x07; // interior differs

        let mut full_a = [0xF0u8; 4096];
        let mut full_b = [0xF0u8; 4096];
        full_a[0] = 0xE2;
        full_b[0] = 0xE2;
        full_b[15] = 0xD2; // x=15 high face
        full_b[(15 << 8) | (15 << 4) | 7] = 0xF5; // top-south interior x

        let variants = [
            Light::Uniform(0xF0),
            Light::Uniform(0xF2),
            Light::Uniform(0xE0),
            Light::Uniform(0x00),
            Light::Uniform(0x02),
            Light::Sky(Box::new(sky_a), 0),
            Light::Sky(Box::new(sky_b), 0),
            Light::Sky(Box::new(sky_a), 2),
            Light::Block(Box::new(sky_a), 15),
            Light::Block(Box::new(sky_b), 15),
            Light::Block(Box::new(sky_a), 14),
            Light::Full(Box::new(full_a)),
            Light::Full(Box::new(full_b)),
        ];

        for a in &variants {
            for b in &variants {
                let mut expected_classes = 0u32;
                for i in 0..4096 {
                    if a.get(i) != b.get(i) {
                        let (x, y, z) = (i as i32 & 15, (i >> 8) as i32, (i >> 4) as i32 & 15);
                        expected_classes |= 1 << LightChanges::class(x, y, z);
                    }
                }
                assert_eq!(light_diff_classes(a, b), expected_classes);
                for bits in [0xF0u8, 0x0Fu8] {
                    let expected_bits = (0..4096).any(|i| (a.get(i) ^ b.get(i)) & bits != 0);
                    assert_eq!(light_differs_in_bits(a, b, bits), expected_bits);
                }
            }
        }
    }

    #[test]
    fn class_index_matches_independent_coordinates_for_all_section_cells() {
        let axis_class = |v: i32| match v & 15 {
            0 => 0u32,
            15 => 2,
            _ => 1,
        };
        for i in 0..4096usize {
            let x = (i & 15) as i32;
            let z = ((i >> 4) & 15) as i32;
            let y = (i >> 8) as i32;
            let expected = axis_class(x) + 3 * axis_class(y) + 9 * axis_class(z);
            assert_eq!(LightChanges::class_index(i), expected, "index {i}");
            assert_eq!(LightChanges::class(x, y, z), expected, "({x},{y},{z})");
        }
    }
}
