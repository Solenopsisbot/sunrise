//! `ItemPredicate`, read once: its codec builds the tests, a roll only runs them.
//!
//! The reader knows nothing of loot, so every place with an item predicate can share it: it asks a
//! [`PredicateRegistries`] which names exist and a [`PredicateWorld`] what a tag or a stored stack holds.
use super::bind::{BindError, BindErrorKind, Obj, at, fail, identifier, number, opt, req, wrong};
use super::kinds::RegistryKind;
use super::location::expected_tag;
use super::number::int_value;
use crate::component_value::{
    Value as Decoded, source::from_component_tag, types::builtin_component_id,
};
use serde_json::Value;
use sunrise_core::identifier::Identifier;
use sunrise_core::nbt::{Compound, Tag, compare_nbt, numeric_int};

/// The registries a predicate names entries and tags of, when it is read.
pub trait PredicateRegistries {
    fn has_entry(&self, registry: RegistryKind, id: &Identifier) -> bool;
    fn has_tag(&self, registry: RegistryKind, tag: &Identifier) -> bool;
}

/// What a test asks beyond the stack's own components.
pub trait PredicateWorld {
    fn in_tag(&self, registry: &str, tag: &str, id: &str) -> bool;
    /// The effective components of a stack stored in another one.
    fn stored(&self, id: &str, patch: &[(String, Option<Tag>)]) -> Compound;
    /// A potion's effects as (effect, duration, amplifier).
    fn potion_effects(&self, potion: &str) -> Vec<(String, i32, i32)>;
}

/// Names are taken as they are, for a predicate whose owner admitted it before.
pub struct AdmittedNames;

impl PredicateRegistries for AdmittedNames {
    fn has_entry(&self, _: RegistryKind, _: &Identifier) -> bool {
        true
    }
    fn has_tag(&self, _: RegistryKind, _: &Identifier) -> bool {
        true
    }
}

/// `MinMaxBounds`: an exact number, or `min` and `max`, both inclusive; absent bounds hold for all.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds<T> {
    min: Option<T>,
    max: Option<T>,
}

impl<T: PartialOrd + Copy> Bounds<T> {
    const ANY: Self = Self {
        min: None,
        max: None,
    };

    fn holds(&self, value: T) -> bool {
        self.min.is_none_or(|min| value >= min) && self.max.is_none_or(|max| value <= max)
    }
}

/// A holder set: `#tag`, one id or a list of ids, each with its namespace written.
#[derive(Clone, Debug)]
enum IdSet {
    Tag(Box<str>),
    Ids(Box<[Box<str>]>),
}

impl IdSet {
    fn contains(&self, registry: &str, id: &str, world: &dyn PredicateWorld) -> bool {
        match self {
            Self::Tag(tag) => world.in_tag(registry, tag, id),
            Self::Ids(ids) => ids.iter().any(|entry| **entry == *id),
        }
    }
}

/// `CollectionPredicate`: each `contains` test holds for some element, each `count` test for a number of
/// elements in its bounds, and the size is in `size`.
#[derive(Clone, Debug)]
struct Collection<T> {
    contains: Box<[T]>,
    counts: Box<[(T, Bounds<i32>)]>,
    size: Bounds<i32>,
}

impl<T> Collection<T> {
    fn holds<E>(&self, elements: &[E], test: impl Fn(&T, &E) -> bool) -> bool {
        self.contains
            .iter()
            .all(|want| elements.iter().any(|element| test(want, element)))
            && self.counts.iter().all(|(want, bounds)| {
                let count = elements.iter().filter(|element| test(want, element));
                bounds.holds(count.count() as i32)
            })
            && self.size.holds(elements.len() as i32)
    }
}

/// `EnchantmentPredicate`.
#[derive(Clone, Debug)]
struct EnchantmentTest {
    enchantments: Option<IdSet>,
    levels: Bounds<i32>,
}

/// `MobEffectsPredicate.MobEffectInstancePredicate` of one effect.
#[derive(Clone, Debug)]
struct EffectTest {
    effect: Box<str>,
    amplifier: Bounds<i32>,
    duration: Bounds<i32>,
    ambient: Option<bool>,
    visible: Option<bool>,
}

/// `FireworkExplosionPredicate.FireworkPredicate`.
#[derive(Clone, Debug)]
struct ExplosionTest {
    shape: Option<Box<str>>,
    twinkle: Option<bool>,
    trail: Option<bool>,
}

/// `AttributeModifiersPredicate.EntryPredicate`.
#[derive(Clone, Debug)]
struct AttributeTest {
    attribute: Option<IdSet>,
    id: Option<Box<str>>,
    amount: Bounds<f64>,
    operation: Option<Box<str>>,
    slot: Option<Box<str>>,
}

/// `DataComponentPredicate`: one of `DataComponentPredicates`, or `AnyValue` of a component type.
#[derive(Clone, Debug)]
enum ComponentTest {
    Any(Box<str>),
    Damage {
        durability: Bounds<i32>,
        damage: Bounds<i32>,
    },
    Enchantments {
        component: &'static str,
        entries: Box<[EnchantmentTest]>,
    },
    Potion {
        potions: Option<IdSet>,
        effects: Option<Collection<Box<[EffectTest]>>>,
    },
    CustomData(Compound),
    /// A list of stacks; `slots` when each is wrapped with its slot.
    Stacks {
        component: &'static str,
        slots: bool,
        items: Option<Collection<ItemPredicate>>,
    },
    Explosion(ExplosionTest),
    Fireworks {
        explosions: Option<Collection<ExplosionTest>>,
        flight_duration: Bounds<i32>,
    },
    WritableBook(Option<Collection<Decoded>>),
    WrittenBook {
        pages: Option<Collection<Decoded>>,
        author: Option<Box<str>>,
        title: Option<Box<str>>,
        generation: Bounds<i32>,
        resolved: Option<bool>,
    },
    Attributes(Option<Collection<AttributeTest>>),
    Trim {
        material: Option<IdSet>,
        pattern: Option<IdSet>,
    },
    Jukebox(Option<IdSet>),
    VillagerType(IdSet),
}

/// One component of `DataComponentExactPredicate`; a value that is no tag equals nothing.
#[derive(Clone, Debug)]
struct ExactComponent {
    id: Box<str>,
    tag: Option<Tag>,
    decoded: Option<Decoded>,
}

impl ExactComponent {
    fn read(id: Box<str>, v: &Value) -> Self {
        let tag = expected_tag(&id, v);
        let decoded = tag
            .as_ref()
            .and_then(|tag| from_component_tag(&id, tag).ok());
        Self { id, tag, decoded }
    }

    /// The same tag, or the same value once both are decoded.
    fn holds(&self, components: &Compound) -> bool {
        let Some((want, have)) = self.tag.as_ref().zip(components.get_str(&self.id)) else {
            return false;
        };
        want == have
            || self.decoded.as_ref().is_some_and(|want| {
                from_component_tag(&self.id, have).is_ok_and(|have| *want == have)
            })
            || (builtin_component_id(&self.id).is_none() && same_numbers(want, have))
    }
}

/// Equal but for the types of their numbers. JSON has one kind of number, and the codec of a mod's component, which would settle
/// the type, isn't known here.
fn same_numbers(want: &Tag, have: &Tag) -> bool {
    let whole = |tag: &Tag| match *tag {
        Tag::Byte(n) => Some(i64::from(n)),
        Tag::Short(n) => Some(i64::from(n)),
        Tag::Int(n) => Some(i64::from(n)),
        Tag::Long(n) => Some(n),
        _ => None,
    };
    let real = |tag: &Tag| match *tag {
        Tag::Float(bits) => Some(f64::from(f32::from_bits(bits))),
        Tag::Double(bits) => Some(f64::from_bits(bits)),
        _ => whole(tag).map(|n| n as f64),
    };
    match (want, have) {
        (Tag::Compound(want), Tag::Compound(have)) => {
            want.len() == have.len()
                && want
                    .iter()
                    .all(|(key, want)| have.get(key).is_some_and(|have| same_numbers(want, have)))
        }
        (Tag::List(want), Tag::List(have)) => {
            want.len() == have.len() && want.iter().zip(have).all(|(a, b)| same_numbers(a, b))
        }
        _ => match (whole(want), whole(have)) {
            (Some(want), Some(have)) => want == have,
            _ => real(want).is_some_and(|want| real(have) == Some(want)) || want == have,
        },
    }
}

/// `DataComponentMatchers`: exact components, then the partial tests.
#[derive(Clone, Debug, Default)]
pub struct ComponentMatchers {
    exact: Box<[ExactComponent]>,
    partial: Box<[ComponentTest]>,
    /// The components both parts read.
    names: Box<[Box<str>]>,
}

/// `ItemPredicate`.
#[derive(Clone, Debug)]
pub struct ItemPredicate {
    items: Option<IdSet>,
    count: Bounds<i32>,
    matchers: ComponentMatchers,
}

/// The item predicates inside one `EntityPredicate`, at the parts that hold them.
#[derive(Clone, Debug, Default)]
pub struct EntityItems {
    equipment: Vec<(Box<str>, ItemPredicate)>,
    slots: Vec<(Box<str>, ItemPredicate)>,
    nested: Vec<(Box<str>, EntityItems)>,
}

static NO_ENTITY_ITEMS: EntityItems = EntityItems {
    equipment: Vec::new(),
    slots: Vec::new(),
    nested: Vec::new(),
};

/// `EntityPredicate`: its parts as written, and its item predicates read.
#[derive(Clone, Debug)]
pub struct EntityPredicate {
    pub json: Value,
    pub items: EntityItems,
}

/// `DamageSourcePredicate`, whose entity predicates sit under `direct_entity` and `source_entity`.
#[derive(Clone, Debug)]
pub struct DamageSourcePredicate {
    pub json: Value,
    pub direct: EntityItems,
    pub causing: EntityItems,
}

/// Reads predicates against the names the data generation has.
pub struct PredicateReader<'a> {
    pub registries: &'a dyn PredicateRegistries,
    /// Whether the predicate was typed in a command: its NBT writes a flag as a number, and every number but zero is true. A file
    /// says `true` or `false`.
    pub typed: bool,
}

type Read<T> = Result<T, BindError>;

fn object<'v>(v: &'v Value, p: &str) -> Read<&'v Obj> {
    v.as_object().ok_or_else(|| wrong(p, "an object", v))
}

fn list<'v>(v: &'v Value, p: &str) -> Read<&'v [Value]> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| wrong(p, "a list", v))
}

fn string(v: &Value, p: &str) -> Read<Box<str>> {
    v.as_str()
        .map(Into::into)
        .ok_or_else(|| wrong(p, "a string", v))
}

fn int(v: &Value, p: &str) -> Read<i32> {
    Ok(int_value(&number(v, p)?) as i32)
}

fn double(v: &Value, p: &str) -> Read<f64> {
    number(v, p)?
        .as_f64()
        .ok_or_else(|| wrong(p, "a number", v))
}

fn field<T>(
    obj: &Obj,
    name: &str,
    p: &str,
    read: impl FnOnce(&Value, &str) -> Read<T>,
) -> Read<Option<T>> {
    opt(obj, name).map(|v| read(v, &at(p, name))).transpose()
}

fn bounds<T: PartialOrd + Copy>(
    v: &Value,
    p: &str,
    read: impl Fn(&Value, &str) -> Read<T>,
) -> Read<Bounds<T>> {
    let Value::Object(obj) = v else {
        let exact = read(v, p)?;
        return Ok(Bounds {
            min: Some(exact),
            max: Some(exact),
        });
    };
    let bounds = Bounds {
        min: field(obj, "min", p, &read)?,
        max: field(obj, "max", p, &read)?,
    };
    if bounds
        .min
        .zip(bounds.max)
        .is_some_and(|(min, max)| min > max)
    {
        let detail = "the minimum is above the maximum".to_owned();
        return Err(fail(p, BindErrorKind::OutOfRange { detail }));
    }
    Ok(bounds)
}

fn ints(obj: &Obj, name: &str, p: &str) -> Read<Bounds<i32>> {
    Ok(field(obj, name, p, |v, p| bounds(v, p, int))?.unwrap_or(Bounds::ANY))
}

fn one_of(v: &Value, p: &str, name: &'static str, known: &[&str]) -> Read<Box<str>> {
    let value = string(v, p)?;
    if known.contains(&&*value) {
        return Ok(value);
    }
    let value = value.into();
    Err(fail(p, BindErrorKind::UnknownValue { name, value }))
}

fn collection<T>(
    v: &Value,
    p: &str,
    test: impl Fn(&Value, &str) -> Read<T>,
) -> Read<Collection<T>> {
    let obj = object(v, p)?;
    let contains = field(obj, "contains", p, |v, p| {
        let tests = list(v, p)?.iter().enumerate();
        tests.map(|(i, v)| test(v, &format!("{p}[{i}]"))).collect()
    })?;
    let counts = field(obj, "count", p, |v, p| {
        let entries = list(v, p)?.iter().enumerate();
        entries
            .map(|(i, v)| {
                let p = &format!("{p}[{i}]");
                let entry = object(v, p)?;
                let want = test(req(entry, "test", p)?, &at(p, "test"))?;
                Ok((want, bounds(req(entry, "count", p)?, &at(p, "count"), int)?))
            })
            .collect()
    })?;
    Ok(Collection {
        contains: contains.unwrap_or_default(),
        counts: counts.unwrap_or_default(),
        size: ints(obj, "size", p)?,
    })
}

impl PredicateReader<'_> {
    /// `ItemPredicate.CODEC`.
    pub fn item(&self, v: &Value, p: &str) -> Read<ItemPredicate> {
        let obj = object(v, p)?;
        Ok(ItemPredicate {
            items: self.set(obj, "items", p, RegistryKind::Item)?,
            count: ints(obj, "count", p)?,
            matchers: self.matchers(obj, p)?,
        })
    }

    /// `DataComponentMatchers.CODEC`, a map codec: `obj` is the predicate that holds both fields.
    pub fn matchers(&self, obj: &Obj, p: &str) -> Read<ComponentMatchers> {
        let exact = field(obj, "components", p, |v, p| {
            let entries = object(v, p)?.iter();
            entries
                .map(|(key, want)| {
                    let id = self.component_type(key, &at(p, key))?;
                    Ok(ExactComponent::read(id, want))
                })
                .collect()
        })?;
        let partial = field(obj, "predicates", p, |v, p| {
            let entries = object(v, p)?.iter();
            entries
                .map(|(key, test)| self.component_test(key, test, &at(p, key)))
                .collect()
        })?;
        let exact: Box<[ExactComponent]> = exact.unwrap_or_default();
        let partial: Box<[ComponentTest]> = partial.unwrap_or_default();
        let mut names: Vec<Box<str>> = exact.iter().map(|component| component.id.clone()).collect();
        names.extend(partial.iter().flat_map(ComponentTest::names).map(Box::from));
        Ok(ComponentMatchers {
            exact,
            partial,
            names: names.into(),
        })
    }

    /// The item predicates of an `EntityPredicate` and of the entities it names.
    pub fn entity_items(&self, v: &Value, p: &str) -> Read<EntityItems> {
        let mut out = EntityItems::default();
        let mut nested = Vec::new();
        for (key, part) in object(v, p)? {
            let p = &at(p, key);
            match key.strip_prefix("minecraft:").unwrap_or(key) {
                "equipment" => out.equipment = self.named_items(part, p)?,
                "slots" => out.slots = self.named_items(part, p)?,
                name @ ("vehicle" | "passenger" | "targeted_entity") => {
                    nested.push((name.into(), self.entity_items(part, p)?));
                }
                _ => {}
            }
        }
        out.nested = nested;
        Ok(out)
    }

    fn named_items(&self, v: &Value, p: &str) -> Read<Vec<(Box<str>, ItemPredicate)>> {
        let entries = object(v, p)?.iter();
        entries
            .map(|(name, item)| Ok((name.as_str().into(), self.item(item, &at(p, name))?)))
            .collect()
    }

    fn flag(&self, v: &Value, p: &str) -> Read<bool> {
        match v {
            Value::Bool(value) => Ok(*value),
            Value::Number(n) if self.typed => Ok(n.as_f64() != Some(0.0)),
            other => Err(wrong(p, "a boolean", other)),
        }
    }

    fn explosion(&self, v: &Value, p: &str) -> Read<ExplosionTest> {
        let obj = object(v, p)?;
        Ok(ExplosionTest {
            shape: field(obj, "shape", p, |v, p| {
                let known = ["small_ball", "large_ball", "star", "creeper", "burst"];
                one_of(v, p, "FireworkShape", &known)
            })?,
            twinkle: field(obj, "has_twinkle", p, |v, p| self.flag(v, p))?,
            trail: field(obj, "has_trail", p, |v, p| self.flag(v, p))?,
        })
    }

    fn component_type(&self, key: &str, p: &str) -> Read<Box<str>> {
        let id = identifier(key, p)?;
        let registry = RegistryKind::DataComponentType;
        if builtin_component_id(id.as_str()).is_some() || self.registries.has_entry(registry, &id) {
            return Ok(id.as_str().into());
        }
        let id = id.to_string();
        Err(fail(p, BindErrorKind::UnknownEntry { registry, id }))
    }

    fn entry(&self, v: &Value, p: &str, registry: RegistryKind) -> Read<Box<str>> {
        let id = identifier(&string(v, p)?, p)?;
        if self.registries.has_entry(registry, &id) {
            return Ok(id.as_str().into());
        }
        let id = id.to_string();
        Err(fail(p, BindErrorKind::UnknownEntry { registry, id }))
    }

    fn id_set(&self, v: &Value, p: &str, registry: RegistryKind) -> Read<IdSet> {
        match v {
            Value::String(text) => match text.strip_prefix('#') {
                Some(tag) => {
                    let tag = identifier(tag, p)?;
                    if self.registries.has_tag(registry, &tag) {
                        return Ok(IdSet::Tag(tag.as_str().into()));
                    }
                    let tag = tag.to_string();
                    Err(fail(p, BindErrorKind::UnknownTag { registry, tag }))
                }
                None => Ok(IdSet::Ids([self.entry(v, p, registry)?].into())),
            },
            Value::Array(ids) => {
                let ids = ids.iter().enumerate();
                ids.map(|(i, id)| self.entry(id, &format!("{p}[{i}]"), registry))
                    .collect::<Read<_>>()
                    .map(IdSet::Ids)
            }
            other => Err(wrong(p, "a holder set (id, #tag or list of ids)", other)),
        }
    }

    fn set(&self, obj: &Obj, name: &str, p: &str, registry: RegistryKind) -> Read<Option<IdSet>> {
        field(obj, name, p, |v, p| self.id_set(v, p, registry))
    }

    /// `DataComponentPredicate.CODEC`: the type names its own test, else a component that is only asked for.
    fn component_test(&self, key: &str, v: &Value, p: &str) -> Read<ComponentTest> {
        let id = identifier(key, p)?;
        let obj = || object(v, p);
        let stacks = |component, slots| {
            let items = field(obj()?, "items", p, |v, p| {
                collection(v, p, |v, p| self.item(v, p))
            })?;
            Ok(ComponentTest::Stacks {
                component,
                slots,
                items,
            })
        };
        let enchantments = |component| {
            let entries = list(v, p)?.iter().enumerate();
            let entries = entries
                .map(|(i, v)| self.enchantment(v, &format!("{p}[{i}]")))
                .collect::<Read<_>>()?;
            Ok(ComponentTest::Enchantments { component, entries })
        };
        match id.as_str() {
            "minecraft:damage" => Ok(ComponentTest::Damage {
                durability: ints(obj()?, "durability", p)?,
                damage: ints(obj()?, "damage", p)?,
            }),
            "minecraft:enchantments" => enchantments("minecraft:enchantments"),
            "minecraft:stored_enchantments" => enchantments("minecraft:stored_enchantments"),
            "minecraft:potion_contents" => Ok(ComponentTest::Potion {
                potions: self.set(obj()?, "potions", p, RegistryKind::Potion)?,
                effects: field(obj()?, "effects", p, |v, p| {
                    collection(v, p, |v, p| self.effects(v, p))
                })?,
            }),
            "minecraft:custom_data" => match super::nbt_predicate_tag(v) {
                Some(Tag::Compound(pattern)) => Ok(ComponentTest::CustomData(pattern)),
                _ => Err(wrong(p, "a compound or its SNBT text", v)),
            },
            "minecraft:container" => stacks("minecraft:container", true),
            "minecraft:bundle_contents" => stacks("minecraft:bundle_contents", false),
            "minecraft:firework_explosion" => self.explosion(v, p).map(ComponentTest::Explosion),
            "minecraft:fireworks" => Ok(ComponentTest::Fireworks {
                explosions: field(obj()?, "explosions", p, |v, p| {
                    collection(v, p, |v, p| self.explosion(v, p))
                })?,
                flight_duration: ints(obj()?, "flight_duration", p)?,
            }),
            "minecraft:writable_book_content" => {
                let page = |v: &Value, p: &str| Ok(Decoded::string(&string(v, p)?));
                let pages = field(obj()?, "pages", p, |v, p| collection(v, p, page))?;
                Ok(ComponentTest::WritableBook(pages))
            }
            "minecraft:written_book_content" => Ok(ComponentTest::WrittenBook {
                pages: field(obj()?, "pages", p, |v, p| collection(v, p, written_page))?,
                author: field(obj()?, "author", p, string)?,
                title: field(obj()?, "title", p, string)?,
                generation: ints(obj()?, "generation", p)?,
                resolved: field(obj()?, "resolved", p, |v, p| self.flag(v, p))?,
            }),
            "minecraft:attribute_modifiers" => {
                let modifiers = field(obj()?, "modifiers", p, |v, p| {
                    collection(v, p, |v, p| self.attribute(v, p))
                })?;
                Ok(ComponentTest::Attributes(modifiers))
            }
            "minecraft:trim" => Ok(ComponentTest::Trim {
                material: self.set(obj()?, "material", p, RegistryKind::TrimMaterial)?,
                pattern: self.set(obj()?, "pattern", p, RegistryKind::TrimPattern)?,
            }),
            "minecraft:jukebox_playable" => Ok(ComponentTest::Jukebox(self.set(
                obj()?,
                "song",
                p,
                RegistryKind::JukeboxSong,
            )?)),
            "minecraft:villager/variant" => Ok(ComponentTest::VillagerType(self.id_set(
                v,
                p,
                RegistryKind::VillagerType,
            )?)),
            _ => {
                let id = self.component_type(key, p)?;
                obj().map(|_| ComponentTest::Any(id))
            }
        }
    }

    fn enchantment(&self, v: &Value, p: &str) -> Read<EnchantmentTest> {
        let obj = object(v, p)?;
        Ok(EnchantmentTest {
            enchantments: self.set(obj, "enchantments", p, RegistryKind::Enchantment)?,
            levels: ints(obj, "levels", p)?,
        })
    }

    fn effects(&self, v: &Value, p: &str) -> Read<Box<[EffectTest]>> {
        let entries = object(v, p)?.iter();
        entries
            .map(|(key, v)| {
                let p = &at(p, key);
                let obj = object(v, p)?;
                let effect = Value::String(key.clone());
                Ok(EffectTest {
                    effect: self.entry(&effect, p, RegistryKind::MobEffect)?,
                    amplifier: ints(obj, "amplifier", p)?,
                    duration: ints(obj, "duration", p)?,
                    ambient: field(obj, "ambient", p, |v, p| self.flag(v, p))?,
                    visible: field(obj, "visible", p, |v, p| self.flag(v, p))?,
                })
            })
            .collect()
    }

    fn attribute(&self, v: &Value, p: &str) -> Read<AttributeTest> {
        let obj = object(v, p)?;
        Ok(AttributeTest {
            attribute: self.set(obj, "attribute", p, RegistryKind::Attribute)?,
            id: field(obj, "id", p, |v, p| {
                Ok(identifier(&string(v, p)?, p)?.as_str().into())
            })?,
            amount: field(obj, "amount", p, |v, p| bounds(v, p, double))?.unwrap_or(Bounds::ANY),
            operation: field(obj, "operation", p, |v, p| {
                let known = ["add_value", "add_multiplied_base", "add_multiplied_total"];
                one_of(v, p, "AttributeOperation", &known)
            })?,
            slot: field(obj, "slot", p, |v, p| {
                let known = [
                    "any", "mainhand", "offhand", "hand", "feet", "legs", "chest", "head", "armor",
                    "body", "saddle",
                ];
                one_of(v, p, "EquipmentSlotGroup", &known)
            })?,
        })
    }
}

/// `WrittenBookPredicate.PagePredicate`: a text component, compared as the book's own page decodes.
fn written_page(v: &Value, p: &str) -> Read<Decoded> {
    let refused = |reason: String| fail(p, BindErrorKind::InvalidComponent { reason });
    let tag = sunrise_core::json_nbt::json_to_tag(v).map_err(|error| refused(error.to_string()))?;
    from_component_tag("minecraft:custom_name", &tag).map_err(refused)
}

fn get<'v>(value: &'v Decoded, name: &str) -> Option<&'v Decoded> {
    let Decoded::Map(entries) = value else {
        return None;
    };
    entries
        .iter()
        .find(|(key, _)| is_text(key, name))
        .map(|(_, value)| value)
}

fn is_text(value: &Decoded, text: &str) -> bool {
    matches!(value, Decoded::String(units) if units.iter().copied().eq(text.encode_utf16()))
}

fn text_of(value: Option<&Decoded>) -> Option<String> {
    match value {
        Some(Decoded::String(units)) => Some(String::from_utf16_lossy(units)),
        _ => None,
    }
}

fn int_of(value: Option<&Decoded>) -> i32 {
    match value {
        Some(Decoded::Byte(n)) => i32::from(*n),
        Some(Decoded::Int(n)) => *n,
        _ => 0,
    }
}

fn elements(value: Option<&Decoded>) -> &[Decoded] {
    match value {
        Some(Decoded::List(values)) => values,
        _ => &[],
    }
}

/// An optional name test against the text of a decoded value.
fn named(want: Option<&str>, have: Option<&Decoded>) -> bool {
    want.is_none_or(|want| have.is_some_and(|have| is_text(have, want)))
}

/// An optional test of a yes or no, which a value leaves out when it is no.
fn flagged(want: Option<bool>, have: Option<&Decoded>) -> bool {
    want.is_none_or(|want| want == (have == Some(&Decoded::Bool(true))))
}

/// An optional set against a holder: one written out in place has no key, so no set holds it.
fn set_holds(
    want: Option<&IdSet>,
    registry: &str,
    have: Option<&Decoded>,
    world: &dyn PredicateWorld,
) -> bool {
    want.is_none_or(|want| text_of(have).is_some_and(|id| want.contains(registry, &id, world)))
}

impl ExplosionTest {
    fn holds(&self, explosion: &Decoded) -> bool {
        named(self.shape.as_deref(), get(explosion, "shape"))
            && flagged(self.twinkle, get(explosion, "has_twinkle"))
            && flagged(self.trail, get(explosion, "has_trail"))
    }
}

/// One `MobEffectInstance` of a potion.
struct Effect {
    id: String,
    duration: i32,
    amplifier: i32,
    ambient: bool,
    visible: bool,
}

/// The potion's own effects, then the custom ones.
fn potion_effects(contents: &Decoded, world: &dyn PredicateWorld) -> Vec<Effect> {
    let own =
        text_of(get(contents, "potion")).map_or_else(Vec::new, |id| world.potion_effects(&id));
    let mut effects: Vec<Effect> = own
        .into_iter()
        .map(|(id, duration, amplifier)| Effect {
            id,
            duration,
            amplifier,
            ambient: false,
            visible: true,
        })
        .collect();
    for custom in elements(get(contents, "custom_effects")) {
        let Some(id) = text_of(get(custom, "id")) else {
            continue;
        };
        effects.push(Effect {
            id,
            duration: int_of(get(custom, "duration")),
            // An unsigned byte, kept as the signed one.
            amplifier: int_of(get(custom, "amplifier")) & 0xff,
            ambient: get(custom, "ambient") == Some(&Decoded::Bool(true)),
            visible: get(custom, "show_particles") != Some(&Decoded::Bool(false)),
        });
    }
    effects
}

/// `MobEffectsPredicate.test`: the effect is listed and its test holds.
fn effect_holds(tests: &[EffectTest], have: &Effect) -> bool {
    tests.iter().any(|want| {
        *want.effect == *have.id
            && want.amplifier.holds(have.amplifier)
            && want.duration.holds(have.duration)
            && want.ambient.is_none_or(|ambient| ambient == have.ambient)
            && want.visible.is_none_or(|visible| visible == have.visible)
    })
}

/// A named enchantment needs a level above zero.
fn enchantment_holds(
    want: &EnchantmentTest,
    levels: &[(String, i32)],
    world: &dyn PredicateWorld,
) -> bool {
    levels.iter().any(|(id, level)| {
        want.levels.holds(*level)
            && want
                .enchantments
                .as_ref()
                .is_none_or(|set| *level != 0 && set.contains("enchantment", id, world))
    })
}

/// The stacks a `container` or `bundle_contents` component holds, empty ones left out.
fn stored_stacks(component: &Tag, slots: bool) -> Vec<Stored> {
    let Tag::List(entries) = component else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| Stored::read(if slots { entry.get("item")? } else { entry }))
        .collect()
}

struct Stored {
    id: String,
    count: i32,
    patch: Vec<(String, Option<Tag>)>,
}

impl Stored {
    fn read(item: &Tag) -> Option<Self> {
        let Some(Tag::String(id)) = item.get("id") else {
            return None;
        };
        let count = item.get("count").map_or(Some(1), numeric_int)?;
        let patch = match item.get("components") {
            Some(Tag::Compound(components)) => components
                .iter()
                .map(|(key, value)| {
                    let key = key.to_string_lossy();
                    match key.strip_prefix('!') {
                        Some(removed) => (full_id(removed), None),
                        None => (full_id(&key), Some(value.clone())),
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        let id = full_id(&id.to_string_lossy());
        (count > 0 && id != "minecraft:air").then_some(Self { id, count, patch })
    }
}

fn full_id(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

impl ComponentTest {
    /// The components the test reads.
    fn names(&self) -> impl Iterator<Item = &str> {
        let (name, other) = match self {
            Self::Any(id) => (&**id, None),
            Self::Damage { .. } => ("minecraft:damage", Some("minecraft:max_damage")),
            Self::Enchantments { component, .. } | Self::Stacks { component, .. } => {
                (*component, None)
            }
            Self::Potion { .. } => ("minecraft:potion_contents", None),
            Self::CustomData(_) => ("minecraft:custom_data", None),
            Self::Explosion(_) => ("minecraft:firework_explosion", None),
            Self::Fireworks { .. } => ("minecraft:fireworks", None),
            Self::WritableBook(_) => ("minecraft:writable_book_content", None),
            Self::WrittenBook { .. } => ("minecraft:written_book_content", None),
            Self::Attributes(_) => ("minecraft:attribute_modifiers", None),
            Self::Trim { .. } => ("minecraft:trim", None),
            Self::Jukebox(_) => ("minecraft:jukebox_playable", None),
            Self::VillagerType(_) => ("minecraft:villager/variant", None),
        };
        std::iter::once(name).chain(other)
    }

    fn holds(&self, components: &Compound, world: &dyn PredicateWorld) -> bool {
        let decoded = |id: &str| {
            let tag = components.get_str(id)?;
            from_component_tag(id, tag).ok()
        };
        match self {
            Self::Any(id) => components.get_str(id).is_some(),
            Self::Damage { durability, damage } => {
                let have = |id| components.get_str(id).and_then(numeric_int);
                have("minecraft:damage").is_some_and(|value| {
                    let max = have("minecraft:max_damage").unwrap_or(0);
                    durability.holds(max.wrapping_sub(value)) && damage.holds(value)
                })
            }
            Self::Enchantments { component, entries } => {
                components.get_str(component).is_some_and(|have| {
                    let levels = enchantment_levels(Some(have));
                    let mut entries = entries.iter();
                    entries.all(|want| enchantment_holds(want, &levels, world))
                })
            }
            Self::Potion { potions, effects } => {
                decoded("minecraft:potion_contents").is_some_and(|have| {
                    set_holds(potions.as_ref(), "potion", get(&have, "potion"), world)
                        && effects.as_ref().is_none_or(|want| {
                            let effects = potion_effects(&have, world);
                            want.holds(&effects, |want, have| effect_holds(want, have))
                        })
                })
            }
            Self::CustomData(pattern) => {
                let empty = Compound::new();
                let have = match components.get_str("minecraft:custom_data") {
                    Some(Tag::Compound(have)) => have,
                    _ => &empty,
                };
                pattern
                    .iter()
                    .all(|(key, value)| compare_nbt(value, have.get(key)))
            }
            Self::Stacks {
                component,
                slots,
                items,
            } => components.get_str(component).is_some_and(|have| {
                items.as_ref().is_none_or(|want| {
                    want.holds(&stored_stacks(have, *slots), |want, stack: &Stored| {
                        want.holds(&stack.id, stack.count, world, || {
                            world.stored(&stack.id, &stack.patch)
                        })
                    })
                })
            }),
            Self::Explosion(want) => {
                decoded("minecraft:firework_explosion").is_some_and(|have| want.holds(&have))
            }
            Self::Fireworks {
                explosions,
                flight_duration,
            } => decoded("minecraft:fireworks").is_some_and(|have| {
                // An unsigned byte, kept as the signed one.
                let flight = int_of(get(&have, "flight_duration")) & 0xff;
                explosions.as_ref().is_none_or(|want| {
                    want.holds(elements(get(&have, "explosions")), ExplosionTest::holds)
                }) && flight_duration.holds(flight)
            }),
            Self::WritableBook(pages) => decoded("minecraft:writable_book_content")
                .is_some_and(|have| pages_hold(pages.as_ref(), &have)),
            Self::WrittenBook {
                pages,
                author,
                title,
                generation,
                resolved,
            } => decoded("minecraft:written_book_content").is_some_and(|have| {
                let own_title = get(&have, "title").and_then(|title| get(title, "raw"));
                named(author.as_deref(), get(&have, "author"))
                    && named(title.as_deref(), own_title)
                    && generation.holds(int_of(get(&have, "generation")))
                    && flagged(*resolved, get(&have, "resolved"))
                    && pages_hold(pages.as_ref(), &have)
            }),
            Self::Attributes(modifiers) => {
                decoded("minecraft:attribute_modifiers").is_some_and(|have| {
                    modifiers.as_ref().is_none_or(|want| {
                        want.holds(elements(Some(&have)), |want, have| {
                            attribute_holds(want, have, world)
                        })
                    })
                })
            }
            Self::Trim { material, pattern } => decoded("minecraft:trim").is_some_and(|have| {
                let holds = |want: &Option<IdSet>, registry, name| {
                    set_holds(want.as_ref(), registry, get(&have, name), world)
                };
                holds(material, "trim_material", "material")
                    && holds(pattern, "trim_pattern", "pattern")
            }),
            Self::Jukebox(song) => decoded("minecraft:jukebox_playable")
                .is_some_and(|have| set_holds(song.as_ref(), "jukebox_song", Some(&have), world)),
            Self::VillagerType(types) => decoded("minecraft:villager/variant")
                .is_some_and(|have| set_holds(Some(types), "villager_type", Some(&have), world)),
        }
    }
}

fn pages_hold(want: Option<&Collection<Decoded>>, book: &Decoded) -> bool {
    want.is_none_or(|want| {
        want.holds(elements(get(book, "pages")), |want, page| {
            get(page, "raw") == Some(want)
        })
    })
}

fn attribute_holds(want: &AttributeTest, have: &Decoded, world: &dyn PredicateWorld) -> bool {
    let amount = match get(have, "amount") {
        Some(Decoded::Double(bits)) => f64::from_bits(*bits),
        _ => return false,
    };
    set_holds(
        want.attribute.as_ref(),
        "attribute",
        get(have, "type"),
        world,
    ) && named(want.id.as_deref(), get(have, "id"))
        && want.amount.holds(amount)
        && named(want.operation.as_deref(), get(have, "operation"))
        // A modifier for any slot leaves its slot out.
        && want.slot.as_deref().is_none_or(|want| {
            get(have, "slot").map_or(want == "any", |have| is_text(have, want))
        })
}

impl ComponentMatchers {
    pub fn is_empty(&self) -> bool {
        self.exact.is_empty() && self.partial.is_empty()
    }

    /// The components a test reads; `holds` needs no other.
    pub fn names(&self) -> &[Box<str>] {
        &self.names
    }

    /// Both parts over effective components.
    pub fn holds(&self, components: &Compound, world: &dyn PredicateWorld) -> bool {
        self.exact
            .iter()
            .all(|component| component.holds(components))
            && self
                .partial
                .iter()
                .all(|test| test.holds(components, world))
    }
}

impl ItemPredicate {
    /// `components` answers the stack's effective components, and is asked last.
    pub fn holds(
        &self,
        id: &str,
        count: i32,
        world: &dyn PredicateWorld,
        components: impl FnOnce() -> Compound,
    ) -> bool {
        self.holds_kind(id, count, world)
            && (self.matchers.is_empty() || self.matchers.holds(&components(), world))
    }

    /// The part that needs no components: the item and its count.
    pub fn holds_kind(&self, id: &str, count: i32, world: &dyn PredicateWorld) -> bool {
        self.items
            .as_ref()
            .is_none_or(|items| items.contains("item", id, world))
            && self.count.holds(count)
    }

    pub fn matchers(&self) -> &ComponentMatchers {
        &self.matchers
    }
}

impl EntityItems {
    pub fn equipment(&self, slot: &str) -> Option<&ItemPredicate> {
        let mut entries = self.equipment.iter();
        entries
            .find(|(name, _)| **name == *slot)
            .map(|(_, item)| item)
    }

    pub fn slots(&self) -> impl Iterator<Item = (&str, &ItemPredicate)> {
        self.slots.iter().map(|(name, item)| (&**name, item))
    }

    /// The items of the entity predicate under `part`.
    pub fn nested(&self, part: &str) -> &Self {
        let mut entries = self.nested.iter();
        entries
            .find(|(name, _)| **name == *part)
            .map_or(&NO_ENTITY_ITEMS, |(_, items)| items)
    }
}

/// The levels of an enchantments component, by enchantment.
pub fn enchantment_levels(component: Option<&Tag>) -> Vec<(String, i32)> {
    let Some(Tag::Compound(levels)) = component else {
        return Vec::new();
    };
    levels
        .iter()
        .filter_map(|(id, level)| Some((full_id(&id.to_string_lossy()), numeric_int(level)?)))
        .collect()
}

#[cfg(test)]
#[path = "item_predicates_tests.rs"]
mod tests;
