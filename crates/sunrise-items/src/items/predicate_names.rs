//! The names a world gives the registries an item predicate asks about and `Items` keeps no table for.
use sunrise_core::fast_hash::{FxHashMap, FxHashSet};

type Names = FxHashSet<String>;

/// The ids and tags of attributes, songs, trims and villager types, as one world's packs leave them.
#[derive(Debug, Default)]
pub struct PredicateNames {
    ids: FxHashMap<String, Names>,                     // LOOKUP
    tags: FxHashMap<String, FxHashMap<String, Names>>, // LOOKUP
}

impl PredicateNames {
    /// The registries these names cover, without their namespace.
    pub const REGISTRIES: [&'static str; 5] = [
        "attribute",
        "jukebox_song",
        "trim_material",
        "trim_pattern",
        "villager_type",
    ];

    pub fn set_ids(&mut self, registry: &str, given: impl IntoIterator<Item = String>) {
        self.ids
            .insert(registry.to_owned(), given.into_iter().collect());
    }

    pub fn set_tag(&mut self, registry: &str, tag: &str, given: impl IntoIterator<Item = String>) {
        self.tags
            .entry(registry.to_owned())
            .or_default()
            .insert(tag.to_owned(), given.into_iter().collect());
    }

    /// Whether `registry` has `id`, or `None` where only the prepared report knows.
    pub fn has_id(&self, registry: &str, id: &str) -> Option<bool> {
        self.ids.get(registry).map(|ids| ids.contains(id))
    }

    pub fn has_tag(&self, registry: &str, tag: &str) -> bool {
        self.tags
            .get(registry)
            .is_some_and(|tags| tags.contains_key(tag))
    }

    pub fn in_tag(&self, registry: &str, tag: &str, id: &str) -> bool {
        self.tags
            .get(registry)
            .and_then(|tags| tags.get(tag))
            .is_some_and(|ids| ids.contains(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::Items;
    use std::{collections::HashMap, sync::Arc};
    use sunrise_world::loot::LootTags;

    #[test]
    fn a_roll_reads_the_tags_the_world_gave() {
        let mut names = PredicateNames::default();
        for registry in PredicateNames::REGISTRIES {
            names.set_tag(registry, "pack:some", ["pack:one".to_owned()]);
        }
        names.set_ids("trim_material", ["pack:one".to_owned()]);
        assert_eq!(names.has_id("trim_material", "pack:one"), Some(true));
        assert_eq!(names.has_id("trim_material", "pack:two"), Some(false));
        assert_eq!(names.has_id("trim_pattern", "pack:one"), None);
        assert!(names.has_tag("attribute", "pack:some"));
        assert!(!names.has_tag("attribute", "pack:none"));

        let mut items = Items::for_tests(HashMap::new());
        items.predicate_names = Some(Arc::new(names));
        for registry in PredicateNames::REGISTRIES {
            assert!(
                items.contains(registry, "pack:some", "pack:one"),
                "{registry}"
            );
            assert!(
                !items.contains(registry, "pack:some", "pack:two"),
                "{registry}"
            );
            assert!(
                !items.contains(registry, "pack:none", "pack:one"),
                "{registry}"
            );
        }
    }
}
