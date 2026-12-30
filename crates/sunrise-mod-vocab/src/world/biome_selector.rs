//! Composable biome selection predicates over biome keys, tags and categories.

use crate::{BiomeKey, TagKey, TagMembers, Tags};

// exhaustive: the closed category vocabulary, each backed by its c:is_* convention tag
/// A named biome category; membership is whatever the current c:is_* convention tag layer plus
/// data packs say, never a hard-coded biome list, so modded and datapack biomes participate by
/// joining the tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, sunrise_mod_api_macros::Wire)]
pub enum BiomeCategory {
    /// Biomes in the overworld, backed by `c:is_overworld`.
    Overworld,
    /// Biomes in the nether, backed by `c:is_nether`.
    Nether,
    /// Biomes in the end, backed by `c:is_end`.
    End,
    /// Ocean biomes, backed by `c:is_ocean`.
    Ocean,
    /// Beach biomes, backed by `c:is_beach`.
    Beach,
    /// River biomes, backed by `c:is_river`.
    River,
    /// Forest biomes, backed by `c:is_forest`.
    Forest,
    /// Taiga biomes, backed by `c:is_taiga`.
    Taiga,
    /// Jungle biomes, backed by `c:is_jungle`.
    Jungle,
    /// Savanna biomes, backed by `c:is_savanna`.
    Savanna,
    /// Plains biomes, backed by `c:is_plains`.
    Plains,
    /// Desert biomes, backed by `c:is_desert`.
    Desert,
    /// Badlands biomes, backed by `c:is_badlands`.
    Badlands,
    /// Swamp biomes, backed by `c:is_swamp`.
    Swamp,
    /// Mushroom biomes, backed by `c:is_mushroom`.
    Mushroom,
    /// Mountain biomes, backed by `c:is_mountain`.
    Mountain,
    /// Cave biomes, backed by `c:is_cave`.
    Cave,
    /// Underground biomes, backed by `c:is_underground`.
    Underground,
    /// Icy biomes, backed by `c:is_icy`.
    Icy,
}

impl BiomeCategory {
    /// Returns the convention tag backing this category.
    pub fn tag(self) -> TagKey<BiomeKey> {
        match self {
            Self::Overworld => crate::tags::c::biomes::IS_OVERWORLD,
            Self::Nether => crate::tags::c::biomes::IS_NETHER,
            Self::End => crate::tags::c::biomes::IS_END,
            Self::Ocean => crate::tags::c::biomes::IS_OCEAN,
            Self::Beach => crate::tags::c::biomes::IS_BEACH,
            Self::River => crate::tags::c::biomes::IS_RIVER,
            Self::Forest => crate::tags::c::biomes::IS_FOREST,
            Self::Taiga => crate::tags::c::biomes::IS_TAIGA,
            Self::Jungle => crate::tags::c::biomes::IS_JUNGLE,
            Self::Savanna => crate::tags::c::biomes::IS_SAVANNA,
            Self::Plains => crate::tags::c::biomes::IS_PLAINS,
            Self::Desert => crate::tags::c::biomes::IS_DESERT,
            Self::Badlands => crate::tags::c::biomes::IS_BADLANDS,
            Self::Swamp => crate::tags::c::biomes::IS_SWAMP,
            Self::Mushroom => crate::tags::c::biomes::IS_MUSHROOM,
            Self::Mountain => crate::tags::c::biomes::IS_MOUNTAIN,
            Self::Cave => crate::tags::c::biomes::IS_CAVE,
            Self::Underground => crate::tags::c::biomes::IS_UNDERGROUND,
            Self::Icy => crate::tags::c::biomes::IS_ICY,
        }
    }
}

// no wire: a local predicate value mods store and evaluate against Tags; no registration or wire boundary carries it yet
/// Composable biome selection as data (Fabric BiomeSelectors shape) that mods store, inspect and
/// compare, evaluated against the current Tags snapshot.
///
/// A cold overworld biome that is not ocean:
///
/// ```text
/// And[Category(Overworld), Tag(c:is_cold), Not(Category(Ocean))]
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BiomeSelector {
    /// Matches every biome.
    All,
    /// Matches exactly the given biome key; an unknown key never equals a real biome and does not
    /// panic.
    Biome(BiomeKey),
    /// Matches members of the given biome tag.
    Tag(TagKey<BiomeKey>),
    /// Matches members of the tag backing the given category.
    Category(BiomeCategory),
    /// Matches every biome the inner selector does not match.
    Not(Box<BiomeSelector>),
    /// Matches when every child matches; an empty `And` matches everything.
    And(Vec<BiomeSelector>),
    /// Matches when any child matches; an empty `Or` matches nothing.
    Or(Vec<BiomeSelector>),
}

impl BiomeSelector {
    /// Evaluates this predicate against the biome tag snapshot.
    ///
    /// `All` and `Biome` leaves allocate nothing; `Tag` and `Category` leaves read the member list
    /// per call, so cache the answer per biome set instead of evaluating per position in hot
    /// worldgen loops.
    ///
    /// Missing tags and an unavailable snapshot match nothing (`false`) and never panic.
    /// Collapsing `Unavailable` to `false` means callers who must distinguish it check the
    /// snapshot first, and `Not` of an unknown or unavailable tag matches every biome (pure
    /// algebra, explicit).
    ///
    /// `And` and `Or` short-circuit.
    pub fn matches(&self, tags: &dyn Tags, biome: &BiomeKey) -> bool {
        match self {
            Self::All => true,
            Self::Biome(k) => k == biome,
            Self::Tag(t) => {
                matches!(tags.biomes(*t), TagMembers::Members(m) if m.contains(biome))
            }
            Self::Category(c) => {
                matches!(tags.biomes(c.tag()), TagMembers::Members(m) if m.contains(biome))
            }
            Self::Not(inner) => !inner.matches(tags, biome),
            Self::And(children) => children.iter().all(|child| child.matches(tags, biome)),
            Self::Or(children) => children.iter().any(|child| child.matches(tags, biome)),
        }
    }
}

impl BiomeSelector {
    /// Returns the selector that matches every biome.
    pub fn all() -> Self {
        Self::All
    }

    /// Returns the selector that matches exactly the given biome key.
    pub fn biome(key: BiomeKey) -> Self {
        Self::Biome(key)
    }

    /// Returns the selector that matches the members of the given biome tag.
    pub fn tag(tag: TagKey<BiomeKey>) -> Self {
        Self::Tag(tag)
    }

    /// Returns the selector that matches the members of the tag backing the given category.
    pub fn category(category: BiomeCategory) -> Self {
        Self::Category(category)
    }

    /// Returns the selector that matches every biome this one does not.
    #[must_use]
    pub fn negate(self) -> Self {
        Self::Not(Box::new(self))
    }

    /// Combines this selector with `other` under `And`, flattening one level: an `And` receiver
    /// pushes or extends its children with `other`, and a non-`And` receiver prepends itself to an
    /// `And` `other`'s children. Two non-`And` selectors make a two-child `And`.
    #[must_use]
    pub fn and(self, other: BiomeSelector) -> Self {
        match (self, other) {
            (Self::And(mut children), Self::And(more)) => {
                children.extend(more);
                Self::And(children)
            }
            (Self::And(mut children), other) => {
                children.push(other);
                Self::And(children)
            }
            (selector, Self::And(mut children)) => {
                children.insert(0, selector);
                Self::And(children)
            }
            (selector, other) => Self::And(vec![selector, other]),
        }
    }

    /// Combines this selector with `other` under `Or`, flattening one level: an `Or` receiver
    /// pushes or extends its children with `other`, and a non-`Or` receiver prepends itself to an
    /// `Or` `other`'s children. Two non-`Or` selectors make a two-child `Or`.
    #[must_use]
    pub fn or(self, other: BiomeSelector) -> Self {
        match (self, other) {
            (Self::Or(mut children), Self::Or(more)) => {
                children.extend(more);
                Self::Or(children)
            }
            (Self::Or(mut children), other) => {
                children.push(other);
                Self::Or(children)
            }
            (selector, Self::Or(mut children)) => {
                children.insert(0, selector);
                Self::Or(children)
            }
            (selector, other) => Self::Or(vec![selector, other]),
        }
    }

    /// Returns the `And` of every selector in `selectors`. An empty input matches everything.
    pub fn all_of(selectors: impl IntoIterator<Item = BiomeSelector>) -> Self {
        Self::And(selectors.into_iter().collect())
    }

    /// Returns the `Or` of every selector in `selectors`. An empty input matches nothing.
    pub fn any_of(selectors: impl IntoIterator<Item = BiomeSelector>) -> Self {
        Self::Or(selectors.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::c::biomes::{IS_COLD, IS_FOREST, IS_OCEAN, IS_OVERWORLD};
    use std::collections::HashSet;

    struct FakeTags {
        entries: Vec<(TagKey<BiomeKey>, Vec<BiomeKey>)>,
        unavailable: bool,
    }

    impl Tags for FakeTags {
        fn biomes(&self, tag: TagKey<BiomeKey>) -> TagMembers<BiomeKey> {
            if self.unavailable {
                TagMembers::Unavailable
            } else if let Some((_, members)) = self.entries.iter().find(|(t, _)| *t == tag) {
                TagMembers::Members(members.clone())
            } else {
                TagMembers::Missing
            }
        }
    }

    fn key(id: &str) -> BiomeKey {
        BiomeKey::parse(id).unwrap()
    }

    fn tags(entries: &[(TagKey<BiomeKey>, &[&str])]) -> FakeTags {
        FakeTags {
            entries: entries
                .iter()
                .map(|(tag, members)| (*tag, members.iter().map(|id| key(id)).collect::<Vec<_>>()))
                .collect(),
            unavailable: false,
        }
    }

    #[test]
    fn all_and_biome_selectors_match_only_their_target() {
        let t = tags(&[]);
        let plains = key("minecraft:plains");
        let caverns = key("mymod:crystal_caverns");
        let desert = key("minecraft:desert");
        let all = BiomeSelector::all();
        assert!(all.matches(&t, &plains));
        assert!(all.matches(&t, &caverns));
        let cavern_sel = BiomeSelector::biome(caverns.clone());
        assert!(cavern_sel.matches(&t, &caverns));
        assert!(!cavern_sel.matches(&t, &plains));
        let missing = BiomeSelector::biome(key("mymod:missing"));
        assert!(!missing.matches(&t, &plains));
        assert!(!missing.matches(&t, &desert));
    }

    #[test]
    fn tag_selectors_match_members_and_unknown_tags_match_nothing() {
        let t = tags(&[
            (IS_FOREST, &["minecraft:birch_forest"]),
            (IS_COLD, &["minecraft:birch_forest"]),
        ]);
        let forest = BiomeSelector::tag(IS_FOREST);
        assert!(forest.matches(&t, &key("minecraft:birch_forest")));
        assert!(!forest.matches(&t, &key("minecraft:plains")));
        let cold = BiomeSelector::tag(IS_COLD);
        let birch = key("minecraft:birch_forest");
        assert!(forest.matches(&t, &birch));
        assert!(cold.matches(&t, &birch));
        let ocean = BiomeSelector::tag(IS_OCEAN);
        let plains = key("minecraft:plains");
        assert!(!ocean.matches(&t, &plains));
        assert!(ocean.negate().matches(&t, &plains));
    }

    #[test]
    fn category_selectors_use_the_convention_tag() {
        let t = tags(&[(IS_OVERWORLD, &["minecraft:plains", "minecraft:desert"])]);
        let overworld = BiomeSelector::category(BiomeCategory::Overworld);
        assert!(overworld.matches(&t, &key("minecraft:plains")));
        assert!(overworld.matches(&t, &key("minecraft:desert")));
        assert!(!overworld.matches(&t, &key("minecraft:nether_wastes")));
        assert_eq!(BiomeCategory::Forest.tag(), IS_FOREST);
    }

    #[test]
    fn boolean_algebra_matches_expected_biomes() {
        let t = tags(&[
            (
                IS_OVERWORLD,
                &[
                    "minecraft:snowy_plains",
                    "minecraft:plains",
                    "minecraft:cold_ocean",
                ],
            ),
            (IS_COLD, &["minecraft:snowy_plains", "minecraft:cold_ocean"]),
            (IS_OCEAN, &["minecraft:cold_ocean"]),
        ]);
        let cold_overworld = BiomeSelector::all_of([
            BiomeSelector::category(BiomeCategory::Overworld),
            BiomeSelector::tag(IS_COLD),
            BiomeSelector::category(BiomeCategory::Ocean).negate(),
        ]);
        assert!(cold_overworld.matches(&t, &key("minecraft:snowy_plains")));
        assert!(!cold_overworld.matches(&t, &key("minecraft:plains")));
        assert!(!cold_overworld.matches(&t, &key("minecraft:cold_ocean")));

        let either =
            BiomeSelector::category(BiomeCategory::Overworld).or(BiomeSelector::tag(IS_OCEAN));
        assert!(either.matches(&t, &key("minecraft:plains")));
        assert!(either.matches(&t, &key("minecraft:cold_ocean")));
        assert!(!either.matches(&t, &key("minecraft:nether_wastes")));

        assert!(
            !BiomeSelector::all()
                .negate()
                .matches(&t, &key("minecraft:plains"))
        );
        assert!(BiomeSelector::all_of([]).matches(&t, &key("minecraft:plains")));
        assert!(!BiomeSelector::any_of([]).matches(&t, &key("minecraft:plains")));

        let duplicate_and =
            BiomeSelector::all_of([BiomeSelector::tag(IS_COLD), BiomeSelector::tag(IS_COLD)]);
        let single_and = BiomeSelector::tag(IS_COLD);
        let reordered_and =
            BiomeSelector::all_of([BiomeSelector::tag(IS_COLD), BiomeSelector::tag(IS_FOREST)]);
        let canonical_and =
            BiomeSelector::all_of([BiomeSelector::tag(IS_FOREST), BiomeSelector::tag(IS_COLD)]);
        let duplicate_or =
            BiomeSelector::any_of([BiomeSelector::tag(IS_COLD), BiomeSelector::tag(IS_COLD)]);
        let single_or = BiomeSelector::tag(IS_COLD);
        let reordered_or = BiomeSelector::any_of([
            BiomeSelector::tag(IS_COLD),
            BiomeSelector::category(BiomeCategory::Overworld),
        ]);
        let canonical_or = BiomeSelector::any_of([
            BiomeSelector::category(BiomeCategory::Overworld),
            BiomeSelector::tag(IS_COLD),
        ]);
        for id in [
            "minecraft:snowy_plains",
            "minecraft:plains",
            "minecraft:cold_ocean",
        ] {
            let b = key(id);
            assert_eq!(duplicate_and.matches(&t, &b), single_and.matches(&t, &b));
            assert_eq!(reordered_and.matches(&t, &b), canonical_and.matches(&t, &b));
            assert_eq!(duplicate_or.matches(&t, &b), single_or.matches(&t, &b));
            assert_eq!(reordered_or.matches(&t, &b), canonical_or.matches(&t, &b));
        }
    }

    #[test]
    fn unavailable_tags_collapse_tag_and_category_to_false() {
        let t = FakeTags {
            entries: vec![(IS_FOREST, vec![key("minecraft:plains")])],
            unavailable: true,
        };
        let plains = key("minecraft:plains");
        let forest = BiomeSelector::tag(IS_FOREST);
        assert!(!forest.matches(&t, &plains));
        assert!(!BiomeSelector::category(BiomeCategory::Forest).matches(&t, &plains));
        assert!(BiomeSelector::all().matches(&t, &plains));
        assert!(BiomeSelector::biome(plains.clone()).matches(&t, &plains));
        assert!(forest.negate().matches(&t, &plains));
    }

    #[test]
    fn constructors_and_flattening_build_expected_shapes() {
        let a = BiomeSelector::tag(IS_FOREST);
        let b = BiomeSelector::tag(IS_COLD);
        let c = BiomeSelector::tag(IS_OCEAN);
        match a.clone().and(b.clone()).and(c.clone()) {
            BiomeSelector::And(children) => assert_eq!(children.len(), 3),
            other => panic!("expected And, got {other:?}"),
        }
        match a.clone().or(b.clone().or(c.clone())) {
            BiomeSelector::Or(children) => assert_eq!(children.len(), 3),
            other => panic!("expected Or, got {other:?}"),
        }
        match a.clone().and(b.clone()) {
            BiomeSelector::And(children) => assert_eq!(children, vec![a.clone(), b.clone()]),
            other => panic!("expected And, got {other:?}"),
        }
        match b.clone().or(c.clone()) {
            BiomeSelector::Or(children) => assert_eq!(children, vec![b.clone(), c.clone()]),
            other => panic!("expected Or, got {other:?}"),
        }
        match BiomeSelector::all_of([a.clone(), b.clone()]) {
            BiomeSelector::And(children) => assert_eq!(children.len(), 2),
            other => panic!("expected And, got {other:?}"),
        }
        match BiomeSelector::any_of([a.clone(), b.clone()]) {
            BiomeSelector::Or(children) => assert_eq!(children.len(), 2),
            other => panic!("expected Or, got {other:?}"),
        }
        match a.clone().negate() {
            BiomeSelector::Not(inner) => assert_eq!(*inner, a),
            other => panic!("expected Not, got {other:?}"),
        }
    }

    #[test]
    fn structurally_equal_selectors_have_equal_hashes_and_differing_ones_do_not() {
        let one = BiomeSelector::all_of([
            BiomeSelector::tag(IS_FOREST),
            BiomeSelector::category(BiomeCategory::Overworld),
        ]);
        let two = BiomeSelector::all_of([
            BiomeSelector::tag(IS_FOREST),
            BiomeSelector::category(BiomeCategory::Overworld),
        ]);
        let three = BiomeSelector::tag(IS_FOREST);
        assert_eq!(one, two);
        assert_ne!(one, three);
        let mut set = HashSet::new();
        set.insert(one.clone());
        assert!(set.contains(&two));
        assert!(!set.contains(&three));
    }
}
