//! Shared persistent component parsing and borrowed decoded-value comparisons.
use crate::properties::resolvable;
use sunrise_core::nbt::Tag;
use sunrise_game_data::registries::Registries;

/// Decode `Identifier.CODEC` without requiring a registered resource.
pub fn identifier(value: &Tag) -> Result<Tag, String> {
    if !matches!(value, Tag::String(_)) {
        return Err("Not a string".into());
    }
    resolvable::identifier(value)
        .map(resolvable::Identifier::to_tag)
        .ok_or_else(|| "Not a valid resource location".into())
}

/// `HolderSetCodec` with `RegistryFixedCodec` and compact singleton spelling.
pub fn holder_set(value: &Tag, registry_key: &str, registry: &Registries) -> Result<Tag, String> {
    let json = sunrise_core::json_nbt::tag_to_json(value).map_err(|error| error.to_string())?;
    let lookup = RegistryLookup {
        registry,
        key: registry_key,
    };
    let set = sunrise_world::holder_set::normalize_with(
        &json,
        &sunrise_world::holder_set::HolderSetKinds::installed(),
        &lookup,
    )?;
    // `HolderSetCodec`'s compact singleton spelling.
    let set = match set {
        serde_json::Value::Array(mut list) if list.len() == 1 => list.remove(0),
        set => set,
    };
    sunrise_core::json_nbt::json_to_tag(&set).map_err(|error| error.to_string())
}

/// One registry as the decoder's admission test: its entry ids and tag names.
struct RegistryLookup<'a> {
    registry: &'a Registries,
    key: &'a str,
}

impl sunrise_world::holder_set::HolderLookup for RegistryLookup<'_> {
    type Id = String;

    fn what(&self) -> &str {
        self.key
    }

    fn registry_key(&self) -> Option<&str> {
        Some(self.key)
    }

    fn entry(&self, id: &str) -> Result<Vec<String>, String> {
        if self.registry.ids(self.key).iter().any(|entry| entry == id) {
            Ok(vec![id.to_owned()])
        } else {
            Err(format!(
                "Failed to get element {id} from registry {}",
                self.key
            ))
        }
    }

    fn tag(&self, tag: &str) -> Result<Vec<String>, String> {
        Err(format!("Missing tag: '{tag}' in '{}'", self.key))
    }

    fn contains_tag(&self, tag: &str) -> bool {
        self.registry.tags(self.key).iter().any(|name| name == tag)
    }

    fn all(&self) -> Result<Vec<String>, String> {
        Ok(self.registry.ids(self.key).to_vec())
    }
}

/// Named sets compare by registry tag identity; direct lists preserve order and duplicates.
pub fn holder_set_equal(a: &Tag, b: &Tag) -> bool {
    enum HolderSet<'a> {
        Named(resolvable::Identifier<'a>),
        Direct(&'a [Tag]),
    }

    fn holders(value: &Tag) -> Option<HolderSet<'_>> {
        match value {
            Tag::String(name) if name.0.first() == Some(&u16::from(b'#')) => {
                resolvable::identifier_units(&name.0[1..]).map(HolderSet::Named)
            }
            value @ Tag::String(_) => Some(HolderSet::Direct(std::slice::from_ref(value))),
            Tag::List(values) => Some(HolderSet::Direct(values)),
            _ => None,
        }
    }

    match (holders(a), holders(b)) {
        (Some(HolderSet::Named(a)), Some(HolderSet::Named(b))) => a == b,
        (Some(HolderSet::Direct(a)), Some(HolderSet::Direct(b))) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    match (canonical_identifier(Some(a)), canonical_identifier(Some(b))) {
                        (Some(a), Some(b)) => a == b,
                        _ => false,
                    }
                })
        }
        _ => false,
    }
}

fn canonical_identifier(value: Option<&Tag>) -> Option<Tag> {
    value
        .and_then(resolvable::identifier)
        .map(resolvable::Identifier::to_tag)
}

/// `DamageResistant.CODEC` has one required field and ignores unknown record fields.
fn damage_types(value: &Tag) -> Option<&Tag> {
    let Tag::Compound(_) = value else {
        return None;
    };
    value.get("types")
}

/// Full persistent `DamageResistant.CODEC`, without inline damage definitions.
pub fn damage_resistant(value: &Tag, registry: &Registries) -> Result<Tag, String> {
    let types = holder_set(
        damage_types(value).ok_or("Missing field types in damage resistance map")?,
        "minecraft:damage_type",
        registry,
    )?;
    Ok(Tag::compound([("types", types)]))
}

pub(crate) fn damage_resistant_equal(a: Option<&Tag>, b: Option<&Tag>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    match (damage_types(a), damage_types(b)) {
        (Some(a), Some(b)) => holder_set_equal(a, b),
        _ => false,
    }
}
