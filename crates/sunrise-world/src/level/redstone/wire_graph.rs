//! Per-cascade indexed wire graph and O(1) redstone-wire state tables.
//!
//! `DefaultRedstoneWireEvaluator.updatePowerStrength` visits every wire in a
//! cascade multiple times (e.g. a turning-off wire line or field bounces power
//! down in steps of two). Without a per-cascade graph, every wire change
//! re-reads the world across:
//!
//! - `getBestNeighborSignal` with wire signals off (six neighbours, plus
//!   `getDirectSignalTo`'s six around every conductor);
//! - `getIncomingSignal` (four horizontal neighbours plus the step up or down);
//! - `canSurvive` on every wire notification (the block below);
//! - `set_block`'s shape updates (`updateIndirectNeighbourShapes` twice plus six
//!   `updateNeighbourShapes`, which re-run `RedstoneWireBlock.updateShape` on
//!   neighbouring wires even though only `power` changed); and
//! - the seven `updateNeighborsAt` fan-outs (`7 x 6 = 42` `neighborChanged`
//!   dispatches, mostly hitting inert blocks such as air and stone).
//!
//! [`WireGraph`] caches the cells touched by one neighbour-update run in a flat
//! `Vec<GraphNode>` indexed by [`NodeId`] (backed by `FxHashMap<BlockPos, NodeId>`).
//! Every cell is read from the level at most once per unbroken wire-only segment
//! of a run:
//!
//! - Each wire node caches its `block_signal`, its direct source wire [`NodeId`]s
//!   (at most 8, eliminating per-neighbour hash lookups during `getIncomingSignal`),
//!   its `can_survive` answer, its active `update_neighbour_shapes` targets, its
//!   `settled_shape_dirs` mask, its indirect-shape mask, and its active (non-inert)
//!   fan-out slice in exact vanilla `java_hash_set_order` x `UPDATE_ORDER` sequence.
//! - Each conductor cell caches `getDirectSignalTo` (with wire signals off).
//! - Any write where both old and new states are `minecraft:redstone_wire` updates
//!   the node in place (clearing shape-dependent flags only if connection sides
//!   changed).
//! - Any write where either side is not `minecraft:redstone_wire` clears the graph
//!   and bumps [`WireGraph::generation`]; any in-flight `WireFanout` frame on the
//!   updater stack observes the generation mismatch and seamlessly finishes its
//!   remaining raw vanilla slots (`raw_slot..42`) against live level reads.
//!
//! Nothing survives a neighbour-update run (`begin` / `end` in `add_and_run`), so
//! there is no cross-tick invalidation. Vanilla's exact write order, intermediate
//! block states, `neighborChanged` order on every active block, `updateShape`
//! results, and `updater.count` budget are preserved bit-for-bit.

use crate::{
    level::{
        data::Props,
        states::{BlockId, StateTable},
    },
    registry::BlockStateId,
};
use sunrise_core::{fast_hash::FxHashMap, geometry::Direction, position::BlockPos};

/// Index into [`WireGraph::nodes`].
pub(crate) type NodeId = u32;
pub(crate) const NO_NODE: NodeId = u32::MAX;

/// Encoded `RedstoneSide` values for [`WireStates`].
pub(crate) const WIRE_NONE: u8 = 0;
pub(crate) const WIRE_SIDE: u8 = 1;
pub(crate) const WIRE_UP: u8 = 2;

/// Bitmask of the four horizontal [`Direction`] discriminants (`North..=East`).
pub(crate) const HORIZONTAL_DIR_MASK: u8 = (1 << Direction::North as u8)
    | (1 << Direction::East as u8)
    | (1 << Direction::South as u8)
    | (1 << Direction::West as u8);

/// Horizontal direction index matching `update::HORIZONTAL` (`N=0, E=1, S=2, W=3`).
#[inline]
pub(crate) const fn horizontal_index(direction: Direction) -> u8 {
    match direction {
        Direction::North => 0,
        Direction::East => 1,
        Direction::South => 2,
        Direction::West => 3,
        _ => 0,
    }
}

/// Precomputed O(1) lookup tables for `minecraft:redstone_wire`'s 1,296 states.
///
/// Replaces repeated `StateTable` linear slot/value scans on the wire hot path.
/// For synthetic minimal unit-test registries that lack the full wire properties,
/// `valid` is false and callers fall back to `StateTable`.
#[derive(Clone, Debug, Default)]
pub(crate) struct WireStates {
    valid: bool,
    base: u32,
    count: u32,
    power_stride: i32,
    /// `state.0 - base` -> `power` (`0..=15`).
    power: Box<[u8]>,
    /// `state.0 - base` -> packed 4x2-bit sides: `N | (E << 2) | (S << 4) | (W << 6)`.
    shape: Box<[u8]>,
    /// `((((n * 3 + e) * 3 + s) * 3 + w) * 16) + power` -> `BlockStateId`.
    by_shape_power: Box<[BlockStateId]>,
}

impl WireStates {
    pub(crate) fn new(table: &StateTable, props: &Props, wire_block: BlockId) -> Self {
        let info = table.info(wire_block);
        let base = info.base.0;
        let count = info.count;
        if count != 81 * 16 {
            return Self::default();
        }
        let side_code = |text: &str| match text {
            "none" => Some(WIRE_NONE),
            "side" => Some(WIRE_SIDE),
            "up" => Some(WIRE_UP),
            _ => None,
        };
        let mut power = vec![0u8; count as usize];
        let mut shape = vec![0u8; count as usize];
        let mut by_shape_power = vec![BlockStateId(u32::MAX); 81 * 16];
        for offset in 0..count {
            let state = BlockStateId(base + offset);
            let Some(p) = table.value(state, props.power).and_then(|v| v.int) else {
                return Self::default();
            };
            if !(0..16).contains(&p) {
                return Self::default();
            }
            let (Some(n), Some(e), Some(s), Some(w)) = (
                side_code(table.text(state, props.north)),
                side_code(table.text(state, props.east)),
                side_code(table.text(state, props.south)),
                side_code(table.text(state, props.west)),
            ) else {
                return Self::default();
            };
            let idx = offset as usize;
            power[idx] = p as u8;
            shape[idx] = n | (e << 2) | (s << 4) | (w << 6);
            let shape_idx = (((n as usize * 3 + e as usize) * 3 + s as usize) * 3) + w as usize;
            let slot = &mut by_shape_power[shape_idx * 16 + p as usize];
            if slot.0 != u32::MAX {
                return Self::default();
            }
            *slot = state;
        }
        if by_shape_power.iter().any(|s| s.0 == u32::MAX) {
            return Self::default();
        }
        let power_stride = by_shape_power[1].0 as i32 - by_shape_power[0].0 as i32;
        for shape_idx in 0..81 {
            let start = by_shape_power[shape_idx * 16].0 as i32;
            for p in 0..16 {
                if by_shape_power[shape_idx * 16 + p].0 as i32 != start + p as i32 * power_stride {
                    return Self::default();
                }
            }
        }
        Self {
            valid: true,
            base,
            count,
            power_stride,
            power: power.into_boxed_slice(),
            shape: shape.into_boxed_slice(),
            by_shape_power: by_shape_power.into_boxed_slice(),
        }
    }

    #[inline]
    pub(crate) fn is_valid(&self) -> bool {
        self.valid
    }

    #[inline]
    pub(crate) fn is_wire(&self, state: BlockStateId) -> bool {
        self.valid && state.0.wrapping_sub(self.base) < self.count
    }

    #[inline]
    pub(crate) fn power(&self, state: BlockStateId) -> u8 {
        debug_assert!(self.is_wire(state));
        self.power[(state.0 - self.base) as usize]
    }

    #[inline]
    pub(crate) fn set_power(
        &self,
        state: BlockStateId,
        old_power: u8,
        new_power: u8,
    ) -> BlockStateId {
        debug_assert!(self.is_wire(state));
        debug_assert_eq!(self.power(state), old_power);
        debug_assert!(new_power < 16);
        let id = state.0 as i32 + (i32::from(new_power) - i32::from(old_power)) * self.power_stride;
        let next = BlockStateId(id as u32);
        debug_assert!(self.is_wire(next));
        debug_assert_eq!(self.power(next), new_power);
        debug_assert_eq!(self.shape(next), self.shape(state));
        next
    }

    #[inline]
    pub(crate) fn shape(&self, state: BlockStateId) -> u8 {
        debug_assert!(self.is_wire(state));
        self.shape[(state.0 - self.base) as usize]
    }

    #[inline]
    pub(crate) fn side(&self, state: BlockStateId, direction: Direction) -> u8 {
        (self.shape(state) >> (horizontal_index(direction) * 2)) & 3
    }

    #[inline]
    pub(crate) fn connected(&self, state: BlockStateId, direction: Direction) -> bool {
        self.side(state, direction) != WIRE_NONE
    }

    #[inline]
    pub(crate) fn is_dot(&self, state: BlockStateId) -> bool {
        self.shape(state) == 0
    }

    #[inline]
    pub(crate) fn is_cross(&self, state: BlockStateId) -> bool {
        let s = self.shape(state);
        ((s & 0x55) | ((s >> 1) & 0x55)) == 0x55
    }

    #[inline]
    pub(crate) fn state_for_sides(&self, n: u8, e: u8, s: u8, w: u8, power: u8) -> BlockStateId {
        let shape_idx = (((n as usize * 3 + e as usize) * 3 + s as usize) * 3) + w as usize;
        self.by_shape_power[shape_idx * 16 + power as usize]
    }

    #[inline]
    pub(crate) fn with_side(
        &self,
        state: BlockStateId,
        direction: Direction,
        side: u8,
    ) -> BlockStateId {
        let off = (state.0 - self.base) as usize;
        let p = self.power[off];
        let shift = horizontal_index(direction) * 2;
        let s = (self.shape[off] & !(3 << shift)) | (side << shift);
        self.state_for_sides(s & 3, (s >> 2) & 3, (s >> 4) & 3, (s >> 6) & 3, p)
    }

    #[inline]
    pub(crate) fn cross_state(&self, power: u8) -> BlockStateId {
        self.state_for_sides(WIRE_SIDE, WIRE_SIDE, WIRE_SIDE, WIRE_SIDE, power)
    }
}

/// Bit flags on [`GraphNode::flags`].
pub(crate) const NODE_IS_WIRE: u8 = 1 << 0;
pub(crate) const NODE_WIRE_IDENTIFIED: u8 = 1 << 1;
pub(crate) const NODE_SURVIVE_KNOWN: u8 = 1 << 2;
pub(crate) const NODE_CAN_SURVIVE: u8 = 1 << 3;
pub(crate) const NODE_FANOUT_BUILT: u8 = 1 << 4;
pub(crate) const NODE_DIRECT_SIGNAL_KNOWN: u8 = 1 << 5;
pub(crate) const NODE_INDIRECT_KNOWN: u8 = 1 << 6;
pub(crate) const NODE_SHAPES_BUILT: u8 = 1 << 7;

/// One active target in a wire's 42-slot `updateNeighborsAt` fan-out.
#[derive(Clone, Copy)]
pub(crate) struct FanoutEntry {
    pub node_id: NodeId,
    /// Vanilla slot index `target_idx * 6 + dir_idx` in `0..42`.
    pub raw_slot: u8,
    pub is_wire: bool,
}

/// One active cardinal neighbour in a wire's `updateNeighbourShapes` loop.
#[derive(Clone, Copy)]
pub(crate) struct ShapeTarget {
    pub node_id: NodeId,
    /// Direction from the notified neighbour back toward the changed wire.
    pub opp_dir: Direction,
    /// `1 << (opp_dir as u8)`.
    pub opp_bit: u8,
    pub is_wire: bool,
}

/// One cell cached during a neighbour-update cascade.
#[derive(Clone, Copy)]
pub(crate) struct GraphNode {
    pub pos: BlockPos,
    /// Live `BlockStateId` at `pos` (kept in sync by `begin_block_write`).
    pub state: BlockStateId,
    /// `getBestNeighborSignal` with wire signals suppressed (`NODE_WIRE_IDENTIFIED`).
    pub block_signal: u8,
    /// Current wire `POWER` (`0..=15`) when `NODE_IS_WIRE` is set.
    pub power: u8,
    /// `getDirectSignalTo` with wire signals suppressed (`NODE_DIRECT_SIGNAL_KNOWN`).
    pub direct_signal_no_wire: u8,
    pub flags: u8,
    /// Number of valid entries in `source_ids` (`0..=8`).
    pub source_count: u8,
    /// Bit `d` (`Direction as u8`) set when `redstone_wire_update_shape` already
    /// returned `current` unchanged for this wire's current connection shape.
    pub settled_shape_dirs: u8,
    /// Bitmask for `wire_update_indirect` (`NODE_INDIRECT_KNOWN`):
    /// bit `h * 2` = `below(rel(pos, HORIZONTAL[h]))` is wire,
    /// bit `h * 2 + 1` = `above(rel(pos, HORIZONTAL[h]))` is wire.
    pub indirect_mask: u8,
    pub fanout_len: u8,
    pub shape_len: u8,
    pub fanout_start: u32,
    pub shape_start: u32,
    /// Direct [`NodeId`]s of surrounding wires whose power feeds `getIncomingSignal`.
    pub source_ids: [NodeId; 8],
}

impl GraphNode {
    #[inline]
    fn new(pos: BlockPos, state: BlockStateId, is_wire: bool, power: u8) -> Self {
        Self {
            pos,
            state,
            block_signal: 0,
            power,
            direct_signal_no_wire: 0,
            flags: if is_wire { NODE_IS_WIRE } else { 0 },
            source_count: 0,
            settled_shape_dirs: 0,
            indirect_mask: 0,
            fanout_len: 0,
            shape_len: 0,
            fanout_start: 0,
            shape_start: 0,
            source_ids: [NO_NODE; 8],
        }
    }
}

/// The per-run cell and wire topology graph.
///
/// Lives on [`Ticks`](crate::level::Ticks) and reuses its backing allocations
/// across runs so steady-state cascades perform zero heap allocations.
#[derive(Default)]
pub(crate) struct WireGraph {
    index: FxHashMap<BlockPos, NodeId>,
    pub(crate) nodes: Vec<GraphNode>,
    pub(crate) fanout_entries: Vec<FanoutEntry>,
    pub(crate) shape_targets: Vec<ShapeTarget>,
    /// Monotonically incremented on every [`Self::begin`] and [`Self::invalidate`].
    /// In-flight `Update::WireFanout` frames compare against this to detect
    /// mid-cascade non-wire writes and fall back cleanly to live reads.
    generation: u32,
    active: bool,
}

impl WireGraph {
    /// Start a neighbour-update run. When `enabled` is false (e.g. mod hooks or
    /// `redstone_experiments` are active), the graph stays inactive and all
    /// callers run the uncached vanilla path.
    #[inline]
    pub(crate) fn begin(&mut self, enabled: bool) {
        debug_assert!(!self.active, "an update run left its wire cache behind");
        self.active = enabled;
        self.generation = self.generation.wrapping_add(1);
        if !self.nodes.is_empty() {
            self.clear_storage();
        }
    }

    /// Finish the run. Nothing survives past `add_and_run`.
    #[inline]
    pub(crate) fn end(&mut self) {
        self.active = false;
        self.generation = self.generation.wrapping_add(1);
        if !self.nodes.is_empty() {
            self.clear_storage();
        }
    }

    #[inline]
    fn clear_storage(&mut self) {
        self.index.clear();
        self.nodes.clear();
        self.fanout_entries.clear();
        self.shape_targets.clear();
    }

    #[inline]
    pub(crate) fn active(&self) -> bool {
        self.active
    }

    #[inline]
    pub(crate) fn generation(&self) -> u32 {
        self.generation
    }

    #[inline]
    pub(crate) fn is_generation(&self, generation: u32) -> bool {
        self.active && self.generation == generation
    }

    /// Return the node id and state for `pos`, inserting a fresh node on miss.
    #[inline]
    pub(crate) fn get_or_insert_with(
        &mut self,
        pos: BlockPos,
        wire_states: &WireStates,
        read: impl FnOnce() -> BlockStateId,
    ) -> (NodeId, BlockStateId) {
        if let Some(&id) = self.index.get(&pos) {
            return (id, self.nodes[id as usize].state);
        }
        let state = read();
        let is_wire = wire_states.is_wire(state);
        let power = if is_wire { wire_states.power(state) } else { 0 };
        let id = self.nodes.len() as NodeId;
        self.nodes.push(GraphNode::new(pos, state, is_wire, power));
        self.index.insert(pos, id);
        (id, state)
    }

    /// Update a wire node in place after a `redstone_wire -> redstone_wire` write.
    ///
    /// When `shape_changed` is true, connection-shape flags on this node are
    /// cleared; neighbours' `settled_shape_dirs` remain valid because no wire's
    /// `updateShape` depends on a neighbour wire's `power` or connection shape.
    #[inline]
    pub(crate) fn update_wire_state(
        &mut self,
        pos: BlockPos,
        state: BlockStateId,
        power: u8,
        shape_changed: bool,
    ) {
        if !self.active {
            return;
        }
        if let Some(&id) = self.index.get(&pos) {
            let node = &mut self.nodes[id as usize];
            node.state = state;
            node.power = power;
            if shape_changed {
                node.settled_shape_dirs = 0;
                node.flags &= !NODE_INDIRECT_KNOWN;
            }
        }
    }

    /// Fast-path in-place update when the caller already holds `node_id` and
    /// only `power` changed (connection shape unchanged).
    #[inline]
    pub(crate) fn set_wire_power_by_id(&mut self, id: NodeId, state: BlockStateId, power: u8) {
        let node = &mut self.nodes[id as usize];
        node.state = state;
        node.power = power;
    }

    /// Drop every cached node and bump the generation after any non-wire write.
    #[inline]
    pub(crate) fn invalidate(&mut self) {
        if self.active {
            self.generation = self.generation.wrapping_add(1);
            if !self.nodes.is_empty() {
                self.clear_storage();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_advances_and_invalidates_nodes() {
        let mut graph = WireGraph::default();
        let empty = WireStates::default();
        assert!(!graph.active());
        graph.begin(true);
        assert!(graph.active());
        let g1 = graph.generation();
        assert!(graph.is_generation(g1));
        let pos = BlockPos::new(1, 64, 2);
        let mut reads = 0;
        let (id, state) = graph.get_or_insert_with(pos, &empty, || {
            reads += 1;
            BlockStateId(42)
        });
        assert_eq!(id, 0);
        assert_eq!(state, BlockStateId(42));
        assert_eq!(reads, 1);
        // Second read hits the cache without calling the level reader.
        let (id2, state2) = graph.get_or_insert_with(pos, &empty, || {
            reads += 1;
            BlockStateId(99)
        });
        assert_eq!((id2, state2), (0, BlockStateId(42)));
        assert_eq!(reads, 1);

        // In-place wire power update preserves generation and updates state/power.
        graph.nodes[0].settled_shape_dirs = HORIZONTAL_DIR_MASK;
        graph.nodes[0].flags |= NODE_INDIRECT_KNOWN;
        graph.update_wire_state(pos, BlockStateId(43), 7, false);
        assert!(graph.is_generation(g1));
        assert_eq!(graph.nodes[0].state, BlockStateId(43));
        assert_eq!(graph.nodes[0].power, 7);
        assert_eq!(graph.nodes[0].settled_shape_dirs, HORIZONTAL_DIR_MASK);
        assert_ne!(graph.nodes[0].flags & NODE_INDIRECT_KNOWN, 0);

        // A wire shape change clears shape-dependent caches without dropping the graph.
        graph.update_wire_state(pos, BlockStateId(44), 7, true);
        assert!(graph.is_generation(g1));
        assert_eq!(graph.nodes[0].settled_shape_dirs, 0);
        assert_eq!(graph.nodes[0].flags & NODE_INDIRECT_KNOWN, 0);

        // A non-wire write drops the graph and bumps generation.
        graph.invalidate();
        assert!(graph.active());
        assert!(!graph.is_generation(g1));
        assert!(graph.nodes.is_empty());

        graph.end();
        assert!(!graph.active());
        assert!(!graph.is_generation(graph.generation()));
    }

    #[test]
    fn inactive_graph_ignores_invalidate() {
        let mut graph = WireGraph::default();
        graph.begin(false);
        assert!(!graph.active());
        let g = graph.generation();
        graph.invalidate();
        assert_eq!(graph.generation(), g);
        graph.end();
    }
}
