//! Finding a mob by its network id without walking the whole list: a
//! multiplayer client looks one up for every movement, data, motion and
//! event packet. A `Mob` is ~3 KB, so a linear search touches a cache line
//! per mob: 1000 movement packets in a 3000-mob farm cost ~5 ms a tick that
//! way, against ~0.01 ms through the index.
//!
//! The index is a cache: the mob list changes in many places (spawns,
//! removals, dimension swaps), and none of them has to tell it. A hit is
//! checked against the list, and a miss falls back to the linear search,
//! which rebuilds the index when it finds the mob. Ids are unique in the list
//! (`spawn_entity` drops a mob with the same id before adding one), so the
//! answer is always the linear search's.

use std::collections::hash_map::Entry;
use sunrise_level::fast_hash::{FxHashMap, FxHashSet};
use sunrise_sim::join_seq::{JoinList, StructureStamp};
use sunrise_sim::mobs::Mob;

#[derive(Default)]
pub struct MobIndex {
    slots: FxHashMap<u32, u32>,
}

impl MobIndex {
    /// The position of the mob with this id in `mobs`, as
    /// `mobs.iter().position(|m| m.core.id == id)`.
    pub fn find(&mut self, mobs: &[Mob], id: u32) -> Option<usize> {
        self.position(mobs, |m| m.core.id, id)
    }

    /// Read-only lookup: checks the cached slot before falling back to linear search.
    pub fn find_ref(&self, mobs: &[Mob], id: u32) -> Option<usize> {
        self.position_ref(mobs, |m| m.core.id, id)
    }

    fn position_ref<T>(&self, items: &[T], id_of: impl Fn(&T) -> u32, id: u32) -> Option<usize> {
        if let Some(&i) = self.slots.get(&id)
            && items.get(i as usize).is_some_and(|m| id_of(m) == id)
        {
            return Some(i as usize);
        }
        items.iter().position(|m| id_of(m) == id)
    }

    fn position<T>(&mut self, items: &[T], id_of: impl Fn(&T) -> u32, id: u32) -> Option<usize> {
        if let Some(&i) = self.slots.get(&id)
            && items.get(i as usize).is_some_and(|m| id_of(m) == id)
        {
            return Some(i as usize);
        }
        let i = items.iter().position(|m| id_of(m) == id)?;
        self.slots.clear();
        for (i, m) in items.iter().enumerate() {
            self.slots.entry(id_of(m)).or_insert(i as u32);
        }
        Some(i)
    }

    /// The mob with this id, as `mobs.iter_mut().find(|m| m.core.id == id)`.
    pub fn get_mut<'a>(
        &mut self,
        mobs: &'a mut sunrise_sim::join_seq::JoinList<Mob>,
        id: u32,
    ) -> Option<&'a mut Mob> {
        let i = self.find(mobs, id)?;
        Some(&mut mobs[i])
    }

    /// The mob with this id, as `mobs.iter().find(|m| m.core.id == id)`.
    pub fn get<'a>(&mut self, mobs: &'a [Mob], id: u32) -> Option<&'a Mob> {
        let i = self.find(mobs, id)?;
        Some(&mobs[i])
    }

    /// Immutable indexed borrow: O(1) on cache hit, falls back to linear scan on miss.
    pub fn get_ref<'a>(&self, mobs: &'a [Mob], id: u32) -> Option<&'a Mob> {
        let i = self.find_ref(mobs, id)?;
        Some(&mobs[i])
    }
}

/// Structure-stamped ID-to-index cache for any [`JoinList`].
///
/// Unlike [`MobIndex`], a miss is also O(1) because [`JoinList::structure_stamp`]
/// guarantees no removal, reorder, or ID reassignment occurred since the last sync,
/// and tail `push`es sync incrementally in O(delta). Duplicate IDs are tracked so
/// `find` (`position`), `rfind` (`rposition`), and removals match linear scans
/// bit-for-bit even on synthetic lists with repeated IDs.
#[derive(Default)]
pub struct JoinIdIndex {
    stamp: Option<StructureStamp>,
    indexed_len: usize,
    has_duplicates: bool,
    slots: FxHashMap<u32, u32>,
}

impl JoinIdIndex {
    pub fn clear(&mut self) {
        self.stamp = None;
        self.indexed_len = 0;
        self.has_duplicates = false;
        self.slots.clear();
    }

    fn sync<T, const DIRECT: bool>(
        &mut self,
        list: &JoinList<T, DIRECT>,
        id_of: impl Fn(&T) -> u32,
    ) {
        let stamp = list.structure_stamp();
        if self.stamp == Some(stamp) && self.indexed_len <= list.len() {
            if self.indexed_len < list.len() {
                for (offset, item) in list[self.indexed_len..].iter().enumerate() {
                    let idx = (self.indexed_len + offset) as u32;
                    match self.slots.entry(id_of(item)) {
                        Entry::Vacant(slot) => {
                            slot.insert(idx);
                        }
                        Entry::Occupied(_) => {
                            self.has_duplicates = true;
                        }
                    }
                }
                self.indexed_len = list.len();
            }
            return;
        }
        self.slots.clear();
        self.has_duplicates = false;
        let len = list.len();
        if len > self.slots.capacity() {
            self.slots.reserve(len - self.slots.capacity());
        }
        for (idx, item) in list.iter().enumerate() {
            match self.slots.entry(id_of(item)) {
                Entry::Vacant(slot) => {
                    slot.insert(idx as u32);
                }
                Entry::Occupied(_) => {
                    self.has_duplicates = true;
                }
            }
        }
        self.stamp = Some(stamp);
        self.indexed_len = len;
    }

    /// Position of the first element matching `id`, matching `list.iter().position(...)`.
    pub fn find<T, const DIRECT: bool>(
        &mut self,
        list: &JoinList<T, DIRECT>,
        id_of: impl Fn(&T) -> u32,
        id: u32,
    ) -> Option<usize> {
        if list.is_empty() {
            return None;
        }
        self.sync(list, &id_of);
        let &idx = self.slots.get(&id)?;
        let idx = idx as usize;
        if list.get(idx).is_some_and(|item| id_of(item) == id) {
            return Some(idx);
        }
        // Fallback if an audited in-place edit changed an ID without bumping structure_epoch.
        self.stamp = None;
        self.sync(list, &id_of);
        self.slots.get(&id).map(|&idx| idx as usize)
    }

    /// Position of the last element matching `id`, matching `list.iter().rposition(...)`.
    pub fn rfind<T, const DIRECT: bool>(
        &mut self,
        list: &JoinList<T, DIRECT>,
        id_of: impl Fn(&T) -> u32,
        id: u32,
    ) -> Option<usize> {
        if list.is_empty() {
            return None;
        }
        self.sync(list, &id_of);
        if !self.has_duplicates {
            let &idx = self.slots.get(&id)?;
            let idx = idx as usize;
            if list.get(idx).is_some_and(|item| id_of(item) == id) {
                return Some(idx);
            }
            self.stamp = None;
            self.sync(list, &id_of);
            if !self.has_duplicates {
                return self.slots.get(&id).map(|&idx| idx as usize);
            }
        }
        list.iter().rposition(|item| id_of(item) == id)
    }

    /// Removes every element matching `id`, preserving exact order of survivors.
    /// Skips scanning `list` altogether when `id` is absent.
    pub fn remove_one<T, const DIRECT: bool>(
        &mut self,
        list: &mut JoinList<T, DIRECT>,
        id_of: impl Fn(&T) -> u32,
        id: u32,
    ) -> bool {
        if list.is_empty() {
            return false;
        }
        self.sync(list, &id_of);
        let Some(&idx) = self.slots.get(&id) else {
            return false;
        };
        let idx = idx as usize;
        if !self.has_duplicates && list.get(idx).is_some_and(|item| id_of(item) == id) {
            list.remove(idx);
            if list.len() - idx <= 64 {
                self.slots.remove(&id);
                for (offset, item) in list[idx..].iter().enumerate() {
                    self.slots.insert(id_of(item), (idx + offset) as u32);
                }
                self.indexed_len = list.len();
                self.stamp = Some(list.structure_stamp());
            }
            return true;
        }
        let before = list.len();
        list.retain(|item| id_of(item) != id);
        list.len() != before
    }

    /// Removes every element whose ID is in `ids` / `removed`, preserving exact order.
    /// Returns whether any element was removed, skipping `list` in O(`ids.len()`) when
    /// none of `ids` are present.
    pub fn remove_batch<T, const DIRECT: bool>(
        &mut self,
        list: &mut JoinList<T, DIRECT>,
        id_of: impl Fn(&T) -> u32,
        ids: &[i32],
        removed: &FxHashSet<u32>,
    ) -> bool {
        if list.is_empty() || ids.is_empty() {
            return false;
        }
        if ids.len() == 1 {
            return self.remove_one(list, id_of, ids[0] as u32);
        }
        self.sync(list, &id_of);
        let mut single_idx: Option<usize> = None;
        let mut multiple = false;
        for &raw_id in ids {
            if let Some(&idx) = self.slots.get(&(raw_id as u32)) {
                let idx = idx as usize;
                match single_idx {
                    None => single_idx = Some(idx),
                    Some(prev) if prev == idx => {}
                    Some(_) => {
                        multiple = true;
                        break;
                    }
                }
            }
        }
        let Some(idx) = single_idx else {
            return false;
        };
        if !multiple
            && !self.has_duplicates
            && list
                .get(idx)
                .is_some_and(|item| removed.contains(&id_of(item)))
        {
            let removed_id = id_of(&list[idx]);
            list.remove(idx);
            if list.len() - idx <= 64 {
                self.slots.remove(&removed_id);
                for (offset, item) in list[idx..].iter().enumerate() {
                    self.slots.insert(id_of(item), (idx + offset) as u32);
                }
                self.indexed_len = list.len();
                self.stamp = Some(list.structure_stamp());
            }
            return true;
        }
        let before = list.len();
        list.retain(|item| !removed.contains(&id_of(item)));
        list.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the list went through since the last lookup, the index
    /// answers as the linear search does.
    #[test]
    fn finds_what_a_linear_search_finds_after_any_change() {
        let mut index = MobIndex::default();
        let check = |index: &mut MobIndex, ids: &[u32]| {
            for id in 0..20 {
                let want = ids.iter().position(|&m| m == id);
                assert_eq!(
                    index.position_ref(ids, |&m| m, id),
                    want,
                    "ref id {id} in {ids:?}"
                );
                let found = index.position(ids, |&m| m, id);
                assert_eq!(found, want, "id {id} in {ids:?}");
                assert_eq!(
                    index.position_ref(ids, |&m| m, id),
                    want,
                    "cached ref id {id} in {ids:?}"
                );
            }
        };
        let mut ids = vec![7, 3, 9, 12];
        check(&mut index, &ids);
        ids.remove(1);
        check(&mut index, &ids);
        ids.push(3);
        ids.swap(0, 2);
        check(&mut index, &ids);
        ids.retain(|&m| m != 9);
        ids.insert(0, 15);
        check(&mut index, &ids);
        // Another list altogether: a dimension swapped in.
        check(&mut index, &[12, 15, 1]);
        ids.clear();
        check(&mut index, &ids);
    }

    #[derive(Clone, Debug, PartialEq)]
    struct EntryItem {
        id: u32,
        seq: sunrise_sim::join_seq::JoinSeq,
        y: f64,
        attachment_lifetime: sunrise_mod_runtime::attachments::AttachmentLifetime,
    }

    impl sunrise_sim::join_seq::Joined for EntryItem {
        fn join_seq(&self) -> sunrise_sim::join_seq::JoinSeq {
            self.seq
        }
        fn set_join_seq(&mut self, join: sunrise_sim::join_seq::JoinSeq) {
            self.seq = join;
        }
    }

    impl sunrise_mod_runtime::attachments::HasAttachmentLifetime for EntryItem {
        fn attachment_lifetime(
            &mut self,
        ) -> &mut sunrise_mod_runtime::attachments::AttachmentLifetime {
            &mut self.attachment_lifetime
        }
    }

    fn item(id: u32, y: f64) -> EntryItem {
        EntryItem {
            id,
            seq: sunrise_sim::join_seq::JoinSeq::UNJOINED,
            y,
            attachment_lifetime: Default::default(),
        }
    }

    fn assert_index_parity(
        index: &mut JoinIdIndex,
        list: &JoinList<EntryItem, false>,
        reference: &[(u32, f64)],
        probe_ids: &[u32],
    ) {
        let actual: Vec<(u32, f64)> = list.iter().map(|e| (e.id, e.y)).collect();
        assert_eq!(actual, reference, "list order/values diverged");
        for &id in probe_ids {
            assert_eq!(
                index.find(list, |e| e.id, id),
                list.iter().position(|e| e.id == id),
                "find({id}) mismatch"
            );
            assert_eq!(
                index.rfind(list, |e| e.id, id),
                list.iter().rposition(|e| e.id == id),
                "rfind({id}) mismatch"
            );
        }
    }

    #[test]
    fn join_id_index_matches_linear_scans_and_removals_across_all_edge_cases() {
        let mut index = JoinIdIndex::default();
        let mut list: JoinList<EntryItem, false> = JoinList::default();
        let mut reference: Vec<(u32, f64)> = Vec::new();
        let probes: Vec<u32> = (0..=150).collect();

        // Incremental tail pushes and non-existent lookups.
        assert_index_parity(&mut index, &list, &reference, &probes);
        for id in 1..=100u32 {
            let y = f64::from(id) * 0.5;
            list.push(item(id, y));
            reference.push((id, y));
            if id % 25 == 0 {
                assert_index_parity(&mut index, &list, &reference, &probes);
            }
        }

        // Motion updates via rfind and find match linear scans bit-for-bit.
        for id in [1u32, 50, 100, 140] {
            let idx = index.rfind(&list, |e| e.id, id);
            let want = reference.iter().rposition(|(rid, _)| *rid == id);
            assert_eq!(idx, want);
            if let Some(i) = idx {
                list.update(i, |e| e.y -= 0.04);
                reference[i].1 -= 0.04;
            }
        }
        assert_index_parity(&mut index, &list, &reference, &probes);

        // Single removals: non-existent, tail (in-place shift), mid-tail, front.
        for target in [145u32, 100, 90, 1] {
            let removed = index.remove_one(&mut list, |e| e.id, target);
            let before = reference.len();
            reference.retain(|(id, _)| *id != target);
            assert_eq!(removed, reference.len() != before);
            assert_index_parity(&mut index, &list, &reference, &probes);
        }

        // Batch removals: empty, non-existent only, single-id, repeated ids in batch, mixed ids.
        for batch in [
            vec![],
            vec![130, 131, 132],
            vec![75],
            vec![60, 60, 149],
            vec![2, 3, 50, 50, 99, 140, 10],
        ] {
            let set: FxHashSet<u32> = batch.iter().map(|&id| id as u32).collect();
            let removed = index.remove_batch(&mut list, |e| e.id, &batch, &set);
            let before = reference.len();
            reference.retain(|(id, _)| !set.contains(id));
            assert_eq!(removed, reference.len() != before);
            assert_index_parity(&mut index, &list, &reference, &probes);
        }

        // Duplicate IDs in the list itself: find returns first, rfind returns last,
        // and removals drop every copy while preserving exact survivor order.
        list.push(item(20, 999.0));
        reference.push((20, 999.0));
        list.push(item(120, 1.0));
        reference.push((120, 1.0));
        list.push(item(120, 2.0));
        reference.push((120, 2.0));
        assert_index_parity(&mut index, &list, &reference, &probes);

        // Motion on duplicated ID updates the last occurrence (matching rposition).
        let last_120 = index.rfind(&list, |e| e.id, 120).unwrap();
        assert_eq!(last_120, reference.len() - 1);
        list.update(last_120, |e| e.y = 42.0);
        reference[last_120].1 = 42.0;
        assert_index_parity(&mut index, &list, &reference, &probes);

        assert!(index.remove_one(&mut list, |e| e.id, 20));
        reference.retain(|(id, _)| *id != 20);
        assert_index_parity(&mut index, &list, &reference, &probes);

        let batch = [120i32, 120, 150];
        let set: FxHashSet<u32> = batch.iter().map(|&id| id as u32).collect();
        assert!(index.remove_batch(&mut list, |e| e.id, &batch, &set));
        reference.retain(|(id, _)| !set.contains(id));
        assert_index_parity(&mut index, &list, &reference, &probes);

        // External structural edits (insert, swap, clear, and switching JoinList instances).
        list.insert(0, item(148, 7.0));
        reference.insert(0, (148, 7.0));
        list.swap(0, 5);
        reference.swap(0, 5);
        assert_index_parity(&mut index, &list, &reference, &probes);

        let mut other: JoinList<EntryItem, false> = JoinList::default();
        other.push(item(148, 8.0));
        other.push(item(3, 9.0));
        assert_index_parity(&mut index, &other, &[(148, 8.0), (3, 9.0)], &probes);

        list.clear();
        reference.clear();
        index.clear();
        assert_index_parity(&mut index, &list, &reference, &probes);
    }
}
