//! Memoized nether-portal palette eligibility per resident chunk.
//!
//! `Game::find_entity_portals` asks the same sections every tick whether their
//! palette may hold a portal state. The answer only changes when a chunk's
//! blocks change, so it is kept per chunk until the weak handle stops matching.
use crate::{
    chunk::{Chunk, Section},
    fast_hash::{FxHashMap, FxHashSet},
    section_mask::SectionMask,
};
use std::sync::{Arc, Weak};
use sunrise_level::chunk_map::{ChunkMap, ContentRevision};

struct Cached {
    chunk: Weak<Chunk>,
    /// The section each bit of `sections` was read from.
    read: Vec<Weak<Section>>,
    /// The sections whose palette may hold a portal.
    sections: SectionMask,
}

#[derive(Default)]
struct MapPortalSections {
    chunks: FxHashMap<(i32, i32), Cached>,
    /// Resident chunks whose cached `SectionMask` is non-empty.
    non_empty: FxHashSet<(i32, i32)>,
    /// `ChunkMap::content_revision` this `non_empty` summary was last synced to.
    synced_revision: ContentRevision,
}

impl MapPortalSections {
    fn remove(&mut self, key: &(i32, i32)) {
        self.chunks.remove(key);
        self.non_empty.remove(key);
    }
    fn get(
        &mut self,
        key: (i32, i32),
        chunk: &Arc<Chunk>,
        mut portal: impl FnMut(u32) -> bool,
    ) -> SectionMask {
        let cached = self.chunks.entry(key).or_insert_with(|| Cached {
            chunk: Weak::new(),
            read: Vec::new(),
            sections: SectionMask::EMPTY,
        });
        if cached.chunk.as_ptr() != Arc::as_ptr(chunk) {
            if cached.read.len() != chunk.sections.len() {
                cached.read = chunk.sections.iter().map(|_| Weak::new()).collect();
                cached.sections = SectionMask::EMPTY;
            }
            for (i, (section, read)) in chunk.sections.iter().zip(&mut cached.read).enumerate() {
                if read.as_ptr() == Arc::as_ptr(section) {
                    continue;
                }
                // Preserve maybe_has, including unused entries and global palettes.
                if section.blocks.maybe_has(&mut portal) {
                    cached.sections.insert(i);
                } else {
                    cached.sections.remove(i);
                }
                *read = Arc::downgrade(section);
            }
            cached.chunk = Arc::downgrade(chunk);
            if cached.sections.is_empty() {
                self.non_empty.remove(&key);
            } else {
                self.non_empty.insert(key);
            }
        }
        cached.sections
    }
    fn level_may_hold(&mut self, chunks: &ChunkMap, mut portal: impl FnMut(u32) -> bool) -> bool {
        let rev = chunks.content_revision();
        if self.synced_revision != rev {
            if let Some(changed) = chunks.content_changes_since(self.synced_revision) {
                for key in changed {
                    match chunks.get(&key) {
                        Some(chunk) => {
                            self.get(key, chunk, &mut portal);
                        }
                        None => {
                            self.remove(&key);
                        }
                    }
                }
            } else {
                self.non_empty.clear();
                self.chunks.retain(|k, _| chunks.contains_key(k));
                for (&key, chunk) in chunks.iter() {
                    self.get(key, chunk, &mut portal);
                }
            }
            self.synced_revision = rev;
        }
        !self.non_empty.is_empty()
    }
}

/// Resident chunks are immutable behind `Arc`; edits use `Arc::make_mut`.
/// A weak reference detects both edits and replacement, without retaining block
/// data or forcing a deep copy on the next edit. It also prevents address reuse.
/// Keyed by [`ContentRevision::map_id`] so multi-level servers keep each
/// dimension's cache warm across level swaps.
/// Clear this cache whenever the gameplay facts change (including resource reload).
#[derive(Default)]
pub struct PortalSections {
    maps: FxHashMap<u64, MapPortalSections>,
    /// `map_id` last passed to [`Self::level_may_hold`] (`0` for direct `get`/`remove` callers).
    active_map: u64,
}

impl PortalSections {
    pub fn clear(&mut self) {
        self.maps.clear();
        self.active_map = 0;
    }
    pub fn remove(&mut self, key: &(i32, i32)) {
        if let Some(map) = self.maps.get_mut(&self.active_map) {
            map.remove(key);
        }
    }
    /// The sections of `chunk` whose palette may hold a portal, by index
    /// (`MIN_Y`'s section is 0). `portal` is only called while
    /// (re)building an entry, so an unchanged chunk scans its palette once,
    /// and a single-section edit skips unchanged sections.
    pub fn get(
        &mut self,
        key: (i32, i32),
        chunk: &Arc<Chunk>,
        portal: impl FnMut(u32) -> bool,
    ) -> SectionMask {
        self.maps
            .entry(self.active_map)
            .or_default()
            .get(key, chunk, portal)
    }
    /// Whether any resident section in `chunks` has a portal state in its palette.
    /// Synchronizes incrementally against `ChunkMap::content_changes_since` so
    /// steady-state ticks inspect only chunks added, removed, or mutated since the
    /// previous call instead of scanning every loaded column.
    pub fn level_may_hold(&mut self, chunks: &ChunkMap, portal: impl FnMut(u32) -> bool) -> bool {
        let map_id = chunks.content_revision().map_id();
        self.active_map = map_id;
        self.maps
            .entry(map_id)
            .or_default()
            .level_may_hold(chunks, portal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{MIN_Y, SECTIONS, Section};

    #[test]
    fn edits_replacements_compaction_and_reload() {
        let mut cache = PortalSections::default();
        let mut chunk = Arc::new(Chunk::empty(0, 0));
        assert_eq!(cache.get((0, 0), &chunk, |id| id == 7), SectionMask::EMPTY);
        cache.get((0, 0), &chunk, |_| panic!("unchanged chunk rescanned"));
        let worker = chunk.clone();
        Arc::make_mut(&mut chunk).set(0, MIN_Y, 0, 7);
        assert_eq!(
            cache.get((0, 0), &chunk, |id| id == 7),
            SectionMask::single(0)
        );
        assert_eq!(worker.get(0, MIN_Y, 0), 0);
        // Even after the last portal block is removed, its unused palette entry counts.
        Arc::make_mut(&mut chunk).set(0, MIN_Y, 0, 0);
        assert_eq!(
            cache.get((0, 0), &chunk, |id| id == 7),
            SectionMask::single(0)
        );
        Arc::make_mut(&mut Arc::make_mut(&mut chunk).sections[0]).compact();
        assert_eq!(cache.get((0, 0), &chunk, |id| id == 7), SectionMask::EMPTY);
        Arc::make_mut(&mut chunk).sections[SECTIONS - 1] = Arc::new(Section::default());
        cache.clear(); // resource reload, with changed facts for the same state IDs
        assert_eq!(
            cache.get((0, 0), &chunk, |id| id == 0),
            SectionMask::below(SECTIONS),
            "a fresh palette is rescanned for every section"
        );
        cache.remove(&(0, 0));
        assert!(cache.maps[&0].chunks.is_empty());
    }

    #[test]
    fn replacement_at_same_coordinates_and_early_snapshot() {
        let mut cache = PortalSections::default();
        let mut chunk = Arc::new(Chunk::empty(-2, 3));
        let before = cache.get((-2, 3), &chunk, |id| id == 1);
        Arc::make_mut(&mut chunk).set(0, MIN_Y + 16, 0, 1);
        assert_eq!(before, SectionMask::EMPTY);
        assert_eq!(
            cache.get((-2, 3), &chunk, |id| id == 1),
            SectionMask::single(1)
        );
        let weak = Arc::downgrade(&chunk);
        drop(chunk);
        assert!(weak.upgrade().is_none()); // cache does not retain unloaded block data
        let replacement = Arc::new(Chunk::empty(-2, 3));
        assert_eq!(
            cache.get((-2, 3), &replacement, |id| id == 1),
            SectionMask::EMPTY
        );
    }

    #[test]
    fn global_palette_covers_the_whole_id_range() {
        let mut chunk = Chunk::empty(0, 0);
        for i in [0, 9, SECTIONS - 1] {
            Arc::make_mut(&mut chunk.sections[i]).blocks =
                Section::from_blocks(&std::array::from_fn(|j| (j % 300) as u32));
        }
        let chunk = Arc::new(chunk);
        let mut cache = PortalSections::default();
        // Global maybe_has considers the entire ID range, including absent states.
        assert_eq!(
            cache.get((0, 0), &chunk, |id| id == 40000),
            SectionMask::from_iter([0, 9, SECTIONS - 1])
        );
    }

    #[test]
    fn level_may_hold_tracks_loads_edits_unloads_resets_and_map_swaps_incrementally() {
        let mut map = ChunkMap::default();
        for x in 0..8 {
            map.insert((x, 0), Arc::new(Chunk::empty(x, 0)));
        }
        let mut cache = PortalSections::default();
        assert!(!cache.level_may_hold(&map, |id| id == 42));
        // Unchanged map does not touch any chunk or predicate.
        assert!(!cache.level_may_hold(&map, |_| panic!("unchanged map rescanned")));

        // Editing one section of one chunk scans only that section's 2 palette entries
        // ([air, 42]), skipping its 23 unchanged sibling sections.
        Arc::make_mut(map.get_mut(&(3, 0)).unwrap()).set(0, MIN_Y, 0, 42);
        let mut scanned = 0usize;
        assert!(cache.level_may_hold(&map, |id| {
            scanned += 1;
            id == 42
        }));
        assert_eq!(
            scanned, 2,
            "only the edited section's two palette entries [0, 42] should be probed"
        );

        // Many consecutive edits to one chunk coalesce without overflowing the delta ring.
        for x in 0..10_000 {
            Arc::make_mut(map.get_mut(&(2, 0)).unwrap()).set(x & 15, MIN_Y, 0, 1);
        }
        let mut coalesced_scanned = 0usize;
        assert!(cache.level_may_hold(&map, |id| {
            coalesced_scanned += 1;
            id == 42
        }));
        assert_eq!(
            coalesced_scanned, 2,
            "consecutive edits to one chunk should probe only its edited section [0, 1]"
        );

        // Removing the portal chunk clears the level answer without rescanning siblings.
        map.remove(&(3, 0));
        assert!(!cache.level_may_hold(&map, |_| panic!("removal should not rescan siblings")));

        // Alternating a second map (e.g. Overworld + Nether in one tick) keeps both maps'
        // caches warm without forcing a full resync of the first map.
        let mut other = ChunkMap::default();
        let mut portal_chunk = Chunk::empty(0, 0);
        portal_chunk.set(0, MIN_Y, 0, 42);
        other.insert((0, 0), Arc::new(portal_chunk));
        assert!(cache.level_may_hold(&other, |id| id == 42));
        assert!(!cache.level_may_hold(&map, |_| panic!(
            "first map must stay warm across level swap"
        )));
        assert!(cache.level_may_hold(&other, |_| panic!(
            "second map must stay warm across level swap"
        )));

        // Clearing the second map resets its answer without disturbing the first map.
        other.clear();
        assert!(!cache.level_may_hold(&other, |id| id == 42));
        assert!(!cache.level_may_hold(&map, |_| panic!(
            "clearing other map must not resync first map"
        )));
    }
}
