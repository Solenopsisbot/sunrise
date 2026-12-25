//! The data maps fake: what a registry's published data maps answer.
use crate::{DataMapError, Tag};
use std::{borrow::Cow, collections::BTreeMap};

// no wire: in-process testing harness state, not a mod boundary payload.
/// The data maps a test reads: each registry's maps, holding the entries and values the game
/// would publish, in entry-id order.
///
/// Read them through the handles that answer from a host — a key's `data`, a
/// [`DataMap`](crate::DataMap)'s `entries`, or
/// [`data_map_value`](crate::data_map_value)/[`data_map_entries`](crate::data_map_entries) —
/// after seeding one with [`set`](Self::set). A host with no seeded map reports every map
/// [`DataMapError::Unavailable`](crate::DataMapError::Unavailable), as one before its world
/// loads its data does; once seeded, a map `set` did not give it is
/// [`UnknownType`](crate::DataMapError::UnknownType), and a seeded map that names no value for
/// an entry gives `None`.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct FakeDataMaps {
    /// Registry → map → entries, each list sorted by entry id.
    maps: BTreeMap<String, BTreeMap<String, Vec<(String, Tag)>>>,
}

impl FakeDataMaps {
    /// Seeds data map `map` of `registry` with `entries` and their values, replacing anything
    /// a previous call gave that map: `set("minecraft:item", "test:emc",
    /// &[("minecraft:coal", Tag::Int(10))])` answers an item's EMC as the game's merged maps
    /// would. Entries are kept in id order, and a bare entry id (`"coal"`) gains the
    /// `minecraft` namespace as the game's reads give it one.
    pub fn set(&mut self, registry: &str, map: &str, entries: &[(&str, Tag)]) -> &mut Self {
        let rows: Vec<_> = entries
            .iter()
            .map(|(entry, value)| (full_id(entry).into_owned(), value.clone()))
            .collect::<BTreeMap<_, _>>()
            .into_iter()
            .collect();
        self.maps
            .entry(registry.to_owned())
            .or_default()
            .insert(map.to_owned(), rows);
        self
    }

    /// `entry`'s value in map `map` of `registry`.
    pub(super) fn value(
        &self,
        registry: &str,
        entry: &str,
        map: &str,
    ) -> Result<Option<&Tag>, DataMapError> {
        let entry = full_id(entry);
        let rows = self.entries(registry, map)?;
        Ok(rows
            .binary_search_by(|(id, _)| id.as_str().cmp(entry.as_ref()))
            .ok()
            .map(|index| &rows[index].1))
    }

    /// Every entry of map `map` in `registry`, in id order.
    pub(super) fn entries(
        &self,
        registry: &str,
        map: &str,
    ) -> Result<&[(String, Tag)], DataMapError> {
        if self.maps.is_empty() {
            return Err(DataMapError::Unavailable);
        }
        self.maps
            .get(registry)
            .and_then(|maps| maps.get(map))
            .map(Vec::as_slice)
            .ok_or(DataMapError::UnknownType)
    }
}

/// `id` with the `minecraft` namespace, as the game reads an entry id written bare.
fn full_id(id: &str) -> Cow<'_, str> {
    if id.contains(':') {
        Cow::Borrowed(id)
    } else {
        Cow::Owned(format!("minecraft:{id}"))
    }
}
