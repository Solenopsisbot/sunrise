//! The `[...]` tests of an item predicate argument, read once for the stacks a command asks about.
use super::split_top_level;
use sunrise_command::args::ItemInput;
use sunrise_core::java_string::java_trim;
use sunrise_core::nbt::{Compound, Tag, compare_nbt, parse_snbt};
use sunrise_items::items::ItemStack;
use sunrise_world::loot::item_predicates::{
    AdmittedNames, ComponentMatchers, PredicateReader, PredicateWorld,
};

/// What one term asks of a stack, without its `!`.
enum Test {
    /// `count`, which every stack has.
    Always,
    /// The least and the greatest count.
    Count(Option<i32>, Option<i32>),
    /// A component the stack has, whatever its value.
    Present(String),
    /// `id=value`.
    Equal(String, Tag),
    /// `id~value`, a test of the game's own.
    Matches(ComponentMatchers),
    /// `id~value`, a test a mod registered: the value is in the component's.
    Holds(String, Tag),
    /// A value that isn't read; the parser refuses those.
    Never,
}

struct Term {
    negated: bool,
    test: Test,
}

/// Every group has a term that holds.
pub(in crate::game) struct ItemTests(Vec<Vec<Term>>);

/// What a component test asks of the level: its tags, and the items' own components.
struct Level<'a>(&'a crate::game::ServerGame<'a>);

impl PredicateWorld for Level<'_> {
    fn in_tag(&self, registry: &str, tag: &str, id: &str) -> bool {
        self.0.registry_tag_contains(registry, tag, id)
    }

    fn stored(&self, id: &str, patch: &[(String, Option<Tag>)]) -> Compound {
        let prototype = self.0.common.res.items().component_defaults.get(id);
        sunrise_world::loot::copy::stack_components(prototype, patch)
    }

    fn potion_effects(&self, potion: &str) -> Vec<(String, i32, i32)> {
        sunrise_game_data::potions::effects_of(potion)
    }
}

/// The game's own test `id` over `value`.
fn component_test(id: &str, value: Tag) -> Option<ComponentMatchers> {
    let test = Tag::compound([("predicates", Tag::compound([(id, value)]))]);
    let json = sunrise_game_data::scoreboard::codec_tag_to_json(&test);
    let json = sunrise_world::loot::with_nbt_text(&json, &test);
    let reader = PredicateReader {
        registries: &AdmittedNames,
        typed: true,
    };
    reader.matchers(json.as_object()?, "").ok()
}

impl crate::game::ServerGame<'_> {
    pub(in crate::game) fn item_tests(&self, predicate: &ItemInput) -> ItemTests {
        let text = predicate.components.as_deref().map_or("", java_trim);
        let inner = text
            .strip_prefix('[')
            .and_then(|text| text.strip_suffix(']'))
            .unwrap_or("");
        let groups = split_top_level(inner, ',');
        let groups = groups.iter().filter(|group| !java_trim(group).is_empty());
        ItemTests(
            groups
                .map(|group| {
                    let terms = split_top_level(group, '|');
                    terms.iter().map(|term| self.item_term(term)).collect()
                })
                .collect(),
        )
    }

    fn item_term(&self, term: &str) -> Term {
        let term = java_trim(term);
        let (negated, term) = match term.strip_prefix('!') {
            Some(term) => (true, java_trim(term)),
            None => (false, term),
        };
        let split = term.find(['=', '~']).unwrap_or(term.len());
        let id = java_trim(&term[..split]);
        let id = match id.contains(':') {
            true => id.to_owned(),
            false => format!("minecraft:{id}"),
        };
        let partial = term[split..].starts_with('~');
        let count = id == "minecraft:count";
        let test = match term
            .get(split + 1..)
            .map(|text| parse_snbt(java_trim(text)))
        {
            None if count => Test::Always,
            None => Test::Present(id),
            Some(Err(_)) => Test::Never,
            Some(Ok((value, _))) if count => {
                let (min, max) = sunrise_command::item_tests::count_bounds(&value);
                Test::Count(min, max)
            }
            Some(Ok((value, _))) if !partial => Test::Equal(id, value),
            Some(Ok((value, _))) => match () {
                () if !self.has_component_predicate(&id) => Test::Present(id),
                () if !id.starts_with("minecraft:") => Test::Holds(id, value),
                () => component_test(&id, value).map_or(Test::Never, Test::Matches),
            },
        };
        Term { negated, test }
    }

    /// `Context.lookupPredicateType`: a registered `DataComponentPredicate.Type`, which
    /// comes ahead of `createComponentExistencePredicate`.
    fn has_component_predicate(&self, id: &str) -> bool {
        self.ui
            .registries
            .ids("minecraft:data_component_predicate_type")
            .iter()
            .any(|name| name == id)
    }

    /// `ItemPredicateArgument`: the item, then each group of `tests`.
    pub(in crate::game) fn stack_passes(
        &self,
        predicate: &ItemInput,
        tests: &ItemTests,
        stack: &ItemStack,
    ) -> bool {
        if !self.item_matches(predicate, &stack.item) {
            return false;
        }
        let components = std::cell::OnceCell::new();
        let items = self.common.res.items();
        let components = || {
            components.get_or_init(|| sunrise_items::item_data::effective_components(stack, items))
        };
        let holds = |term: &Term| {
            let holds = match &term.test {
                Test::Always => true,
                Test::Never => false,
                Test::Count(min, max) => {
                    let count = stack.count as i32;
                    min.is_none_or(|min| count >= min) && max.is_none_or(|max| count <= max)
                }
                Test::Present(id) => self.stack_component_present(stack, id),
                Test::Equal(id, want) => components().get_str(id).is_some_and(|have| {
                    sunrise_world::loot::component_value_equals(id, want, have)
                }),
                Test::Matches(matchers) => matchers.holds(components(), &Level(self)),
                Test::Holds(id, want) => components()
                    .get_str(id)
                    .is_some_and(|have| compare_nbt(want, Some(have))),
            };
            holds != term.negated
        };
        tests.0.iter().all(|group| group.iter().any(holds))
    }

    /// [`Self::item_tests`] and [`Self::stack_passes`] for one stack.
    pub fn stack_matches(&self, predicate: &ItemInput, stack: &ItemStack) -> bool {
        self.stack_passes(predicate, &self.item_tests(predicate), stack)
    }
}
