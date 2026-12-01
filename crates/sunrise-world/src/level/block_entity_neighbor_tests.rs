use super::tests::{TestLevel, fixture};
use super::*;
use std::cell::RefCell;

#[test]
#[ignore = "daily"]
fn block_entity_neighbor_notices_and_weak_changes() {
    struct Observer {
        inner: TestLevel,
        seen: RefCell<Vec<(BlockPos, BlockPos)>>,
        weak: bool,
        unloaded: Option<BlockPos>,
        queries: RefCell<Vec<BlockPos>>,
    }
    impl BlockEntityNeighbors for Observer {
        fn observe_block_entity_neighbor(
            &self,
            pos: BlockPos,
            _: BlockStateId,
            neighbor: BlockPos,
        ) {
            self.seen.borrow_mut().push((pos, neighbor));
        }
        fn receives_weak_changes(&self, pos: BlockPos, _: BlockStateId) -> bool {
            self.queries.borrow_mut().push(pos);
            self.weak
        }
    }
    impl LevelAccess for Observer {
        fn block_state(&self, pos: BlockPos) -> BlockStateId {
            self.inner.block_state(pos)
        }
        fn set_raw(&mut self, pos: BlockPos, state: BlockStateId) -> Option<BlockStateId> {
            self.inner.set_raw(pos, state)
        }
        fn is_loaded(&self, pos: BlockPos) -> bool {
            Some(pos) != self.unloaded && self.inner.is_loaded(pos)
        }
        fn random(&mut self) -> &mut LegacyRandom {
            self.inner.random()
        }
        fn game_time(&self) -> i64 {
            0
        }

        fn observe_neighbor_changed(
            &mut self,
            _: &mut Ticks,
            pos: BlockPos,
            _: BlockStateId,
            _: BlockId,
            _: bool,
        ) {
            self.seen.borrow_mut().push((pos, BlockPos::new(-99, 0, 0)));
        }
    }
    let f = fixture();
    let b = &f.behaviours;
    let origin = BlockPos::new(0, 64, 0);
    let adjacent = BlockPos::new(1, 64, 0);
    let far = BlockPos::new(2, 64, 0);
    // Independent coordinates pin every direction, not the production direction list.
    for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        let adjacent = BlockPos::new(dx, 64, dz);
        let far = BlockPos::new(2 * dx, 64, 2 * dz);
        for unloaded in [adjacent, far] {
            let mut level = Observer {
                inner: TestLevel::new(b),
                seen: RefCell::new(Vec::new()),
                weak: true,
                unloaded: Some(unloaded),
                queries: RefCell::new(Vec::new()),
            };
            level.set_raw(
                adjacent,
                f.registry.default_state("minecraft:stone").unwrap(),
            );
            level.set_raw(origin, f.registry.default_state("minecraft:chest").unwrap());
            let mut ticks = Ticks::new(0);
            b.container_changed(&mut level, &mut ticks, origin);
            let seen = level.seen.borrow();
            if unloaded == adjacent {
                assert!(!seen.contains(&(adjacent, origin)));
                assert!(!seen.contains(&(far, origin)));
                assert!(!level.queries.borrow().contains(&far));
            } else {
                assert!(seen.contains(&(adjacent, origin)), "direction {dx}, {dz}");
                assert!(
                    level.queries.borrow().contains(&far),
                    "unloaded far cell is queried"
                );
                assert!(
                    seen.contains(&(far, origin)),
                    "unloaded far cell is notified"
                );
                assert!(!level.is_loaded(far), "notification must not load its cell");
            }
        }
    }
    for weak in [false, true] {
        let mut level = Observer {
            inner: TestLevel::new(b),
            seen: RefCell::new(Vec::new()),
            weak,
            unloaded: None,
            queries: RefCell::new(Vec::new()),
        };
        level.set_raw(
            adjacent,
            f.registry.default_state("minecraft:stone").unwrap(),
        );
        let mut ticks = Ticks::new(0);
        level.set_raw(origin, f.registry.default_state("minecraft:chest").unwrap());
        b.container_changed(&mut level, &mut ticks, origin);
        let seen = level.seen.borrow();
        assert_eq!(
            seen.iter()
                .filter(|&&(p, n)| p == adjacent && n == origin)
                .count(),
            1
        );
        assert_eq!(
            seen.iter()
                .filter(|&&(p, n)| p == far && n == origin)
                .count(),
            usize::from(weak)
        );
        drop(seen);
        level.seen.borrow_mut().clear();
        level.set_raw(
            adjacent,
            f.registry.default_state("minecraft:comparator").unwrap(),
        );
        level.set_raw(
            origin,
            f.registry.default_state("minecraft:command_block").unwrap(),
        );
        b.update_neighbour_for_output_signal(&mut level, &mut ticks, origin);
        let seen = level.seen.borrow();
        let vanilla = seen
            .iter()
            .position(|&(p, n)| p == adjacent && n == BlockPos::new(-99, 0, 0))
            .unwrap();
        let notice = seen
            .iter()
            .position(|&(p, n)| p == adjacent && n == origin)
            .unwrap();
        assert!(vanilla < notice);
        assert_eq!(
            seen.iter()
                .filter(|&&(p, n)| p == adjacent && n == origin)
                .count(),
            1
        );
    }
}

#[test]
#[ignore = "daily"]
fn notify_tile_change_tells_six_neighbours_then_forwards_weak_changes() {
    use sunrise_core::geometry::Direction;
    struct Observer {
        inner: TestLevel,
        log: RefCell<Vec<(&'static str, BlockPos)>>,
        /// The `neighbor` argument of every `on_neighbor_change` notice.
        sources: RefCell<Vec<BlockPos>>,
        /// The block every `neighbor_changed` named as the one that changed.
        changed_blocks: RefCell<Vec<BlockId>>,
        weak: bool,
        unloaded: Option<BlockPos>,
        queries: RefCell<Vec<BlockPos>>,
    }
    impl BlockEntityNeighbors for Observer {
        fn observe_block_entity_neighbor(
            &self,
            pos: BlockPos,
            _: BlockStateId,
            neighbor: BlockPos,
        ) {
            self.log.borrow_mut().push(("on_neighbor_change", pos));
            self.sources.borrow_mut().push(neighbor);
        }
        fn receives_weak_changes(&self, pos: BlockPos, _: BlockStateId) -> bool {
            self.queries.borrow_mut().push(pos);
            self.weak
        }
    }
    impl LevelAccess for Observer {
        fn block_state(&self, pos: BlockPos) -> BlockStateId {
            self.inner.block_state(pos)
        }
        fn set_raw(&mut self, pos: BlockPos, state: BlockStateId) -> Option<BlockStateId> {
            self.inner.set_raw(pos, state)
        }
        fn is_loaded(&self, pos: BlockPos) -> bool {
            Some(pos) != self.unloaded && self.inner.is_loaded(pos)
        }
        fn random(&mut self) -> &mut LegacyRandom {
            self.inner.random()
        }
        fn game_time(&self) -> i64 {
            0
        }

        fn observe_neighbor_changed(
            &mut self,
            _: &mut Ticks,
            pos: BlockPos,
            _: BlockStateId,
            changed: BlockId,
            _: bool,
        ) {
            self.log.borrow_mut().push(("neighbor_changed", pos));
            self.changed_blocks.borrow_mut().push(changed);
        }
    }
    fn observer(inner: TestLevel, weak: bool, unloaded: Option<BlockPos>) -> Observer {
        Observer {
            inner,
            log: RefCell::new(Vec::new()),
            sources: RefCell::new(Vec::new()),
            changed_blocks: RefCell::new(Vec::new()),
            weak,
            unloaded,
            queries: RefCell::new(Vec::new()),
        }
    }
    let f = fixture();
    let b = &f.behaviours;
    let origin = BlockPos::new(0, 64, 0);
    let stone = f.registry.default_state("minecraft:stone").unwrap();
    let chest = f.registry.default_state("minecraft:chest").unwrap();
    // Every neighbour of `origin` is stone: a redstone conductor, so each one continues the
    // walk to the cell behind it.
    let directions = [
        Direction::Down,
        Direction::Up,
        Direction::North,
        Direction::South,
        Direction::West,
        Direction::East,
    ];
    for weak in [false, true] {
        let mut level = observer(TestLevel::new(b), weak, None);
        level.set_raw(origin, chest);
        for direction in directions {
            level.set_raw(
                origin.offset(
                    direction.normal()[0],
                    direction.normal()[1],
                    direction.normal()[2],
                ),
                stone,
            );
        }
        let mut ticks = Ticks::new(0);
        b.notify_tile_change(&mut level, &mut ticks, origin);
        let log = level.log.borrow();
        for direction in directions {
            let [dx, dy, dz] = direction.normal();
            let neighbor = origin.offset(dx, dy, dz);
            let farther = neighbor.offset(dx, dy, dz);
            let notice = log
                .iter()
                .position(|&(kind, at)| kind == "on_neighbor_change" && at == neighbor)
                .unwrap_or_else(|| panic!("{direction:?}: the neighbour hears on_neighbor_change"));
            let changed = log
                .iter()
                .position(|&(kind, at)| kind == "neighbor_changed" && at == neighbor)
                .unwrap_or_else(|| panic!("{direction:?}: the neighbour hears neighbor_changed"));
            assert!(
                notice < changed,
                "{direction:?}: onNeighborChange runs first"
            );
            assert_eq!(
                log.iter()
                    .filter(|&&(kind, at)| kind == "neighbor_changed" && at == neighbor)
                    .count(),
                1,
                "{direction:?}: one neighbor_changed"
            );
            // The weak-changes hop is asked about the farther cell, whose `weak_changes`
            // answer alone decides whether it hears; the notice stays a comparator-walk one.
            assert!(level.queries.borrow().contains(&farther));
            assert!(
                !log.iter()
                    .any(|&(kind, at)| kind == "on_neighbor_change" && at == farther)
            );
            assert_eq!(
                log.iter()
                    .filter(|&&(kind, at)| kind == "neighbor_changed" && at == farther)
                    .count(),
                usize::from(weak),
                "{direction:?}: the conductor forwards neighbor_changed only to a weak-changes cell"
            );
        }
        assert!(
            level
                .sources
                .borrow()
                .iter()
                .all(|&source| source == origin)
        );
        assert!(
            level
                .changed_blocks
                .borrow()
                .iter()
                .all(|&changed| changed == b.block(chest))
        );
    }
    // A neighbour that is not a conductor forwards nothing and asks nothing about its farther
    // cell; a cell that is not loaded hears nothing at all.
    let mut level = observer(TestLevel::new(b), true, None);
    level.set_raw(origin, chest);
    let mut ticks = Ticks::new(0);
    b.notify_tile_change(&mut level, &mut ticks, origin);
    assert!(
        level.queries.borrow().is_empty(),
        "air neighbours are no conductors and have no weak-changes cell behind them"
    );
    level.log.borrow_mut().clear();
    level.set_raw(origin.offset(1, 0, 0), stone);
    b.notify_tile_change(&mut level, &mut ticks, origin);
    assert_eq!(
        *level.queries.borrow(),
        vec![origin.offset(2, 0, 0)],
        "only the cell behind the one conductor is asked"
    );
    assert!(
        level
            .log
            .borrow()
            .iter()
            .any(|&(kind, at)| kind == "neighbor_changed" && at == origin.offset(2, 0, 0))
    );
    let mut level = observer(TestLevel::new(b), true, Some(origin.offset(1, 0, 0)));
    level.set_raw(origin, chest);
    level.set_raw(origin.offset(1, 0, 0), stone);
    b.notify_tile_change(&mut level, &mut ticks, origin);
    assert!(
        !level
            .log
            .borrow()
            .iter()
            .any(|&(_, at)| at == origin.offset(1, 0, 0)),
        "an unloaded neighbour hears nothing and loads no chunk"
    );
    assert!(!level.queries.borrow().contains(&origin.offset(2, 0, 0)));
}

#[test]
#[ignore = "daily"]
fn block_entity_neighbor_default_is_vanilla() {
    let f = fixture();
    let b = &f.behaviours;
    let mut level = TestLevel::new(b);
    let origin = BlockPos::new(0, 64, 0);
    level.set_raw(
        origin,
        f.registry.default_state("minecraft:command_block").unwrap(),
    );
    let mut ticks = Ticks::new(0);
    b.update_neighbour_for_output_signal(&mut level, &mut ticks, origin);
    assert_eq!(
        level.block_state(origin),
        f.registry.default_state("minecraft:command_block").unwrap()
    );
    assert!(!level.receives_weak_changes(BlockPos::new(2, 64, 0), b.air()));
}
