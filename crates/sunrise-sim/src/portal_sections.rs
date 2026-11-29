//! Memoized nether-portal palette eligibility per resident chunk.
//!
//! `Game::find_entity_portals` asks the same sections every tick whether their
//! palette may hold a portal state. The answer only changes when a chunk's
//! blocks change, so it is kept per chunk until the weak handle stops matching.
use crate::{
    chunk::Chunk,
    fast_hash::{FxHashMap, FxHashSet},
    section_mask::SectionMask,
};
use std::sync::{Arc, Weak};
use sunrise_level::chunk_map::ChunkMap;

struct Cached {
    chunk: Weak<Chunk>,
    /// The sections whose palette may hold a portal.
    sections: SectionMask,
}

/// Resident chunks are immutable behind `Arc`; edits use `Arc::make_mut`.
/// A weak reference detects both edits and replacement, without retaining block
/// data or forcing a deep copy on the next edit. It also prevents address reuse.
/// Clear this cache whenever the gameplay facts change (including resource reload).
#[derive(Default)]
pub struct PortalSections {
    chunks: FxHashMap<(i32, i32), Cached>,
    /// Resident chunks whose cached `SectionMask` is non-empty.
    non_empty: FxHashSet<(i32, i32)>,
    /// `ChunkMap::content_revision` this `non_empty` summary was last synced to.
    synced_revision: u64,
}

impl PortalSections {
    pub fn clear(&mut self) {
        self.chunks.clear();
        self.non_empty.clear();
        self.synced_revision = 0;
    }
    pub fn remove(&mut self, key: &(i32, i32)) {
        self.chunks.remove(key);
        self.non_empty.remove(key);
    }
    /// The sections of `chunk` whose palette may hold a portal, by index
    /// (`MIN_Y`'s section is 0). `portal` is only called while
    /// (re)building an entry, so an unchanged chunk scans its palette once.
    pub fn get(
        &mut self,
        key: (i32, i32),
        chunk: &Arc<Chunk>,
        mut portal: impl FnMut(u32) -> bool,
    ) -> SectionMask {
        let cached = self.chunks.entry(key).or_insert_with(|| Cached {
            chunk: Weak::new(),
            sections: SectionMask::EMPTY,
        });
        if cached.chunk.as_ptr() != Arc::as_ptr(chunk) {
            // Preserve maybe_has, including unused entries and global palettes.
            cached.sections = chunk
                .sections
                .iter()
                .enumerate()
                .filter(|(_, section)| section.blocks.maybe_has(&mut portal))
                .map(|(i, _)| i)
                .collect();
            cached.chunk = Arc::downgrade(chunk);
            if cached.sections.is_empty() {
                self.non_empty.remove(&key);
            } else {
                self.non_empty.insert(key);
            }
        }
        cached.sections
    }
    /// Whether any resident section in `chunks` has a portal state in its palette.
    /// Synchronizes incrementally against `ChunkMap::content_changes_since` so
    /// steady-state ticks inspect only chunks added, removed, or mutated since the
    /// previous call instead of scanning every loaded column.
    pub fn level_may_hold(
        &mut self,
        chunks: &ChunkMap,
        mut portal: impl FnMut(u32) -> bool,
    ) -> bool {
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
                    let sections = self.get(key, chunk, &mut portal);
                    if !sections.is_empty() {
                        self.non_empty.insert(key);
                    }
                }
            }
            self.synced_revision = rev;
        }
        !self.non_empty.is_empty()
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
        assert!(cache.chunks.is_empty());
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

        // Editing one chunk scans only that chunk and flips the answer to true.
        Arc::make_mut(map.get_mut(&(3, 0)).unwrap()).set(0, MIN_Y, 0, 42);
        let mut scanned = 0usize;
        assert!(cache.level_may_hold(&map, |id| {
            scanned += 1;
            id == 42
        }));
        assert!(
            scanned > 0 && scanned < 64,
            "only the edited chunk was scanned"
        );

        // Removing the portal chunk clears the level answer without rescanning siblings.
        map.remove(&(3, 0));
        assert!(!cache.level_may_hold(&map, |_| panic!("removal should not rescan siblings")));

        // Swapping to another map forces a resync even if its revision is higher.
        let mut other = ChunkMap::default();
        let mut portal_chunk = Chunk::empty(0, 0);
        portal_chunk.set(0, MIN_Y, 0, 42);
        other.insert((0, 0), Arc::new(portal_chunk));
        assert!(cache.level_may_hold(&other, |id| id == 42));

        // Clearing the map resets the answer to false.
        other.clear();
        assert!(!cache.level_may_hold(&other, |id| id == 42));
    }
}
