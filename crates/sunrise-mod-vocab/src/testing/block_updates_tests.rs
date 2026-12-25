//! What the fake answers for `level_block_updates`: a capability cache that polls it, the
//! generation an invalidation moves, and the block updates it records.
use crate::prelude::LevelBlockUpdatesBackendMut;
use crate::testing::FakeHost;
use crate::{BlockCapabilityCache, BlockSide, ITEMS};

/// A position the fake holds one item slot of a block entity at.
const POS: [i32; 3] = [0, 64, 0];

fn host_with_a_container() -> (FakeHost, crate::LevelRef) {
    let mut host = FakeHost::new();
    let level = host.level.level();
    host.level.block_entity(POS).with_items(1);
    (host, level)
}

fn at(level: crate::LevelRef, pos: [i32; 3]) -> BlockSide {
    BlockSide {
        level,
        pos,
        side: None,
    }
}

#[test]
fn a_capability_cache_polls_the_fake_level_and_looks_again_after_an_invalidation() {
    let (mut host, level) = host_with_a_container();
    // The fake answers no push listener, so the cache takes its polling path.
    assert!(
        host.level_register_capability_listener(at(level, POS))
            .is_none()
    );
    let mut cache = BlockCapabilityCache::new(&ITEMS, level, POS, None);
    assert!(cache.get(&mut host).is_some(), "the game's item handler");
    // Nothing the cache compares moved, so the kept handler answers again; the block entity's
    // slots are only visible to a lookup.
    host.level.block_entity(POS).items = None;
    assert!(cache.get(&mut host).is_some(), "the kept handler");
    // A provider saying its answer there changed moves the generation, so the next poll looks
    // the capability up again and finds no handler there now.
    assert!(level.invalidate_capabilities(&mut host, POS));
    assert!(cache.get(&mut host).is_none());

    // A handler acquired in an aborted scope must expire even when the generation stays put.
    cache.invalidate();
    host.with_test_transaction(|host, _| {
        host.level.block_entity(POS).with_items(1);
        assert!(cache.get(host).is_some());
        (false, ())
    });
    assert!(cache.get(&mut host).is_none());
}

#[test]
fn a_capability_invalidation_moves_the_generation_and_an_abort_keeps_it() {
    let (mut host, level) = host_with_a_container();
    let empty = [1, 64, 0];
    assert_eq!(level.capability_generation(&host, POS), Some(0));
    assert!(level.invalidate_capabilities(&mut host, POS));
    assert_eq!(level.capability_generation(&host, POS), Some(1));
    assert!(level.invalidate_capabilities(&mut host, POS));
    assert_eq!(level.capability_generation(&host, POS), Some(2));
    // A position nothing stands at is unloaded to the fake, as one with no chunk is.
    assert_eq!(level.capability_generation(&host, empty), None);
    assert!(!level.invalidate_capabilities(&mut host, empty));
    // The bump is immediate and survives an abort.
    host.with_test_transaction(|host, _| {
        assert!(level.invalidate_capabilities(host, POS));
        assert_eq!(level.capability_generation(&*host, POS), Some(3));
        (false, ())
    });
    assert_eq!(level.capability_generation(&host, POS), Some(3));
    host.with_test_transaction(|host, _| {
        assert!(level.invalidate_capabilities(host, POS));
        (true, ())
    });
    assert_eq!(level.capability_generation(&host, POS), Some(4));
}

#[test]
fn the_fake_records_block_updates_and_an_abort_drops_them() {
    let (mut host, level) = host_with_a_container();
    assert!(level.set_break_progress(&mut host, -1, POS, 4));
    assert!(level.send_block_updated(&mut host, POS));
    // A position nothing stands at is not told anything.
    assert!(!level.set_break_progress(&mut host, -1, [1, 64, 0], 4));
    host.with_test_transaction(|host, _| {
        assert!(level.send_block_updated(host, POS));
        (false, ())
    });
    assert_eq!(
        host.block_updates,
        [
            crate::testing::FakeBlockUpdate::BreakProgress {
                level,
                breaker: -1,
                pos: POS,
                progress: 4
            },
            crate::testing::FakeBlockUpdate::BlockUpdated { level, pos: POS }
        ]
    );
}
